//! `ifcnext doctor [FILE]`: the report to attach to a bug report (the
//! `diagnostics` operation), plus, for FILE, what happened when it was opened
//! with debug log records captured.

use super::Ctx;
use crate::cli::Format;
use crate::error::CommandResult;
use ifcnext::geom::{Kernel, Settings};
use ifcnext_ops::log::{self as logger, redact};
use log::LevelFilter;
use rayon::prelude::*;
use serde_json::{json, Value as Json};
use std::path::Path;
use std::process::ExitCode;

/// Products whose failure is listed (the count covers them all).
const FAILURES_LISTED: usize = 20;

pub fn run(cx: &Ctx, file: Option<&Path>, geometry: bool, as_json: bool) -> CommandResult {
    // the state before FILE is opened; what opening it logs is in report.file.records
    let mut report = ifcnext_ops::ops::diag::diagnostics(&json!({})).map_err(crate::error::op_fail)?;
    let checked = file.map(|p| check(cx, p, geometry));
    let ok = match &checked {
        None => true,
        Some(f) => f["ok"] == true && f["geometry"]["failed"].as_u64().unwrap_or(0) == 0,
    };
    if let Some(f) = checked {
        report["file"] = f;
    }
    if let Some(cache) = super::doctor_cache::summary() {
        report["cache"] = cache;
    }
    if as_json || cx.fmt != Format::Text {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else {
        print!("{}", text(&report));
    }
    Ok(if ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// Open `p` with debug records captured: the outcome, and those records.
fn check(cx: &Ctx, p: &Path, geometry: bool) -> Json {
    let shown = redact(&p.display().to_string()).into_owned();
    let prev = logger::set_capture(LevelFilter::Debug);
    let seq = logger::last_seq();
    let loaded = logger::traced("open", || cx.load(p).map_err(op_error));
    let mut v = match &loaded {
        Ok((m, secs)) => json!({
            "path": shown, "ok": true, "schema": m.schema(), "entities": m.len(), "bytes": m.file_size(),
            "duplicate_ids": m.duplicate_ids().len(), "seconds": secs,
        }),
        Err(e) => json!({"path": shown, "ok": false, "error": {"code": e.code.as_str(), "message": redact(&e.message)}}),
    };
    // per-product records would crowd out the rest: warnings and errors only
    logger::set_capture(prev);
    if let (Ok((m, _)), true) = (&loaded, geometry) {
        v["geometry"] = check_geometry(m);
    }
    v["records"] = Json::Array(logger::since(seq).iter().map(logger::Entry::to_json).collect());
    v
}

/// A command failure as an operation error, for the log.
fn op_error(f: crate::error::Fail) -> ifcnext_ops::OpError {
    use crate::error::FailCode;
    use ifcnext_ops::ErrorCode;
    let code = match f.code {
        FailCode::Io => ErrorCode::Io,
        FailCode::Ifc => ErrorCode::Ifc,
        FailCode::BadInput => ErrorCode::BadRequest,
        FailCode::Internal => ErrorCode::Internal,
    };
    ifcnext_ops::OpError::new(code, f.message)
}

/// A product's tessellation: whether it has geometry and its warnings, or why it failed.
type Outcome = Result<(bool, usize), String>;

/// Tessellate every product: how many have geometry, none, or failed.
fn check_geometry(m: &ifcnext::Model) -> Json {
    let t = std::time::Instant::now();
    let k = Kernel::new(m, Settings::default());
    let ids = k.products();
    let results: Vec<(u64, Outcome)> = ids
        .par_iter()
        .map(|&id| {
            let r = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| k.shape(id))) {
                Ok(Ok(s)) => Ok((s.is_some(), s.map_or(0, |s| s.warnings.len()))),
                Ok(Err(e)) => Err(e.0),
                Err(p) => {
                    let msg = ifcnext_ops::panic_message(p.as_ref());
                    logger::record(log::Level::Error, "ifcnext::geom", format_args!("#{id}: panic while meshing: {msg}"));
                    Err(format!("panic: {msg}"))
                }
            };
            (id, r)
        })
        .collect();
    let with = results.iter().filter(|r| matches!(r.1, Ok((true, _)))).count();
    let warnings: usize = results.iter().filter_map(|r| r.1.as_ref().ok().map(|x| x.1)).sum();
    let failed: Vec<Json> = results
        .iter()
        .filter_map(|(id, r)| r.as_ref().err().map(|e| json!({"id": id, "type": m.type_of(*id), "error": redact(e)})))
        .collect();
    json!({
        "products": ids.len(),
        "with_geometry": with,
        "without_geometry": ids.len() - with - failed.len(),
        "failed": failed.len(),
        "warnings": warnings,
        "failures": failed.into_iter().take(FAILURES_LISTED).collect::<Vec<_>>(),
        "seconds": t.elapsed().as_secs_f64(),
    })
}

/// A record as one line of text.
fn line(r: &Json) -> String {
    let op = r["op"].as_str().map(|o| format!(" [{o}]")).unwrap_or_default();
    format!("{} {:<5} {}{op} {}", r["time"].as_str().unwrap_or("-"), r["level"].as_str().unwrap_or("").to_uppercase(), r["target"].as_str().unwrap_or(""), r["message"].as_str().unwrap_or(""))
}

fn text(d: &Json) -> String {
    let s = |v: &Json| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
    let mut o = String::from("ifcnext doctor: attach this report to your bug report (`ifcnext doctor --json` for JSON)\n\n");
    o += &format!("ifcnext      {} (ABI {}, {} build)\n", s(&d["version"]), d["abi"], s(&d["build"]));
    let t = &d["target"];
    o += &format!("platform     {} {} ({}, {}-bit)\n", s(&t["os"]), s(&t["arch"]), s(&t["family"]), t["pointer_width"]);
    o += &format!("threads      {}\n", d["threads"]);
    if let Some(c) = d.get("cache") {
        o += &format!("cache        {}\n", super::doctor_cache::line(c));
    }
    let l = &d["log"];
    o += &format!("log          level {}, stderr {}, file {}\n", s(&l["level"]), if l["stderr"] == true { "on" } else { "off" }, l["file"].as_str().unwrap_or("none"));
    let env: Vec<String> = d["env"].as_array().into_iter().flatten().map(s).collect();
    o += &format!("environment  {}\n", if env.is_empty() { "no IFCNEXT_*, AWS_* or AZURE_* variables".to_string() } else { format!("{} (names only)", env.join(", ")) });
    if let Some(f) = d.get("file") {
        o += &format!("\nfile         {}\n", s(&f["path"]));
        if f["ok"] == true {
            o += &format!("result       opened: {}, {} entities, {} bytes, {} duplicate ids, {:.3} s\n", s(&f["schema"]), f["entities"], f["bytes"], f["duplicate_ids"], f["seconds"].as_f64().unwrap_or(0.0));
        } else {
            o += &format!("result       FAILED ({}): {}\n", s(&f["error"]["code"]), s(&f["error"]["message"]));
        }
        if let Some(g) = f.get("geometry") {
            o += &format!(
                "geometry     {} products: {} with geometry, {} without, {} failed, {} warnings, {:.3} s\n",
                g["products"], g["with_geometry"], g["without_geometry"], g["failed"], g["warnings"], g["seconds"].as_f64().unwrap_or(0.0)
            );
            for x in g["failures"].as_array().into_iter().flatten() {
                o += &format!("  #{} {}: {}\n", x["id"], s(&x["type"]), s(&x["error"]));
            }
        }
        let recs = f["records"].as_array().cloned().unwrap_or_default();
        o += &format!("log of this check ({} records):\n", recs.len());
        for r in &recs {
            o += &format!("  {}\n", line(r));
        }
    }
    let recent = d["recent"].as_array().cloned().unwrap_or_default();
    o += &format!("\nrecent log ({} records, warnings and errors unless a level asks for more):\n", recent.len());
    for r in &recent {
        o += &format!("  {}\n", line(r));
    }
    o += &format!("last error   {}\n", if d["last_error"].is_null() { "none".to_string() } else { line(&d["last_error"]) });
    o
}
