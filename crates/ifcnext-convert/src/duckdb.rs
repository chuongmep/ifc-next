//! DuckDB databases. DuckDB's file format is not documented (and changes
//! between versions), so the tables are written as Parquet files next to the
//! output and the `duckdb` program loads them:
//! `CREATE TABLE elements AS SELECT * FROM read_parquet('...')`, one per table.
//! The program is [`crate::Options::duckdb`], else `IFCNEXT_DUCKDB`, else
//! `duckdb` on the `PATH`.

use crate::data::{feed, TableSink};
use crate::output::{Output, Sink};
use crate::parquet::ParquetSink;
use crate::table::Dataset;
use crate::{Error, ErrorKind, Options, Report, Result, Table};
use std::path::{Path, PathBuf};

/// The environment variable naming the `duckdb` program.
pub(crate) const ENV: &str = "IFCNEXT_DUCKDB";

/// The program to run.
fn program(o: &Options) -> PathBuf {
    o.duckdb.clone().or_else(|| std::env::var_os(ENV).filter(|v| !v.is_empty()).map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("duckdb"))
}

/// A path as an SQL string literal.
fn sql_path(p: &Path) -> String {
    format!("'{}'", p.to_string_lossy().replace('\\', "/").replace('\'', "''"))
}

pub(crate) fn write(ds: &Dataset, tables: &[Table], o: &Options, out: &mut Output, report: &mut Report) -> Result<()> {
    let main = out.main().to_path_buf();
    let mut sql = String::new();
    for &t in tables {
        let scratch = out.scratch_path(&format!("{}.parquet", t.name()));
        let f = std::fs::File::create(&scratch).map_err(|e| crate::output::io_err(&scratch, e))?;
        let mut sink = Sink::File(std::io::BufWriter::with_capacity(1 << 20, f));
        {
            let mut w: Box<dyn TableSink + '_> = Box::new(ParquetSink::new(&mut sink));
            feed(ds, &[t], w.as_mut(), report)?;
            w.finish_file()?;
        }
        if let Sink::File(mut f) = sink {
            std::io::Write::flush(&mut f).map_err(|e| crate::output::io_err(&scratch, e))?;
        }
        sql.push_str(&format!("CREATE TABLE \"{}\" AS SELECT * FROM read_parquet({});\n", t.name(), sql_path(&scratch)));
    }
    let db = out.create_external(&main)?;
    run(&program(o), &db, &sql)
}

#[cfg(not(target_arch = "wasm32"))]
fn run(prog: &Path, db: &Path, sql: &str) -> Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(prog).arg("-bail").arg(db).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::new(
                ErrorKind::Tool,
                format!("DuckDB output needs the duckdb program ({} was not found): install DuckDB (https://duckdb.org/docs/installation), put duckdb on the PATH or set {ENV}, or write .parquet or .sqlite instead", prog.display()),
            )
        } else {
            Error::new(ErrorKind::Tool, format!("{}: {e}", prog.display()))
        }
    })?;
    let fed = child.stdin.take().map(|mut s| s.write_all(sql.as_bytes()));
    let res = child.wait_with_output().map_err(|e| Error::new(ErrorKind::Tool, format!("{}: {e}", prog.display())))?;
    if let Some(Err(e)) = fed {
        return Err(Error::new(ErrorKind::Tool, format!("{}: {e}", prog.display())));
    }
    if !res.status.success() || !db.exists() {
        let msg = String::from_utf8_lossy(&res.stderr).trim().to_string();
        let _ = std::fs::remove_file(db);
        return Err(Error::new(ErrorKind::Tool, format!("{} failed ({}){}", prog.display(), res.status, if msg.is_empty() { String::new() } else { format!(": {msg}") })));
    }
    // a clean exit checkpoints the database; a write-ahead log left behind is not ours to keep
    let _ = std::fs::remove_file(db.with_file_name(format!("{}.wal", db.file_name().unwrap_or_default().to_string_lossy())));
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn run(_prog: &Path, _db: &Path, _sql: &str) -> Result<()> {
    Err(Error::new(ErrorKind::Tool, "DuckDB output needs the duckdb program, which a browser cannot run: write .parquet instead"))
}
