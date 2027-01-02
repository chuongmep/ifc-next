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
//! - The index of a large file is saved in the user's cache
//!   ([`crate::cache`]) and memory-mapped on the next open: re-opening a huge
//!   file is then instant and the index itself is paged by the OS as well.
//!
//! Limits: files up to 1 TiB (40-bit offsets), 16M distinct type names.

mod checked;
mod entity;
mod index;
mod indexer;
mod light;
mod open;
mod saved;
mod stamp;
mod table;

pub use entity::Entity;
pub use indexer::Indexer;
pub use open::OpenOptions;
pub use saved::index_path_for;
pub(crate) use saved::{pad8, read_source, state_of, unique_tmp_path, write_words, SectionReader, SourceState, Sum};
pub(crate) use stamp::{version_of, Stamp};
pub(crate) use table::Store;

use crate::cache::Cache;
use crate::query::facts::FactsCell;
use crate::step::{Header, Value};
use std::path::PathBuf;
use crate::{bail, FxMap, Result};
use rayon::prelude::*;
use table::{pack, unpack, Buf, Positions, Table, EMPTY};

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
    /// What stood next to the model and was not read (other models of a zip archive): a warning.
    ///
    /// Not part of the stable API (other workspace crates write it).
    #[doc(hidden)]
    pub not_read: Option<String>,
    /// The file it was opened from, when what is made from it is worth keeping.
    origin: Option<Origin>,
    facts: FactsCell,
    /// See [`Model::unreadable_objects`].
    unreadable: std::sync::OnceLock<Vec<u64>>,
}

/// Which version of which file a model is of, and the cache for it.
#[derive(Clone)]
pub(crate) struct Origin {
    pub(crate) path: PathBuf,
    pub(crate) stamp: Stamp,
    pub(crate) cache: Cache,
}

impl Model {
    pub(crate) fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref()
    }
    #[cfg(test)]
    pub(crate) fn set_origin(&mut self, origin: Origin) {
        self.origin = Some(origin);
    }
    pub(crate) fn facts_cell(&self) -> &FactsCell {
        &self.facts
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
        const TRAILER: &[u8] = b"END-ISO-10303-21";
        let tail = &self.buf[self.buf.len().saturating_sub(4096)..];
        let Some(at) = tail.windows(TRAILER.len()).rposition(|w| w.eq_ignore_ascii_case(TRAILER)) else { return false };
        // white space and comments may stand before the `;`
        let semicolon = crate::step::skip_ws(tail, at + TRAILER.len(), tail.len());
        let Some(rest) = tail[semicolon..].strip_prefix(b";").map(<[u8]>::trim_ascii_start) else { return false };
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
        self.table.find(id).and_then(|packed| self.entity(id, packed))
    }
    /// The entity of a table slot. A saved index is not read through when it is
    /// mapped, so a slot that cannot be right is met here: it is no entity.
    #[inline]
    fn entity(&self, id: u64, packed: u64) -> Option<Entity<'_>> {
        let (offset, ty) = unpack(packed);
        (offset < self.buf.len() && (ty as usize) < self.type_names.len()).then_some(Entity { m: self, id, packed })
    }
    /// Whether `#id` exists.
    pub fn contains(&self, id: u64) -> bool {
        self.get(id).is_some()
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
        (0..self.table.len()).into_par_iter().filter_map(move |i| self.table.at(i).and_then(|(id, packed)| self.entity(id, packed)))
    }

    /// Instances of exactly the given type (case-insensitive, no subtypes).
    pub fn by_type<'a>(&'a self, name: &str) -> impl ExactSizeIterator<Item = Entity<'a>> + 'a {
        let (t, r) = self.range_of(name);
        r.map(move |i| self.typed(t, i))
    }
    /// The same as [`Model::by_type`], in parallel.
    pub fn par_by_type<'a>(&'a self, name: &str) -> impl ParallelIterator<Item = Entity<'a>> + 'a {
        let (t, r) = self.range_of(name);
        r.into_par_iter().map(move |i| self.typed(t, i))
    }
    /// Number of a type, and where its instances are in `pos`.
    fn range_of(&self, name: &str) -> (u32, std::ops::Range<usize>) {
        match self.type_ids.get(&name.to_ascii_uppercase()) {
            Some(&t) => (t, self.type_off[t as usize] as usize..self.type_off[t as usize + 1] as usize),
            None => (0, 0..0),
        }
    }
    /// The entity at `i` of `pos`, which is one of type `t`.
    fn typed(&self, t: u32, i: usize) -> Entity<'_> {
        // (a damaged saved index: an entity without arguments, see `entity`)
        let slot = self.table.at(self.pos.get(i)).and_then(|(id, packed)| self.entity(id, packed));
        slot.unwrap_or(Entity { m: self, id: 0, packed: pack(0, t) })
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
            if let Some(e) = self.m.table.at(i).and_then(|(id, packed)| self.m.entity(id, packed)) {
                self.left = self.left.saturating_sub(1);
                return Some(e);
            }
        }
        None
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}
impl ExactSizeIterator for Iter<'_> {}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn file(data: &str) -> Vec<u8> {
        format!(
            "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n"
        )
        .into_bytes()
    }

    #[test]
    fn a_file_with_its_last_line_is_complete() {
        let ends = |end: &str| Model::from_bytes(String::from_utf8(file("#1=A(1);")).unwrap().replace("END-ISO-10303-21;\n", end).into_bytes()).unwrap().is_complete();
        for end in ["END-ISO-10303-21;", "end-iso-10303-21;\r\n", "END-ISO-10303-21 ;\n", "END-ISO-10303-21/* the end */\n;\n/* by me */"] {
            assert!(ends(end), "{end:?}");
        }
        for end in ["", "END-ISO", "END-ISO-10303-21", "END-ISO-10303-21 x;", "END-ISO-10303-21; #2=A(2);"] {
            assert!(!ends(end), "{end:?}");
        }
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

    /// Everything observable about the entities of a model.
    pub(super) fn dump(m: &Model) -> (Vec<String>, Vec<u64>) {
        (m.iter().map(|e| e.to_step()).collect(), m.duplicates.clone())
    }

    /// Exercise every accessor that indexes into the tables.
    pub(super) fn walk(m: &Model) {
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
    fn bad_file() {
        assert!(Model::from_bytes(b"hello".to_vec()).is_err());
        assert!(Model::from_bytes(file("#1 IFCA();")).is_err());
        // indexing is lazy about arguments; decoding reports the error
        let m = Model::from_bytes(file("#1=IFCA((1,2);")).unwrap();
        assert!(m.args(1).is_err());
    }
}
