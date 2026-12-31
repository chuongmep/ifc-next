//! Data formats: which tables each writes, and the loop that feeds them.

use crate::output::Output;
use crate::table::{Cell, Column, Dataset};
use crate::{duckdb, parquet, sqlite, text, xlsx, Error, Format, Options, Report, Result, Table, TableReport};
use ifcnext::query::Record;
use ifcnext::Model;

/// A writer of one or more tables.
pub(crate) trait TableSink {
    /// Start `table` with these columns.
    fn begin_table(&mut self, table: Table, columns: &[Column], ds: &Dataset) -> Result<()>;
    /// One row (as many cells as columns).
    fn row(&mut self, cells: &[Cell]) -> Result<()>;
    /// The table is complete: report what was written.
    fn end_table(&mut self) -> Result<Vec<TableReport>>;
    /// Whether `elements` and `properties` come as records, many at a time
    /// ([`TableSink::batch`]), and not row by row.
    fn takes_batches(&self) -> bool {
        false
    }
    /// The rows of `table` that `records` have ([`Dataset::rows_of`]), to be
    /// rendered in parallel (when [`TableSink::takes_batches`]).
    fn batch(&mut self, _ds: &Dataset, _table: Table, _records: &[Record]) -> Result<()> {
        Err(Error::option("this format writes rows, not records"))
    }
    /// Every table is written: finish the file. Returns warnings.
    fn finish_file(self: Box<Self>) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
}

/// The tables `o` asks of `format`, in the order they are written.
pub(crate) fn tables(format: Format, o: &Options) -> Result<Vec<Table>> {
    let multi = format.info().multi_table;
    let mut t: Vec<Table> = match &o.tables {
        Some(t) => t.clone(),
        None if multi => Table::ALL.to_vec(),
        None => vec![Table::Elements],
    };
    let mut seen = Vec::new();
    t.retain(|x| {
        let new = !seen.contains(x);
        seen.push(*x);
        new
    });
    if !o.properties {
        t.retain(|x| *x != Table::Properties);
    }
    if !multi && t.len() > 1 {
        return Err(Error::option(format!("{} holds one table; pick one of {} (or use xlsx, sqlite or duckdb for several)", format.name(), t.iter().map(|x| x.name()).collect::<Vec<_>>().join(", "))));
    }
    Ok(t)
}

/// Whether `elements` has a column per property by default.
fn default_wide(format: Format) -> bool {
    !matches!(format, Format::Sqlite | Format::Duckdb)
}

pub(crate) fn write(m: &Model, format: Format, o: &Options, out: &mut Output, report: &mut Report) -> Result<()> {
    let tables = tables(format, o)?;
    let wide = o.wide.unwrap_or_else(|| default_wide(format));
    let mut ds = Dataset::new(m, o, wide, &tables)?;
    ds.typed_cells = format == Format::Xlsx;
    if format == Format::Duckdb {
        return duckdb::write(&ds, &tables, o, out, report);
    }
    let main = out.main().to_path_buf();
    let mut sink = out.create(&main)?;
    {
        let mut w: Box<dyn TableSink + '_> = match format {
            Format::Csv => Box::new(text::Delimited::new(&mut sink, b',', o.for_excel)),
            Format::Tsv => Box::new(text::Delimited::new(&mut sink, b'\t', o.for_excel)),
            Format::Json => Box::new(text::Json::new(&mut sink, false)),
            Format::Ndjson => Box::new(text::Json::new(&mut sink, true)),
            Format::Xlsx => Box::new(xlsx::Workbook::new(&mut sink)),
            Format::Sqlite => Box::new(sqlite::Database::new(&mut sink)),
            Format::Parquet => Box::new(parquet::ParquetSink::new(&mut sink)),
            _ => unreachable!("not a data format"),
        };
        feed(&ds, &tables, w.as_mut(), report)?;
        report.warnings.extend(w.finish_file()?);
    }
    out.finish(sink)
}

/// Every row of every table into `w`.
pub(crate) fn feed(ds: &Dataset, tables: &[Table], w: &mut dyn TableSink, report: &mut Report) -> Result<()> {
    for &t in tables {
        let cols = ds.columns(t);
        w.begin_table(t, &cols, ds)?;
        if matches!(t, Table::Elements | Table::Properties) && w.takes_batches() {
            if t == Table::Properties {
                // once, before many threads ask for them
                ds.units();
            }
            ds.batches(|records| w.batch(ds, t, records))?;
        } else {
            ds.rows(t, |cells| w.row(cells))?;
        }
        report.tables.extend(w.end_table()?);
    }
    Ok(())
}
