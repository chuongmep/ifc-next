//! Builds the index: scans the file in parallel chunks and merges what they
//! find, in file order, into the id table and the per-type lists.

use super::table::{pack, unpack, Buf, Positions, Store, Table, DENSE_SLACK, EMPTY, MAX_OFFSET, TY_MASK};
use super::Model;
use crate::step::{self, Header};
use crate::{bail, FxMap, Result};
use memchr::memmem;
use rayon::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const CHUNK: usize = 4 << 20;

/// Split the DATA section into chunks of about `chunk` bytes that start on
/// likely statement boundaries (`;` + newline + `#`) so that they can be
/// scanned independently.
///
/// The search is purely lexical, so a boundary may fall inside a comment
/// or string that happens to contain `;\n#`. [`Model::index`] detects that
/// (the chunk before such a boundary ends inside an open statement, string
/// or comment, which `scan_with` reports as an error) and the caller then
/// falls back to one sequential pass.
pub(super) fn chunk_bounds(buf: &[u8], start: usize, chunk: usize) -> Vec<usize> {
    let len = buf.len() - start;
    let n = (len / chunk.max(1)).max(1);
    let mut b = vec![start];
    let finder = memmem::Finder::new(b"\n#");
    for k in 1..n {
        let mut p = start + k * (len / n);
        if p <= *b.last().unwrap() {
            continue;
        }
        loop {
            let Some(off) = finder.find(&buf[p..]) else {
                // no boundary up to the end of the file: later chunks have none either
                b.push(buf.len());
                return b;
            };
            let hash = p + off + 1;
            let mut q = p + off;
            while q > start && crate::step::is_ws(buf[q - 1]) {
                q -= 1;
            }
            if q > start && buf[q - 1] == b';' {
                if hash > *b.last().unwrap() {
                    b.push(hash);
                }
                break;
            }
            p = hash;
        }
    }
    b.push(buf.len());
    b
}

/// Local type names, `(id, packed)` records of one chunk, and whether the
/// scan stopped at the final `ENDSEC` before the chunk end.
type ChunkIndex<'a> = (Vec<&'a [u8]>, Vec<(u64, u64)>, bool);

/// Fewer statements than this are merged on one thread.
const PARALLEL: usize = 50_000;

fn empty_slot() -> AtomicU64 {
    AtomicU64::new(EMPTY)
}

/// Incrementally built id table.
#[derive(Default)]
pub(super) struct Builder {
    /// Atomic, so that the statements of many chunks go in at once.
    dense: Vec<AtomicU64>,
    sparse: Option<Vec<(u64, u64)>>,
    pub(super) count: usize,
    duplicates: Vec<u64>,
}

impl Builder {
    fn insert(&mut self, id: u64, packed: u64) {
        self.count += 1;
        if let Some(s) = &mut self.sparse {
            s.push((id, packed));
            return;
        }
        if id >= self.dense.len() as u64 {
            if id > 4 * self.count as u64 + DENSE_SLACK {
                self.make_sparse();
                self.sparse.as_mut().unwrap().push((id, packed));
                return;
            }
            let want = (id as usize + 1).max(self.dense.len() * 3 / 2);
            self.dense.resize_with(want, empty_slot);
        }
        let slot = self.dense[id as usize].get_mut();
        if *slot == EMPTY {
            *slot = packed;
        } else {
            self.count -= 1;
            self.duplicates.push(id);
        }
    }
    /// Insert the statements of `parts`, consecutive parts of the file (ids and
    /// packed offsets): as inserting them one by one in file order.
    fn insert_all(&mut self, parts: &[Vec<(u64, u64)>]) {
        let n: usize = parts.iter().map(Vec::len).sum();
        let max = if n < PARALLEL || self.sparse.is_some() { u64::MAX } else { parts.par_iter().flat_map_iter(|p| p.iter().map(|r| r.0)).max().unwrap_or(0) };
        if max > 4 * (self.count + n) as u64 + DENSE_SLACK {
            for &(id, packed) in parts.iter().flatten() {
                self.insert(id, packed);
            }
            return;
        }
        if max >= self.dense.len() as u64 {
            let want = (max as usize + 1).max(self.dense.len() * 3 / 2);
            self.dense.resize_with(want, empty_slot);
        }
        let dense = &self.dense;
        // the offset is in the high bits: the least value is the first
        // definition, and every collision tells of one that is not
        let mut late: Vec<(u64, u64)> = parts
            .par_iter()
            .flat_map_iter(|part| {
                part.iter().filter_map(|&(id, packed)| {
                    let was = dense[id as usize].fetch_min(packed, Ordering::Relaxed);
                    (was != EMPTY).then(|| (was.max(packed), id))
                })
            })
            .collect();
        late.sort_unstable();
        self.count += n - late.len();
        self.duplicates.extend(late.into_iter().map(|(_, id)| id));
    }
    fn make_sparse(&mut self) {
        let d = std::mem::take(&mut self.dense);
        self.sparse = Some(d.into_iter().map(AtomicU64::into_inner).enumerate().filter(|x| x.1 != EMPTY).map(|(i, p)| (i as u64, p)).collect());
    }
    fn finish(mut self) -> (Table, usize, Vec<u64>) {
        if self.sparse.is_none() && self.dense.len() as u64 > 4 * self.count as u64 + DENSE_SLACK {
            self.make_sparse();
        }
        match self.sparse {
            None => {
                let mut d: Vec<u64> = self.dense.into_iter().map(AtomicU64::into_inner).collect();
                while d.last() == Some(&EMPTY) {
                    d.pop();
                }
                d.shrink_to_fit();
                (Table::Dense { base: 0, slots: Store::Vec(d) }, self.count, self.duplicates)
            }
            Some(mut s) => {
                s.par_sort_by_key(|x| x.0); // stable: first definition first
                let mut dups = self.duplicates;
                let mut ids = Vec::with_capacity(s.len());
                let mut slots = Vec::with_capacity(s.len());
                for (id, p) in s {
                    if ids.last() == Some(&id) {
                        dups.push(id);
                    } else {
                        ids.push(id);
                        slots.push(p);
                    }
                }
                let n = ids.len();
                (Table::Sparse { ids: Store::Vec(ids), slots: Store::Vec(slots) }, n, dups)
            }
        }
    }
}

/// An id table and type names being built from scanned chunks.
#[derive(Default)]
pub(super) struct IndexState {
    pub(super) b: Builder,
    type_ids: FxMap<String, u32>,
    pub(super) names: Vec<String>,
    /// The final `ENDSEC` was seen: nothing after it is entity data.
    pub(super) ended: bool,
}

impl IndexState {
    /// Scan the chunks `buf[bounds[k]..bounds[k + 1]]` in parallel batches and
    /// add their statements in file order (so the first definition of a
    /// duplicate id wins), at offsets moved by `base` (where `buf` starts in
    /// the file). `part`: `buf` is only part of the file, so its end is a
    /// chunk boundary as well.
    ///
    /// Correctness of the split: the first chunk starts at the top level of
    /// the DATA section. A chunk that scans to its end without error ends at
    /// the top level too (an open statement, string or comment at the end
    /// is an error), so the next chunk starts at a real statement boundary
    /// and scans exactly what a sequential pass would. Any error therefore
    /// means "bad boundary or bad file", and the caller re-scans
    /// sequentially. On an error, the chunks before the one that failed are
    /// in: the error comes with the start of that chunk, the top level.
    pub(super) fn add(&mut self, buf: &[u8], bounds: &[usize], base: usize, part: bool) -> std::result::Result<(), (usize, crate::Error)> {
        let windows: Vec<(usize, usize)> = bounds.windows(2).map(|w| (w[0], w[1])).collect();
        let batch = (rayon::current_num_threads() * 4).max(4);
        for group in windows.chunks(batch) {
            if self.ended {
                break;
            }
            let parts: Vec<Result<ChunkIndex>> = group
                .par_iter()
                .map(|&(s, e)| {
                    let mut map: FxMap<&[u8], u32> = FxMap::default();
                    let mut local: Vec<&[u8]> = Vec::new();
                    let mut recs = Vec::with_capacity((e - s) / 80);
                    let found = |r: step::StatementStart| {
                        let name = &buf[r.ty.0..r.ty.1];
                        let ty = *map.entry(name).or_insert_with(|| {
                            local.push(name);
                            local.len() as u32 - 1
                        });
                        recs.push((r.id, pack(r.start, ty)));
                    };
                    let stop = if part { step::scan_part(buf, s, e, found)? } else { step::scan_with(buf, s, e, found)? };
                    Ok((local, recs, stop < e))
                })
                .collect();
            // the statements of the chunks up to the first error or the end
            let mut good = Vec::with_capacity(parts.len());
            let mut failed = None;
            for (part, &(s, _)) in parts.into_iter().zip(group) {
                let (local, recs, ended) = match part {
                    Ok(p) => p,
                    Err(e) => {
                        failed = Some((s, e));
                        break;
                    }
                };
                let remap: Vec<u32> = local
                    .iter()
                    .map(|n| {
                        let s = String::from_utf8_lossy(n).to_ascii_uppercase();
                        *self.type_ids.entry(s.clone()).or_insert_with(|| {
                            self.names.push(s);
                            self.names.len() as u32 - 1
                        })
                    })
                    .collect();
                if self.names.len() as u64 > TY_MASK {
                    failed = Some((s, crate::Error("too many distinct entity types".into())));
                    break;
                }
                good.push((recs, remap));
                if ended {
                    // the final ENDSEC: a sequential scan stops here too, so
                    // whatever later chunks found is not entity data
                    self.ended = true;
                    break;
                }
            }
            // on this thread: spread over the workers, it leaves them contending
            // for one malloc arena (glibc), and all that follows is several times slower
            let good: Vec<Vec<(u64, u64)>> = good
                .into_iter()
                .map(|(mut recs, remap)| {
                    for (_, p) in &mut recs {
                        let (off, t) = unpack(*p);
                        *p = pack(base + off, remap[t as usize]);
                    }
                    recs
                })
                .collect();
            self.b.insert_all(&good);
            if let Some(e) = failed {
                return Err(e);
            }
        }
        Ok(())
    }
}

impl Model {
    pub(super) fn build(buf: Buf) -> Result<Model> {
        Model::build_chunked(buf, CHUNK)
    }

    fn build_chunked(buf: Buf, chunk: usize) -> Result<Model> {
        if buf.len() as u64 >= MAX_OFFSET {
            bail!("file larger than 1 TiB");
        }
        let (header, data) = step::parse_header(&buf)?;
        let bounds = chunk_bounds(&buf, data, chunk);
        match Model::index(&buf, &bounds) {
            Ok((b, names)) => Ok(Model::assemble(buf, header, b, names)),
            // A chunk boundary inside a comment or a multi-line string makes
            // the chunk before it end in an open comment / string /
            // statement, which the scan reports: fall back to one
            // sequential pass (which also reports genuine syntax errors).
            Err(_) if bounds.len() > 2 => {
                let (b, names) = Model::index(&buf, &[data, buf.len()])?;
                Ok(Model::assemble(buf, header, b, names))
            }
            Err(e) => Err(e),
        }
    }

    /// Scan chunks in parallel batches and merge them into the id table in
    /// file order (so the first definition of a duplicate id wins).
    fn index(buf: &[u8], bounds: &[usize]) -> Result<(Builder, Vec<String>)> {
        let mut st = IndexState::default();
        st.add(buf, bounds, 0, false).map_err(|(_, e)| e)?;
        Ok((st.b, st.names))
    }

    pub(super) fn assemble(buf: Buf, header: Header, b: Builder, type_names: Vec<String>) -> Model {
        let (table, count, duplicates) = b.finish();
        let (type_off, pos) = by_type_lists(&table, type_names.len());
        let type_ids = type_names.iter().enumerate().map(|(i, n)| (n.clone(), i as u32)).collect();
        Model { buf, header, table, count, type_names, type_ids, type_off: Store::Vec(type_off), pos, duplicates, not_read: None, origin: None, facts: Default::default(), unreadable: Default::default() }
    }
}

/// Group table positions by type, each group in table order: every part of
/// the table is grouped on its own, then the groups are put together.
fn by_type_lists(table: &Table, ntypes: usize) -> (Vec<u64>, Positions) {
    let n = table.len();
    let pos = if n <= u32::MAX as usize { Positions::U32(Store::Vec(vec![])) } else { Positions::U64(Store::Vec(vec![])) };
    let part = n.div_ceil(rayon::current_num_threads() * 2).max(PARALLEL);
    let parts: Vec<std::ops::Range<usize>> = (0..n).step_by(part).map(|s| s..(s + part).min(n)).collect();
    match pos {
        Positions::U32(_) => {
            let (off, v) = grouped(table, ntypes, &parts, |i| i as u32);
            (off, Positions::U32(Store::Vec(v)))
        }
        Positions::U64(_) => {
            let (off, v) = grouped(table, ntypes, &parts, |i| i as u64);
            (off, Positions::U64(Store::Vec(v)))
        }
    }
}

/// The start of each type's group (and the end of the last), and the groups.
fn grouped<P: Copy + Default + Send + Sync>(table: &Table, ntypes: usize, parts: &[std::ops::Range<usize>], position: impl Fn(usize) -> P + Sync) -> (Vec<u64>, Vec<P>) {
    let by_part: Vec<(Vec<usize>, Vec<P>)> = parts
        .par_iter()
        .map(|range| {
            let mut off = vec![0usize; ntypes + 1];
            for (_, p) in range.clone().filter_map(|i| table.at(i)) {
                off[unpack(p).1 as usize + 1] += 1;
            }
            for t in 0..ntypes {
                off[t + 1] += off[t];
            }
            let mut next = off.clone();
            let mut v = vec![P::default(); off[ntypes]];
            for i in range.clone() {
                if let Some((_, p)) = table.at(i) {
                    let t = unpack(p).1 as usize;
                    v[next[t]] = position(i);
                    next[t] += 1;
                }
            }
            (off, v)
        })
        .collect();
    if by_part.len() == 1 {
        let (off, v) = by_part.into_iter().next().expect("one part");
        return (off.into_iter().map(|o| o as u64).collect(), v);
    }
    let mut off = vec![0u64; ntypes + 1];
    let mut out = vec![P::default(); by_part.iter().map(|(_, v)| v.len()).sum()];
    let mut copies: Vec<(&mut [P], &[P])> = vec![];
    let mut rest = out.as_mut_slice();
    for t in 0..ntypes {
        off[t + 1] = off[t];
        for (o, v) in &by_part {
            let group = &v[o[t]..o[t + 1]];
            if !group.is_empty() {
                let (to, tail) = std::mem::take(&mut rest).split_at_mut(group.len());
                copies.push((to, group));
                rest = tail;
                off[t + 1] += group.len() as u64;
            }
        }
    }
    copies.into_par_iter().for_each(|(to, from)| to.copy_from_slice(from));
    (off, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{dump, file};

    #[test]
    fn parallel_matches_sequential() {
        // ~6 MB so the parallel chunker kicks in; strings contain ";\n#".
        let mut s = String::new();
        for i in 1..120_000u64 {
            s.push_str(&format!("#{i}=IFCLABELLED('a;\n#{i}=X(',(#{},{}.5));\n", i + 1, i));
        }
        let m = Model::from_bytes(file(&s)).unwrap();
        assert_eq!(m.len(), 119_999);
        let a = m.args(77_777).unwrap();
        assert_eq!(a[0].as_str().unwrap(), "a;\n#77777=X(");
        assert_eq!(a[1].as_list().unwrap()[0].as_ref(), Some(77_778));
        assert!(m.duplicates.is_empty());
    }

    #[test]
    fn many_chunks_keep_first_duplicate_and_types() {
        // > 2 chunks of 4 MB; duplicate ids across chunks: first one wins
        let mut s = String::new();
        for i in 1..300_000u64 {
            s.push_str(&format!("#{i}=IFCT{}((#{},'xxxxxxxxxxxxxxxxxxxxxxxx'));\n", i % 7, i + 1));
        }
        s.push_str("#5=IFCLATE(());\n");
        let m = Model::from_bytes(file(&s)).unwrap();
        assert!(m.file_size() > 2 * CHUNK);
        assert_eq!(m.len(), 299_999);
        assert_eq!(m.duplicates, vec![5]);
        assert_eq!(m.type_of(5), Some("IFCT5"));
        assert_eq!(m.count_of("IFCT3"), (1..300_000u64).filter(|i| i % 7 == 3).count());
        assert!(m.by_type("ifct3").all(|e| e.id() % 7 == 3));
        let total: usize = m.type_counts().iter().map(|x| x.1).sum();
        assert_eq!(total, m.len());
        assert_eq!(m.par_iter().count(), m.len());
    }

    #[test]
    fn merging_at_once_is_merging_one_by_one() {
        // many statements: dense ids with repeats inside and across the
        // parts, ids far apart, and a second batch over the first
        for spread in [1u64, 3, 900_000] {
            let parts: Vec<Vec<(u64, u64)>> = (0..7u64)
                .map(|k| (0..30_000u64).map(|i| ((i * 7 + k * 20_000) % 150_000 * spread, pack((k * 30_000 + i) as usize * 10, (i % 5) as u32))).collect())
                .collect();
            let (mut one, mut all) = (Builder::default(), Builder::default());
            for batch in [&parts[..4], &parts[4..]] {
                batch.iter().flatten().for_each(|&(id, p)| one.insert(id, p));
                all.insert_all(batch);
            }
            let ((a, n, mut da), (b, m, mut db)) = (one.finish(), all.finish());
            let rows = |t: &Table| (0..t.len()).filter_map(|i| t.at(i)).collect::<Vec<_>>();
            assert_eq!((n, rows(&a)), (m, rows(&b)), "ids {spread} apart");
            assert!(n < 210_000 && !da.is_empty());
            da.sort_unstable();
            db.sort_unstable();
            assert_eq!(da, db);
            let (off, pos) = by_type_lists(&b, 5);
            let mut want: Vec<(u32, usize)> = (0..b.len()).filter_map(|i| b.at(i).map(|(_, p)| (unpack(p).1, i))).collect();
            want.sort_unstable();
            assert_eq!(off[5] as usize, want.len());
            for (k, &(ty, at)) in want.iter().enumerate() {
                assert_eq!(pos.get(k), at);
                assert!((off[ty as usize]..off[ty as usize + 1]).contains(&(k as u64)));
            }
        }
    }

    #[test]
    fn chunk_split_ignores_comments_and_strings() {
        // `;\n#` inside comments and strings, some of them straddling any
        // split point a small chunk size produces; the comment bodies look
        // like valid statements on their own.
        let mut s = String::new();
        for i in 1..400u64 {
            match i % 5 {
                0 => s.push_str(&format!("#{i}=IFCA('x');\n/* ;\n#{}=PHANTOM(' */\n#{}=IFCB('');\n", i + 1000, i + 2000)),
                1 => s.push_str(&format!("#{i}=IFCC('a;\n#{}=PHANTOM();\n',#{});\n", i + 3000, i + 1)),
                2 => s.push_str(&format!("/* x;\n#{}=PHANTOM(); */\n#{i}=IFCD(/* ;\n#{}=P(); */ 1);\n", i + 4000, i + 5000)),
                3 => s.push_str(&format!("#{i}=IFCE('it''s;\n#{}=P(''');\n", i + 6000)),
                _ => s.push_str(&format!("#{i}=IFCF((1.,2.));\n")),
            }
        }
        let bytes = file(&s);
        let seq = Model::build_chunked(Buf::Owned(bytes.clone()), usize::MAX).unwrap();
        assert_eq!(seq.len(), 399 + 79);
        assert!(seq.type_names().iter().all(|t| t.starts_with("IFC")), "{:?}", seq.type_names());
        for chunk in [7, 16, 33, 64, 100, 257, 1000] {
            let par = Model::build_chunked(Buf::Owned(bytes.clone()), chunk).unwrap();
            assert_eq!(dump(&par), dump(&seq), "chunk size {chunk}");
        }
        // a split inside the comment: the chunk before it must not silently
        // stop, and the scan must not report the phantom statement
        let src = file("#1=IFCA();\n/* ;\n#2=PHANTOM(' */\n#3=IFCB('');\n#4=IFCC();");
        let (_, data) = step::parse_header(&src).unwrap();
        let at = data + memmem::find(&src[data..], b"#2=").unwrap();
        assert!(Model::index(&src, &[data, at, src.len()]).is_err());
        let m = Model::build_chunked(Buf::Owned(src), 1).unwrap();
        assert_eq!(m.iter().map(|e| e.id()).collect::<Vec<_>>(), vec![1, 3, 4]);
    }

    #[test]
    fn chunks_after_the_final_endsec_are_ignored() {
        let mut src = file("#1=IFCA();\n#2=IFCB();");
        src.extend_from_slice(b"garbage;\n#9=IFCZ();\n");
        let seq = Model::build_chunked(Buf::Owned(src.clone()), usize::MAX).unwrap();
        assert_eq!(seq.len(), 2);
        for chunk in [1, 8, 20] {
            assert_eq!(dump(&Model::build_chunked(Buf::Owned(src.clone()), chunk).unwrap()), dump(&seq));
        }
    }

    #[test]
    fn a_file_without_line_breaks_is_searched_once() {
        let buf = vec![b' '; 4 << 20];
        let start = std::time::Instant::now();
        assert_eq!(chunk_bounds(&buf, 0, 256), [0, buf.len()]);
        // a search per chunk reads 32 GiB
        assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
    }
}
