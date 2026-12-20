//! The index saved next to the file (`.ifcx`) and mapped on the next open.

use super::table::{unpack, Buf, Positions, Store, Table, EMPTY, TY_MASK};
use super::Model;
use crate::step::{self, Header};
use crate::{bail, FxMap, Result};
use memmap2::Mmap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"IFCNXIDX";
/// 2: header word 11 holds a [`fingerprint`] of the file contents.
const INDEX_VERSION: u64 = 2;
/// Words in the index file header after [`MAGIC`].
const HEAD_WORDS: usize = 12;
/// [`IndexHeader::kind`] of a [`Table::Dense`].
const KIND_DENSE: u64 = 0;
/// [`IndexHeader::kind`] of a [`Table::Sparse`].
const KIND_SPARSE: u64 = 1;
/// [`IndexHeader::width`] of [`Positions::U32`].
const WIDTH_U32: u64 = 4;
/// [`IndexHeader::width`] of [`Positions::U64`].
const WIDTH_U64: u64 = 8;

/// The header of a saved index: [`HEAD_WORDS`] little-endian `u64`s after
/// [`MAGIC`], in field order. The sections follow, each padded to 8 bytes:
/// type names (`u32` length + bytes each), the table (dense: slots; sparse:
/// ids then slots), the per-type offsets, the positions and the duplicates.
#[derive(Clone, Copy, Debug, PartialEq)]
struct IndexHeader {
    /// [`INDEX_VERSION`].
    version: u64,
    /// [`Stamp::len`] of the indexed file.
    len: u64,
    /// [`Stamp::mtime`] of the indexed file.
    mtime: u64,
    /// [`KIND_DENSE`] or [`KIND_SPARSE`].
    kind: u64,
    /// First id of a dense table (0 when sparse).
    base: u64,
    /// Number of table slots.
    table_len: u64,
    /// Number of entities.
    count: u64,
    /// Number of type names.
    ntypes: u64,
    /// Bytes per position: [`WIDTH_U32`] or [`WIDTH_U64`].
    width: u64,
    /// Number of duplicate ids.
    ndup: u64,
    /// Bytes of the type name section (unpadded).
    names_len: u64,
    /// [`fingerprint`] of the indexed file.
    fingerprint: u64,
}

impl IndexHeader {
    fn to_words(self) -> [u64; HEAD_WORDS] {
        [self.version, self.len, self.mtime, self.kind, self.base, self.table_len, self.count, self.ntypes, self.width, self.ndup, self.names_len, self.fingerprint]
    }
    fn from_words(w: [u64; HEAD_WORDS]) -> IndexHeader {
        let [version, len, mtime, kind, base, table_len, count, ntypes, width, ndup, names_len, fingerprint] = w;
        IndexHeader { version, len, mtime, kind, base, table_len, count, ntypes, width, ndup, names_len, fingerprint }
    }
    /// The header of an index file (`None` without [`MAGIC`] or when too short).
    fn read(file: &[u8]) -> Option<IndexHeader> {
        if file.get(..MAGIC.len())? != MAGIC {
            return None;
        }
        let mut w = [0u64; HEAD_WORDS];
        for (i, x) in w.iter_mut().enumerate() {
            let at = MAGIC.len() + i * 8;
            *x = u64::from_le_bytes(file.get(at..at + 8)?.try_into().ok()?);
        }
        Some(IndexHeader::from_words(w))
    }
}

/// Bytes before the first section of an index file.
const HEAD_BYTES: usize = MAGIC.len() + HEAD_WORDS * 8;

/// Type names section: `count` names, each a `u32` length and UTF-8 bytes,
/// filling `bytes` exactly.
fn decode_type_names(bytes: &[u8], count: usize) -> Option<Vec<String>> {
    // each name takes at least its 4-byte length
    if count > bytes.len() / 4 || count as u64 > TY_MASK + 1 {
        return None;
    }
    let mut names = Vec::with_capacity(count);
    let mut q = 0usize;
    for _ in 0..count {
        let l = u32::from_le_bytes(bytes.get(q..q.checked_add(4)?)?.try_into().ok()?) as usize;
        let s = q.checked_add(4)?;
        names.push(std::str::from_utf8(bytes.get(s..s.checked_add(l)?)?).ok()?.to_string());
        q = s + l;
    }
    (q == bytes.len()).then_some(names)
}

/// Reads consecutive 8-byte aligned sections of a mapped index file.
struct SectionReader {
    map: Arc<Mmap>,
    at: usize,
}

impl SectionReader {
    /// The next `n` items of `w` bytes: their offset (bounds checked).
    fn take(&mut self, n: usize, w: usize) -> Option<usize> {
        let bytes = n.checked_mul(w)?;
        let start = self.at;
        if start.checked_add(bytes)? > self.map.len() {
            return None;
        }
        self.at += bytes.next_multiple_of(8);
        Some(start)
    }
    /// The next `n` raw bytes.
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        let at = self.take(n, 1)?;
        self.map.get(at..at + n)
    }
    fn u64s(&mut self, n: usize) -> Option<Store<u64>> {
        let at = self.take(n, 8)?;
        Some(Store::Map { map: self.map.clone(), at, len: n })
    }
    fn u32s(&mut self, n: usize) -> Option<Store<u32>> {
        let at = self.take(n, 4)?;
        Some(Store::Map { map: self.map.clone(), at, len: n })
    }
    /// Whether every byte of the file was consumed (catches truncation and
    /// trailing garbage).
    fn at_end(&self) -> bool {
        self.at == self.map.len()
    }
}

/// Cheap content fingerprint of an indexed file: its length, first and last
/// 64 KiB and 64 evenly spaced 4 KiB blocks. Catches same-size edits that
/// keep the modification time (copies with preserved timestamps, coarse
/// file-system clocks) without reading the whole file.
fn fingerprint(buf: &[u8]) -> u64 {
    use std::hash::Hasher;
    const EDGE: usize = 64 << 10;
    const BLOCK: usize = 4 << 10;
    const BLOCKS: usize = 64;
    let mut h = crate::FxHasher::default();
    h.write_usize(buf.len());
    h.write(&buf[..buf.len().min(EDGE)]);
    h.write(&buf[buf.len().saturating_sub(EDGE)..]);
    let stride = (buf.len() / BLOCKS).max(1);
    for k in 0..BLOCKS {
        let s = (k * stride).min(buf.len());
        h.write(&buf[s..(s + BLOCK).min(buf.len())]);
    }
    h.finish()
}

/// Why a saved index was not used.
pub(super) enum IndexMiss {
    /// There is none (or it cannot be read).
    Missing,
    /// It is for another version of the file, or of the format.
    Stale(&'static str),
    /// It does not hold together: ignored.
    Damaged,
}

/// Default index location: `<file>.ifcx`.
pub fn index_path_for(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".ifcx");
    PathBuf::from(s)
}

/// Identity of the indexed file: size and modification time.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Stamp {
    len: u64,
    mtime: u64,
}

impl Stamp {
    pub(super) fn of(m: &std::fs::Metadata) -> Stamp {
        let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0);
        Stamp { len: m.len(), mtime }
    }
}

/// A temporary file name next to `path` that no other writer uses: process
/// id, a per-process counter and the current time in nanoseconds.
fn unique_tmp_path(path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut name = path.file_name().map(|s| s.to_owned()).unwrap_or_default();
    name.push(format!(".{}.{n}.{nanos}.tmp", std::process::id()));
    path.with_file_name(name)
}

fn pad8(w: &mut impl Write, n: usize) -> std::io::Result<usize> {
    let p = (8 - n % 8) % 8;
    w.write_all(&[0u8; 8][..p])?;
    Ok(n + p)
}

fn write_words<T: Copy>(w: &mut impl Write, s: &[T]) -> std::io::Result<usize> {
    // SAFETY: T is u32/u64 (plain integers, no padding).
    let bytes = unsafe { std::slice::from_raw_parts(s.as_ptr() as *const u8, std::mem::size_of_val(s)) };
    for c in bytes.chunks(64 << 20) {
        w.write_all(c)?;
    }
    pad8(w, bytes.len())
}

impl Model {
    /// Save the index so the next [`Model::open`] maps it instead of
    /// re-scanning the file.
    pub fn save_index_to(&self, path: impl AsRef<Path>, source: impl AsRef<Path>) -> Result<()> {
        let meta = std::fs::metadata(source.as_ref()).map_err(|e| crate::Error(e.to_string()))?;
        if meta.len() != self.buf.len() as u64 {
            bail!("source file does not match the model");
        }
        let t = crate::trace::Timer::start();
        self.save_index(path.as_ref(), Stamp::of(&meta)).map_err(|e| {
            log::warn!(target: "ifcnext::model", "cannot save the index {}: {e}", path.as_ref().display());
            crate::Error(e.to_string())
        })?;
        log::info!(target: "ifcnext::model", "saved index {} ({} entities), {t}", path.as_ref().display(), self.len());
        Ok(())
    }

    /// Write the index to a uniquely named temporary file next to `path`,
    /// then rename it over `path`, so that concurrent writers never mix
    /// their bytes and readers only ever see a complete file.
    pub(super) fn save_index(&self, path: &Path, stamp: Stamp) -> std::io::Result<()> {
        if !cfg!(target_endian = "little") {
            return Ok(());
        }
        let tmp = unique_tmp_path(path);
        let r = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .and_then(|f| self.write_index(f, stamp))
            .and_then(|()| std::fs::rename(&tmp, path));
        if r.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        r
    }

    fn write_index(&self, f: std::fs::File, stamp: Stamp) -> std::io::Result<()> {
        let mut w = std::io::BufWriter::with_capacity(8 << 20, f);
        let (kind, base) = match &self.table {
            Table::Dense { base, .. } => (KIND_DENSE, *base),
            Table::Sparse { .. } => (KIND_SPARSE, 0),
        };
        let width = match &self.pos {
            Positions::U32(_) => WIDTH_U32,
            Positions::U64(_) => WIDTH_U64,
        };
        let mut names = Vec::new();
        for n in &self.type_names {
            names.extend_from_slice(&(n.len() as u32).to_le_bytes());
            names.extend_from_slice(n.as_bytes());
        }
        let head = IndexHeader {
            version: INDEX_VERSION,
            len: stamp.len,
            mtime: stamp.mtime,
            kind,
            base,
            table_len: self.table.len() as u64,
            count: self.count as u64,
            ntypes: self.type_names.len() as u64,
            width,
            ndup: self.duplicates.len() as u64,
            names_len: names.len() as u64,
            fingerprint: fingerprint(&self.buf),
        };
        w.write_all(MAGIC)?;
        write_words(&mut w, &head.to_words())?;
        w.write_all(&names)?;
        pad8(&mut w, names.len())?;
        match &self.table {
            Table::Dense { slots, .. } => {
                write_words(&mut w, slots)?;
            }
            Table::Sparse { ids, slots } => {
                write_words(&mut w, ids)?;
                write_words(&mut w, slots)?;
            }
        }
        write_words(&mut w, &self.type_off)?;
        match &self.pos {
            Positions::U32(s) => write_words(&mut w, s)?,
            Positions::U64(s) => write_words(&mut w, s)?,
        };
        write_words(&mut w, &self.duplicates)?;
        w.into_inner().map_err(|e| e.into_error())?.sync_all()
    }

    /// Map a saved index; why not when it is missing, stale or damaged.
    ///
    /// The index is untrusted input: every count, offset, id and type number
    /// is checked against the file and the other arrays before it is used,
    /// so a corrupt, truncated or tampered index is discarded (and the file
    /// re-parsed) instead of causing a panic later.
    pub(super) fn load_index(buf: &[u8], path: &Path, stamp: Stamp) -> std::result::Result<Model, IndexMiss> {
        if !cfg!(target_endian = "little") {
            return Err(IndexMiss::Missing);
        }
        let f = std::fs::File::open(path).map_err(|_| IndexMiss::Missing)?;
        // SAFETY: index files are written atomically (rename) and never
        // modified in place; their contents are validated below.
        let map = Arc::new(unsafe { Mmap::map(&f) }.map_err(|_| IndexMiss::Damaged)?);
        let h = IndexHeader::read(&map).ok_or(IndexMiss::Damaged)?;
        if h.version != INDEX_VERSION {
            return Err(IndexMiss::Stale("written by another version"));
        }
        if h.len != stamp.len || h.mtime != stamp.mtime || stamp.len != buf.len() as u64 {
            return Err(IndexMiss::Stale("the file changed since it was saved"));
        }
        if h.fingerprint != fingerprint(buf) {
            return Err(IndexMiss::Stale("the file contents changed"));
        }
        Model::read_index(buf, map, &h).ok_or(IndexMiss::Damaged)
    }

    /// The model of a mapped index whose header `h` matches the file `buf`.
    fn read_index(buf: &[u8], map: Arc<Mmap>, h: &IndexHeader) -> Option<Model> {
        let size = |w: u64| usize::try_from(w).ok();
        let (tlen, count, ntypes, ndup, nlen) = (size(h.table_len)?, size(h.count)?, size(h.ntypes)?, size(h.ndup)?, size(h.names_len)?);
        let mut r = SectionReader { map, at: HEAD_BYTES };
        let type_names = decode_type_names(r.bytes(nlen)?, ntypes)?;
        let table = match h.kind {
            KIND_DENSE => Table::Dense { base: h.base, slots: r.u64s(tlen)? },
            KIND_SPARSE => {
                let ids = r.u64s(tlen)?;
                Table::Sparse { ids, slots: r.u64s(tlen)? }
            }
            _ => return None,
        };
        let type_off = r.u64s(ntypes.checked_add(1)?)?;
        let npos = usize::try_from(*type_off.last()?).ok()?;
        let pos = match h.width {
            WIDTH_U32 => Positions::U32(r.u32s(npos)?),
            WIDTH_U64 => Positions::U64(r.u64s(npos)?),
            _ => return None,
        };
        let duplicates = r.u64s(ndup)?.to_vec();
        if !r.at_end() {
            return None;
        }
        let type_ids: FxMap<String, u32> = type_names.iter().enumerate().map(|(i, n)| (n.clone(), i as u32)).collect();
        if type_ids.len() != ntypes {
            return None;
        }
        // the file buffer is attached by the caller
        let m = Model { buf: Buf::Owned(Vec::new()), header: Header::default(), table, count, type_names, type_ids, type_off, pos, duplicates };
        m.index_is_consistent(buf).then_some(m)
    }

    /// Check the invariants that [`Model`]'s accessors rely on for an index
    /// read from disk: packed slots point inside the file and at known types,
    /// sparse ids are strictly increasing, `count` matches the occupied slots,
    /// and the per-type lists exactly partition the occupied slots by type.
    /// A sample of entries is also checked against the file itself (`#id` at
    /// the recorded offset) without paging in the whole file.
    ///
    /// `self` comes from [`Model::load_index`] and has no file buffer yet:
    /// `buf` is the file.
    fn index_is_consistent(&self, buf: &[u8]) -> bool {
        self.occupied_slots(buf) == Some(self.count) && self.type_lists_match_table() && self.sampled_slots_match_file(buf)
    }

    /// Number of occupied slots, or `None` when one is invalid or the ids are out of order.
    fn occupied_slots(&self, buf: &[u8]) -> Option<usize> {
        let is_valid = |p: u64| {
            let (off, t) = unpack(p);
            p != EMPTY && off < buf.len() && (t as usize) < self.type_names.len()
        };
        match &self.table {
            Table::Dense { base, slots } => {
                base.checked_add(slots.len() as u64)?;
                let mut occupied = 0usize;
                for &p in slots.iter().filter(|&&p| p != EMPTY) {
                    if !is_valid(p) {
                        return None;
                    }
                    occupied += 1;
                }
                Some(occupied)
            }
            Table::Sparse { ids, slots } => {
                let ok = ids.windows(2).all(|w| w[0] < w[1]) && slots.iter().all(|&p| is_valid(p));
                ok.then_some(self.table.len())
            }
        }
    }

    /// Whether the CSR per-type lists have monotonic offsets covering every
    /// entity once, each position pointing at an occupied slot of that type,
    /// after the one before it.
    fn type_lists_match_table(&self) -> bool {
        let type_off: &[u64] = &self.type_off;
        let (ntypes, count) = (self.type_names.len(), self.count);
        if type_off.len() != ntypes + 1 || type_off[0] != 0 || type_off[ntypes] != count as u64 || type_off.windows(2).any(|w| w[0] > w[1]) {
            return false;
        }
        let npos = match &self.pos {
            Positions::U32(s) => s.len(),
            Positions::U64(s) => s.len(),
        };
        if npos != count {
            return false;
        }
        let tlen = self.table.len();
        for t in 0..ntypes {
            let first = type_off[t] as usize;
            for i in first..type_off[t + 1] as usize {
                let p = self.pos.get(i);
                if i > first && p <= self.pos.get(i - 1) {
                    return false;
                }
                match (p < tlen).then(|| self.table.at(p)).flatten() {
                    Some((_, packed)) if unpack(packed).1 as usize == t => {}
                    _ => return false,
                }
            }
        }
        true
    }

    /// Spot-check that offsets really point at the statements of those ids
    /// and types (size + mtime alone do not prove the file is unchanged).
    fn sampled_slots_match_file(&self, buf: &[u8]) -> bool {
        const SAMPLES: usize = 64;
        let tlen = self.table.len();
        let stride = (tlen / SAMPLES).max(1);
        (0..tlen).step_by(stride).filter_map(|i| self.table.at(i)).all(|(id, p)| {
            let (off, t) = unpack(p);
            step::stmt_head(buf, off, buf.len()).is_ok_and(|h| h.id == id && buf[h.ty.0..h.ty.1].eq_ignore_ascii_case(self.type_names[t as usize].as_bytes()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{dump, file, walk};
    use crate::OpenOptions;

    #[test]
    fn saved_index_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ifcnext_idx_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (k, body) in [("dense", "#1=A('x');#3=B(#1);#4=A(2);#3=C();"), ("sparse", "#1=A('x');#90000000000=B(#1);#4=A(2);")] {
            let p = dir.join(format!("{k}.ifc"));
            std::fs::write(&p, file(body)).unwrap();
            let o = OpenOptions { use_index: false, write_index: true, index_path: None };
            let built = Model::open_with(&p, &o).unwrap();
            assert!(index_path_for(&p).exists());
            let mapped = Model::open(&p).unwrap();
            assert!(matches!(mapped.type_off, Store::Map { .. }), "{k}: saved index must be used");
            assert_eq!(mapped.header.schemas, built.header.schemas);
            assert_eq!(mapped.len(), built.len());
            assert_eq!(mapped.duplicates, built.duplicates);
            assert_eq!(mapped.type_counts(), built.type_counts());
            let a: Vec<String> = built.iter().map(|e| e.to_step()).collect();
            let b: Vec<String> = mapped.iter().map(|e| e.to_step()).collect();
            assert_eq!(a, b);
            assert_eq!(mapped.by_type("a").map(|e| e.id()).collect::<Vec<_>>(), vec![1, 4]);
            // a changed file invalidates the index (Windows refuses to write a
            // mapped file, so release the models first)
            drop((built, mapped));
            std::fs::write(&p, file("#1=Z();")).unwrap();
            let fresh = Model::open(&p).unwrap();
            assert_eq!(fresh.type_of(1), Some("Z"));
            assert!(matches!(fresh.type_off, Store::Vec(_)));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ifcnext_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn corrupt_index_is_discarded() {
        let dir = temp_dir("corrupt_idx");
        for (k, body) in [("dense", "#1=A('x');#3=B(#1);#4=A(2);#3=C();#7=IFCD((1.,2.));"), ("sparse", "#1=A('x');#90000000000=B(#1);#4=A(2);")] {
            let p = dir.join(format!("{k}.ifc"));
            let idx = index_path_for(&p);
            std::fs::write(&p, file(body)).unwrap();
            let expected = dump(&Model::from_bytes(file(body)).unwrap());
            let o = OpenOptions { use_index: false, write_index: true, index_path: None };
            drop(Model::open_with(&p, &o).unwrap());
            let good = std::fs::read(&idx).unwrap();
            let check = |bytes: &[u8], what: &str, exact: bool| {
                std::fs::write(&idx, bytes).unwrap();
                let m = Model::open(&p).unwrap_or_else(|e| panic!("{k} {what}: {e}"));
                walk(&m);
                if exact {
                    assert_eq!(dump(&m), expected, "{k} {what}");
                    assert!(matches!(m.type_off, Store::Vec(_)), "{k} {what}: index must be rejected");
                }
            };
            check(&good, "intact", false);
            check(b"", "empty", true);
            check(b"IFCNXIDX garbage garbage garbage garbage", "garbage", true);
            let mut noise = good.clone();
            let mut x = 0x2545_f491_4f6c_dd1du64;
            for b in noise.iter_mut().skip(8 + 3 * 8) {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *b = x as u8;
            }
            check(&noise, "random body", true);
            for n in (0..good.len()).step_by(5).chain([good.len() - 1]) {
                check(&good[..n], &format!("truncated to {n}"), true);
            }
            let mut longer = good.clone();
            longer.extend_from_slice(&[0; 8]);
            check(&longer, "trailing bytes", true);
            for i in 0..good.len() {
                let mut b = good.clone();
                b[i] ^= 1 << (i % 8);
                // some flips (padding, duplicate list, name bytes) are
                // undetectable but harmless: only require a usable model
                check(&b, &format!("flip byte {i}"), false);
            }
            for i in (8 + 3 * 8..good.len()).step_by(8) {
                // huge counts / offsets
                let mut b = good.clone();
                b[i..i + 8].copy_from_slice(&u64::MAX.to_le_bytes());
                check(&b, &format!("max word at {i}"), false);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn index_save_failure_does_not_fail_open() {
        let dir = temp_dir("save_fail");
        let p = dir.join("m.ifc");
        std::fs::write(&p, file("#1=A('x');")).unwrap();
        let o = OpenOptions { use_index: true, write_index: true, index_path: Some(dir.join("missing").join("m.ifcx")) };
        let m = Model::open_with(&p, &o).unwrap();
        assert_eq!(m.type_of(1), Some("A"));
        // a directory where the index file should be cannot be replaced
        let blocked = dir.join("blocked.ifcx");
        std::fs::create_dir_all(blocked.join("x")).unwrap();
        let o = OpenOptions { use_index: true, write_index: true, index_path: Some(blocked) };
        assert_eq!(Model::open_with(&p, &o).unwrap().len(), 1);
        // no temporary files are left behind
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
        assert!(left.is_empty(), "{left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_index_saves() {
        let dir = temp_dir("concurrent_idx");
        let p = dir.join("m.ifc");
        let mut s = String::new();
        for i in 1..2000u64 {
            s.push_str(&format!("#{i}=IFCT{}((#{},'x'));\n", i % 5, i + 1));
        }
        std::fs::write(&p, file(&s)).unwrap();
        let m = Model::open_with(&p, &OpenOptions::default()).unwrap();
        let idx = index_path_for(&p);
        assert_ne!(unique_tmp_path(&idx), unique_tmp_path(&idx));
        std::thread::scope(|sc| {
            for _ in 0..8 {
                // Windows may refuse a rename while another one is in
                // flight; that is fine as long as the result is never torn
                sc.spawn(|| {
                    for _ in 0..4 {
                        let _ = m.save_index_to(&idx, &p);
                    }
                });
            }
        });
        let expected = dump(&m);
        drop(m);
        let mapped = Model::open(&p).unwrap();
        assert_eq!(dump(&mapped), expected);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
        assert!(left.is_empty(), "{left:?}");
        drop(mapped);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_index_listing_one_entity_twice_is_damaged() {
        let dir = temp_dir("repeated_position");
        let p = dir.join("m.ifc");
        std::fs::write(&p, file("#1=A('x');#2=A(2);")).unwrap();
        let o = OpenOptions { use_index: false, write_index: true, index_path: None };
        drop(Model::open_with(&p, &o).unwrap());
        // the file ends with the positions of A, as u32: slots 1 and 2
        let idx = index_path_for(&p);
        let mut b = std::fs::read(&idx).unwrap();
        let at = b.len() - 4;
        assert_eq!(b[at - 4..], [1, 0, 0, 0, 2, 0, 0, 0]);
        b[at] = 1;
        std::fs::write(&idx, &b).unwrap();
        let m = Model::open(&p).unwrap();
        assert_eq!(m.by_type("A").map(|e| e.id()).collect::<Vec<_>>(), [1, 2]);
        drop(m);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
