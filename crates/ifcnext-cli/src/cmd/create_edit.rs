//! `ifcnext create`, `ifcnext edit` and `ifcnext merge`: write IFC files.

use super::Ctx;
use crate::cli::Format;
use crate::error::{op_fail, CommandResult, Fail};
use crate::output::Out;
use serde_json::Value as Json;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The JSON spec in file `path`, or on stdin when `path` is `-`.
fn read_spec(path: &Path) -> Result<Json, Fail> {
    let text = if path.as_os_str() == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| Fail::input(format!("stdin: {e}")))?;
        s
    } else {
        std::fs::read_to_string(path).map_err(|e| Fail::input(format!("{}: {e}", path.display())))?
    };
    serde_json::from_str(&text).map_err(|e| Fail::input(format!("{}: not JSON: {e}", path.display())))
}

pub fn edit(cx: &Ctx, file: &Path, spec_path: &Path, output: Option<PathBuf>, overwrite: bool) -> CommandResult {
    let spec = read_spec(spec_path)?;
    let spec = if spec.is_array() { serde_json::json!({ "ops": spec }) } else { spec };
    if !file.is_file() {
        return Err(Fail::input(format!("{}: no such file", file.display())));
    }
    let r = ifcnext_ops::ops::edit::edit_at(file, output.as_deref(), &spec, overwrite).map_err(op_fail)?;
    if cx.fmt == Format::Text {
        let s = &r["saved"];
        println!(
            "wrote {}: {} operation(s); {} entities changed, {} added, {} deleted; {} entities, {} bytes",
            r["path"].as_str().unwrap_or_default(),
            r["results"].as_array().map(Vec::len).unwrap_or(0),
            s["changed"],
            s["added"],
            s["deleted"],
            s["entities"],
            s["bytes"]
        );
        for w in s["warnings"].as_array().into_iter().flatten() {
            eprintln!("warning: {}", w.as_str().unwrap_or_default());
        }
    } else {
        let mut o = Out::new(cx.fmt);
        o.doc(&r)?;
    }
    Ok(ExitCode::SUCCESS)
}

pub fn create(cx: &Ctx, spec_path: &Path, output: Option<PathBuf>, overwrite: bool) -> CommandResult {
    let spec = read_spec(spec_path)?;
    let out = match (output, spec.get("path").and_then(Json::as_str)) {
        (Some(o), _) => o,
        (None, Some(p)) => PathBuf::from(p),
        (None, None) if spec_path.as_os_str() != "-" => spec_path.with_extension("ifc"),
        (None, None) => return Err(Fail::input("give -o out.ifc (or \"path\" in the spec) when the spec comes from stdin")),
    };
    let overwrite = overwrite || ifcnext_ops::ops::write::overwrite_arg(&spec).map_err(op_fail)?;
    let mut spec = spec;
    if let Some(m) = spec.as_object_mut() {
        m.remove("path");
    }
    let r = ifcnext_ops::ops::write::create_at(&out, &spec, overwrite).map_err(op_fail)?;
    let s = &r["summary"];
    if cx.fmt == Format::Text {
        println!(
            "wrote {}: {} elements, {} openings, {} spaces, {} storeys, {} entities",
            out.display(),
            s["elements"],
            s["openings"],
            s["spaces"],
            s["storeys"],
            s["entities"]
        );
        for w in s["warnings"].as_array().into_iter().flatten() {
            eprintln!("warning: {}", w.as_str().unwrap_or_default());
        }
    } else {
        let mut o = Out::new(cx.fmt);
        o.doc(&r)?;
    }
    Ok(ExitCode::SUCCESS)
}

/// `ifcnext merge`; `req` is the request of the `merge` operation.
pub fn merge(cx: &Ctx, req: &Json) -> CommandResult {
    let r = ifcnext_ops::ops::merge::merge(req).map_err(op_fail)?;
    if cx.fmt != Format::Text {
        Out::new(cx.fmt).doc(&r)?;
        return Ok(ExitCode::SUCCESS);
    }
    let models = r["models"].as_array().map(Vec::as_slice).unwrap_or_default();
    println!("wrote {}: {} files, {} entities, {} bytes", r["path"].as_str().unwrap_or_default(), models.len(), r["entities"], r["bytes"]);
    for m in models {
        let mut notes = vec![format!("{} entities", m["entities"])];
        let joined: Vec<String> = m["joined"].as_array().into_iter().flatten().map(|j| format!("{} {:?}", j["type"].as_str().unwrap_or_default(), j["name"].as_str().unwrap_or_default())).collect();
        if !joined.is_empty() {
            notes.push(format!("joined with {}", joined.join(", ")));
        }
        if m["converted"] == true {
            notes.push("units converted".into());
        }
        if m["moved"] == true {
            notes.push("moved to its place on the map".into());
        }
        if m["new_guids"].as_u64().is_some_and(|n| n > 0) {
            notes.push(format!("{} new GlobalIds", m["new_guids"]));
        }
        println!("  {}: {}", m["path"].as_str().unwrap_or_default(), notes.join("; "));
    }
    for w in r["warnings"].as_array().into_iter().flatten() {
        eprintln!("warning: {}", w.as_str().unwrap_or_default());
    }
    Ok(ExitCode::SUCCESS)
}
