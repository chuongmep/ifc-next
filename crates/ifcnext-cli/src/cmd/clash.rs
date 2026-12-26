//! `ifcnext clash`: clash detection in one model or between several.

use super::{found, Ctx};
use crate::cli::{ClashArgs, Format};
use crate::error::{CommandResult, Fail};
use crate::output::Out;
use ifcnext::common::csv_cell;
use ifcnext::Model;
use ifcnext_clash::{run_in, tests_from_json, Coordinates, Report};
use serde_json::{json, Value as Json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub fn run(cx: &Ctx, a: ClashArgs) -> CommandResult {
    let spec = spec_of(&a)?;
    let tests = tests_from_json(&spec).map_err(|e| Fail::input(a.rules.as_ref().map_or(e.clone(), |p| format!("{}: {e}", p.display()))))?;
    let mut models: Vec<(String, Model)> = vec![];
    for f in &a.files {
        // NAME=FILE, unless the whole argument is a file that exists
        let (name, path) = match f.split_once('=') {
            Some((n, p)) if !n.is_empty() && !Path::new(f).exists() => (n.to_string(), PathBuf::from(p)),
            _ => (ifcnext_ops::ops::clash::model_name(f), PathBuf::from(f)),
        };
        if models.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            return Err(Fail::input(format!("two models are named {name:?}: name them with NAME=FILE")));
        }
        let (m, _) = cx.load(&path)?;
        models.push((name, m));
    }
    let refs: Vec<(&str, &Model)> = models.iter().map(|(n, m)| (n.as_str(), m)).collect();
    let mut report = run_in(&refs, &tests, Coordinates::parse(a.coordinates.as_deref()).map_err(Fail::input)?);
    ifcnext_ops::ops::clash::add_hints(&mut report, &refs, &json!({"tests": spec.get("tests").unwrap_or(&spec)}));
    let total: usize = report.tests.iter().map(|t| t.clashes.len() + t.dropped).sum();
    let mut out = Out::new(cx.fmt);
    if !out.machine() || cx.fmt == Format::Csv {
        report.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    }
    match cx.fmt {
        Format::Json | Format::Ndjson => out.doc(&report.to_json())?,
        Format::Csv => csv(&mut out, &report)?,
        Format::Text => text(&mut out, &report)?,
    }
    out.w.flush()?;
    // without this, a test that was not run would look like a test without clashes
    match refused_tests(&report.errors) {
        Some(message) => Err(Fail::input(message)),
        None => Ok(found(total)),
    }
}

/// The messages of the tests that were not run: the errors that name no element (id 0).
fn refused_tests(errors: &[(usize, u64, String)]) -> Option<String> {
    let messages: Vec<&str> = errors.iter().filter(|(_, id, _)| *id == 0).map(|(_, _, message)| message.as_str()).collect();
    (!messages.is_empty()).then(|| messages.join("\n"))
}

/// The tests as JSON: those of `--rules`, or the one of the other options.
fn spec_of(a: &ClashArgs) -> Result<Json, Fail> {
    if let Some(p) = &a.rules {
        let mut s = String::new();
        if p.as_os_str() == "-" {
            std::io::stdin().read_to_string(&mut s)?;
        } else {
            s = std::fs::read_to_string(p).map_err(|e| Fail::io(format!("{}: {e}", p.display()), &e))?;
        }
        return serde_json::from_str(&s).map_err(|e| Fail::input(format!("{}: not JSON: {e}", p.display())));
    }
    let side = |types: &[String], filters: &[String]| json!({"types": types, "where": filters});
    let mut t = json!({
        "kind": a.kind.as_deref().unwrap_or("hard"),
        "a": side(&a.a, &a.a_where),
        "ignore": {"same": a.ignore_same, "same_model": a.cross},
    });
    if !a.b.is_empty() || !a.b_where.is_empty() {
        t["b"] = side(&a.b, &a.b_where);
    }
    if let Some(x) = a.tolerance {
        // JSON has no NaN or infinity: they would become the default
        if !x.is_finite() {
            return Err(Fail::input(format!("tolerance must be a number of metres >= 0, got {x}")));
        }
        t["tolerance"] = json!(x);
    }
    if let Some(x) = a.limit {
        t["limit"] = json!(x);
    }
    Ok(json!([t]))
}

fn label(r: &Report, i: usize) -> String {
    let it = &r.items[i];
    let model = if r.models.len() > 1 { format!("{}:", r.models[it.model]) } else { String::new() };
    format!("{model}#{} {} {:?}", it.id, it.ty, it.name)
}

fn text(out: &mut Out, r: &Report) -> std::io::Result<()> {
    out.line(&format!("{} elements, {} triangles, meshed in {:.0} ms", r.items.len(), r.triangles, r.mesh_ms))?;
    for t in &r.tests {
        let n = t.clashes.len() + t.dropped;
        out.line(&format!("\n{} ({}, tolerance {} m): {n} clash{} ({} pairs checked, {:.0} ms)", t.test.name, t.test.kind.name(), t.test.tolerance, if n == 1 { "" } else { "es" }, t.checked, t.ms))?;
        for c in &t.clashes {
            let p = c.point;
            out.line(&format!("  {:>8.3} m  {}  x  {}  at ({:.2}, {:.2}, {:.2})", c.distance, label(r, c.a), label(r, c.b), p.x, p.y, p.z))?;
        }
        if t.dropped > 0 {
            out.line(&format!("  ... {} more (raise the test's limit)", t.dropped))?;
        }
    }
    for (m, id, e) in r.errors.iter().filter(|(_, id, _)| *id != 0) {
        out.line(&format!("warning: {}#{id}: no geometry: {e}", r.models[*m]))?;
    }
    Ok(())
}

fn csv(out: &mut Out, r: &Report) -> std::io::Result<()> {
    out.line("test,kind,distance,a_model,a_id,a_guid,a_type,a_name,b_model,b_id,b_guid,b_type,b_name,x,y,z")?;
    for t in &r.tests {
        for c in &t.clashes {
            let item = |i: usize| {
                let it = &r.items[i];
                format!("{},{},{},{},{}", csv_cell(&r.models[it.model]), it.id, csv_cell(&it.guid), it.ty, csv_cell(&it.name))
            };
            out.line(&format!("{},{},{:.6},{},{},{:.3},{:.3},{:.3}", csv_cell(&t.test.name), t.test.kind.name(), c.distance, item(c.a), item(c.b), c.point.x, c.point.y, c.point.z))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::refused_tests;

    #[test]
    fn a_test_that_was_not_run_is_an_error() {
        let no_geometry = (0, 12, "no shape".to_string());
        assert_eq!(refused_tests(&[]), None);
        assert_eq!(refused_tests(std::slice::from_ref(&no_geometry)), None);
        let refused = (0, 0, "test \"all\" was not run".to_string());
        assert_eq!(refused_tests(&[no_geometry, refused]).as_deref(), Some("test \"all\" was not run"));
    }
}
