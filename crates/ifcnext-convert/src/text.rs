//! Text tables: CSV (RFC 4180), TSV, JSON and NDJSON.

use crate::data::TableSink;
use crate::output::Sink;
use crate::table::{Cell, Column, Dataset};
use crate::{Result, Table, TableReport};
use ifcnext::meta::json_str;
use ifcnext::query::Record;
use std::io::Write;

/// CSV (`,`, fields quoted when they hold a comma, a quote or a line break)
/// or TSV (`\t`, tabs, line breaks and backslashes escaped as `\t`, `\n`,
/// `\r`, `\\`: TSV has no quoting). Lines end with `\r\n` (CSV) or `\n` (TSV).
pub(crate) struct Delimited<'a> {
    out: &'a mut Sink,
    sep: u8,
    table: String,
    rows: u64,
    columns: usize,
    line: Vec<u8>,
}

impl<'a> Delimited<'a> {
    pub fn new(out: &'a mut Sink, sep: u8) -> Delimited<'a> {
        Delimited { out, sep, table: String::new(), rows: 0, columns: 0, line: Vec::new() }
    }

    fn field(&mut self, s: &str) {
        if self.sep == b'\t' {
            for b in s.bytes() {
                match b {
                    b'\t' => self.line.extend_from_slice(b"\\t"),
                    b'\n' => self.line.extend_from_slice(b"\\n"),
                    b'\r' => self.line.extend_from_slice(b"\\r"),
                    b'\\' => self.line.extend_from_slice(b"\\\\"),
                    b => self.line.push(b),
                }
            }
        } else if s.bytes().any(|b| matches!(b, b',' | b'"' | b'\n' | b'\r')) {
            self.line.push(b'"');
            for b in s.bytes() {
                if b == b'"' {
                    self.line.push(b'"');
                }
                self.line.push(b);
            }
            self.line.push(b'"');
        } else {
            self.line.extend_from_slice(s.as_bytes());
        }
    }

    fn end_line(&mut self) -> Result<()> {
        self.line.extend_from_slice(if self.sep == b'\t' { b"\n" } else { b"\r\n" });
        self.out.write_all(&self.line)?;
        self.line.clear();
        Ok(())
    }
}

impl TableSink for Delimited<'_> {
    fn begin(&mut self, table: Table, columns: &[Column], _ds: &Dataset) -> Result<()> {
        self.table = table.name().to_string();
        self.columns = columns.len();
        for (i, c) in columns.iter().enumerate() {
            if i > 0 {
                self.line.push(self.sep);
            }
            self.field(&c.name);
        }
        self.end_line()
    }

    fn row(&mut self, cells: &[Cell]) -> Result<()> {
        for (i, c) in cells.iter().enumerate() {
            if i > 0 {
                self.line.push(self.sep);
            }
            let s = c.text();
            self.field(&s);
        }
        self.rows += 1;
        self.end_line()
    }

    fn end(&mut self) -> Result<Vec<TableReport>> {
        Ok(vec![TableReport { name: self.table.clone(), rows: self.rows, columns: self.columns }])
    }
}

/// JSON (one array) or NDJSON (one object per line). `elements` is written
/// as records, as `ifcnext elements` writes them: the built-in fields, then
/// the property sets nested under `props`; the other tables as one object per row.
pub(crate) struct Json<'a> {
    out: &'a mut Sink,
    lines: bool,
    table: String,
    columns: Vec<Column>,
    select: Option<Vec<String>>,
    rows: u64,
}

impl<'a> Json<'a> {
    pub fn new(out: &'a mut Sink, lines: bool) -> Json<'a> {
        Json { out, lines, table: String::new(), columns: Vec::new(), select: None, rows: 0 }
    }

    fn put(&mut self, obj: &str) -> Result<()> {
        if self.lines {
            self.out.write_all(obj.as_bytes())?;
            self.out.write_all(b"\n")?;
        } else {
            self.out.write_all(if self.rows == 0 { b"[\n" } else { b",\n" })?;
            self.out.write_all(obj.as_bytes())?;
        }
        self.rows += 1;
        Ok(())
    }
}

impl TableSink for Json<'_> {
    fn begin(&mut self, table: Table, columns: &[Column], ds: &Dataset) -> Result<()> {
        self.table = table.name().to_string();
        self.columns = columns.to_vec();
        self.select = ds.json_select();
        self.rows = 0;
        Ok(())
    }

    fn row(&mut self, cells: &[Cell]) -> Result<()> {
        let mut s = String::from("{");
        for (i, (c, v)) in self.columns.iter().zip(cells).enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&json_str(&c.name));
            s.push(':');
            s.push_str(&v.json());
        }
        s.push('}');
        self.put(&s)
    }

    fn wants_records(&self) -> bool {
        true
    }

    fn record(&mut self, r: &Record) -> Result<()> {
        let s = r.to_json(self.select.as_deref());
        self.put(&s)
    }

    fn end(&mut self) -> Result<Vec<TableReport>> {
        if !self.lines {
            self.out.write_all(if self.rows == 0 { b"[]\n" } else { b"\n]\n" })?;
        }
        Ok(vec![TableReport { name: self.table.clone(), rows: self.rows, columns: self.columns.len() }])
    }
}
