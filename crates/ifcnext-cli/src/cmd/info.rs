//! `ifcnext info`: header, schema, units and entity statistics.

use super::Ctx;
use crate::error::CommandResult;
use crate::output::Out;
use ifcnext::geom::Kernel;
use ifcnext_ops::ops::model as model_ops;
use serde_json::{json, Value as Json};
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

pub fn run(cx: &Ctx, file: &Path, top: usize) -> CommandResult {
    let (m, secs) = cx.load(file)?;
    let h = &m.header;
    let (lu, au) = Kernel::units(&m);
    let counts = m.type_counts();
    let n = if top == 0 { counts.len() } else { top.min(counts.len()) };
    let saved = !cx.no_index && ifcnext::cache::saved_index(file).is_some();
    let mut out = Out::new(cx.fmt);
    if out.machine() {
        // the `info` operation of the ABI / HTTP / MCP, plus what only the CLI knows
        let mut v = model_ops::info(&m, &json!({"top": top}));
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
        out.doc(&v)?;
    } else {
        let w = &mut out;
        let s = format!(
            "file          {}\nsize          {:.2} MB\nschema        {}\ndescription   {}\nname          {}\ntimestamp     {}\nauthor        {}\norganization  {}\napplication   {} / {}\nlength unit   {} m\nangle unit    {} rad\nentities      {}\nindex         {} ({:.1} MB)\nopen time     {:.3} s ({:.0} MB/s)\ntypes         {}",
            file.display(), m.file_size() as f64 / 1e6, h.schemas.join(", "), h.description.join("; "), h.name, h.time_stamp,
            h.author.join(", "), h.organization.join(", "), h.originating_system, h.preprocessor_version, lu, au, m.len(),
            if saved { "saved" } else { "in memory" }, m.index_bytes() as f64 / 1e6, secs, m.file_size() as f64 / 1e6 / secs.max(1e-9), counts.len()
        );
        w.line(&s)?;
        for (t, c) in &counts[..n] {
            w.line(&format!("  {c:>10}  {t}"))?;
        }
        if !m.duplicates.is_empty() {
            w.line(&format!("duplicates    {}", m.duplicates.len()))?;
        }
        for warning in ifcnext::units::unit_warnings(&m) {
            eprintln!("warning: {warning}");
        }
    }
    out.w.flush()?;
    Ok(ExitCode::SUCCESS)
}
