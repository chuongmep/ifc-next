//! `ifcnext validate`: syntax, duplicate ids and dangling references.

use super::Ctx;
use crate::cli::Format;
use crate::error::R;
use crate::output::Out;
use ifcnext::{Model, Value};
use rayon::prelude::*;
use serde_json::json;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

/// Dangling references in `v` (an argument of entity `id`), into `out`.
fn dangling(v: &Value, m: &Model, id: u64, out: &mut Vec<(u64, String)>) {
    match v {
        Value::Ref(r) if !m.contains(*r) => out.push((id, format!("#{id}: dangling reference #{r}"))),
        Value::List(l) => l.iter().for_each(|x| dangling(x, m, id, out)),
        Value::Typed(_, x) => dangling(x, m, id, out),
        _ => {}
    }
}

pub fn run(cx: &Ctx, file: &Path, max: usize) -> R {
    let (m, _) = cx.load(file)?;
    let mut problems: Vec<(u64, String)> = m
        .par_iter()
        .flat_map_iter(|e| {
            let mut out = vec![];
            match e.args() {
                Err(er) => out.push((e.id(), er.0)),
                Ok(a) => a.iter().for_each(|v| dangling(v, &m, e.id(), &mut out)),
            }
            out
        })
        .collect();
    problems.par_sort_by_key(|p| p.0);
    let mut all: Vec<String> = m.duplicates.iter().map(|d| format!("duplicate id #{d}")).collect();
    all.extend(problems.into_iter().map(|p| p.1));
    let n = all.len();
    let mut out = Out::new(cx.fmt);
    match cx.fmt {
        Format::Text => {
            for p in all.iter().take(max) {
                out.line(p)?;
            }
            if n > max {
                out.line(&format!("... {} more", n - max))?;
            }
            out.line(&format!("{} entities checked, {} problem(s)", m.len(), n))?;
        }
        Format::Ndjson | Format::Csv => {
            for p in all.iter().take(max) {
                out.line(&json!({"problem": p}).to_string())?;
            }
        }
        Format::Json => out.doc(&json!({"entities": m.len(), "problem_count": n, "problems": all.iter().take(max).collect::<Vec<_>>(), "valid": n == 0}))?,
    }
    out.w.flush()?;
    Ok(if n == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
}
