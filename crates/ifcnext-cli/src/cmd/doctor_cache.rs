//! `ifcnext doctor --cache`, `--clean`, `--clean-all`: what the cache holds
//! and may hold, and cleaning it by hand (it cleans itself too, whenever
//! something is added and now and then when it is used: see `ifcnext::cache`).

use super::Ctx;
use crate::cli::{CacheArgs, Format};
use crate::error::{CommandResult, Fail};
use ifcnext::cache::{Cache, Clean, Cleaned, Entry, Kind, State};
use serde_json::{json, Value as Json};
use std::io::Write;
use std::process::ExitCode;

/// Entries listed as text, the largest first (JSON has them all).
const LISTED: usize = 30;

pub fn run(cx: &Ctx, a: &CacheArgs, as_json: bool) -> CommandResult {
    let how = match (a.clean, a.clean_all) {
        (_, true) => Some(Clean::All),
        (true, false) => Some(Clean::Smart),
        (false, false) if a.dry_run => return Err(Fail::input("--dry-run goes with --clean or --clean-all")),
        (false, false) => None,
    };
    let Some(cache) = Cache::user() else { return Err(Fail::input("this system has no place for a cache")) };
    let cleaned = how.map(|how| cache.clean(how, a.dry_run));
    let entries = cache.entries();
    let mut report = json!({"cache": totals(&cache, &entries)});
    if let Some(c) = &cleaned {
        report["cleaned"] = json!({
            "dry_run": a.dry_run, "removed": c.removed.len(), "freed_bytes": c.freed(),
            "busy": c.busy.len(), "files": c.removed.iter().map(entry_json).collect::<Vec<_>>(),
        });
    }
    if a.cache {
        report["entries"] = entries.iter().rev().map(entry_json).collect();
    }
    // (print! would panic when the reader has gone: `... | head`)
    let mut out = std::io::stdout().lock();
    if as_json || cx.fmt != Format::Text {
        writeln!(out, "{}", serde_json::to_string_pretty(&report).unwrap_or_default())?;
    } else {
        write!(out, "{}", text(&report["cache"], cleaned.as_ref(), a, &entries))?;
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

/// The cache in the report of `ifcnext doctor`.
pub fn summary() -> Option<Json> {
    let cache = Cache::user()?;
    let mut c = totals(&cache, &cache.entries());
    // the report goes into bug reports: without the name of the user
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok().filter(|h| !h.is_empty());
    if let (Some(home), Some(path)) = (home, c["path"].as_str()) {
        c["path"] = json!(path.replacen(&home, "~", 1));
    }
    Some(c)
}

fn totals(cache: &Cache, entries: &[Entry]) -> Json {
    let sum = |keep: &dyn Fn(&&Entry) -> bool| {
        let (n, bytes) = entries.iter().filter(keep).fold((0u64, 0u64), |(n, b), e| (n + 1, b + e.size));
        json!({"files": n, "bytes": bytes})
    };
    let used = entries.iter().map(|e| e.size).sum();
    let disk = cache.disk();
    json!({
        "path": ifcnext_ops::log::redact(&cache.dir().display().to_string()),
        "bytes": used,
        "limit_bytes": cache.budget(used),
        "indexes": sum(&|e| e.kind == Kind::Index),
        "tables": sum(&|e| e.kind == Kind::Table),
        "models": sum(&|e| e.kind == Kind::Model),
        "unusable": sum(&|e| e.state != State::Good),
        "disk": disk.map(|d| json!({"free_bytes": d.free, "total_bytes": d.total})),
        "saves_indexes": Cache::for_indexes().is_some(),
    })
}

fn entry_json(e: &Entry) -> Json {
    json!({
        "kind": kind_of(e), "path": e.path.display().to_string(), "bytes": e.size, "state": e.state.as_str(), "unused_days": days(e),
        "file": e.source.as_ref().map(|p| p.display().to_string()),
    })
}

fn kind_of(e: &Entry) -> &'static str {
    match e.kind {
        Kind::Index => "index",
        Kind::Table => "table",
        Kind::Model => "model",
        Kind::Leftover => "leftover",
    }
}

/// Whole days since it was used.
fn days(e: &Entry) -> u64 {
    e.used.elapsed().map_or(0, |d| d.as_secs() / 86_400)
}

fn size(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..=999 => format!("{bytes} B"),
        1_000..=999_999 => format!("{:.0} KB", b / 1e3),
        1_000_000..=999_999_999 => format!("{:.1} MB", b / 1e6),
        _ => format!("{:.1} GB", b / 1e9),
    }
}

/// The cache in one line: `12.3 MB of at most 7.5 GB (4 indexes, 3 tables, 0 models) in ...`.
pub fn line(c: &Json) -> String {
    let n = |v: &Json| v.as_u64().unwrap_or(0);
    let mut s = format!(
        "{} of at most {} ({} indexes, {} tables, {} models) in {}",
        size(n(&c["bytes"])), size(n(&c["limit_bytes"])), c["indexes"]["files"], c["tables"]["files"], c["models"]["files"], c["path"].as_str().unwrap_or("")
    );
    if n(&c["unusable"]["files"]) > 0 || n(&c["bytes"]) > n(&c["limit_bytes"]) {
        s += "; `ifcnext doctor --clean` frees some";
    }
    s
}

fn text(c: &Json, cleaned: Option<&Cleaned>, a: &CacheArgs, entries: &[Entry]) -> String {
    let n = |v: &Json| v.as_u64().unwrap_or(0);
    let mut o = String::new();
    if let Some(done) = cleaned {
        let word = if a.dry_run { "would remove" } else { "removed" };
        o += &format!("{word} {} files, {}\n", done.removed.len(), size(done.freed()));
        for (state, what) in [
            (State::SourceGone, "their file is gone"), (State::SourceChanged, "their file changed"), (State::OldVersion, "from another version"),
            (State::Damaged, "damaged"), (State::Leftover, "left behind by a program that was stopped"), (State::Good, "usable, but over the limit, unused for long, or all were asked for"),
        ] {
            let k = done.removed.iter().filter(|e| e.state == state).count();
            if k > 0 {
                o += &format!("  {k:>6}  {what}\n");
            }
        }
        if !done.busy.is_empty() {
            o += &format!("  {:>6}  in use by another program, kept: try again later\n", done.busy.len());
        }
        o.push('\n');
    }
    o += &format!("folder       {}\n", c["path"].as_str().unwrap_or(""));
    o += &format!("used         {}: {} indexes ({}), {} tables ({}), {} models ({})\n", size(n(&c["bytes"])), c["indexes"]["files"], size(n(&c["indexes"]["bytes"])), c["tables"]["files"], size(n(&c["tables"]["bytes"])), c["models"]["files"], size(n(&c["models"]["bytes"])));
    o += &format!("limit        {}, by the free space of the disk{}\n", size(n(&c["limit_bytes"])), if std::env::var_os("IFCNEXT_CACHE_MAX_MB").is_some() { " and IFCNEXT_CACHE_MAX_MB" } else { "" });
    if let Some(d) = c["disk"].as_object() {
        o += &format!("disk         {} free of {}\n", size(n(&d["free_bytes"])), size(n(&d["total_bytes"])));
    }
    let unusable = &c["unusable"];
    o += &format!("unusable     {} files ({}){}\n", unusable["files"], size(n(&unusable["bytes"])), if n(&unusable["files"]) > 0 { ": `ifcnext doctor --clean` removes them" } else { "" });
    if c["saves_indexes"] == false {
        o += "indexes      off (IFCNEXT_INDEX)\n";
    }
    if a.cache && !entries.is_empty() {
        o += "\n      size  unused  what   state         file\n";
        let mut largest: Vec<&Entry> = entries.iter().collect();
        largest.sort_by_key(|e| std::cmp::Reverse(e.size));
        for e in largest.iter().take(LISTED) {
            let shown = e.source.as_ref().unwrap_or(&e.path);
            o += &format!("{:>10}  {:>4} d  {:<5}  {:<12}  {}\n", size(e.size), days(e), kind_of(e), e.state.as_str(), shown.display());
        }
        if largest.len() > LISTED {
            o += &format!("            and {} smaller ones (--json lists them all)\n", largest.len() - LISTED);
        }
    }
    o
}
