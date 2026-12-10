//! One module per command (or family of commands).

pub mod convert;
pub mod create_edit;
pub mod describe;
pub mod elements;
pub mod index;
pub mod info;
pub mod props;
pub mod query;
pub mod serve;
pub mod tree;
pub mod validate;

use crate::cli::Format;
use crate::error::Fail;
use ifcnext::{Model, OpenOptions};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

/// What every command gets from the global flags.
pub struct Ctx {
    pub fmt: Format,
    pub no_index: bool,
}

impl Ctx {
    /// Open `p` (with its saved index unless `--no-index`); also the seconds it took.
    pub fn load(&self, p: &Path) -> Result<(Model, f64), Fail> {
        let t = Instant::now();
        let m = Model::open_with(p, &OpenOptions { use_index: !self.no_index, ..OpenOptions::default() })?;
        Ok((m, t.elapsed().as_secs_f64()))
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
