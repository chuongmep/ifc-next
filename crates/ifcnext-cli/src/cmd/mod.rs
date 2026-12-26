//! One module per command (or family of commands).

pub mod clash;
pub mod convert;
pub mod create_edit;
pub mod describe;
pub mod doctor;
pub mod doctor_cache;
pub mod elements;
pub mod fields;
pub mod index;
pub mod keys;
pub mod info;
pub mod props;
pub mod query;
pub mod serve;
pub mod tree;
pub mod upgrade;
pub mod validate;

use crate::cli::{Format, Shown};
use crate::error::Fail;
use ifcnext::{Model, OpenOptions};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

/// What every command gets from the global flags.
pub struct Ctx {
    pub fmt: Format,
    /// `--format`, when it was given.
    pub shown: Option<Shown>,
    pub no_index: bool,
}

impl Ctx {
    /// Open `p` (with its saved index, or saving it, unless `--no-index`); also the seconds it took.
    /// `-` reads the model from standard input, and a gzip file (`.ifc.gz`)
    /// or a zip archive (`.ifczip`) is unpacked: both into memory, so `curl ... | ifcnext info -` needs no file.
    /// So are `https://`, `s3://` and `az://` locations (see `remote`).
    pub fn load(&self, p: &Path) -> Result<(Model, f64), Fail> {
        let t = Instant::now();
        let read = |r: &mut dyn std::io::Read, what: &Path| ifcnext_ops::ops::model::read_model(r).map_err(|e| ifcnext::Error(format!("{}: {}", what.display(), e.message)));
        let m = if let Some(loc) = p.to_str().and_then(crate::remote::Location::parse) {
            let body = crate::remote::Remote::from_env().and_then(|r| r.open(&loc)).map_err(crate::error::op_fail)?;
            ifcnext_ops::ops::model::read_model(body).map_err(|e| crate::error::op_fail(ifcnext_ops::OpError { message: format!("{loc}: {}", e.message), ..e }))?
        } else if p.as_os_str() == "-" {
            read(&mut std::io::stdin().lock(), Path::new("<stdin>"))?
        } else if ifcnext_ops::ops::model::is_packed_file(p) {
            read(&mut std::io::BufReader::new(std::fs::File::open(p)?), p)?
        } else {
            if self.no_index { Model::open_with(p, &OpenOptions::default())? } else { Model::open(p)? }
        };
        Ok((m, t.elapsed().as_secs_f64()))
    }
}

/// Refuse an `output` that is the `input` itself: creating it would destroy
/// the model that is being read.
pub fn not_the_input(input: &Path, output: &Path) -> Result<(), Fail> {
    if same_file(input, output) {
        return Err(Fail::input(format!("{} is the input: write the output to another file", output.display())));
    }
    Ok(())
}

/// Whether two paths name one existing file (after links and `..`; on Unix
/// also two hard links to it).
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    if let (Ok(x), Ok(y)) = (std::fs::metadata(a), std::fs::metadata(b)) {
        use std::os::unix::fs::MetadataExt;
        return (x.dev(), x.ino()) == (y.dev(), y.ino());
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Exit code 1 when nothing was found.
pub fn found(n: usize) -> ExitCode {
    if n > 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
