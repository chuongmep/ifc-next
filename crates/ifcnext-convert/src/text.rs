//! Text tables: CSV (RFC 4180), TSV, JSON and NDJSON.

use crate::data::TableSink;
use crate::output::Sink;
use crate::table::{Cell, Column, Dataset};
use crate::{Result, Table, TableReport};
use ifcnext::common::csv_cell;
use ifcnext::meta::json_str;
use ifcnext::query::Record;
use rayon::prelude::*;
use std::io::Write;

/// CSV (`,`, fields quoted when they hold a comma, a quote or a line break)
/// or TSV (`\t`, tabs, line breaks and backslashes escaped as `\t`, `\n`,
/// `\r`, `\\`: TSV has no quoting). Lines end with `\r\n` (CSV) or `\n` (TSV).
/// `for_excel`: see [`crate::Options::for_excel`].
pub(crate) struct Delimited<'a> {
    out: &'a mut Sink,
    sep: u8,
    for_excel: bool,
    table: String,
    rows: u64,
    columns: usize,
    line: Vec<u8>,
}

impl<'a> Delimited<'a> {
    pub fn new(out: &'a mut Sink, sep: u8, for_excel: bool) -> Delimited<'a> {
        Delimited { out, sep, for_excel, table: String::new(), rows: 0, columns: 0, line: Vec::new() }
    }
}

fn field(sep: u8, s: &str, line: &mut Vec<u8>) {
    if sep == b'\t' {
        for b in s.bytes() {
            match b {
                b'\t' => line.extend_from_slice(b"\\t"),
                b'\n' => line.extend_from_slice(b"\\n"),
                b'\r' => line.extend_from_slice(b"\\r"),
                b'\\' => line.extend_from_slice(b"\\\\"),
                b => line.push(b),
            }
        }
    } else {
        line.extend_from_slice(csv_cell(s).as_bytes());
    }
}

/// Whether a spreadsheet would read the text `s` as a formula. A number (`-5`) and a lone sign
/// (`-`, often written for "none") are not formulas.
fn is_formula(s: &str) -> bool {
    s.len() > 1 && s.starts_with(['=', '+', '-', '@', '\t', '\r']) && !(s.parse::<f64>().is_ok_and(f64::is_finite))
}

/// A line of `cells`, its end included.
fn line(sep: u8, for_excel: bool, cells: &[Cell], out: &mut Vec<u8>) {
    for (i, c) in cells.iter().enumerate() {
        if i > 0 {
            out.push(sep);
        }
        match c {
            Cell::Null => {}
            Cell::Text(t) if for_excel && is_formula(t) => field(sep, &format!("'{t}"), out),
            Cell::Text(t) => field(sep, t, out),
            c => field(sep, &c.text(), out),
        }
    }
    out.extend_from_slice(if sep == b'\t' { b"\n" } else { b"\r\n" });
}

/// `render` each stretch of `records` to bytes, in parallel, and write them in order.
fn write_parts(out: &mut Sink, ds: &Dataset, records: &[Record], render: impl Fn(&Record, &mut Vec<u8>) + Sync) -> Result<()> {
    let render = |records: &[Record]| {
        let mut part = Vec::with_capacity(1 << 16);
        records.iter().for_each(|r| render(r, &mut part));
        part
    };
    let parts: Vec<Vec<u8>> = records.par_chunks(ds.stretch()).map(render).collect();
    parts.iter().try_for_each(|p| out.write_all(p))?;
    Ok(())
}

impl TableSink for Delimited<'_> {
    fn begin_table(&mut self, table: Table, columns: &[Column], _ds: &Dataset) -> Result<()> {
        self.table = table.name().to_string();
        self.columns = columns.len();
        let names: Vec<Cell> = columns.iter().map(|c| Cell::Text(c.name.clone())).collect();
        self.line.clear();
        if self.for_excel {
            // the byte order mark: without it Excel reads the file in the system's code page
            self.line.extend_from_slice("\u{feff}".as_bytes());
        }
        line(self.sep, self.for_excel, &names, &mut self.line);
        self.out.write_all(&self.line)?;
        Ok(())
    }

    fn row(&mut self, cells: &[Cell]) -> Result<()> {
        self.line.clear();
        line(self.sep, self.for_excel, cells, &mut self.line);
        self.out.write_all(&self.line)?;
        self.rows += 1;
        Ok(())
    }

    fn takes_batches(&self) -> bool {
        true
    }

    fn batch(&mut self, ds: &Dataset, table: Table, records: &[Record]) -> Result<()> {
        let (sep, for_excel) = (self.sep, self.for_excel);
        write_parts(self.out, ds, records, |r, part| ds.rows_of(table, r, &mut |cells| line(sep, for_excel, cells, part)))?;
        self.rows += records.iter().map(|r| ds.count_of(table, r)).sum::<u64>();
        Ok(())
    }

    fn end_table(&mut self) -> Result<Vec<TableReport>> {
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
}

/// A row as a JSON object.
fn object(columns: &[Column], cells: &[Cell]) -> String {
    let mut s = String::from("{");
    for (i, (c, v)) in columns.iter().zip(cells).enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&json_str(&c.name));
        s.push(':');
        s.push_str(&v.json());
    }
    s.push('}');
    s
}

/// Add `object` to `out`: on a line of its own, after a comma in an array
/// (where `is_first` has none).
fn put(lines: bool, is_first: bool, object: &str, out: &mut Vec<u8>) {
    if !lines {
        out.extend_from_slice(if is_first { b"\n" } else { b",\n" });
    }
    out.extend_from_slice(object.as_bytes());
    if lines {
        out.push(b'\n');
    }
}

impl TableSink for Json<'_> {
    fn begin_table(&mut self, table: Table, columns: &[Column], ds: &Dataset) -> Result<()> {
        self.table = table.name().to_string();
        self.columns = columns.to_vec();
        self.select = ds.json_select();
        self.rows = 0;
        if !self.lines {
            self.out.write_all(b"[")?;
        }
        Ok(())
    }

    fn row(&mut self, cells: &[Cell]) -> Result<()> {
        let mut s = Vec::new();
        put(self.lines, self.rows == 0, &object(&self.columns, cells), &mut s);
        self.out.write_all(&s)?;
        self.rows += 1;
        Ok(())
    }

    fn takes_batches(&self) -> bool {
        true
    }

    fn batch(&mut self, ds: &Dataset, table: Table, records: &[Record]) -> Result<()> {
        let (columns, select, lines) = (&self.columns, self.select.as_deref(), self.lines);
        // the record with the first object of the table
        let first = if self.rows == 0 { records.iter().find(|r| ds.count_of(table, r) > 0).map(|r| r.id) } else { None };
        write_parts(self.out, ds, records, |r, part| {
            let mut is_first = first == Some(r.id);
            // elements as `ifcnext elements` writes them, the other tables a row each
            if table == Table::Elements {
                return put(lines, is_first, &r.to_json(select), part);
            }
            ds.rows_of(table, r, &mut |cells| put(lines, std::mem::take(&mut is_first), &object(columns, cells), part));
        })?;
        self.rows += records.iter().map(|r| ds.count_of(table, r)).sum::<u64>();
        Ok(())
    }

    fn end_table(&mut self) -> Result<Vec<TableReport>> {
        if !self.lines {
            self.out.write_all(if self.rows == 0 { b"]\n" } else { b"\n]\n" })?;
        }
        Ok(vec![TableReport { name: self.table.clone(), rows: self.rows, columns: self.columns.len() }])
    }
}
