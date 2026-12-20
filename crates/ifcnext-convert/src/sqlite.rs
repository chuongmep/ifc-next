//! SQLite 3 databases, written page by page (the file format is
//! <https://www.sqlite.org/fileformat2.html>): no SQLite library involved.
//!
//! Each table is a table B-tree built bottom-up as its rows arrive: leaf pages
//! are written when full, interior pages above them as they fill, and the
//! schema (`sqlite_schema` on page 1) last. Rows larger than a page spill to
//! overflow pages. `elements.id` is the table's `INTEGER PRIMARY KEY` (the rowid)
//! when the ids are unique, so looking an element up by id is a B-tree search.
//! No index is created: `CREATE INDEX` afterwards when a query needs one.

use crate::data::TableSink;
use crate::output::Sink;
use crate::table::{Cell, ColType, Column, Dataset};
use crate::{Error, Result, Table, TableReport};
use std::io::{Seek, SeekFrom, Write};

/// Page size (bytes); also the usable size (no reserved bytes).
const PAGE: usize = 4096;
/// SQLite's default limit on the columns of a table.
const MAX_COLUMNS: usize = 2000;
/// The SQLite version the header names as the last writer (3.45.0).
const SQLITE_VERSION: u32 = 3_045_000;
/// Largest payload kept on a table leaf page (U - 35).
const MAX_LOCAL: usize = PAGE - 35;
/// Smallest local part of a payload that overflows ((U-12)*32/255 - 23).
const MIN_LOCAL: usize = (PAGE - 12) * 32 / 255 - 23;
/// Interior cells per table interior page: a cell is at most 4 + 9 bytes
/// plus its 2-byte pointer, after the 12-byte header.
const INTERIOR_CAP: usize = (PAGE - 12) / (4 + 9 + 2);

/// The page that holds byte 2^30 of the file. SQLite keeps it for its locks:
/// it stays empty and no page number may point at it.
const LOCK_PAGE: u32 = (1 << 30) / PAGE as u32 + 1;

/// The number of the page after page `n` (`None` past the last number),
/// leaving out `lock_page`.
fn page_after(n: u32, lock_page: u32) -> Option<u32> {
    let next = n.checked_add(1)?;
    if next == lock_page {
        next.checked_add(1)
    } else {
        Some(next)
    }
}

/// SQLite varint: big-endian groups of 7 bits, the ninth byte holds 8.
fn varint(mut v: u64, out: &mut Vec<u8>) {
    if v > 0x00ff_ffff_ffff_ffff {
        let mut b = [0u8; 9];
        b[8] = v as u8;
        v >>= 8;
        for i in (0..8).rev() {
            b[i] = ((v & 0x7f) as u8) | 0x80;
            v >>= 7;
        }
        out.extend_from_slice(&b);
        return;
    }
    let mut b = [0u8; 9];
    let mut n = 0;
    loop {
        b[n] = (v & 0x7f) as u8;
        n += 1;
        v >>= 7;
        if v == 0 {
            break;
        }
    }
    for i in (0..n).rev() {
        out.push(if i > 0 { b[i] | 0x80 } else { b[i] });
    }
}

fn varint_len(v: u64) -> usize {
    let mut b = Vec::with_capacity(9);
    varint(v, &mut b);
    b.len()
}

/// A value of a record.
#[derive(Clone, Debug)]
enum Value<'a> {
    Null,
    Int(i64),
    Real(f64),
    Text(&'a str),
}

/// The record format: a header of serial types, then the values.
fn record(values: &[Value], out: &mut Vec<u8>) {
    let mut types = Vec::with_capacity(values.len() * 2);
    let mut body = Vec::new();
    for v in values {
        match v {
            Value::Null => varint(0, &mut types),
            Value::Int(0) => varint(8, &mut types),
            Value::Int(1) => varint(9, &mut types),
            Value::Int(i) => {
                let i = *i;
                let (t, n) = if (-128..128).contains(&i) {
                    (1, 1)
                } else if (-32768..32768).contains(&i) {
                    (2, 2)
                } else if (-8_388_608..8_388_608).contains(&i) {
                    (3, 3)
                } else if (i32::MIN as i64..=i32::MAX as i64).contains(&i) {
                    (4, 4)
                } else if (-(1i64 << 47)..(1i64 << 47)).contains(&i) {
                    (5, 6)
                } else {
                    (6, 8)
                };
                varint(t, &mut types);
                body.extend_from_slice(&i.to_be_bytes()[8 - n..]);
            }
            Value::Real(r) => {
                varint(7, &mut types);
                body.extend_from_slice(&r.to_bits().to_be_bytes());
            }
            Value::Text(s) => {
                varint(13 + 2 * s.len() as u64, &mut types);
                body.extend_from_slice(s.as_bytes());
            }
        }
    }
    // the header size counts itself
    let mut h = types.len() + 1;
    while varint_len(h as u64) + types.len() != h {
        h = varint_len(h as u64) + types.len();
    }
    varint(h as u64, out);
    out.extend_from_slice(&types);
    out.extend_from_slice(&body);
}

/// Pages of the file. Page `n` is at offset `(n - 1) * PAGE`; pages are
/// numbered as they are written, so the file grows by appending (only page 1,
/// the schema, is written last, at the start).
struct Pager<'a> {
    out: &'a mut Sink,
    /// The last page written or reserved (page 1 is reserved from the start),
    /// so the pages of the file, the lock page counted.
    pages: u32,
    /// [`LOCK_PAGE`] (tests use a small number).
    lock_page: u32,
    /// Where the next sequential write lands.
    at: u64,
}

impl Pager<'_> {
    /// The number the next page gets after page `n`.
    fn after(&self, n: u32) -> Result<u32> {
        page_after(n, self.lock_page).ok_or_else(|| Error::limit("the database has more pages than SQLite allows"))
    }

    /// Write a new page; its number.
    fn append(&mut self, data: &[u8]) -> Result<u32> {
        debug_assert_eq!(data.len(), PAGE);
        self.pages = self.after(self.pages)?;
        let off = (self.pages as u64 - 1) * PAGE as u64;
        if self.at != off {
            self.out.seek(SeekFrom::Start(off))?;
        }
        self.out.write_all(data)?;
        self.at = off + PAGE as u64;
        Ok(self.pages)
    }

    /// Write page `n` (already counted).
    fn put(&mut self, n: u32, data: &[u8]) -> Result<()> {
        let off = (n as u64 - 1) * PAGE as u64;
        self.out.seek(SeekFrom::Start(off))?;
        self.out.write_all(data)?;
        self.at = off + PAGE as u64;
        Ok(())
    }
}

/// A table leaf or interior page being filled.
struct PageBuf {
    cells: Vec<Vec<u8>>,
    used: usize,
}

impl PageBuf {
    fn new() -> PageBuf {
        PageBuf { cells: Vec::new(), used: 0 }
    }

    /// Whether a cell of `n` bytes still fits after a header of `header` bytes
    /// on a page starting at `start` (100 on page 1).
    fn fits(&self, n: usize, header: usize, start: usize) -> bool {
        start + header + 2 * (self.cells.len() + 1) + self.used + n <= PAGE
    }

    fn push(&mut self, c: Vec<u8>) {
        self.used += c.len();
        self.cells.push(c);
    }

    /// The page: `flag`, its header (with `right` on interior pages), the
    /// cell pointers and the cells packed at the end. `start` is 100 on page 1.
    fn page(&self, flag: u8, right: Option<u32>, start: usize, prefix: &[u8]) -> Vec<u8> {
        let mut p = vec![0u8; PAGE];
        p[..prefix.len()].copy_from_slice(prefix);
        let header = if right.is_some() { 12 } else { 8 };
        let mut end = PAGE;
        let mut ptrs = Vec::with_capacity(self.cells.len());
        for c in &self.cells {
            end -= c.len();
            p[end..end + c.len()].copy_from_slice(c);
            ptrs.push(end as u16);
        }
        p[start] = flag;
        p[start + 3..start + 5].copy_from_slice(&(self.cells.len() as u16).to_be_bytes());
        // a cell content area that starts at 65536 is written as 0
        let content = if end == 65536 { 0 } else { end as u16 };
        p[start + 5..start + 7].copy_from_slice(&content.to_be_bytes());
        if let Some(r) = right {
            p[start + 8..start + 12].copy_from_slice(&r.to_be_bytes());
        }
        let mut at = start + header;
        for q in ptrs {
            p[at..at + 2].copy_from_slice(&q.to_be_bytes());
            at += 2;
        }
        p
    }
}

/// The cell of a table leaf for `payload` and `rowid`; the part that does
/// not fit goes to overflow pages written now.
fn leaf_cell(pager: &mut Pager, rowid: i64, payload: &[u8]) -> Result<Vec<u8>> {
    let p = payload.len();
    let local = if p <= MAX_LOCAL {
        p
    } else {
        let k = MIN_LOCAL + (p - MIN_LOCAL) % (PAGE - 4);
        if k <= MAX_LOCAL {
            k
        } else {
            MIN_LOCAL
        }
    };
    let mut c = Vec::with_capacity(local + 22);
    varint(p as u64, &mut c);
    varint(rowid as u64, &mut c);
    c.extend_from_slice(&payload[..local]);
    if local < p {
        // overflow pages: each starts with the number the next one will get
        let chunks: Vec<&[u8]> = payload[local..].chunks(PAGE - 4).collect();
        let first = pager.after(pager.pages)?;
        let mut number = first;
        for (i, ch) in chunks.iter().enumerate() {
            let mut pg = vec![0u8; PAGE];
            let next = if i + 1 < chunks.len() { pager.after(number)? } else { 0 };
            pg[..4].copy_from_slice(&next.to_be_bytes());
            pg[4..4 + ch.len()].copy_from_slice(ch);
            pager.append(&pg)?;
            number = next;
        }
        c.extend_from_slice(&first.to_be_bytes());
    }
    Ok(c)
}

/// A table B-tree built bottom-up from rows in rowid order.
struct TableTree {
    leaf: PageBuf,
    leaf_max: i64,
    /// Per interior level, the children waiting for a page: (page, largest rowid).
    levels: Vec<Vec<(u32, i64)>>,
}

impl TableTree {
    fn new() -> TableTree {
        TableTree { leaf: PageBuf::new(), leaf_max: 0, levels: Vec::new() }
    }

    fn add(&mut self, pager: &mut Pager, rowid: i64, payload: &[u8]) -> Result<()> {
        let cell = leaf_cell(pager, rowid, payload)?;
        if !self.leaf.fits(cell.len(), 8, 0) {
            self.flush_leaf(pager)?;
        }
        self.leaf.push(cell);
        self.leaf_max = rowid;
        Ok(())
    }

    fn flush_leaf(&mut self, pager: &mut Pager) -> Result<()> {
        let n = pager.append(&self.leaf.page(0x0D, None, 0, &[]))?;
        self.leaf = PageBuf::new();
        self.add_child(pager, 0, n, self.leaf_max)
    }

    /// A finished page at `level` (0 = leaves): queued for the level above,
    /// which writes a page once enough children wait that the rest can still
    /// fill a page of at least two children.
    fn add_child(&mut self, pager: &mut Pager, level: usize, page: u32, max: i64) -> Result<()> {
        if self.levels.len() <= level {
            self.levels.push(Vec::new());
        }
        self.levels[level].push((page, max));
        if self.levels[level].len() >= INTERIOR_CAP + 3 {
            let kids: Vec<(u32, i64)> = self.levels[level].drain(..INTERIOR_CAP + 1).collect();
            let (n, m) = write_interior_page(pager, &kids)?;
            self.add_child(pager, level + 1, n, m)?;
        }
        Ok(())
    }

    /// Write what is left; the root page.
    fn finish(mut self, pager: &mut Pager) -> Result<u32> {
        if self.levels.is_empty() {
            // one leaf (maybe empty): the root
            return pager.append(&self.leaf.page(0x0D, None, 0, &[]));
        }
        if !self.leaf.cells.is_empty() {
            self.flush_leaf(pager)?;
        }
        let mut level = 0;
        while level < self.levels.len() {
            let kids = std::mem::take(&mut self.levels[level]);
            let top = level + 1 == self.levels.len();
            if top && kids.len() == 1 {
                return Ok(kids[0].0);
            }
            // at most INTERIOR_CAP + 2 children: one page, or two of at least two each
            let parts: Vec<&[(u32, i64)]> = if kids.len() <= INTERIOR_CAP + 1 { vec![&kids[..]] } else { let h = kids.len() / 2; vec![&kids[..h], &kids[h..]] };
            for part in parts {
                let (n, m) = write_interior_page(pager, part)?;
                if self.levels.len() <= level + 1 {
                    self.levels.push(Vec::new());
                }
                self.levels[level + 1].push((n, m));
            }
            level += 1;
        }
        unreachable!("the top level ends with the root")
    }
}

/// A table interior page over `kids` (every child but the last is a cell
/// keyed by its largest rowid; the last is the right-most pointer).
fn write_interior_page(pager: &mut Pager, kids: &[(u32, i64)]) -> Result<(u32, i64)> {
    let mut pb = PageBuf::new();
    for (p, k) in &kids[..kids.len() - 1] {
        let mut c = p.to_be_bytes().to_vec();
        varint(*k as u64, &mut c);
        pb.push(c);
    }
    let (right, max) = kids[kids.len() - 1];
    let n = pager.append(&pb.page(0x05, Some(right), 0, &[]))?;
    Ok((n, max))
}

/// One table being written.
struct Current {
    name: String,
    columns: usize,
    /// The column that is the rowid (`INTEGER PRIMARY KEY`).
    pk: Option<usize>,
    tree: TableTree,
    rows: u64,
    last_rowid: i64,
}

/// A row of `sqlite_schema`.
struct SchemaRow {
    kind: &'static str,
    name: String,
    root: u32,
    sql: String,
}

pub(crate) struct Database<'a> {
    pager: Pager<'a>,
    schema: Vec<SchemaRow>,
    cur: Option<Current>,
    payload: Vec<u8>,
}

/// A quoted SQL identifier.
fn quoted_name(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

impl<'a> Database<'a> {
    pub fn new(out: &'a mut Sink) -> Database<'a> {
        // page 1 (header and schema) is written last
        Database { pager: Pager { out, pages: 1, lock_page: LOCK_PAGE, at: 0 }, schema: Vec::new(), cur: None, payload: Vec::new() }
    }
}

/// The SQL type of a column.
fn sql_type(t: ColType) -> &'static str {
    match t {
        ColType::Int => "INTEGER",
        ColType::Real => "REAL",
        ColType::Bool => "BOOLEAN",
        ColType::Text => "TEXT",
    }
}

impl TableSink for Database<'_> {
    fn begin_table(&mut self, table: Table, columns: &[Column], ds: &Dataset) -> Result<()> {
        if columns.len() > MAX_COLUMNS {
            return Err(Error::limit(format!("{} has {} columns, more than SQLite allows ({MAX_COLUMNS}): turn the wide layout off (properties then go to the properties table)", table.name(), columns.len())));
        }
        let unique = ds.model().duplicate_ids().is_empty();
        let pk = (table == Table::Elements && unique).then(|| columns.iter().position(|c| c.name == "id" && c.ty == ColType::Int)).flatten();
        let cols: Vec<String> = columns
            .iter()
            .enumerate()
            .map(|(i, c)| if Some(i) == pk { format!("{} INTEGER PRIMARY KEY", quoted_name(&c.name)) } else { format!("{} {}", quoted_name(&c.name), sql_type(c.ty)) })
            .collect();
        let sql = format!("CREATE TABLE {}({})", quoted_name(table.name()), cols.join(", "));
        self.schema.push(SchemaRow { kind: "table", name: table.name().to_string(), root: 0, sql });
        self.cur = Some(Current { name: table.name().to_string(), columns: columns.len(), pk, tree: TableTree::new(), rows: 0, last_rowid: 0 });
        Ok(())
    }

    fn row(&mut self, cells: &[Cell]) -> Result<()> {
        let cur = self.cur.as_mut().expect("a table is open");
        let rowid = match cur.pk {
            Some(i) => match cells[i] {
                Cell::Int(v) if v > cur.last_rowid || cur.rows == 0 => v,
                _ => return Err(Error::new(crate::ErrorKind::Io, format!("{}: id {:?} out of order", cur.name, cells[i]))),
            },
            None => cur.last_rowid + 1,
        };
        let values: Vec<Value> = cells
            .iter()
            .enumerate()
            .map(|(i, c)| match c {
                _ if Some(i) == cur.pk => Value::Null,
                Cell::Null => Value::Null,
                Cell::Int(v) => Value::Int(*v),
                Cell::Real(v) if v.is_finite() => Value::Real(*v),
                Cell::Real(_) => Value::Null,
                Cell::Bool(b) => Value::Int(*b as i64),
                Cell::Text(s) => Value::Text(s),
            })
            .collect();
        self.payload.clear();
        record(&values, &mut self.payload);
        cur.tree.add(&mut self.pager, rowid, &self.payload)?;
        cur.last_rowid = rowid;
        cur.rows += 1;
        Ok(())
    }

    fn end_table(&mut self) -> Result<Vec<TableReport>> {
        let cur = self.cur.take().expect("a table is open");
        let root = cur.tree.finish(&mut self.pager)?;
        self.schema.last_mut().expect("begin_table added the table").root = root;
        Ok(vec![TableReport { name: cur.name, rows: cur.rows, columns: cur.columns }])
    }

    fn finish_file(mut self: Box<Self>) -> Result<Vec<String>> {
        // the schema table, rooted at page 1
        let mut cells = Vec::new();
        for (i, s) in self.schema.iter().enumerate() {
            let mut payload = Vec::new();
            record(&[Value::Text(s.kind), Value::Text(&s.name), Value::Text(&s.name), Value::Int(s.root as i64), Value::Text(&s.sql)], &mut payload);
            cells.push(leaf_cell(&mut self.pager, i as i64 + 1, &payload)?);
        }
        let mut one = PageBuf::new();
        let mut all_fit = true;
        for c in &cells {
            if !one.fits(c.len(), 8, 100) {
                all_fit = false;
                break;
            }
            one.push(c.clone());
        }
        let page1 = if all_fit {
            one
        } else {
            // leaves on their own pages, an interior root on page 1
            let mut kids: Vec<(u32, i64)> = Vec::new();
            let mut leaf = PageBuf::new();
            let mut max = 0;
            for (i, c) in cells.into_iter().enumerate() {
                if !leaf.fits(c.len(), 8, 0) {
                    kids.push((self.pager.append(&leaf.page(0x0D, None, 0, &[]))?, max));
                    leaf = PageBuf::new();
                }
                leaf.push(c);
                max = i as i64 + 1;
            }
            kids.push((self.pager.append(&leaf.page(0x0D, None, 0, &[]))?, max));
            let mut root = PageBuf::new();
            for (p, k) in &kids[..kids.len() - 1] {
                let mut c = p.to_be_bytes().to_vec();
                varint(*k as u64, &mut c);
                if !root.fits(c.len(), 12, 100) {
                    return Err(Error::limit("the schema is too large"));
                }
                root.push(c);
            }
            let right = kids[kids.len() - 1].0;
            let header = header(self.pager.pages);
            let p = root.page(0x05, Some(right), 100, &header);
            self.pager.put(1, &p)?;
            self.pager.out.seek(SeekFrom::End(0))?;
            return Ok(Vec::new());
        };
        let header = header(self.pager.pages);
        let p = page1.page(0x0D, None, 100, &header);
        self.pager.put(1, &p)?;
        self.pager.out.seek(SeekFrom::End(0))?;
        Ok(Vec::new())
    }
}

/// The 100-byte database header for a file of `pages` pages.
fn header(pages: u32) -> Vec<u8> {
    let mut h = vec![0u8; 100];
    h[..16].copy_from_slice(b"SQLite format 3\0");
    h[16..18].copy_from_slice(&(PAGE as u16).to_be_bytes());
    h[18] = 1; // write version: legacy (no WAL)
    h[19] = 1; // read version
    h[20] = 0; // reserved bytes per page
    h[21] = 64; // maximum embedded payload fraction
    h[22] = 32; // minimum embedded payload fraction
    h[23] = 32; // leaf payload fraction
    h[24..28].copy_from_slice(&1u32.to_be_bytes()); // file change counter
    h[28..32].copy_from_slice(&pages.to_be_bytes()); // size in pages
    // 32..40: no freelist
    h[40..44].copy_from_slice(&1u32.to_be_bytes()); // schema cookie
    h[44..48].copy_from_slice(&4u32.to_be_bytes()); // schema format 4
    // 48..52 default cache size, 52..56 no auto-vacuum
    h[56..60].copy_from_slice(&1u32.to_be_bytes()); // UTF-8
    // 60..64 user version, 64..68 incremental vacuum, 68..72 application id, 72..92 reserved
    h[92..96].copy_from_slice(&1u32.to_be_bytes()); // version-valid-for = change counter
    h[96..100].copy_from_slice(&SQLITE_VERSION.to_be_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Page `n` of a database.
    fn page(file: &[u8], n: u32) -> &[u8] {
        &file[(n as usize - 1) * PAGE..n as usize * PAGE]
    }

    fn number(b: &[u8]) -> u32 {
        u32::from_be_bytes(b[..4].try_into().unwrap())
    }

    fn read_varint(b: &[u8], at: &mut usize) -> u64 {
        let mut v = 0;
        loop {
            let byte = b[*at];
            *at += 1;
            v = v << 7 | (byte & 0x7f) as u64;
            if byte < 0x80 {
                return v;
            }
        }
    }

    /// The payloads below page `n`, in order, and every page visited.
    fn read_tree(file: &[u8], n: u32, payloads: &mut Vec<Vec<u8>>, visited: &mut Vec<u32>) {
        visited.push(n);
        let p = page(file, n);
        let cells = u16::from_be_bytes([p[3], p[4]]) as usize;
        let header = if p[0] == 0x05 { 12 } else { 8 };
        for i in 0..cells {
            let mut at = u16::from_be_bytes([p[header + 2 * i], p[header + 2 * i + 1]]) as usize;
            if p[0] == 0x05 {
                read_tree(file, number(&p[at..]), payloads, visited);
                continue;
            }
            assert_eq!(p[0], 0x0D, "page {n} is a table page");
            let size = read_varint(p, &mut at) as usize;
            read_varint(p, &mut at); // the rowid
            if size <= MAX_LOCAL {
                payloads.push(p[at..at + size].to_vec());
                continue;
            }
            let spilled = MIN_LOCAL + (size - MIN_LOCAL) % (PAGE - 4);
            let local = if spilled <= MAX_LOCAL { spilled } else { MIN_LOCAL };
            let mut payload = p[at..at + local].to_vec();
            let mut next = number(&p[at + local..]);
            while next != 0 {
                visited.push(next);
                let overflow = page(file, next);
                let take = (size - payload.len()).min(PAGE - 4);
                payload.extend_from_slice(&overflow[4..4 + take]);
                next = number(overflow);
            }
            assert_eq!(payload.len(), size);
            payloads.push(payload);
        }
        if p[0] == 0x05 {
            read_tree(file, number(&p[8..]), payloads, visited);
        }
    }

    #[test]
    fn the_lock_page_is_left_out() {
        // the page of byte 2^30, whatever the tests below use
        assert_eq!(LOCK_PAGE, 262_145);
        assert_eq!((page_after(262_143, LOCK_PAGE), page_after(262_144, LOCK_PAGE), page_after(262_146, LOCK_PAGE)), (Some(262_144), Some(262_146), Some(262_147)));
        assert_eq!(page_after(u32::MAX, LOCK_PAGE), None);

        // one row per leaf, some with overflow pages, and enough leaves for two interior levels
        let rows: Vec<Vec<u8>> = (0..290usize).map(|i| vec![(i % 255) as u8 + 1; if i % 40 == 3 { 13_000 } else { 3_000 }]).collect();
        // the lock page in each place a page can have: leaf, overflow, interior, the last, past the end
        for lock_page in (2..30).chain(270..340) {
            let mut out = crate::output::Output::memory();
            let mut sink = out.create(std::path::Path::new("x")).unwrap();
            let mut pager = Pager { out: &mut sink, pages: 1, lock_page, at: 0 };
            let mut tree = TableTree::new();
            for (i, row) in rows.iter().enumerate() {
                tree.add(&mut pager, i as i64 + 1, row).unwrap();
            }
            let root = tree.finish(&mut pager).unwrap();
            let pages = pager.pages;
            pager.put(1, &PageBuf::new().page(0x0D, None, 100, &header(pages))).unwrap();
            out.finish(sink).unwrap();
            let file = out.into_bytes().unwrap();

            let (mut payloads, mut visited) = (Vec::new(), Vec::new());
            read_tree(&file, root, &mut payloads, &mut visited);
            assert!(payloads == rows, "lock page {lock_page}: the rows read back");
            // every page but the first and the lock page is used once, and the header counts them all
            visited.sort();
            let expected: Vec<u32> = (2..=pages).filter(|&n| n != lock_page).collect();
            assert_eq!(visited, expected, "lock page {lock_page}");
            assert_eq!((number(&file[28..]), file.len()), (pages, pages as usize * PAGE));
            if lock_page < pages {
                assert!(page(&file, lock_page).iter().all(|&b| b == 0), "lock page {lock_page} is empty");
            }
        }
    }

    #[test]
    fn varints() {
        let enc = |v: u64| {
            let mut b = Vec::new();
            varint(v, &mut b);
            b
        };
        assert_eq!(enc(0), [0]);
        assert_eq!(enc(127), [0x7f]);
        assert_eq!(enc(128), [0x81, 0x00]);
        assert_eq!(enc(16383), [0xff, 0x7f]);
        assert_eq!(enc(16384), [0x81, 0x80, 0x00]);
        assert_eq!(enc(u64::MAX).len(), 9);
        assert_eq!(enc(0x00ff_ffff_ffff_ffff).len(), 8);
    }

    #[test]
    fn records() {
        let mut r = Vec::new();
        record(&[Value::Null, Value::Int(0), Value::Int(1), Value::Int(-2), Value::Int(300), Value::Real(1.5), Value::Text("ab")], &mut r);
        // header: size 8, types 0 8 9 1 2 7 17
        assert_eq!(&r[..8], &[8, 0, 8, 9, 1, 2, 7, 17]);
        assert_eq!(&r[8..], &[0xfe, 0x01, 0x2c, 0x3f, 0xf8, 0, 0, 0, 0, 0, 0, b'a', b'b']);
        // a header of 127+ bytes needs a two-byte size
        let many = vec![Value::Int(5); 130];
        let mut r = Vec::new();
        record(&many, &mut r);
        assert_eq!(&r[..2], &[0x81, 0x04]); // 132 = 2 + 130
    }
}
