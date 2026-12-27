//! [`Facts`]: every object of a model as a table of columns, made once and
//! kept in the [cache](crate::cache).
//!
//! Without it a query reads the relationships and property sets of a model again
//! each time. The first one does, and has the table [made](super::facts_later) meanwhile. The answers are always taken from the same table: a row for each
//! object, a column for each field. Here it is on disk, each distinct value
//! once, so a filter looks at one column and compares each value once.
//!
//! It is used in place of [`RecordBuilder`] and gives the same records, in
//! the same order. A table is for one version of one file ([`Stamp`]): it is
//! never used with another.

use super::coverage::StoreyMismatch;
use super::facts_later::{self, Progress, Step};
use super::index::NeededFields;
use super::record::{FieldValue, Record, FIELDS};
use super::{Filter, Query};
use crate::cache::Cache;
use crate::model::{SectionReader, SourceState, Stamp, Store, Sum};
use crate::{FxHasher, FxMap, Model};
use memmap2::Mmap;
use rayon::prelude::*;
use std::hash::Hasher;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) const MAGIC: &[u8; 8] = b"IFCNFACT";
/// Raise it when the layout, or what a record holds, changes.
pub(super) const VERSION: u64 = 7;
pub(super) const WORDS: usize = 15;
const HEAD: usize = MAGIC.len() + WORDS * 8;
/// Built-in fields with a column (all but `id`).
pub(super) const CELLS: usize = FIELDS.len() - 1;
/// Rows handled as one task.
pub(super) const STRETCH: usize = 1 << 14;
/// Fewer objects than this are read from the model as fast as a table is made.
const WORTH: usize = 100;

/// A value's number: 0 is "none", the others are numbered as they turn up.
pub(super) type Code = u32;

/// The table of a model.
pub(crate) struct Facts {
    ids: Store<u64>,
    /// The columns of the built-in fields after `id`, one after the other.
    cells: Store<Code>,
    /// Value `c` is of kind `kinds[c]` and ends at `ends[c]` of `text`.
    kinds: Store<u32>,
    ends: Store<u64>,
    text: Store<u8>,
    /// Property set and property of each key, as values.
    keys: Store<Code>,
    /// The properties of row `r`: entries `row_ends[r - 1]..row_ends[r]`.
    row_ends: Store<u64>,
    entry_keys: Store<u32>,
    entry_values: Store<Code>,
    /// The same by key: `key_ends`, and the rows and values in row order.
    key_ends: Store<u64>,
    key_rows: Store<u32>,
    key_values: Store<Code>,
    mismatches: Store<u8>,
    /// The types of the rows.
    types: Vec<(String, Code)>,
    /// Whether every line of the file could be read when the table was made.
    readable: bool,
}

/// The table of a model once it is there.
#[derive(Default)]
pub(crate) struct FactsCell {
    facts: std::sync::OnceLock<Facts>,
    looked: std::sync::atomic::AtomicBool,
    progress: Progress,
    opening: std::sync::Mutex<()>,
}

impl FactsCell {
    /// The table of `m`, when there is one by now.
    fn get<'a>(&'a self, m: &Model) -> Option<&'a Facts> {
        use std::sync::atomic::Ordering::SeqCst;
        // looked for once, and again when it has been made
        let settled = || self.facts.get().is_some() || (self.looked.load(SeqCst) && !self.progress.is(Step::Made));
        if settled() {
            return self.facts.get();
        }
        let origin = m.origin()?;
        let _one = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        if settled() {
            return self.facts.get();
        }
        let was_made = self.progress.is(Step::Made);
        let found = Facts::open(&origin.cache.table_path(&origin.path), &origin.stamp);
        if was_made && found.is_none() {
            self.progress.set(Step::Failed); // removed since: not again and again
        }
        self.looked.store(true, SeqCst);
        found.map(|f| self.facts.get_or_init(|| f))
    }

    /// Wait for the table that is being made: whether `m` has one then.
    #[cfg(test)]
    pub(super) fn wait(&self, m: &Model) -> bool {
        while self.progress.is(Step::Making) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.get(m).is_some()
    }
}

impl Facts {
    /// The table saved at `path`, when it is of the version `stamp` of its file.
    pub(super) fn open(path: &Path, stamp: &Stamp) -> Option<Facts> {
        let f = std::fs::File::open(path).ok()?;
        let used = f.metadata().and_then(|m| m.modified()).ok();
        // SAFETY: written to another name and renamed; never changed in place.
        let map = Arc::new(unsafe { Mmap::map(&f) }.ok()?);
        let words = header(&map)?;
        if words[0] != VERSION || stamp_of(&words) != *stamp {
            return None;
        }
        let facts = Facts::read(map, &words)?;
        if let (Some(cache), Some(used)) = (Cache::for_indexes(), used) {
            cache.note_use(path, used);
        }
        Some(facts)
    }

    fn read(map: Arc<Mmap>, words: &[u64; WORDS]) -> Option<Facts> {
        let size = |k: usize| usize::try_from(words[k]).ok();
        let (rows, values, keys, entries) = (size(5)?, size(6)?, size(7)?, size(8)?);
        let mut r = SectionReader::new(map, HEAD);
        let mut facts = Facts {
            ids: r.u64s(rows)?,
            cells: r.u32s(rows.checked_mul(CELLS)?)?,
            kinds: r.u32s(values)?,
            ends: r.u64s(values)?,
            keys: r.u32s(keys.checked_mul(2)?)?,
            row_ends: r.u64s(rows)?,
            entry_keys: r.u32s(entries)?,
            entry_values: r.u32s(entries)?,
            key_ends: r.u64s(keys)?,
            key_rows: r.u32s(entries)?,
            key_values: r.u32s(entries)?,
            text: r.u8s(size(9)?)?,
            mismatches: r.u8s(size(10)?)?,
            types: vec![],
            readable: words[13] == 1,
        };
        r.u8s(size(11)?)?;
        if !r.at_end() {
            return None;
        }
        // the types of the rows: few, found by their codes
        let codes: Vec<FxMap<Code, ()>> = facts.cells.get(..rows)?.par_chunks(STRETCH).map(|c| c.iter().map(|&c| (c, ())).collect()).collect();
        let codes: FxMap<Code, ()> = codes.into_iter().flatten().collect();
        facts.types = codes.into_keys().map(|c| (facts.value(c).to_text(), c)).collect();
        Some(facts)
    }

    /// Value `c` (in a damaged table maybe none).
    fn value(&self, c: Code) -> FieldValue {
        let c = c as usize;
        let end = |c: usize| self.ends.get(c).copied().and_then(|e| usize::try_from(e).ok());
        let start = if c == 0 { Some(0) } else { end(c - 1) };
        let bytes = start.zip(end(c)).and_then(|(a, b)| self.text.get(a..b)).unwrap_or_default();
        let text = || String::from_utf8_lossy(bytes).into_owned();
        match self.kinds.get(c) {
            Some(1) => FieldValue::Bool(false),
            Some(2) => FieldValue::Bool(true),
            Some(3) => bytes.try_into().map_or(FieldValue::Null, |b| FieldValue::Num(f64::from_bits(u64::from_le_bytes(b)))),
            Some(6) => bytes.try_into().map_or(FieldValue::Null, |b| FieldValue::Int(i64::from_le_bytes(b))),
            Some(4) => FieldValue::Str(text()),
            Some(5) => FieldValue::Json(text()),
            _ => FieldValue::Null,
        }
    }

    /// The code of built-in field `field` (not `id`) in row `row`.
    fn cell(&self, field: usize, row: usize) -> Code {
        self.cells.get((field - 1) * self.ids.len() + row).copied().unwrap_or(0)
    }

    /// The entries of row `row`.
    fn entries(&self, row: usize) -> std::ops::Range<usize> {
        range(&self.row_ends, row, self.entry_keys.len())
    }

    /// Where the rows of `key` are in `key_rows`.
    fn rows_of(&self, key: usize) -> std::ops::Range<usize> {
        range(&self.key_ends, key, self.key_rows.len())
    }

    /// The set and the property of `key`.
    fn key_names(&self, key: usize) -> (String, String) {
        let name = |at: usize| self.keys.get(at).map(|&c| self.value(c).to_text()).unwrap_or_default();
        (name(2 * key), name(2 * key + 1))
    }

    fn entry_value(&self, entry: usize) -> Code {
        self.entry_values.get(entry).copied().unwrap_or(0)
    }

    /// The record of `row`, as `RecordBuilder::record` makes it for `need`.
    fn record(&self, row: usize, need: NeededFields) -> Record {
        let id = self.ids.get(row).copied().unwrap_or(0);
        let mut fields = Vec::with_capacity(FIELDS.len());
        fields.push((FIELDS[0], FieldValue::Num(id as f64)));
        for (k, &name) in FIELDS.iter().enumerate().skip(1) {
            let (there, wanted) = match name {
                "type" => (true, true),
                "storey" | "container" => (need.spatial, true),
                "type_name" => (need.types, true),
                "material" => (need.material, true),
                "classification" => (need.classification, true),
                _ => (true, need.attrs),
            };
            if there {
                fields.push((name, if wanted { self.value(self.cell(k, row)) } else { FieldValue::Null }));
            }
        }
        let prop = |e: usize| {
            let (set, name) = self.key_names(self.entry_keys[e] as usize);
            (set, name, self.value(self.entry_value(e)))
        };
        let props = if need.props { self.entries(row).map(prop).collect() } else { vec![] };
        Record { id, fields, props }
    }

    /// The value of `field` in every row, found as [`Record::get`] finds it.
    fn column(&self, field: &str) -> Column<'_> {
        let named = FIELDS.iter().position(|f| *f == field).or_else(|| FIELDS.iter().position(|f| f.eq_ignore_ascii_case(field)));
        let rows = self.ids.len();
        match named {
            Some(0) => return Column::Ids(&self.ids),
            Some(k) => return Column::Cells(self.cells.get((k - 1) * rows..k * rows).unwrap_or_default()),
            None => {}
        }
        // the keys it may mean, the best first: exactly, then in any case; for each, the last dot first
        let names: Vec<(String, String)> = (0..self.key_ends.len()).map(|k| self.key_names(k)).collect();
        let splits: Vec<(&str, &str)> = field.rmatch_indices('.').map(|(dot, _)| (&field[..dot], &field[dot + 1..])).collect();
        let keys_like = |same: &dyn Fn(&str, &str) -> bool| -> Vec<Vec<usize>> {
            splits.iter().map(|(set, prop)| (0..names.len()).filter(|&k| same(&names[k].0, set) && same(&names[k].1, prop)).collect()).collect()
        };
        let mut ranks = keys_like(&|a, b| a == b);
        ranks.extend(keys_like(&|a, b| a.eq_ignore_ascii_case(b)));
        ranks.retain(|keys| !keys.is_empty());
        if ranks.is_empty() {
            return Column::None;
        }
        let mut out = vec![0 as Code; rows];
        // the best last, over the others
        for keys in ranks.iter().rev() {
            self.fill(keys, &mut out);
        }
        Column::Made(out)
    }

    /// Put the value of the first property of each row that is one of `keys` in `out`.
    fn fill(&self, keys: &[usize], out: &mut [Code]) {
        if let [key] = *keys {
            // a row that has it twice comes twice: backwards, the first stays
            for e in self.rows_of(key).rev() {
                if let Some(to) = out.get_mut(self.key_rows[e] as usize) {
                    *to = self.key_values.get(e).copied().unwrap_or(0);
                }
            }
            return;
        }
        // names that differ only in case: whichever comes first in the row
        for &row in keys.iter().flat_map(|&k| &self.key_rows[self.rows_of(k)]) {
            let first = self.entries(row as usize).find(|&e| keys.contains(&(self.entry_keys[e] as usize)));
            if let (Some(to), Some(e)) = (out.get_mut(row as usize), first) {
                *to = self.entry_value(e);
            }
        }
    }

    /// The rows that `q` matches (its limit does not count), in id order;
    /// `None` when it asks for types that are not in the table.
    fn rows(&self, m: &Model, q: &Query) -> Option<Vec<u32>> {
        let code_of = |t: &String| self.types.iter().find(|(name, _)| name == t).map(|x| x.1);
        let wanted: Option<Vec<Code>> = if q.types.is_empty() { None } else { Some(q.resolve_types(m).iter().map(code_of).collect::<Option<_>>()?) };
        let columns: Vec<(&Filter, Column)> = q.filters.iter().map(|f| (f, self.column(&f.field))).collect();
        // IFC2X3 occurrences that stand for an IFC4 class asked for
        let mut beside: Vec<u32> = q.stand_ins(m).ids().map(|id| self.ids.binary_search(&id).ok().map(|r| r as u32)).collect::<Option<_>>()?;
        beside.sort_unstable();
        let of_type = |row: u32| wanted.as_ref().is_none_or(|codes| codes.contains(&self.cell(1, row as usize)) || beside.binary_search(&row).is_ok());
        let passes = |row: u32, known: &mut [FxMap<Code, bool>]| {
            columns.iter().zip(known).all(|((f, column), known)| match column {
                Column::Ids(ids) => f.matches_value(Some(&FieldValue::Num(ids[row as usize] as f64))),
                // each value is compared once
                _ => *known.entry(column.code(row)).or_insert_with_key(|&code| f.matches_value(Some(&self.value(code)))),
            })
        };
        let rows: Vec<u32> = (0..self.ids.len() as u32).collect();
        let found: Vec<Vec<u32>> = rows
            .par_chunks(STRETCH)
            .map(|rows| {
                let mut known: Vec<FxMap<Code, bool>> = vec![FxMap::default(); columns.len()];
                rows.iter().copied().filter(|&r| of_type(r) && passes(r, &mut known)).collect()
            })
            .collect();
        Some(found.concat())
    }
}

/// Whether `m` has so many objects of `types` that a table helps.
fn is_many(m: &Model, types: &[String]) -> bool {
    types.iter().map(|t| m.count_of(t)).sum::<usize>() >= WORTH
}

/// Have the table of `m` made for the queries to come, unless it is there.
pub(crate) fn prepare(m: &Model) {
    let cell = m.facts_cell();
    if cell.get(m).is_some() || !is_many(m, &super::object_types(m)) {
        return;
    }
    if let Some(origin) = m.origin() {
        facts_later::ask(origin, &cell.progress);
    }
}

impl Model {
    /// Whether it is known without reading them that every line of the file can be read: the
    /// saved table says so. `false` when there is no table (yet), or a line cannot be read.
    pub fn is_known_readable(&self) -> bool {
        self.facts_cell().get(self).is_some_and(|facts| facts.readable)
    }
}

/// The part of a list that belongs to `k`, whose parts end at `ends`.
fn range(ends: &[u64], k: usize, len: usize) -> std::ops::Range<usize> {
    let end = |k: usize| ends.get(k).map_or(0, |&e| usize::try_from(e).unwrap_or(usize::MAX)).min(len);
    let start = if k == 0 { 0 } else { end(k - 1) };
    start..end(k).max(start)
}

/// One field of every row.
enum Column<'a> {
    Ids(&'a [u64]),
    Cells(&'a [Code]),
    Made(Vec<Code>),
    /// No object has it.
    None,
}

impl Column<'_> {
    fn code(&self, row: u32) -> Code {
        match self {
            Column::Cells(c) => c.get(row as usize).copied().unwrap_or(0),
            Column::Made(c) => c.get(row as usize).copied().unwrap_or(0),
            Column::Ids(_) | Column::None => 0,
        }
    }
}

/// Groups by their keys: how many, and the sums.
type Groups<K> = FxMap<Vec<K>, (usize, Vec<f64>)>;

/// What a query finds in the table of a model.
pub(super) struct Found<'m> {
    facts: &'m Facts,
    rows: Vec<u32>,
}

impl<'m> Found<'m> {
    /// The matches of `q` (its limit does not count), when the model has a
    /// table. One that is worth a table gets it for the next query.
    pub(super) fn of(m: &'m Model, q: &Query) -> Option<Found<'m>> {
        let need = q.need();
        let reads_much = need.props || need.spatial || need.types || need.material || !q.filters.is_empty();
        let many = || is_many(m, &q.resolve_types(m)) || q.stand_ins(m).len() >= WORTH;
        let cell = m.facts_cell();
        let Some(facts) = cell.get(m) else {
            if let Some(origin) = m.origin().filter(|_| reads_much && many()) {
                facts_later::ask(origin, &cell.progress);
            }
            return None;
        };
        Some(Found { facts, rows: facts.rows(m, q)? })
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    /// The records found, in id order and `size` at a time, until `sink` returns
    /// `false` or `limit` is reached; how many went to `sink`.
    pub(super) fn each(&self, need: NeededFields, limit: Option<usize>, size: usize, sink: &mut dyn FnMut(&[Record]) -> bool) -> usize {
        let mut n = 0;
        for rows in self.rows[..limit.unwrap_or(usize::MAX).min(self.rows.len())].chunks(size) {
            let records: Vec<Record> = rows.par_iter().map(|&r| self.facts.record(r as usize, need)).collect();
            n += records.len();
            if !sink(&records) {
                break;
            }
        }
        n
    }

    /// How many have each combination of `keys` (as text), and their `sums`;
    /// `None` for what is left to [`super::group`].
    pub(super) fn group(&self, keys: &[String], sums: &[String]) -> Option<Groups<String>> {
        let columns: Vec<Column> = keys.iter().map(|k| self.facts.column(k)).collect();
        let summed: Vec<Column> = sums.iter().map(|s| self.facts.column(s)).collect();
        if columns.iter().chain(&summed).any(|c| matches!(c, Column::Ids(_))) {
            return None;
        }
        let by_code = if sums.is_empty() { self.counts(&columns) } else { self.sums(&columns, &summed) };
        // values that read the same are one group (none, and an empty text)
        let mut out: Groups<String> = FxMap::default();
        for (codes, (n, s)) in by_code {
            let text: Vec<String> = codes.iter().map(|&c| self.facts.value(c).to_text()).collect();
            if !sums.is_empty() && out.contains_key(&text) {
                return None; // to be added up in the order of the objects
            }
            out.entry(text).or_insert_with(|| (0, s)).0 += n;
        }
        Some(out)
    }

    fn counts(&self, columns: &[Column]) -> Groups<Code> {
        let values = self.facts.kinds.len();
        if let ([column], true) = (columns, values <= 4 * self.rows.len() + STRETCH) {
            // one key: a counter for each value
            let mut counts = vec![0usize; values];
            for &r in &self.rows {
                if let Some(n) = counts.get_mut(column.code(r) as usize) {
                    *n += 1;
                }
            }
            return counts.into_iter().enumerate().filter(|x| x.1 > 0).map(|(code, n)| (vec![code as Code], (n, vec![]))).collect();
        }
        let parts: Vec<FxMap<Vec<Code>, usize>> = self
            .rows
            .par_chunks(STRETCH)
            .map(|rows| {
                let mut counts: FxMap<Vec<Code>, usize> = FxMap::default();
                let mut key = vec![0; columns.len()];
                for &r in rows {
                    key.iter_mut().zip(columns).for_each(|(k, c)| *k = c.code(r));
                    match counts.get_mut(&key) {
                        Some(n) => *n += 1,
                        None => drop(counts.insert(key.clone(), 1)),
                    }
                }
                counts
            })
            .collect();
        let mut out: Groups<Code> = FxMap::default();
        parts.into_iter().flatten().for_each(|(k, n)| out.entry(k).or_default().0 += n);
        out
    }

    /// In id order on one thread: adding in another order rounds differently.
    fn sums(&self, columns: &[Column], summed: &[Column]) -> Groups<Code> {
        let mut out: Groups<Code> = FxMap::default();
        let mut numbers: FxMap<Code, f64> = FxMap::default();
        for &r in &self.rows {
            let e = out.entry(columns.iter().map(|c| c.code(r)).collect()).or_insert_with(|| (0, vec![0.0; summed.len()]));
            e.0 += 1;
            for (to, c) in e.1.iter_mut().zip(summed) {
                *to += *numbers.entry(c.code(r)).or_insert_with_key(|&code| self.facts.value(code).as_num().unwrap_or(0.0));
            }
        }
        out
    }

    /// Of the objects found whose type is `located`: their ids, and how many
    /// have none of one of `fields`.
    pub(super) fn located(&self, fields: &[String], located: impl Fn(&str) -> bool) -> (Vec<u64>, usize) {
        let types: Vec<Code> = self.facts.types.iter().filter(|(name, _)| located(name)).map(|x| x.1).collect();
        let columns: Vec<Column> = fields.iter().map(|f| self.facts.column(f)).collect();
        let rows: Vec<u32> = self.rows.par_iter().copied().filter(|&r| types.contains(&self.facts.cell(1, r as usize))).collect();
        let lacks = |r: u32| columns.iter().any(|c| c.code(r) == 0);
        (rows.iter().map(|&r| self.facts.ids[r as usize]).collect(), rows.par_iter().filter(|&&r| lacks(r)).count())
    }

    /// `storey_mismatches` of `ids` (ascending).
    pub(super) fn storey_mismatches(&self, ids: &[u64]) -> Vec<StoreyMismatch> {
        super::facts_make::unpack(&self.facts.mismatches).into_iter().filter(|x| ids.binary_search(&x.id).is_ok()).collect()
    }
}

pub(super) fn head_sum(words: &[u64; WORDS]) -> u64 {
    let mut h = FxHasher::default();
    words[..WORDS - 1].iter().for_each(|&w| h.write_u64(w));
    h.finish()
}

/// The words after the magic, when they are what was written.
fn header(file: &[u8]) -> Option<[u64; WORDS]> {
    if !cfg!(target_endian = "little") || file.get(..MAGIC.len())? != MAGIC {
        return None;
    }
    let mut words = [0u64; WORDS];
    for (w, b) in words.iter_mut().zip(file.get(MAGIC.len()..HEAD)?.chunks_exact(8)) {
        *w = u64::from_le_bytes(b.try_into().ok()?);
    }
    (words[WORDS - 1] == head_sum(&words)).then_some(words)
}

fn stamp_of(words: &[u64; WORDS]) -> Stamp {
    Stamp { len: words[1], mtime: words[2], changed: words[3], file: words[4] }
}

/// The file a saved table is for, and whether the table is still of use; with
/// `thorough` all of it is read and compared with its sum.
pub(crate) fn read_source(table: &Path, thorough: bool) -> (Option<PathBuf>, SourceState) {
    let map = std::fs::File::open(table).ok().and_then(|f| {
        // SAFETY: written to another name and renamed; never changed in place.
        unsafe { Mmap::map(&f) }.ok()
    });
    let Some((map, words)) = map.and_then(|m| header(&m).map(|w| (m, w))) else { return (None, SourceState::Damaged) };
    if words[0] != VERSION {
        return (None, SourceState::OldVersion);
    }
    let path = usize::try_from(words[11]).ok().and_then(|n| {
        let at = map.len().checked_sub(n.checked_next_multiple_of(8)?).filter(|&at| at >= HEAD)?;
        std::str::from_utf8(&map[at..at + n]).ok()
    });
    let whole = || {
        let mut sum = Sum::default();
        sum.write_all(&map[HEAD..]).is_ok() && sum.total() == words[12]
    };
    match path {
        Some(path) if !thorough || whole() => crate::model::state_of(path, &stamp_of(&words)),
        _ => (None, SourceState::Damaged),
    }
}
