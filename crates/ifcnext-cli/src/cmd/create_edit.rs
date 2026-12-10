//! `ifcnext create` and `ifcnext edit`: write IFC files from JSON specs.

use super::Ctx;
use crate::cli::Format;
use crate::error::{op_fail, Fail, R};
use crate::output::Out;
use serde_json::Value as Json;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Machine-readable description generated from the clap definitions.
pub fn edit(cx: &Ctx, file: &Path, spec_path: &Path, output: Option<PathBuf>, overwrite: bool) -> R {
    let text = if spec_path.as_os_str() == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| Fail::input(format!("stdin: {e}")))?;
        s
    } else {
        std::fs::read_to_string(spec_path).map_err(|e| Fail::input(format!("{}: {e}", spec_path.display())))?
    };
    let spec: Json = serde_json::from_str(&text).map_err(|e| Fail::input(format!("{}: not JSON: {e}", spec_path.display())))?;
    let spec = if spec.is_array() { serde_json::json!({ "ops": spec }) } else { spec };
    if !file.is_file() {
        return Err(Fail::input(format!("{}: no such file", file.display())));
    }
    let r = ifcnext_ops::ops::edit::edit_at(file, output.as_deref(), &spec, overwrite).map_err(|e| Fail::input(e.message))?;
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

pub fn create(cx: &Ctx, spec_path: &Path, output: Option<PathBuf>, overwrite: bool) -> R {
    let text = if spec_path.as_os_str() == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| Fail::input(format!("stdin: {e}")))?;
        s
    } else {
        std::fs::read_to_string(spec_path).map_err(|e| Fail::input(format!("{}: {e}", spec_path.display())))?
    };
    let spec: Json = serde_json::from_str(&text).map_err(|e| Fail::input(format!("{}: not JSON: {e}", spec_path.display())))?;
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
    let r = ifcnext_ops::ops::write::create_at(&out, &spec, overwrite).map_err(|e| Fail::input(e.message))?;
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
