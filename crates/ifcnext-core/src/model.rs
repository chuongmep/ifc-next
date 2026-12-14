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
    ///
    /// Not part of the stable API (other workspace crates read it); use
    /// [`Model::duplicate_ids`].
    #[doc(hidden)]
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
        parse_args(self.raw_args()).map_err(|e| {
            crate::trace::parse_failure(self.id, self.type_name(), self.offset(), &e.0);
            crate::Error(format!("#{}: {}", self.id, e.0))
        })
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

/// Split the DATA section into chunks of about `chunk` bytes that start on
/// likely statement boundaries (`;` + newline + `#`) so that they can be
/// scanned independently.
///
/// The search is purely lexical, so a boundary may fall inside a comment
/// or string that happens to contain `;\n#`. [`Model::index`] detects that
/// (the chunk before such a boundary ends inside an open statement, string
/// or comment, which `scan_with` reports as an error) and the caller then
/// falls back to one sequential pass.
fn chunk_bounds(buf: &[u8], start: usize, chunk: usize) -> Vec<usize> {
    let len = buf.len() - start;
    let n = (len / chunk.max(1)).max(1);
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

/// Local type names, `(id, packed)` records of one chunk, and whether the
/// scan stopped at the final `ENDSEC` before the chunk end.
type ChunkIndex<'a> = (Vec<&'a [u8]>, Vec<(u64, u64)>, bool);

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

/// An id table and type names being built from scanned chunks.
#[derive(Default)]
struct IndexState {
    b: Builder,
    type_ids: FxMap<String, u32>,
    names: Vec<String>,
    /// The final `ENDSEC` was seen: nothing after it is entity data.
    ended: bool,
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
    fn add(&mut self, buf: &[u8], bounds: &[usize], base: usize, part: bool) -> std::result::Result<(), (usize, crate::Error)> {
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
                    let found = |r: step::RawEnt| {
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
            for (part, &(s, _)) in parts.into_iter().zip(group) {
                let (local, recs, ended) = part.map_err(|e| (s, e))?;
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
                    return Err((s, crate::Error("too many distinct entity types".into())));
                }
                for (id, p) in recs {
                    let (off, t) = unpack(p);
                    self.b.insert(id, pack(base + off, remap[t as usize]));
                }
                if ended {
                    // the final ENDSEC: a sequential scan stops here too, so
                    // whatever later chunks found is not entity data
                    self.ended = true;
                    break;
                }
            }
        }
        Ok(())
    }
}

/// Builds the index of a STEP file while its bytes arrive (a download, a
/// gzip stream being unpacked), so that little is left to do once the last
/// byte is in: [`Indexer::finish`] then only scans the last unfinished
/// statements and sorts the tables.
///
/// Push the bytes in order, in pieces of any size (a few MB each is
/// cheapest: smaller pieces are gathered first). Whole statements are
/// scanned as they complete; only the unfinished tail is kept. Whatever the
/// indexer cannot settle on the way (a statement boundary it cannot tell, a
/// damaged file) is left to `finish`, which then indexes the whole buffer
/// as [`Model::from_bytes`] does: the model and the errors are always the
/// same as from `from_bytes`.
///
/// ```
/// # fn main() -> ifcnext_core::Result<()> {
/// let file = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/wall_opening.ifc")).unwrap();
/// let mut ix = ifcnext_core::Indexer::new();
/// let mut buf = Vec::new();
/// for piece in file.chunks(1000) {
///     buf.extend_from_slice(piece); // e.g. as it comes off the network
///     ix.push(piece);
/// }
/// let m = ix.finish(buf)?;
/// assert!(m.len() > 0);
/// # Ok(()) }
/// ```
pub struct Indexer {
    st: IndexState,
    /// Pieces smaller than this are gathered before they are scanned.
    small: usize,
    /// Chunk size of the parallel scan.
    chunk: usize,
    header: Option<Header>,
    /// Bytes pushed so far.
    len: usize,
    /// Bytes not scanned yet (an unfinished statement, or gathered small
    /// pieces), from offset `tail_at` of the file; before the header is
    /// read, the start of the file.
    tail: Vec<u8>,
    tail_at: usize,
    /// The last scan stopped at a guessed statement boundary that was not
    /// one (inside a string or a comment): the next scans the tail as one
    /// chunk.
    retry: bool,
    /// Indexing on the way stopped; `finish` indexes everything.
    gave_up: bool,
    /// The most bytes kept in `tail` ([`TAIL_MAX`]; smaller in tests).
    tail_max: usize,
}

const SMALL: usize = 1 << 20;
/// Smallest chunk of the parallel scan of a part.
const MIN_CHUNK: usize = 256 << 10;
/// A file whose header is not complete within this many bytes is left to `finish`.
const HEADER_MAX: usize = 16 << 20;
/// Bytes kept unscanned in the tail, at most: more is a statement longer
/// than this, a file with no line breaks between statements (one line, or
/// CR-only), or a damaged file. Indexing on the way then stops and `finish`
/// indexes the whole buffer, so the tail never grows into a second copy of
/// the file.
const TAIL_MAX: usize = 64 << 20;

impl Default for Indexer {
    fn default() -> Indexer {
        Indexer::new()
    }
}

impl Indexer {
    /// An indexer for a file whose first byte comes next.
    pub fn new() -> Indexer {
        Indexer::with_sizes(SMALL, CHUNK)
    }

    fn with_sizes(small: usize, chunk: usize) -> Indexer {
        Indexer { st: IndexState::default(), small, chunk, header: None, len: 0, tail: Vec::new(), tail_at: 0, retry: false, gave_up: false, tail_max: TAIL_MAX }
    }

    /// Bytes pushed so far.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether nothing was pushed yet.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The next bytes of the file.
    pub fn push(&mut self, piece: &[u8]) {
        let at = self.len;
        self.len += piece.len();
        if self.gave_up || self.st.ended || piece.is_empty() {
            return;
        }
        if self.header.is_none() {
            self.tail.extend_from_slice(piece);
            match step::parse_header(&self.tail) {
                Ok((h, data)) => {
                    self.header = Some(h);
                    self.tail.drain(..data);
                    self.tail_at = data;
                    if self.tail.len() >= self.small || self.tail.len() > self.tail_max {
                        self.scan_tail();
                    }
                }
                // not all there yet (or not a STEP file: `finish` says so)
                Err(_) if self.tail.len() > HEADER_MAX => self.give_up(),
                Err(_) => {}
            }
            return;
        }
        let (mut piece, mut at) = (piece, at);
        if piece.len() < self.small {
            if self.tail.is_empty() {
                self.tail_at = at;
            }
            self.tail.extend_from_slice(piece);
            if self.tail.len() >= self.small || self.tail.len() > self.tail_max {
                self.scan_tail();
            }
            return;
        }
        if !self.tail.is_empty() {
            // end the tail at the first statement of this piece, scan it, and
            // go on in the piece itself (no copy of it)
            let Some(b) = first_boundary(&self.tail, piece) else {
                // one statement longer than the piece
                if self.tail.len() + piece.len() > self.tail_max {
                    self.give_up();
                } else {
                    self.tail.extend_from_slice(piece);
                }
                return;
            };
            self.tail.extend_from_slice(&piece[..b]);
            let tail = std::mem::take(&mut self.tail);
            let n = self.scan(&tail, self.tail_at);
            if n < tail.len() {
                // stopped at a boundary that was not one: the rest of the
                // tail and the piece go on together
                self.tail = tail;
                self.tail.drain(..n);
                self.tail_at += n;
                self.tail.extend_from_slice(&piece[b..]);
                self.scan_tail();
                return;
            }
            piece = &piece[b..];
            at += b;
        }
        let cut = last_boundary(piece);
        let n = self.scan(&piece[..cut], at);
        if piece.len() - n > self.tail_max {
            self.give_up();
            return;
        }
        self.tail_at = at + n;
        self.tail.extend_from_slice(&piece[n..]);
    }

    /// Scan the tail up to its last statement boundary.
    fn scan_tail(&mut self) {
        let cut = last_boundary(&self.tail);
        if cut > 0 {
            let tail = std::mem::take(&mut self.tail);
            let n = self.scan(&tail[..cut], self.tail_at);
            self.tail = tail;
            self.tail.drain(..n);
            self.tail_at += n;
        }
        if self.tail.len() > self.tail_max {
            self.give_up();
        }
    }

    /// Scan `part`, which starts at offset `at` of the file and ends at a
    /// likely statement boundary: the bytes scanned (all of them, unless a
    /// boundary was guessed wrong; the rest then starts at the top level).
    fn scan(&mut self, part: &[u8], at: usize) -> usize {
        if self.gave_up || self.st.ended || part.is_empty() {
            return part.len();
        }
        // after a wrong guess, one chunk: its only guess is the end; else
        // enough chunks for every thread (a part is smaller than a file)
        let chunk = if self.retry { usize::MAX } else { self.chunk.min((part.len() / (rayon::current_num_threads() * 2)).max(MIN_CHUNK)) };
        let bounds = chunk_bounds(part, 0, chunk);
        match self.st.add(part, &bounds, at, true) {
            Ok(()) => {
                self.retry = false;
                part.len()
            }
            Err((stop, _)) => {
                self.retry = true;
                stop
            }
        }
    }

    fn give_up(&mut self) {
        log::debug!(target: "ifcnext::model", "indexing while the bytes arrive stopped after {} bytes (an unfinished header, statement or line longer than the limit, or a damaged file): the whole buffer is indexed at the end", self.len);
        self.gave_up = true;
        self.st = IndexState::default();
        self.tail = Vec::new();
    }

    /// The model of `buf`, the whole file: every byte pushed, in order.
    pub fn finish(self, buf: Vec<u8>) -> Result<Model> {
        let t = crate::trace::Timer::start();
        let n = buf.len();
        let (r, how) = self.finish_quiet(buf);
        Model::opened_from_memory(r, n, how, &t)
    }

    fn finish_quiet(self, buf: Vec<u8>) -> (Result<Model>, &'static str) {
        let Indexer { mut st, header, len, tail, tail_at, gave_up, .. } = self;
        let header = match header {
            Some(h) if !gave_up && len == buf.len() && (buf.len() as u64) < MAX_OFFSET => h,
            _ => {
                if !gave_up && len != buf.len() {
                    log::debug!(target: "ifcnext::model", "{len} bytes were indexed on the way but the buffer has {}: indexed as given", buf.len());
                }
                return (Model::build(Buf::Owned(buf)), "scanned at the end");
            }
        };
        if !st.ended {
            drop(tail);
            let bounds = chunk_bounds(&buf, tail_at, CHUNK);
            if st.add(&buf, &bounds, 0, false).is_err() {
                // a boundary guessed wrong, or a bad file: as from_bytes
                log::debug!(target: "ifcnext::model", "the end of the index built on the way did not line up: the whole buffer is scanned again");
                return (Model::build(Buf::Owned(buf)), "scanned again at the end");
            }
        }
        (Ok(Model::assemble(Buf::Owned(buf), header, st.b, st.names)), "indexed while arriving")
    }
}

/// Whether only white space separates `b[hash]` (a `#`) from a `;` before
/// it; `before` holds the bytes before `b`, to look back into.
fn after_statement(before: &[u8], b: &[u8], hash: usize) -> bool {
    for &c in b[..hash].iter().rev().chain(before.iter().rev()) {
        match c {
            b' ' | b'\t' | b'\r' | b'\n' => {}
            b';' => return true,
            _ => return false,
        }
    }
    false
}

/// Offset of the first likely statement start (`;` + new line + `#`) in
/// `piece`, whose bytes follow `before`.
fn first_boundary(before: &[u8], piece: &[u8]) -> Option<usize> {
    memmem::find_iter(piece, b"\n#").map(|off| off + 1).find(|&hash| after_statement(before, piece, hash))
}

/// Offset of the last likely statement start in `part` (0: none).
fn last_boundary(part: &[u8]) -> usize {
    memmem::rfind_iter(part, b"\n#").map(|off| off + 1).find(|&hash| after_statement(&[], part, hash)).unwrap_or(0)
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
        let t = crate::trace::Timer::start();
        let r = Model::open_mapped(p, o, &t);
        if let Err(e) = &r {
            // I/O errors name the file already
            let shown = p.display().to_string();
            let sep = if e.0.starts_with(&shown) { "" } else { ": " };
            log::warn!(target: "ifcnext::model", "cannot open {}{sep}{}", if sep.is_empty() { "" } else { shown.as_str() }, crate::trace::redact(&e.0));
        }
        r
    }

    fn open_mapped(p: &Path, o: &OpenOptions, t: &crate::trace::Timer) -> Result<Model> {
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
        let index = if o.use_index {
            match Model::load_index(&buf, &idx_path, stamp) {
                Ok(m) => {
                    let (header, _) = step::parse_header(&buf)?;
                    let m = Model { buf, header, ..m };
                    log::info!(target: "ifcnext::model", "opened {}: {} bytes, {} entities, saved index {} used, {t}", p.display(), m.file_size(), m.len(), idx_path.display());
                    return Ok(m);
                }
                Err(IndexMiss::Missing) => "none",
                Err(IndexMiss::Stale(why)) => {
                    log::debug!(target: "ifcnext::model", "saved index {} is stale ({why}): scanning the file", idx_path.display());
                    "stale"
                }
                Err(IndexMiss::Damaged) => {
                    log::warn!(target: "ifcnext::model", "saved index {} is damaged: ignored, scanning the file", idx_path.display());
                    "damaged"
                }
            }
        } else {
            "not used"
        };
        let m = Model::build(buf)?;
        let mut saved = "";
        if o.write_index {
            // Best effort: the model is valid whether or not the index can be
            // cached (read-only directory, full disk, concurrent writer, ...).
            match m.save_index(&idx_path, stamp) {
                Ok(()) => saved = ", index saved",
                Err(e) => log::warn!(target: "ifcnext::model", "cannot save the index {}: {e} (the model is fine; the next open scans the file again)", idx_path.display()),
            }
        }
        log::info!(target: "ifcnext::model", "opened {}: {} bytes, {} entities, scanned (saved index: {index}){saved}, {t}", p.display(), m.file_size(), m.len());
        Ok(m)
    }

    /// Index an in-memory STEP buffer (from object storage, a download, ...).
    pub fn from_bytes(buf: Vec<u8>) -> Result<Model> {
        let t = crate::trace::Timer::start();
        let n = buf.len();
        Model::opened_from_memory(Model::build(Buf::Owned(buf)), n, "scanned", &t)
    }

    /// Log the outcome of indexing `n` bytes held in memory.
    fn opened_from_memory(r: Result<Model>, n: usize, how: &str, t: &crate::trace::Timer) -> Result<Model> {
        match &r {
            Ok(m) => log::info!(target: "ifcnext::model", "opened a model from memory: {n} bytes, {} entities, {how}, {t}", m.len()),
            Err(e) => log::warn!(target: "ifcnext::model", "cannot open a model from memory ({n} bytes): {}", crate::trace::redact(&e.0)),
        }
        r
    }

    /// Read a whole STEP file from `r` (an HTTP body, an S3 or Azure Blob
    /// stream, a pipe, ...) and index it. For gzip data wrap the reader in a
    /// gzip decoder (e.g. `flate2::read::MultiGzDecoder`).
    pub fn from_reader(mut r: impl std::io::Read) -> Result<Model> {
        let mut buf = Vec::new();
        r.read_to_end(&mut buf).map_err(|e| crate::Error(format!("read failed: {e}")))?;
        Model::from_bytes(buf)
    }

    fn build(buf: Buf) -> Result<Model> {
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
    /// Whether the file ends with the `END-ISO-10303-21;` trailer (only
    /// whitespace or comments after it). A file cut off at the end of a
    /// statement (still being copied, written or downloaded) opens without an
    /// error but holds only part of the model, so counts over it are short:
    /// callers should say so. Looks at the last few KB only.
    pub fn is_complete(&self) -> bool {
        const TRAILER: &[u8] = b"END-ISO-10303-21;";
        let tail = &self.buf[self.buf.len().saturating_sub(4096)..];
        let Some(at) = tail.windows(TRAILER.len()).rposition(|w| w.eq_ignore_ascii_case(TRAILER)) else { return false };
        let rest = tail[at + TRAILER.len()..].trim_ascii_start();
        rest.is_empty() || rest.starts_with(b"/*") || rest.iter().all(|&b| b == 0)
    }
    /// The file contents (memory-mapped: the OS pages it in on demand).
    pub fn bytes(&self) -> &[u8] {
        &self.buf
    }
    /// Ids that were defined more than once (the first definition wins).
    pub fn duplicate_ids(&self) -> &[u64] {
        &self.duplicates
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
enum IndexMiss {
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
    fn save_index(&self, path: &Path, stamp: Stamp) -> std::io::Result<()> {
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
    fn load_index(buf: &[u8], path: &Path, stamp: Stamp) -> std::result::Result<Model, IndexMiss> {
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
        let Model { table, type_names, pos, .. } = self;
        let (count, type_off): (usize, &[u64]) = (self.count, &self.type_off);
        let ntypes = type_names.len();
        let valid = |p: u64| {
            let (off, t) = unpack(p);
            p != EMPTY && off < buf.len() && (t as usize) < ntypes
        };
        let tlen = table.len();
        let occupied = match table {
            Table::Dense { base, slots } => {
                if base.checked_add(tlen as u64).is_none() {
                    return false;
                }
                let mut n = 0usize;
                for &p in slots.iter() {
                    if p != EMPTY {
                        if !valid(p) {
                            return false;
                        }
                        n += 1;
                    }
                }
                n
            }
            Table::Sparse { ids, slots } => {
                if ids.windows(2).any(|w| w[0] >= w[1]) || !slots.iter().all(|&p| valid(p)) {
                    return false;
                }
                tlen
            }
        };
        if occupied != count {
            return false;
        }
        // CSR per-type lists: monotonic offsets covering every entity once, each
        // position pointing at an occupied slot of that type
        if type_off.len() != ntypes + 1 || type_off[0] != 0 || type_off[ntypes] != count as u64 || type_off.windows(2).any(|w| w[0] > w[1]) {
            return false;
        }
        let npos = match pos {
            Positions::U32(s) => s.len(),
            Positions::U64(s) => s.len(),
        };
        if npos != count {
            return false;
        }
        for t in 0..ntypes {
            for i in type_off[t] as usize..type_off[t + 1] as usize {
                let p = pos.get(i);
                match (p < tlen).then(|| table.at(p)).flatten() {
                    Some((_, packed)) if unpack(packed).1 as usize == t => {}
                    _ => return false,
                }
            }
        }
        // spot-check that offsets really point at the statements of those ids
        // and types (size + mtime alone do not prove the file is unchanged)
        const SAMPLES: usize = 64;
        let stride = (tlen / SAMPLES).max(1);
        (0..tlen).step_by(stride).filter_map(|i| table.at(i)).all(|(id, p)| {
            let (off, t) = unpack(p);
            step::stmt_head(buf, off, buf.len()).is_ok_and(|h| h.id == id && buf[h.ty.0..h.ty.1].eq_ignore_ascii_case(type_names[t as usize].as_bytes()))
        })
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

    /// Everything observable about the entities of a model.
    fn dump(m: &Model) -> (Vec<String>, Vec<u64>) {
        (m.iter().map(|e| e.to_step()).collect(), m.duplicates.clone())
    }

    /// Exercise every accessor that indexes into the tables.
    fn walk(m: &Model) {
        for e in m.iter() {
            let _ = (e.to_step(), e.span(), e.args());
        }
        assert_eq!(m.iter().count(), m.len());
        assert_eq!(m.par_iter().count(), m.len());
        for t in m.type_names().to_vec() {
            assert!(m.by_type(&t).all(|e| e.type_name() == t));
        }
        let _ = (m.type_counts(), m.max_id(), m.index_bytes());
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

    /// Index `src` pushed in pieces of `piece` bytes.
    fn pushed(src: &[u8], piece: usize, small: usize, chunk: usize) -> (Result<Model>, bool) {
        let mut ix = Indexer::with_sizes(small, chunk);
        for p in src.chunks(piece.max(1)) {
            ix.push(p);
        }
        assert_eq!(ix.len(), src.len());
        let streamed = !ix.gave_up && ix.header.is_some();
        (ix.finish(src.to_vec()), streamed)
    }

    fn tricky() -> Vec<u8> {
        let mut s = String::new();
        for i in 1..400u64 {
            match i % 6 {
                0 => s.push_str(&format!("#{i}=IFCA('x');\n/* ;\n#{}=PHANTOM(' */\n#{}=IFCB('');\n", i + 1000, i + 2000)),
                1 => s.push_str(&format!("#{i}=IFCC('a;\n#{}=PHANTOM();\n',#{});\n", i + 3000, i + 1)),
                2 => s.push_str(&format!("/* x;\n#{}=PHANTOM(); */\n#{i}=IFCD(/* ;\n#{}=P(); */ 1);\n", i + 4000, i + 5000)),
                3 => s.push_str(&format!("#{i}=IFCE('it''s;\n#{}=P(''');\n", i + 6000)),
                4 => s.push_str(&format!("#{}=IFCDUP(); \r\n  #{i}=IFCF((1.,2.));\n", i - 1)),
                _ => s.push_str(&format!("#{i}=IFCF((1.,2.));\n")),
            }
        }
        file(&s)
    }

    #[test]
    fn indexing_while_pushed_matches_from_bytes() {
        let mut two_data = file("#1=IFCA();\n#2=IFCB();");
        let end = memmem::find(&two_data, b"ENDSEC;\nEND-ISO").unwrap();
        two_data.splice(end..end, b"ENDSEC;\nDATA;\n#3=IFCC(#1);\n#1=IFCDUP();\n".iter().copied());
        let mut garbage = file("#1=IFCA();\n#2=IFCB();");
        garbage.extend_from_slice(b"garbage;\n#9=IFCZ();\n");
        let mut bom = b"\xEF\xBB\xBF".to_vec();
        bom.extend(file("#1=IFCA();\n#90000000000=IFCB(#1);"));
        let sources = [tricky(), two_data, garbage, bom, file("#1=IFCA();")];
        for (k, src) in sources.iter().enumerate() {
            let want = dump(&Model::from_bytes(src.clone()).unwrap());
            for piece in [1, 2, 7, 16, 50, 333, 4096, usize::MAX] {
                for (small, chunk) in [(0, 7), (0, 64), (8, 100), (64, usize::MAX), (SMALL, CHUNK)] {
                    let (m, streamed) = pushed(src, piece, small, chunk);
                    let m = m.unwrap();
                    assert_eq!(dump(&m), want, "source {k}, pieces of {piece}, small {small}, chunk {chunk}");
                    assert_eq!(m.header.schemas, vec!["IFC4".to_string()]);
                    walk(&m);
                    if k == 4 {
                        assert!(streamed, "a plain file is indexed on the way (pieces of {piece})");
                    }
                }
            }
        }
    }

    #[test]
    fn indexing_while_pushed_does_the_work_on_the_way() {
        // with whole statements pushed, finish has only the end left
        let src = tricky();
        let mut ix = Indexer::with_sizes(0, 64);
        for p in src.chunks(500) {
            ix.push(p);
        }
        assert!(!ix.gave_up);
        assert!(ix.st.b.count > 300, "{} statements indexed before finish", ix.st.b.count);
        assert!(ix.tail.len() < 2000, "{} bytes left for finish", ix.tail.len());
    }

    #[test]
    fn indexing_while_pushed_a_file_with_no_line_breaks_keeps_no_copy() {
        // all statements on one line (or ended by CR only): no "\n#" boundary,
        // so nothing can be scanned on the way; the tail must not grow into a
        // second copy of the file
        let mut one_line = String::new();
        let mut cr_only = String::new();
        for i in 1..3000u64 {
            one_line.push_str(&format!("#{i}=IFCA('x',#{});", i + 1));
            cr_only.push_str(&format!("#{i}=IFCB((1.,2.),'y');\r"));
        }
        for src in [file(&one_line).iter().map(|&c| if c == b'\n' { b' ' } else { c }).collect::<Vec<u8>>(), file(&cr_only)] {
            let want = dump(&Model::from_bytes(src.clone()).unwrap());
            for piece in [1, 100, 4096, usize::MAX] {
                for (small, chunk) in [(0, 64), (64, 1000), (SMALL, CHUNK)] {
                    let mut ix = Indexer::with_sizes(small, chunk);
                    ix.tail_max = 10_000;
                    let mut peak = 0;
                    for p in src.chunks(piece) {
                        ix.push(p);
                        peak = peak.max(ix.tail.capacity());
                    }
                    assert!(ix.gave_up, "pieces of {piece}, small {small}");
                    assert!(peak <= 2 * 10_000 + piece.min(src.len()), "tail grew to {peak} bytes (pieces of {piece})");
                    assert_eq!(dump(&ix.finish(src.clone()).unwrap()), want, "pieces of {piece}, small {small}");
                }
            }
        }
    }

    #[test]
    fn indexing_while_pushed_reports_bad_files_as_from_bytes() {
        let cut = file("#1=IFCA();\n#2=IFCB('open");
        let bad = [b"not a step file".to_vec(), Vec::new(), file("#1=IFCA();\n#2=;\n#3=IFCC();"), cut[..cut.len() - 30].to_vec()];
        for src in bad {
            let want = Model::from_bytes(src.clone()).err().map(|e| e.to_string());
            for piece in [1, 5, 64, usize::MAX] {
                let got = pushed(&src, piece, 0, 16).0.err().map(|e| e.to_string());
                assert_eq!(got, want, "{:?} in pieces of {piece}", String::from_utf8_lossy(&src));
            }
        }
        // bytes that differ in length from the ones pushed: indexed as given
        let mut ix = Indexer::new();
        ix.push(&file("#1=IFCA();"));
        assert_eq!(ix.finish(file("#1=IFCA();#2=IFCB();")).unwrap().len(), 2);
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
    fn bad_file() {
        assert!(Model::from_bytes(b"hello".to_vec()).is_err());
        assert!(Model::from_bytes(file("#1 IFCA();")).is_err());
        // indexing is lazy about arguments; decoding reports the error
        let m = Model::from_bytes(file("#1=IFCA((1,2);")).unwrap();
        assert!(m.args(1).is_err());
    }
}
