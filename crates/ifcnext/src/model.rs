//! IFC model over a memory-mapped file with a compact, optionally persisted
//! index.
//!
//! Scale design (files of hundreds of GB):
//! - The file is memory-mapped, never read into RAM; the OS pages it in and
//!   out on demand.
//! - The index costs 8 bytes per entity (byte offset | type id packed in a
//!   `u64`, addressed directly by `#id`) plus 4 bytes per entity for the
//!   per-type lists. Argument ranges are re-derived lazily from the offset.
//! - Indexing streams over the file in parallel batches, so peak memory is
//!   the index plus one batch, not a copy of the file.
//! - The index can be saved next to the file (`.ifcx`) and memory-mapped on
//!   the next open: re-opening a huge file is then instant and the index
//!   itself is paged by the OS as well.
//!
//! Limits: files up to 1 TiB (40-bit offsets), 16M distinct type names.

use crate::step::{self, parse_args, Header, Value};
use crate::{bail, FxMap, Result};
use memchr::memmem;
use memmap2::Mmap;
use rayon::prelude::*;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const TY_BITS: u32 = 24;
const TY_MASK: u64 = (1 << TY_BITS) - 1;
const MAX_OFFSET: u64 = 1 << (64 - TY_BITS);
const EMPTY: u64 = u64::MAX;
/// Dense id tables may waste at most this many empty slots beyond 4x the
/// entity count before the index switches to a sorted sparse table.
const DENSE_SLACK: u64 = 16 << 20;

#[inline]
fn pack(offset: usize, ty: u32) -> u64 {
    ((offset as u64) << TY_BITS) | ty as u64
}
#[inline]
fn unpack(p: u64) -> (usize, u32) {
    ((p >> TY_BITS) as usize, (p & TY_MASK) as u32)
}

// ------------------------------------------------------------------ storage

/// Bytes of the IFC file: owned or memory-mapped.
enum Buf {
    Owned(Vec<u8>),
    Mapped(Mmap),
}

impl std::ops::Deref for Buf {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Buf::Owned(v) => v,
            Buf::Mapped(m) => m,
        }
    }
}

/// A slice of plain integers, owned or living inside a mapped index file.
enum Store<T> {
    Vec(Vec<T>),
    Map { map: Arc<Mmap>, at: usize, len: usize },
}

impl<T: Copy> std::ops::Deref for Store<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match self {
            Store::Vec(v) => v,
            // SAFETY: `at` is 8-byte aligned inside a page-aligned mapping,
            // bounds were checked when the index was opened, and T is u32/u64.
            Store::Map { map, at, len } => unsafe { std::slice::from_raw_parts(map.as_ptr().add(*at) as *const T, *len) },
        }
    }
}

/// `#id` → packed (offset, type).
enum Table {
    /// `slots[id - base]`, `EMPTY` for missing ids.
    Dense { base: u64, slots: Store<u64> },
    /// Sorted ids with parallel slots.
    Sparse { ids: Store<u64>, slots: Store<u64> },
}

impl Table {
    fn len(&self) -> usize {
        match self {
            Table::Dense { slots, .. } | Table::Sparse { slots, .. } => slots.len(),
        }
    }
    #[inline]
    fn at(&self, pos: usize) -> Option<(u64, u64)> {
        match self {
            Table::Dense { base, slots } => {
                let p = slots[pos];
                (p != EMPTY).then_some((base + pos as u64, p))
            }
            Table::Sparse { ids, slots } => Some((ids[pos], slots[pos])),
        }
    }
    #[inline]
    fn find(&self, id: u64) -> Option<u64> {
        match self {
            Table::Dense { base, slots } => {
                let p = *slots.get(usize::try_from(id.checked_sub(*base)?).ok()?)?;
                (p != EMPTY).then_some(p)
            }
            Table::Sparse { ids, slots } => ids.binary_search(&id).ok().map(|i| slots[i]),
        }
    }
}

/// Positions in the table grouped by type (CSR layout).
enum Positions {
    U32(Store<u32>),
    U64(Store<u64>),
}

impl Positions {
    #[inline]
    fn get(&self, i: usize) -> usize {
        match self {
            Positions::U32(s) => s[i] as usize,
            Positions::U64(s) => s[i] as usize,
        }
    }
}

// -------------------------------------------------------------------- model

/// A parsed IFC/STEP file. Entities are indexed eagerly (in parallel) and
/// their arguments decoded on demand.
pub struct Model {
    buf: Buf,
    /// Parsed HEADER section.
    pub header: Header,
    table: Table,
    count: usize,
    type_names: Vec<String>,
    type_ids: FxMap<String, u32>,
    /// `type_off[t]..type_off[t+1]` indexes `pos` for type `t`.
    type_off: Store<u64>,
    pos: Positions,
    /// Ids that were defined more than once (the first definition wins).
    pub duplicates: Vec<u64>,
}

/// Borrowed handle to one entity instance.
#[derive(Clone, Copy)]
pub struct Entity<'a> {
    m: &'a Model,
    id: u64,
    packed: u64,
}

impl<'a> Entity<'a> {
    /// STEP id (`#id`).
    pub fn id(&self) -> u64 {
        self.id
    }
    /// Upper-case type name, e.g. `IFCWALL`.
    pub fn type_name(&self) -> &'a str {
        &self.m.type_names[unpack(self.packed).1 as usize]
    }
    /// Whether the type name equals `upper` (an upper-case name such as `IFCWALL`).
    pub fn is(&self, upper: &str) -> bool {
        self.type_name() == upper
    }
    /// Byte offset of the statement (its `#`) in the file.
    pub fn offset(&self) -> usize {
        unpack(self.packed).0
    }
    /// Raw argument bytes, including the outer parentheses.
    pub fn raw_args(&self) -> &'a [u8] {
        let buf: &'a [u8] = &self.m.buf;
        match step::args_at(buf, self.offset()) {
            Some((a0, a1)) => &buf[a0..a1],
            None => b"",
        }
    }
    /// Decode all arguments.
    pub fn args(&self) -> Result<Vec<Value<'a>>> {
        parse_args(self.raw_args()).map_err(|e| crate::Error(format!("#{}: {}", self.id, e.0)))
    }
    /// Byte range of the whole statement (`#id=...;`, the `;` included).
    pub fn span(&self) -> std::ops::Range<usize> {
        let buf: &'a [u8] = &self.m.buf;
        let start = self.offset();
        match step::args_at(buf, start) {
            Some((_, ae)) => start..step::stmt_end(buf, ae, buf.len()).map(|p| p + 1).unwrap_or(buf.len()),
            None => start..start,
        }
    }
    /// The entity as a STEP statement.
    pub fn to_step(&self) -> String {
        format!("#{}={}{};", self.id, self.type_name(), String::from_utf8_lossy(self.raw_args()))
    }
}

impl std::fmt::Debug for Entity<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_step())
    }
}

const CHUNK: usize = 4 << 20;

/// Split the DATA section into chunks that start on statement boundaries
/// (`;` + newline + `#`) so that they can be scanned independently.
fn chunk_bounds(buf: &[u8], start: usize) -> Vec<usize> {
    let len = buf.len() - start;
    let n = (len / CHUNK).max(1);
    let mut b = vec![start];
    let finder = memmem::Finder::new(b"\n#");
    for k in 1..n {
        let mut p = start + k * (len / n);
        if p <= *b.last().unwrap() {
            continue;
        }
        while let Some(off) = finder.find(&buf[p..]) {
            let hash = p + off + 1;
            let mut q = p + off;
            while q > start && matches!(buf[q - 1], b' ' | b'\t' | b'\r' | b'\n') {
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

/// Local type names and `(id, packed)` records of one chunk.
type ChunkIndex<'a> = (Vec<&'a [u8]>, Vec<(u64, u64)>);

/// Incrementally built id table.
#[derive(Default)]
struct Builder {
    dense: Vec<u64>,
    sparse: Option<Vec<(u64, u64)>>,
    count: usize,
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
            self.dense.resize(want, EMPTY);
        }
        let slot = &mut self.dense[id as usize];
        if *slot == EMPTY {
            *slot = packed;
        } else {
            self.count -= 1;
            self.duplicates.push(id);
        }
    }
    fn make_sparse(&mut self) {
        let d = std::mem::take(&mut self.dense);
        self.sparse = Some(d.into_iter().enumerate().filter(|x| x.1 != EMPTY).map(|(i, p)| (i as u64, p)).collect());
    }
    fn finish(mut self) -> (Table, usize, Vec<u64>) {
        if self.sparse.is_none() && self.dense.len() as u64 > 4 * self.count as u64 + DENSE_SLACK {
            self.make_sparse();
        }
        match self.sparse {
            None => {
                let mut d = self.dense;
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

/// Options for [`Model::open_with`].
#[derive(Clone, Debug, Default)]
pub struct OpenOptions {
    /// Use a saved index (`<file>.ifcx`, or `index_path`) when it matches.
    pub use_index: bool,
    /// Save the index after building it.
    pub write_index: bool,
    /// Where the index lives (default: next to the file).
    pub index_path: Option<PathBuf>,
}

impl Model {
    /// Map and index a file from disk; a matching saved index is used.
    pub fn open(path: impl AsRef<Path>) -> Result<Model> {
        Model::open_with(path, &OpenOptions { use_index: true, ..OpenOptions::default() })
    }

    /// Map and index a file from disk with explicit [`OpenOptions`].
    pub fn open_with(path: impl AsRef<Path>, o: &OpenOptions) -> Result<Model> {
        let p = path.as_ref();
        let io = |e: std::io::Error| crate::Error(format!("{}: {e}", p.display()));
        let f = std::fs::File::open(p).map_err(io)?;
        let meta = f.metadata().map_err(io)?;
        // SAFETY: the file must not be truncated while mapped (standard mmap caveat).
        let buf = if meta.len() == 0 { Buf::Owned(Vec::new()) } else { Buf::Mapped(unsafe { Mmap::map(&f) }.map_err(io)?) };
        #[cfg(unix)]
        if let Buf::Mapped(m) = &buf {
            let _ = m.advise(memmap2::Advice::Sequential);
        }
        let idx_path = o.index_path.clone().unwrap_or_else(|| index_path_for(p));
        let stamp = Stamp::of(&meta);
        if o.use_index {
            if let Some(m) = Model::load_index(&buf, &idx_path, stamp) {
                let (header, _) = step::parse_header(&buf)?;
                return Ok(Model { buf, header, ..m });
            }
        }
        let m = Model::build(buf)?;
        if o.write_index {
            m.save_index(&idx_path, stamp).map_err(|e| crate::Error(format!("{}: {e}", idx_path.display())))?;
        }
        Ok(m)
    }

    /// Index an in-memory STEP buffer.
    pub fn from_bytes(buf: Vec<u8>) -> Result<Model> {
        Model::build(Buf::Owned(buf))
    }

    fn build(buf: Buf) -> Result<Model> {
        if buf.len() as u64 >= MAX_OFFSET {
            bail!("file larger than 1 TiB");
        }
        let (header, data) = step::parse_header(&buf)?;
        let bounds = chunk_bounds(&buf, data);
        match Model::index(&buf, &bounds) {
            Ok((b, names)) => Ok(Model::assemble(buf, header, b, names)),
            // A chunk boundary inside a multi-line string confuses the
            // parallel scan: fall back to one sequential pass.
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
        let windows: Vec<(usize, usize)> = bounds.windows(2).map(|w| (w[0], w[1])).collect();
        let batch = (rayon::current_num_threads() * 4).max(4);
        let mut b = Builder::default();
        let mut type_ids: FxMap<String, u32> = FxMap::default();
        let mut names: Vec<String> = Vec::new();
        for group in windows.chunks(batch) {
            let parts: Vec<Result<ChunkIndex>> = group
                .par_iter()
                .map(|&(s, e)| {
                    let mut map: FxMap<&[u8], u32> = FxMap::default();
                    let mut local: Vec<&[u8]> = Vec::new();
                    let mut recs = Vec::with_capacity((e - s) / 80);
                    step::scan_with(buf, s, e, |r| {
                        let name = &buf[r.ty.0..r.ty.1];
                        let ty = *map.entry(name).or_insert_with(|| {
                            local.push(name);
                            local.len() as u32 - 1
                        });
                        recs.push((r.id, pack(r.start, ty)));
                    })?;
                    Ok((local, recs))
                })
                .collect();
            for part in parts {
                let (local, recs) = part?;
                let remap: Vec<u32> = local
                    .iter()
                    .map(|n| {
                        let s = String::from_utf8_lossy(n).to_ascii_uppercase();
                        *type_ids.entry(s.clone()).or_insert_with(|| {
                            names.push(s);
                            names.len() as u32 - 1
                        })
                    })
                    .collect();
                if names.len() as u64 > TY_MASK {
                    bail!("too many distinct entity types");
                }
                for (id, p) in recs {
                    let (off, t) = unpack(p);
                    b.insert(id, pack(off, remap[t as usize]));
                }
            }
        }
        Ok((b, names))
    }

    fn assemble(buf: Buf, header: Header, b: Builder, type_names: Vec<String>) -> Model {
        let (table, count, duplicates) = b.finish();
        let (type_off, pos) = by_type_lists(&table, type_names.len());
        let type_ids = type_names.iter().enumerate().map(|(i, n)| (n.clone(), i as u32)).collect();
        Model { buf, header, table, count, type_names, type_ids, type_off: Store::Vec(type_off), pos, duplicates }
    }

    /// Main schema identifier, upper case (e.g. `IFC4`, `IFC2X3`, `IFC4X3`).
    pub fn schema(&self) -> String {
        self.header.schemas.first().map(|s| s.to_ascii_uppercase()).unwrap_or_default()
    }
    /// Number of entity instances.
    pub fn len(&self) -> usize {
        self.count
    }
    /// Whether the file has no entity instances.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    /// File size in bytes.
    pub fn file_size(&self) -> usize {
        self.buf.len()
    }
    /// The file contents (memory-mapped: the OS pages it in on demand).
    pub fn bytes(&self) -> &[u8] {
        &self.buf
    }
    /// Largest `#id` in the file (0 when empty).
    pub fn max_id(&self) -> u64 {
        match &self.table {
            Table::Dense { base, slots } => (0..slots.len()).rev().find(|&i| slots[i] != EMPTY).map(|i| base + i as u64).unwrap_or(0),
            Table::Sparse { ids, .. } => ids.last().copied().unwrap_or(0),
        }
    }
    /// Approximate heap + index bytes held by the model (excluding the
    /// mapped file itself).
    pub fn index_bytes(&self) -> usize {
        let t = match &self.table {
            Table::Dense { slots, .. } => slots.len() * 8,
            Table::Sparse { ids, slots } => (ids.len() + slots.len()) * 8,
        };
        let p = match &self.pos {
            Positions::U32(s) => s.len() * 4,
            Positions::U64(s) => s.len() * 8,
        };
        t + p + self.type_off.len() * 8
    }

    /// Look up an instance by its `#id`.
    #[inline]
    pub fn get(&self, id: u64) -> Option<Entity<'_>> {
        self.table.find(id).map(|packed| Entity { m: self, id, packed })
    }
    /// Whether `#id` exists.
    pub fn contains(&self, id: u64) -> bool {
        self.table.find(id).is_some()
    }
    /// Type name of an instance without decoding it.
    pub fn type_of(&self, id: u64) -> Option<&str> {
        self.get(id).map(|e| e.type_name())
    }
    /// Decode the arguments of `#id`.
    pub fn args(&self, id: u64) -> Result<Vec<Value<'_>>> {
        match self.get(id) {
            Some(e) => e.args(),
            None => bail!("#{id} does not exist"),
        }
    }

    /// All instances in id order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = Entity<'_>> + '_ {
        Iter { m: self, pos: 0, left: self.count }
    }
    /// Parallel iterator over all instances.
    pub fn par_iter(&self) -> impl ParallelIterator<Item = Entity<'_>> + '_ {
        (0..self.table.len()).into_par_iter().filter_map(move |i| self.table.at(i).map(|(id, packed)| Entity { m: self, id, packed }))
    }

    /// Instances of exactly the given type (case-insensitive, no subtypes).
    pub fn by_type<'a>(&'a self, name: &str) -> impl ExactSizeIterator<Item = Entity<'a>> + 'a {
        let r = match self.type_ids.get(&name.to_ascii_uppercase()) {
            Some(&t) => self.type_off[t as usize] as usize..self.type_off[t as usize + 1] as usize,
            None => 0..0,
        };
        r.map(move |i| {
            let (id, packed) = self.table.at(self.pos.get(i)).expect("type index points at an entity");
            Entity { m: self, id, packed }
        })
    }
    /// Number of instances of exactly this type.
    pub fn count_of(&self, name: &str) -> usize {
        self.by_type(name).len()
    }

    /// `(type name, instance count)` sorted by descending count.
    pub fn type_counts(&self) -> Vec<(&str, usize)> {
        let mut v: Vec<_> = self
            .type_names
            .iter()
            .enumerate()
            .map(|(t, n)| (n.as_str(), (self.type_off[t + 1] - self.type_off[t]) as usize))
            .filter(|x| x.1 > 0)
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        v
    }
    /// All type names present in the file.
    pub fn type_names(&self) -> &[String] {
        &self.type_names
    }
}

struct Iter<'a> {
    m: &'a Model,
    pos: usize,
    left: usize,
}

impl<'a> Iterator for Iter<'a> {
    type Item = Entity<'a>;
    fn next(&mut self) -> Option<Entity<'a>> {
        while self.pos < self.m.table.len() {
            let i = self.pos;
            self.pos += 1;
            if let Some((id, packed)) = self.m.table.at(i) {
                self.left -= 1;
                return Some(Entity { m: self.m, id, packed });
            }
        }
        None
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}
impl ExactSizeIterator for Iter<'_> {}

/// Group table positions by type: two passes, no per-type vectors.
fn by_type_lists(table: &Table, ntypes: usize) -> (Vec<u64>, Positions) {
    let n = table.len();
    let mut off = vec![0u64; ntypes + 1];
    for i in 0..n {
        if let Some((_, p)) = table.at(i) {
            off[unpack(p).1 as usize + 1] += 1;
        }
    }
    for t in 0..ntypes {
        off[t + 1] += off[t];
    }
    let total = off[ntypes] as usize;
    let mut cur: Vec<u64> = off[..ntypes].to_vec();
    macro_rules! fill {
        ($t:ty) => {{
            let mut v: Vec<$t> = vec![0; total];
            for i in 0..n {
                if let Some((_, p)) = table.at(i) {
                    let t = unpack(p).1 as usize;
                    v[cur[t] as usize] = i as $t;
                    cur[t] += 1;
                }
            }
            v
        }};
    }
    let pos = if n <= u32::MAX as usize { Positions::U32(Store::Vec(fill!(u32))) } else { Positions::U64(Store::Vec(fill!(u64))) };
    (off, pos)
}

// ------------------------------------------------------- persisted index

const MAGIC: &[u8; 8] = b"IFCNXIDX";
const INDEX_VERSION: u64 = 1;

/// Default index location: `<file>.ifcx`.
pub fn index_path_for(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".ifcx");
    PathBuf::from(s)
}

/// Identity of the indexed file: size and modification time.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Stamp {
    len: u64,
    mtime: u64,
}

impl Stamp {
    fn of(m: &std::fs::Metadata) -> Stamp {
        let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0);
        Stamp { len: m.len(), mtime }
    }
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
        self.save_index(path.as_ref(), Stamp::of(&meta)).map_err(|e| crate::Error(e.to_string()))
    }

    fn save_index(&self, path: &Path, stamp: Stamp) -> std::io::Result<()> {
        if !cfg!(target_endian = "little") {
            return Ok(());
        }
        let tmp = path.with_extension("ifcx.tmp");
        let mut w = std::io::BufWriter::with_capacity(8 << 20, std::fs::File::create(&tmp)?);
        let (kind, base) = match &self.table {
            Table::Dense { base, .. } => (0u64, *base),
            Table::Sparse { .. } => (1, 0),
        };
        let width = match &self.pos {
            Positions::U32(_) => 4u64,
            Positions::U64(_) => 8,
        };
        let mut names = Vec::new();
        for n in &self.type_names {
            names.extend_from_slice(&(n.len() as u32).to_le_bytes());
            names.extend_from_slice(n.as_bytes());
        }
        let head = [
            INDEX_VERSION,
            stamp.len,
            stamp.mtime,
            kind,
            base,
            self.table.len() as u64,
            self.count as u64,
            self.type_names.len() as u64,
            width,
            self.duplicates.len() as u64,
            names.len() as u64,
        ];
        w.write_all(MAGIC)?;
        write_words(&mut w, &head)?;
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
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&tmp, path)
    }

    /// Map a saved index; `None` if missing, stale or malformed.
    fn load_index(buf: &[u8], path: &Path, stamp: Stamp) -> Option<Model> {
        if !cfg!(target_endian = "little") {
            return None;
        }
        let f = std::fs::File::open(path).ok()?;
        // SAFETY: index files are written atomically (rename) and never modified.
        let map = Arc::new(unsafe { Mmap::map(&f) }.ok()?);
        let word = |i: usize| -> Option<u64> { Some(u64::from_le_bytes(map.get(8 + i * 8..16 + i * 8)?.try_into().ok()?)) };
        if map.get(..8)? != MAGIC || word(0)? != INDEX_VERSION || word(1)? != stamp.len || word(2)? != stamp.mtime || stamp.len != buf.len() as u64 {
            return None;
        }
        let (kind, base, tlen, count, ntypes, width, ndup, nlen) =
            (word(3)?, word(4)?, word(5)? as usize, word(6)? as usize, word(7)? as usize, word(8)?, word(9)? as usize, word(10)? as usize);
        let mut at: usize = 8 + 11 * 8;
        let names_bytes = map.get(at..at.checked_add(nlen)?)?;
        let mut type_names = Vec::with_capacity(ntypes);
        let mut q = 0;
        for _ in 0..ntypes {
            let l = u32::from_le_bytes(names_bytes.get(q..q + 4)?.try_into().ok()?) as usize;
            type_names.push(std::str::from_utf8(names_bytes.get(q + 4..q + 4 + l)?).ok()?.to_string());
            q += 4 + l;
        }
        at += nlen.next_multiple_of(8);
        let mut take = |n: usize, w: usize| -> Option<(usize, usize)> {
            let bytes = n.checked_mul(w)?;
            let start = at;
            if start.checked_add(bytes)? > map.len() {
                return None;
            }
            at += bytes.next_multiple_of(8);
            Some((start, n))
        };
        let st64 = |(a, n): (usize, usize)| Store::<u64>::Map { map: map.clone(), at: a, len: n };
        let table = match kind {
            0 => Table::Dense { base, slots: st64(take(tlen, 8)?) },
            1 => {
                let ids = st64(take(tlen, 8)?);
                Table::Sparse { ids, slots: st64(take(tlen, 8)?) }
            }
            _ => return None,
        };
        let type_off = st64(take(ntypes + 1, 8)?);
        let npos = *type_off.last()? as usize;
        let pos = match width {
            4 => {
                let (a, n) = take(npos, 4)?;
                Positions::U32(Store::Map { map: map.clone(), at: a, len: n })
            }
            8 => Positions::U64(st64(take(npos, 8)?)),
            _ => return None,
        };
        let duplicates = st64(take(ndup, 8)?).to_vec();
        let type_ids = type_names.iter().enumerate().map(|(i, n)| (n.clone(), i as u32)).collect();
        Some(Model { buf: Buf::Owned(Vec::new()), header: Header::default(), table, count, type_names, type_ids, type_off, pos, duplicates })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(data: &str) -> Vec<u8> {
        format!(
            "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n"
        )
        .into_bytes()
    }

    #[test]
    fn index_and_lookup() {
        let m = Model::from_bytes(file("#1=IFCCARTESIANPOINT((0.,0.,0.));\n#5=IfcDirection((0.,0.,1.));\n#7=IFCCARTESIANPOINT((1.,2.,3.));")).unwrap();
        assert_eq!(m.len(), 3);
        assert_eq!(m.schema(), "IFC4");
        assert_eq!(m.get(5).unwrap().type_name(), "IFCDIRECTION");
        assert_eq!(m.by_type("ifccartesianpoint").count(), 2);
        assert_eq!(m.args(7).unwrap()[0].as_f64s().unwrap(), vec![1.0, 2.0, 3.0]);
        assert!(m.get(2).is_none());
        assert!(m.get(u64::MAX).is_none());
        assert_eq!(m.type_counts()[0], ("IFCCARTESIANPOINT", 2));
        assert_eq!(m.get(1).unwrap().to_step(), "#1=IFCCARTESIANPOINT((0.,0.,0.));");
        assert_eq!(m.iter().map(|e| e.id()).collect::<Vec<_>>(), vec![1, 5, 7]);
        assert_eq!(m.iter().len(), 3);
    }

    #[test]
    fn duplicates_and_sparse_ids() {
        let m = Model::from_bytes(file("#1=A(1);#1=B(2);#90000000000=C(3);")).unwrap();
        assert_eq!(m.duplicates, vec![1]);
        assert_eq!(m.len(), 2);
        assert_eq!(m.type_of(1), Some("A"));
        assert_eq!(m.type_of(90000000000), Some("C"));
        assert!(matches!(m.table, Table::Sparse { .. }));
        assert_eq!(m.iter().map(|e| e.id()).collect::<Vec<_>>(), vec![1, 90000000000]);
    }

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

    #[test]
    fn bad_file() {
        assert!(Model::from_bytes(b"hello".to_vec()).is_err());
        assert!(Model::from_bytes(file("#1 IFCA();")).is_err());
        // indexing is lazy about arguments; decoding reports the error
        let m = Model::from_bytes(file("#1=IFCA((1,2);")).unwrap();
        assert!(m.args(1).is_err());
    }
}
