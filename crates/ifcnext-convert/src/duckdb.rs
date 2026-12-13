//! DuckDB databases. DuckDB's file format is not documented (and changes
//! between versions), so the tables are written as Parquet files next to the
//! output and the `duckdb` program loads them:
//! `CREATE TABLE elements AS SELECT * FROM read_parquet('...')`, one per table.
//! The program is [`crate::Options::duckdb`], else `IFCNEXT_DUCKDB`, else
//! `duckdb` on the `PATH`. With the `duckdb-embedded` feature, DuckDB is built
//! into the library (the `duckdb` crate, which compiles DuckDB's C++ sources)
//! and runs the same statements when no program is named.

use crate::data::{feed, TableSink};
use crate::output::{Output, Sink};
use crate::parquet::ParquetSink;
use crate::table::Dataset;
use crate::{Error, ErrorKind, Options, Report, Result, Table};
use std::path::{Path, PathBuf};

/// The environment variable naming the `duckdb` program.
pub(crate) const ENV: &str = "IFCNEXT_DUCKDB";

/// The program named by the options or the environment.
fn program(o: &Options) -> Option<PathBuf> {
    o.duckdb.clone().or_else(|| std::env::var_os(ENV).filter(|v| !v.is_empty()).map(PathBuf::from))
}

/// A path as an SQL string literal.
fn sql_path(p: &Path) -> String {
    format!("'{}'", p.to_string_lossy().replace('\\', "/").replace('\'', "''"))
}

pub(crate) fn write(ds: &Dataset, tables: &[Table], o: &Options, out: &mut Output, report: &mut Report) -> Result<()> {
    let main = out.main().to_path_buf();
    let mut sql = String::new();
    for &t in tables {
        let scratch = out.scratch(&format!("{}.parquet", t.name()));
        let f = std::fs::File::create(&scratch).map_err(|e| crate::output::io_err(&scratch, e))?;
        let mut sink = Sink::File(std::io::BufWriter::with_capacity(1 << 20, f));
        {
            let mut w: Box<dyn TableSink + '_> = Box::new(ParquetSink::new(&mut sink));
            feed(ds, &[t], w.as_mut(), report)?;
            w.close()?;
        }
        if let Sink::File(mut f) = sink {
            std::io::Write::flush(&mut f).map_err(|e| crate::output::io_err(&scratch, e))?;
        }
        sql.push_str(&format!("CREATE TABLE \"{}\" AS SELECT * FROM read_parquet({});\n", t.name(), sql_path(&scratch)));
    }
    let db = out.external(&main)?;
    match program(o) {
        Some(prog) => run(&prog, &db, &sql),
        None => run_default(&db, &sql),
    }
}

/// No program named: DuckDB built in, else `duckdb` on the PATH.
#[cfg(feature = "duckdb-embedded")]
fn run_default(db: &Path, sql: &str) -> Result<()> {
    let fail = |e: duckdb::Error| {
        let _ = std::fs::remove_file(db);
        Error::new(ErrorKind::Tool, format!("DuckDB (built in): {e}"))
    };
    let conn = duckdb::Connection::open(db).map_err(fail)?;
    conn.execute_batch(sql).map_err(fail)?;
    conn.execute_batch("CHECKPOINT;").map_err(fail)?;
    conn.close().map_err(|(_, e)| fail(e))?;
    remove_wal(db);
    Ok(())
}

#[cfg(not(feature = "duckdb-embedded"))]
fn run_default(db: &Path, sql: &str) -> Result<()> {
    run(Path::new("duckdb"), db, sql)
}

/// A clean close checkpoints the database; a write-ahead log left behind is not ours to keep.
/// (A browser has neither the program nor DuckDB built in, so no database to tidy.)
#[cfg(any(not(target_arch = "wasm32"), feature = "duckdb-embedded"))]
fn remove_wal(db: &Path) {
    let _ = std::fs::remove_file(db.with_file_name(format!("{}.wal", db.file_name().unwrap_or_default().to_string_lossy())));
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
    remove_wal(db);
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn run(_prog: &Path, _db: &Path, _sql: &str) -> Result<()> {
    Err(Error::new(ErrorKind::Tool, "DuckDB output needs the duckdb program, which a browser cannot run: write .parquet instead"))
}
