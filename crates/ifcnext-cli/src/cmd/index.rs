//! `ifcnext index`: build and save the index (`<file>.ifcx`).

use super::Ctx;
use crate::error::CommandResult;
use crate::output::Out;
use ifcnext::{Model, OpenOptions};
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

pub fn run(cx: &Ctx, file: &Path, output: Option<PathBuf>) -> CommandResult {
    let t = Instant::now();
    let path = output.unwrap_or_else(|| ifcnext::index_path_for(file));
    let m = Model::open_with(file, &OpenOptions { use_index: false, write_index: true, index_path: Some(path.clone()) })?;
    let secs = t.elapsed().as_secs_f64();
    let bytes = std::fs::metadata(&path)?.len();
    let mut out = Out::new(cx.fmt);
    if out.machine() {
        out.doc(&json!({"index": path.display().to_string(), "index_bytes": bytes, "entities": m.len(), "file_bytes": m.file_size(), "seconds": secs}))?;
    } else {
        out.line(&format!("indexed {} entities in {:.2} s -> {} ({:.1} MB)", m.len(), secs, path.display(), bytes as f64 / 1e6))?;
    }
    out.w.flush()?;
    Ok(ExitCode::SUCCESS)
}
