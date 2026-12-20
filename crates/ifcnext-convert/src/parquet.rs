//! Apache Parquet files, written directly (the format is
//! <https://parquet.apache.org/docs/file-format/>): no Arrow involved.
//!
//! Rows are buffered column by column and written as row groups of at most
//! [`ROW_GROUP_ROWS`] rows (or [`ROW_GROUP_BYTES`] of values). Each column
//! chunk is one data page (v1): definition levels (RLE), then the present
//! values (PLAIN), gzip-compressed. Every column is optional; text is
//! `BYTE_ARRAY` annotated as `STRING`, integers `INT64`, numbers `DOUBLE`,
//! booleans `BOOLEAN`. The file's key-value metadata holds the table name
//! (`ifcnext.table`) and the units of the property columns (`ifcnext.units`, JSON).

use crate::data::TableSink;
use crate::output::Sink;
use crate::table::{Cell, ColType, Column, Dataset};
use crate::{Error, Result, Table, TableReport};
use flate2::write::GzEncoder;
use flate2::Compression;
use ifcnext::meta::json_str;
use std::io::Write;

/// Rows per row group.
const ROW_GROUP_ROWS: usize = 1 << 16;
/// Bytes of buffered values that end a row group early.
const ROW_GROUP_BYTES: usize = 64 << 20;
const MAGIC: &[u8] = b"PAR1";

// Thrift compact protocol type ids
const T_I32: u8 = 5;
const T_I64: u8 = 6;
const T_BINARY: u8 = 8;
const T_LIST: u8 = 9;
const T_STRUCT: u8 = 12;

// Parquet enums
const BOOLEAN: i32 = 0;
const INT64: i32 = 2;
const DOUBLE: i32 = 5;
const BYTE_ARRAY: i32 = 6;
const OPTIONAL: i32 = 1;
const UTF8: i32 = 0;
const PLAIN: i32 = 0;
const RLE: i32 = 3;
const GZIP: i32 = 2;
const DATA_PAGE: i32 = 0;

/// Thrift compact protocol writer (just what Parquet's metadata needs).
#[derive(Default)]
struct Thrift {
    buf: Vec<u8>,
    last: i16,
    stack: Vec<i16>,
}

fn uvarint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

impl Thrift {
    fn field(&mut self, id: i16, ty: u8) {
        let d = id - self.last;
        if d > 0 && d <= 15 {
            self.buf.push(((d as u8) << 4) | ty);
        } else {
            self.buf.push(ty);
            uvarint(zigzag(id as i64), &mut self.buf);
        }
        self.last = id;
    }
    fn i32(&mut self, id: i16, v: i32) {
        self.field(id, T_I32);
        uvarint(zigzag(v as i64), &mut self.buf);
    }
    fn i64(&mut self, id: i16, v: i64) {
        self.field(id, T_I64);
        uvarint(zigzag(v), &mut self.buf);
    }
    fn bytes(&mut self, id: i16, v: &[u8]) {
        self.field(id, T_BINARY);
        uvarint(v.len() as u64, &mut self.buf);
        self.buf.extend_from_slice(v);
    }
    /// Start a struct field (or, with `id` None, a struct element of a list).
    fn begin(&mut self, id: Option<i16>) {
        if let Some(id) = id {
            self.field(id, T_STRUCT);
        }
        self.stack.push(self.last);
        self.last = 0;
    }
    fn end(&mut self) {
        self.buf.push(0);
        self.last = self.stack.pop().unwrap_or(0);
    }
    fn list(&mut self, id: i16, elem: u8, n: usize) {
        self.field(id, T_LIST);
        if n < 15 {
            self.buf.push(((n as u8) << 4) | elem);
        } else {
            self.buf.push(0xF0 | elem);
            uvarint(n as u64, &mut self.buf);
        }
    }
    fn list_i32(&mut self, id: i16, v: &[i32]) {
        self.list(id, T_I32, v.len());
        for x in v {
            uvarint(zigzag(*x as i64), &mut self.buf);
        }
    }
    fn list_str(&mut self, id: i16, v: &[&str]) {
        self.list(id, T_BINARY, v.len());
        for s in v {
            uvarint(s.len() as u64, &mut self.buf);
            self.buf.extend_from_slice(s.as_bytes());
        }
    }
}

/// The values of one column in the current row group.
enum Values {
    Int(Vec<i64>),
    Real(Vec<f64>),
    Bool(Vec<bool>),
    /// PLAIN BYTE_ARRAY: 4-byte little-endian length, then the bytes.
    Text(Vec<u8>),
}

struct ColBuf {
    present: Vec<bool>,
    values: Values,
}

impl ColBuf {
    fn new(t: ColType) -> ColBuf {
        let values = match t {
            ColType::Int => Values::Int(Vec::new()),
            ColType::Real => Values::Real(Vec::new()),
            ColType::Bool => Values::Bool(Vec::new()),
            ColType::Text => Values::Text(Vec::new()),
        };
        ColBuf { present: Vec::new(), values }
    }

    /// Add a cell; a cell of another type is converted when it can be, else null.
    fn push(&mut self, c: &Cell) -> usize {
        let ok = match (&mut self.values, c) {
            (_, Cell::Null) => false,
            (Values::Int(v), Cell::Int(i)) => {
                v.push(*i);
                true
            }
            (Values::Int(v), Cell::Real(r)) if r.fract() == 0.0 && r.abs() < 9.0e18 => {
                v.push(*r as i64);
                true
            }
            (Values::Real(v), Cell::Real(r)) if r.is_finite() => {
                v.push(*r);
                true
            }
            (Values::Real(v), Cell::Int(i)) => {
                v.push(*i as f64);
                true
            }
            (Values::Bool(v), Cell::Bool(b)) => {
                v.push(*b);
                true
            }
            (Values::Text(v), c) => {
                let s = c.text();
                v.extend_from_slice(&(s.len() as u32).to_le_bytes());
                v.extend_from_slice(s.as_bytes());
                true
            }
            _ => false,
        };
        self.present.push(ok);
        match &self.values {
            Values::Text(_) => match c {
                Cell::Text(s) => s.len() + 4,
                _ => 12,
            },
            _ => 8,
        }
    }

    fn physical(&self) -> i32 {
        match self.values {
            Values::Int(_) => INT64,
            Values::Real(_) => DOUBLE,
            Values::Bool(_) => BOOLEAN,
            Values::Text(_) => BYTE_ARRAY,
        }
    }

    /// The page data: definition levels (length-prefixed RLE runs, bit width 1), then the values.
    fn page_data(&self) -> Vec<u8> {
        let mut levels = Vec::new();
        let mut i = 0;
        while i < self.present.len() {
            let v = self.present[i];
            let mut j = i;
            while j < self.present.len() && self.present[j] == v {
                j += 1;
            }
            uvarint(((j - i) as u64) << 1, &mut levels);
            levels.push(v as u8);
            i = j;
        }
        let mut d = Vec::with_capacity(4 + levels.len());
        d.extend_from_slice(&(levels.len() as u32).to_le_bytes());
        d.extend_from_slice(&levels);
        match &self.values {
            Values::Int(v) => v.iter().for_each(|x| d.extend_from_slice(&x.to_le_bytes())),
            Values::Real(v) => v.iter().for_each(|x| d.extend_from_slice(&x.to_le_bytes())),
            Values::Bool(v) => {
                let mut byte = 0u8;
                for (k, b) in v.iter().enumerate() {
                    byte |= (*b as u8) << (k % 8);
                    if k % 8 == 7 {
                        d.push(byte);
                        byte = 0;
                    }
                }
                if v.len() % 8 != 0 {
                    d.push(byte);
                }
            }
            Values::Text(v) => d.extend_from_slice(v),
        }
        d
    }

    fn clear(&mut self) {
        self.present.clear();
        match &mut self.values {
            Values::Int(v) => v.clear(),
            Values::Real(v) => v.clear(),
            Values::Bool(v) => v.clear(),
            Values::Text(v) => v.clear(),
        }
    }
}

/// Where one column chunk landed.
struct ChunkMeta {
    offset: i64,
    uncompressed: i64,
    compressed: i64,
}

struct RowGroup {
    rows: i64,
    chunks: Vec<ChunkMeta>,
}

pub(crate) struct ParquetSink<'a> {
    out: &'a mut Sink,
    pos: i64,
    columns: Vec<Column>,
    bufs: Vec<ColBuf>,
    rows: usize,
    bytes: usize,
    total_rows: u64,
    groups: Vec<RowGroup>,
    table: String,
    units: Vec<(String, String)>,
    started: bool,
}

impl<'a> ParquetSink<'a> {
    pub fn new(out: &'a mut Sink) -> ParquetSink<'a> {
        ParquetSink { out, pos: 0, columns: Vec::new(), bufs: Vec::new(), rows: 0, bytes: 0, total_rows: 0, groups: Vec::new(), table: String::new(), units: Vec::new(), started: false }
    }

    fn write(&mut self, b: &[u8]) -> Result<()> {
        self.out.write_all(b)?;
        self.pos += b.len() as i64;
        Ok(())
    }

    /// Write the buffered rows as a row group.
    fn flush_group(&mut self) -> Result<()> {
        if self.rows == 0 {
            return Ok(());
        }
        let mut chunks = Vec::with_capacity(self.bufs.len());
        for i in 0..self.bufs.len() {
            let data = self.bufs[i].page_data();
            let mut gz = GzEncoder::new(Vec::new(), Compression::new(6));
            gz.write_all(&data)?;
            let packed = gz.finish()?;
            let n = |x: usize| i32::try_from(x).map_err(|_| Error::limit("a Parquet page passed 2 GiB"));
            let mut h = Thrift::default();
            h.i32(1, DATA_PAGE);
            h.i32(2, n(data.len())?);
            h.i32(3, n(packed.len())?);
            h.begin(Some(5));
            h.i32(1, n(self.rows)?);
            h.i32(2, PLAIN);
            h.i32(3, RLE);
            h.i32(4, RLE);
            h.end();
            h.buf.push(0);
            let offset = self.pos;
            let header = std::mem::take(&mut h.buf);
            self.write(&header)?;
            self.write(&packed)?;
            chunks.push(ChunkMeta { offset, uncompressed: (header.len() + data.len()) as i64, compressed: (header.len() + packed.len()) as i64 });
            self.bufs[i].clear();
        }
        self.groups.push(RowGroup { rows: self.rows as i64, chunks });
        self.rows = 0;
        self.bytes = 0;
        Ok(())
    }

    /// The file metadata (FileMetaData).
    fn footer(&self) -> Vec<u8> {
        let mut t = Thrift::default();
        t.i32(1, 1); // version
        self.write_schema(&mut t);
        t.i64(3, self.total_rows as i64);
        self.write_row_groups(&mut t);
        let mut kv = vec![("ifcnext.table".to_string(), self.table.clone())];
        if !self.units.is_empty() {
            let body: Vec<String> = self.units.iter().map(|(k, v)| format!("{}:{}", json_str(k), json_str(v))).collect();
            kv.push(("ifcnext.units".to_string(), format!("{{{}}}", body.join(","))));
        }
        t.list(5, T_STRUCT, kv.len());
        for (k, v) in &kv {
            t.begin(None);
            t.bytes(1, k.as_bytes());
            t.bytes(2, v.as_bytes());
            t.end();
        }
        t.bytes(6, format!("ifcnext-convert version {}", env!("CARGO_PKG_VERSION")).as_bytes());
        t.buf.push(0);
        t.buf
    }

    /// The root of the schema, then each column.
    fn write_schema(&self, t: &mut Thrift) {
        t.list(2, T_STRUCT, self.columns.len() + 1);
        t.begin(None);
        t.bytes(4, b"schema");
        t.i32(5, self.columns.len() as i32);
        t.end();
        for (c, b) in self.columns.iter().zip(&self.bufs) {
            t.begin(None);
            t.i32(1, b.physical());
            t.i32(3, OPTIONAL);
            t.bytes(4, c.name.as_bytes());
            if c.ty == ColType::Text {
                t.i32(6, UTF8);
                t.begin(Some(10)); // LogicalType
                t.begin(Some(1)); // STRING
                t.end();
                t.end();
            }
            t.end();
        }
    }

    fn write_row_groups(&self, t: &mut Thrift) {
        t.list(4, T_STRUCT, self.groups.len());
        for g in &self.groups {
            t.begin(None);
            t.list(1, T_STRUCT, g.chunks.len());
            for (k, ch) in g.chunks.iter().enumerate() {
                t.begin(None);
                t.i64(2, ch.offset + ch.compressed);
                t.begin(Some(3));
                t.i32(1, self.bufs[k].physical());
                t.list_i32(2, &[PLAIN, RLE]);
                t.list_str(3, &[self.columns[k].name.as_str()]);
                t.i32(4, GZIP);
                t.i64(5, g.rows);
                t.i64(6, ch.uncompressed);
                t.i64(7, ch.compressed);
                t.i64(9, ch.offset);
                t.end();
                t.end();
            }
            t.i64(2, g.chunks.iter().map(|c| c.uncompressed).sum());
            t.i64(3, g.rows);
            t.end();
        }
    }
}

impl TableSink for ParquetSink<'_> {
    fn begin_table(&mut self, table: Table, columns: &[Column], ds: &Dataset) -> Result<()> {
        if self.started {
            return Err(Error::option("a Parquet file holds one table"));
        }
        self.started = true;
        self.write(MAGIC)?;
        self.table = table.name().to_string();
        self.columns = columns.to_vec();
        self.bufs = columns.iter().map(|c| ColBuf::new(c.ty)).collect();
        if table == Table::Elements {
            self.units = columns.iter().filter_map(|c| ds.unit(c).map(|u| (c.name.clone(), u.to_string()))).collect();
        }
        Ok(())
    }

    fn row(&mut self, cells: &[Cell]) -> Result<()> {
        for (b, c) in self.bufs.iter_mut().zip(cells) {
            self.bytes += b.push(c);
        }
        self.rows += 1;
        self.total_rows += 1;
        if self.rows >= ROW_GROUP_ROWS || self.bytes >= ROW_GROUP_BYTES {
            self.flush_group()?;
        }
        Ok(())
    }

    fn end_table(&mut self) -> Result<Vec<TableReport>> {
        self.flush_group()?;
        Ok(vec![TableReport { name: self.table.clone(), rows: self.total_rows, columns: self.columns.len() }])
    }

    fn finish_file(mut self: Box<Self>) -> Result<Vec<String>> {
        let f = self.footer();
        let n = u32::try_from(f.len()).map_err(|_| Error::limit("the Parquet footer passed 4 GiB"))?;
        self.write(&f)?;
        self.write(&n.to_le_bytes())?;
        self.write(MAGIC)?;
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thrift_field_headers() {
        let mut t = Thrift::default();
        t.i32(1, 1);
        t.i32(3, -1);
        t.i32(20, 2); // delta 17: long form
        t.buf.push(0);
        assert_eq!(t.buf, [0x15, 0x02, 0x25, 0x01, 0x05, 40, 0x04, 0]);
    }

    #[test]
    fn levels_are_rle_runs() {
        let mut b = ColBuf::new(ColType::Bool);
        for c in [Cell::Bool(true), Cell::Bool(false), Cell::Null, Cell::Null, Cell::Bool(true)] {
            b.push(&c);
        }
        let d = b.page_data();
        // levels: 2 present, 2 absent, 1 present; then 3 bools packed LSB first (1,0,1)
        assert_eq!(d, [6, 0, 0, 0, 4, 1, 4, 0, 2, 1, 0b101]);
    }
}
