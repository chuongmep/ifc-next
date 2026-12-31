//! `ifcnext info`: header, schema, units and entity statistics.

use super::Ctx;
use crate::cli::Format;
use crate::error::{op_fail, CommandResult};
use crate::output::{Out, RecordSink};
use ifcnext::geom::Kernel;
use ifcnext::georef::MapPosition;
use ifcnext_ops::ops::model as model_ops;
use serde_json::{json, Value as Json};
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

pub fn run(cx: &Ctx, file: &Path, top: usize, points: &[String]) -> CommandResult {
    let (m, secs) = cx.load(file)?;
    let h = &m.header;
    let (lu, au) = Kernel::units(&m);
    let counts = m.type_counts();
    let n = if top == 0 { counts.len() } else { top.min(counts.len()) };
    let saved = !cx.no_index && ifcnext::cache::saved_index(file).is_some();
    // the `info` operation of the ABI / HTTP / MCP
    let mut v = model_ops::info(&m, &json!({"top": top, "points": (!points.is_empty()).then(|| points.join(";"))})).map_err(op_fail)?;
    let mut out = Out::new(cx.fmt);
    if out.machine() {
        // plus what only the CLI knows
        let extra = json!({
            "file": file.display().to_string(),
            "schemas": h.schemas,
            "header": {
                "description": h.description, "name": h.name, "time_stamp": h.time_stamp,
                "author": h.author, "organization": h.organization,
                "preprocessor": h.preprocessor_version, "application": h.originating_system,
                "authorization": h.authorization,
            },
            "units": {"length_m": lu, "angle_rad": au},
            "index": {"saved": saved, "bytes": m.index_bytes()},
            "open_seconds": secs,
        });
        if let (Some(o), Json::Object(e)) = (v.as_object_mut(), extra) {
            o.extend(e);
        }
        if out.fmt == Format::Csv {
            let mut sink = RecordSink::new(&mut out, vec!["key".into(), "value".into()])?;
            let mut rows = Vec::new();
            flatten("", &v, &mut rows);
            for (key, value) in rows {
                sink.push("", || vec![key, value])?;
            }
            sink.finish()?;
        } else {
            out.doc(&v)?;
        }
    } else {
        let w = &mut out;
        let place = MapPosition::of(&m).map(|p| {
            let crs = p.crs.as_deref().unwrap_or("a coordinate system without a name");
            let at = match (p.origin(), p.rotation()) {
                (Some(o), Some(r)) => format!("east {:.3} m, north {:.3} m, height {:.3} m, turned by {r:.4}°", o.x, o.y, o.z),
                _ => "latitude and longitude".into(),
            };
            let mut lines = format!("map position  {at} in {crs} ({} #{})\n", p.source, p.id);
            for (point, on_map) in points.iter().zip(v["map_position"]["points"].as_array().into_iter().flatten()) {
                let n = |i: usize| on_map[i].as_f64().unwrap_or(f64::NAN);
                lines.push_str(&format!("  {point}  east {:.3} m, north {:.3} m, height {:.3} m\n", n(0), n(1), n(2)));
            }
            lines
        });
        let s = format!(
            "file          {}\nsize          {:.2} MB\nschema        {}\ndescription   {}\nname          {}\ntimestamp     {}\nauthor        {}\norganization  {}\napplication   {} / {}\nlength unit   {} m\nangle unit    {} rad\n{}entities      {}\nindex         {} ({:.1} MB)\nopen time     {:.3} s ({:.0} MB/s)\ntypes         {}",
            file.display(), m.file_size() as f64 / 1e6, h.schemas.join(", "), h.description.join("; "), h.name, h.time_stamp,
            h.author.join(", "), h.organization.join(", "), h.originating_system, h.preprocessor_version, lu, au, place.unwrap_or_default(), m.len(),
            if saved { "saved" } else { "in memory" }, m.index_bytes() as f64 / 1e6, secs, m.file_size() as f64 / 1e6 / secs.max(1e-9), counts.len()
        );
        w.line(&s)?;
        for (t, c) in &counts[..n] {
            w.line(&format!("  {c:>10}  {t}"))?;
        }
        if !m.duplicates.is_empty() {
            w.line(&format!("duplicates    {}", m.duplicates.len()))?;
        }
    }
    // JSON has them in the document
    if matches!(out.fmt, Format::Text | Format::Csv) {
        for warning in v["warnings"].as_array().into_iter().flatten().filter_map(Json::as_str) {
            eprintln!("warning: {warning}");
        }
    }
    out.w.flush()?;
    Ok(ExitCode::SUCCESS)
}

/// The values of `v` as rows for CSV, each with the path to it as the key (`units.length_m`); a list is one value.
fn flatten(path: &str, v: &Json, rows: &mut Vec<(String, String)>) {
    let text = |v: &Json| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    match v {
        Json::Object(o) => {
            for (k, v) in o {
                flatten(&if path.is_empty() { k.clone() } else { format!("{path}.{k}") }, v, rows);
            }
        }
        // the warnings go to standard error
        _ if path == "warnings" => {}
        Json::Array(a) => rows.push((path.to_string(), a.iter().map(text).collect::<Vec<_>>().join("; "))),
        _ => rows.push((path.to_string(), text(v))),
    }
}
