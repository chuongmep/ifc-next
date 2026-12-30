//! `convert`: a model to another format (see the `ifcnext-convert` crate).
//!
//! On a model: `{"output"?, ..options}`. As a static operation:
//! `{"path", "output"?, "max_bytes"?, ..options}` opens the file first. With
//! `output` the result is written there (atomically) and the reply is the
//! report; without it `format` is needed and the converted bytes come back
//! in the binary side buffer, the report in the JSON. The options are those
//! of [`ifcnext_convert::json::OPTION_KEYS`]; `formats` lists the formats.

use crate::{ErrorCode, OpError, OpResult, Out};
use ifcnext::Model;
use ifcnext_convert::json::OPTION_KEYS;
use ifcnext_convert::{ErrorKind, Options, Report};
use ifcnext_write::names::unknown_keys;
use serde_json::{json, Value as Json};
use std::path::Path;

/// What a request has besides the options: where the model is and the result goes.
const REQUEST_KEYS: &[&str] = &["op", "path", "output", "max_bytes", "formats", "model", "dry_run"];

/// The error code of a conversion error.
pub fn op_err(e: ifcnext_convert::Error) -> OpError {
    let code = match e.kind {
        ErrorKind::Option | ErrorKind::Model => ErrorCode::BadRequest,
        ErrorKind::Exists => ErrorCode::Exists,
        ErrorKind::Io => ErrorCode::Io,
        ErrorKind::Tool => ErrorCode::Internal,
        ErrorKind::Limit => ErrorCode::TooLarge,
    };
    OpError::new(code, e.message)
}

/// The options of `req` (unknown keys, such as `op` and `path`, are left alone).
pub fn options(req: &Json) -> OpResult<Options> {
    Options::from_json(req).map_err(op_err)
}

/// Convert `m` as `req` says, `path` naming the model in the `model` table.
pub fn run(m: &Model, path: &str, req: &Json) -> OpResult<Out> {
    let mut o = options(req)?;
    if o.source.is_none() && !path.is_empty() {
        o.source = Some(super::clash::model_name(path));
    }
    let ignored = |r: &Report| -> Vec<String> { o.without_effect(r.format).iter().map(|(key, used_by)| format!("the option {key} has no effect on {}: it is for {used_by}", r.format.name())).collect() };
    match req.get("output") {
        None | Some(Json::Null) => {
            let (bytes, mut report) = ifcnext_convert::convert_bytes(m, &o).map_err(op_err)?;
            report.warnings.extend(ignored(&report));
            report.warnings.extend(model_warnings(m, req, &report)?);
            Ok(Out { json: report.to_json().to_string().into_bytes(), bin: bytes })
        }
        Some(Json::String(out)) => {
            let mut report = ifcnext_convert::convert_file(m, Path::new(out), &o).map_err(op_err)?;
            report.warnings.extend(ignored(&report));
            report.warnings.extend(model_warnings(m, req, &report)?);
            Ok(Out::json(report.to_json()))
        }
        Some(_) => Err(OpError::new(ErrorCode::BadRequest, "\"output\" must be a path")),
    }
}

/// What to know about the model the report is of: that its file is cut off
/// (see [`super::model::file_warnings`]), and the names in `types`,
/// `where` and `select` that it does not have (see [`super::model::name_hints`]).
pub fn model_warnings(m: &Model, req: &Json, report: &Report) -> OpResult<Vec<String>> {
    let q = super::model::element_query(req)?;
    let empty = report.tables.iter().any(|t| t.name == "elements" && t.rows == 0) || report.geometry.as_ref().is_some_and(|g| g.products == 0);
    let mut warnings: Vec<String> = super::model::file_warnings(m);
    if let Some(o) = req.as_object() {
        // (a null is an option not given: SDKs send those)
        let keys = o.iter().filter(|(_, v)| !v.is_null()).map(|(k, _)| k.as_str());
        warnings.extend(unknown_keys("options", keys, &[OPTION_KEYS, REQUEST_KEYS].concat()));
    }
    let excluded = super::model::element_query(&json!({"types": options(&json!({"exclude": req.get("exclude")}))?.exclude}))?;
    warnings.extend(super::model::name_hints(m, &excluded, &[], true).into_iter().map(|h| format!("exclude: {h}")));
    warnings.extend(super::model::name_hints(m, &q, q.select.as_deref().unwrap_or_default(), !empty));
    let properties = req.get("properties").and_then(Json::as_bool) != Some(false);
    if q.select.is_none() && properties && !report.tables.is_empty() {
        warnings.extend(super::model::mixed_unit_warnings(m, None));
    }
    Ok(warnings)
}

/// The static `convert`: open `path`, then [`run`]. `{"formats": true}` lists
/// the formats instead.
pub fn run_file(req: &Json) -> OpResult<Out> {
    if req.get("formats").and_then(Json::as_bool) == Some(true) {
        return Ok(Out::json(json!({"formats": ifcnext_convert::json::formats_json()})));
    }
    // option errors before a large file is opened
    options(req)?;
    let path = super::arg_str(req, "path")?;
    let m = super::model::open_model(path, super::model::max_bytes(req)?)?;
    run(&m, path, req)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WALL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");

    #[test]
    fn a_cut_off_file_is_said() {
        let whole = std::fs::read_to_string(WALL).unwrap();
        let cut = &whole[..whole.rfind("\n#").unwrap()];
        let warnings = |text: &str| {
            let m = Model::from_bytes(text.as_bytes().to_vec()).unwrap();
            let report: Json = serde_json::from_slice(&run(&m, "", &json!({"format": "csv"})).unwrap().json).unwrap();
            report["warnings"].to_string()
        };
        assert!(warnings(cut).contains("may be cut off"), "{}", warnings(cut));
        assert!(!warnings(&whole).contains("cut off"));
    }

    #[test]
    fn what_has_no_effect_is_said() {
        let warnings = |req: Json| {
            let mut req = req;
            req["path"] = json!(WALL);
            serde_json::from_slice::<Json>(&run_file(&req).unwrap().json).unwrap()["warnings"].clone()
        };
        assert_eq!(warnings(json!({"format": "csv", "center": true})), json!(["the option center has no effect on csv: it is for 3D formats"]));
        assert_eq!(warnings(json!({"format": "stl", "exclude": [""]})), json!([]));
        assert_eq!(warnings(json!({"format": "stl", "exclude": ["IfcWal"]}))[0].as_str().map(|w| w.starts_with("exclude: the model has no IfcWal")), Some(true));
    }

    #[test]
    fn bytes_files_and_errors() {
        let out = run_file(&json!({"path": WALL, "format": "csv"})).unwrap();
        let report: Json = serde_json::from_slice(&out.json).unwrap();
        assert_eq!(report["format"], "csv");
        assert!(String::from_utf8(out.bin).unwrap().starts_with("id,type,"));

        let dir = std::env::temp_dir().join(format!("ifcnext-ops-convert-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("w.sqlite");
        let _ = std::fs::remove_file(&target);
        let out = run_file(&json!({"path": WALL, "output": target.to_str().unwrap()})).unwrap();
        let report: Json = serde_json::from_slice(&out.json).unwrap();
        assert_eq!(report["files"][0], target.to_str().unwrap());
        assert!(out.bin.is_empty());
        let e = run_file(&json!({"path": WALL, "output": target.to_str().unwrap()})).unwrap_err();
        assert_eq!(e.code, ErrorCode::Exists);
        run_file(&json!({"path": WALL, "output": target.to_str().unwrap(), "overwrite": true})).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(run_file(&json!({"path": WALL})).unwrap_err().code, ErrorCode::BadRequest);
        assert_eq!(run_file(&json!({"path": WALL, "format": "obj"})).unwrap_err().code, ErrorCode::BadRequest);
        assert_eq!(run_file(&json!({"path": WALL, "format": "nope"})).unwrap_err().code, ErrorCode::BadRequest);
        assert_eq!(run_file(&json!({"format": "csv"})).unwrap_err().code, ErrorCode::BadRequest);
        let f = run_file(&json!({"formats": true})).unwrap();
        let f: Json = serde_json::from_slice(&f.json).unwrap();
        assert!(f["formats"].as_array().unwrap().iter().any(|x| x["name"] == "parquet"));
    }
}
