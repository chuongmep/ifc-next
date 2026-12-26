//! `ifcnext index`: build and save the index, in the cache or where `-o` says;
//! in the cache also the table that queries answer from.

use super::Ctx;
use crate::error::{CommandResult, Fail};
use crate::output::Out;
use ifcnext::cache::Cache;
use ifcnext::{Model, OpenOptions};
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

pub fn run(cx: &Ctx, file: &Path, output: Option<PathBuf>) -> CommandResult {
    if let Some(p) = &output {
        super::not_the_input(file, p)?;
    }
    let t = Instant::now();
    let path = match (&output, Cache::for_indexes()) {
        (Some(o), _) => o.clone(),
        (None, Some(cache)) => cache.entry_path(file),
        (None, None) => return Err(Fail::input("saved indexes are turned off (IFCNEXT_INDEX): use -o PATH")),
    };
    let is_cached = output.is_none();
    // one that is there would hide that no new one could be written
    let _ = std::fs::remove_file(&path);
    let m = Model::open_with(file, &OpenOptions { use_index: false, write_index: true, index_path: output })?;
    // (with -o it is for a place of its own, not for the cache)
    let table = is_cached && ifcnext::cache::make_table(file, false);
    let secs = t.elapsed().as_secs_f64();
    let Ok(meta) = std::fs::metadata(&path) else {
        return Err(Fail::from(std::io::Error::other(format!("the index was not saved to {}: the folder cannot be written, or the disk is nearly full (see `ifcnext doctor --cache`)", path.display()))));
    };
    let bytes = meta.len();
    let mut out = Out::new(cx.fmt);
    if out.machine() {
        out.doc(&json!({"index": path.display().to_string(), "index_bytes": bytes, "table": table, "entities": m.len(), "file_bytes": m.file_size(), "seconds": secs}))?;
    } else {
        out.line(&format!("indexed {} entities in {:.2} s -> {} ({:.1} MB)", m.len(), secs, path.display(), bytes as f64 / 1e6))?;
    }
    out.w.flush()?;
    Ok(ExitCode::SUCCESS)
}
