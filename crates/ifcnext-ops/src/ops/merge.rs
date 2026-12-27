//! `merge`: several IFC files in one. See [`ifcnext_edit::merge`].

use super::clash::coordinates;
use super::edit::op_err;
use super::arg_str;
use crate::{ErrorCode, OpError, OpResult};
use ifcnext_clash::Coordinates;
use ifcnext_edit::{MergeOptions, Merged};
use ifcnext_write::names::unknown_keys;
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};

const KEYS: &[&str] = &["op", "models", "output", "join", "coordinates", "overwrite"];

/// `{"models": [path or {"path"}, ..], "output", "join"?: true, "coordinates"?: "map" | "model",
/// "overwrite"?: false}`: the first file with the objects of the others, saved as `output`.
/// Returns `{"path","bytes","entities","models":[{"path","entities","joined":[{"type","name"}],
/// "new_guids","converted","moved"}],"warnings"}`.
pub fn merge(req: &Json) -> OpResult<Json> {
    let flag = |key: &str, default: bool| match req.get(key) {
        None | Some(Json::Null) => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| OpError::new(ErrorCode::BadRequest, format!("{key} must be true or false, got {v}"))),
    };
    let options = MergeOptions { join: flag("join", true)?, map: coordinates(req, Coordinates::Map)? == Coordinates::Map, overwrite: flag("overwrite", false)? };
    let bad = || OpError::new(ErrorCode::BadRequest, "models must be a list of paths, or of {\"path\"}");
    let models = req.get("models").and_then(Json::as_array).ok_or_else(bad)?;
    let models = models.iter().map(|m| m.as_str().or_else(|| m.get("path")?.as_str()).map(PathBuf::from).ok_or_else(bad)).collect::<OpResult<Vec<_>>>()?;
    let mut out = merged_json(&ifcnext_edit::merge(&models, Some(Path::new(arg_str(req, "output")?)), &options).map_err(op_err)?);
    if let (Some(o), Some(list)) = (req.as_object(), out["warnings"].as_array_mut()) {
        list.extend(unknown_keys("merge", o.keys().map(String::as_str), KEYS).into_iter().map(Json::from));
    }
    Ok(out)
}

fn merged_json(r: &Merged) -> Json {
    let models: Vec<Json> = r
        .models
        .iter()
        .map(|m| {
            let joined: Vec<Json> = m.joined.iter().map(|(ty, name)| json!({"type": ty, "name": name})).collect();
            json!({"path": m.path.to_string_lossy(), "entities": m.entities, "joined": joined, "new_guids": m.new_guids, "converted": m.converted, "moved": m.moved})
        })
        .collect();
    json!({"path": r.path.to_string_lossy(), "bytes": r.bytes, "entities": r.entities, "models": models, "warnings": r.warnings})
}
