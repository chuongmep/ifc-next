//! `clash`: clash detection (see the `ifcnext-clash` crate).
//!
//! On a model: `{"tests": [..], "name"?}` checks the model on its own. As a
//! static operation: `{"models": [{"path", "name"?}, ..], "tests": [..], "coordinates"?}`
//! opens the files and checks them together, each test's `a` and `b`
//! choosing models by name. A test is
//! `{"name"?, "kind": "hard"|"clearance"|"duplicate", "tolerance"? (m),
//!   "a"?: {"models"?, "types"?, "where"?}, "b"?: {..},
//!   "ignore"?: {"same"?: [fields], "related"?: bool, "same_model"?: bool}, "limit"?}`.
//! `coordinates`: `"map"` (default) compares models by their places on the map when
//! all have one, `"model"` by their own coordinates.

use crate::{ErrorCode, OpError, OpResult};
use ifcnext::Model;
use ifcnext_clash::Coordinates;
use serde_json::Value as Json;

fn bad(e: String) -> OpError {
    OpError::new(ErrorCode::BadRequest, e)
}

/// The tests of `req`.
pub fn tests(req: &Json) -> OpResult<Vec<ifcnext_clash::Test>> {
    let t = req.get("tests").ok_or_else(|| bad("missing \"tests\": a list of clash tests".into()))?;
    ifcnext_clash::tests_from_json(t).map_err(bad)
}

/// Run the tests of `req` over `models`; the report as JSON.
pub fn run(models: &[(&str, &Model)], req: &Json) -> OpResult<Json> {
    let tests = tests(req)?;
    Ok(ifcnext_clash::run_in(models, &tests, coordinates(req, Coordinates::Map)?).to_json())
}

/// The `coordinates` of `req`: how models with a place on the map are compared.
pub fn coordinates(req: &Json, default: Coordinates) -> OpResult<Coordinates> {
    match req.get("coordinates") {
        None | Some(Json::Null) => Ok(default),
        Some(Json::String(s)) => Coordinates::parse(Some(s)).map_err(bad),
        Some(x) => Err(bad(format!("coordinates is \"map\" or \"model\", got {x}"))),
    }
}

/// A model's name from its path: the file name without `.ifc` / `.ifc.gz`.
pub fn model_name(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let lower = file.to_ascii_lowercase();
    for ext in [".ifc.gz", ".ifczip", ".ifc"] {
        if lower.ends_with(ext) {
            return file[..file.len() - ext.len()].to_string();
        }
    }
    if file.is_empty() {
        "model".into()
    } else {
        file.to_string()
    }
}

/// The `models` of a static `clash` request as (path, name) pairs: each is a
/// path or `{"path", "name"?}`, named after its file unless named; two models
/// with the same name (case aside) are refused.
pub fn model_list(req: &Json) -> OpResult<Vec<(String, String)>> {
    let list = req.get("models").and_then(Json::as_array).filter(|a| !a.is_empty()).ok_or_else(|| bad("missing \"models\": a list of {\"path\", \"name\"?}".into()))?;
    let mut out: Vec<(String, String)> = vec![];
    for (i, m) in list.iter().enumerate() {
        let (path, name) = match m {
            Json::String(p) => (p.as_str(), None),
            m => (m.get("path").and_then(Json::as_str).ok_or_else(|| bad(format!("models[{i}]: missing \"path\"")))?, m.get("name").and_then(Json::as_str)),
        };
        let name = name.map(str::to_string).unwrap_or_else(|| model_name(path));
        if out.iter().any(|(_, n)| n.eq_ignore_ascii_case(&name)) {
            return Err(bad(format!("two models are named {name:?}: give each a \"name\"")));
        }
        out.push((path.to_string(), name));
    }
    Ok(out)
}

/// The static `clash`: open `models` (paths) and check them together.
pub fn run_files(req: &Json) -> OpResult<Json> {
    let list = model_list(req)?;
    let tests = tests(req)?;
    let coordinates = coordinates(req, Coordinates::Map)?;
    let max_bytes = super::model::max_bytes(req)?;
    let mut opened: Vec<(String, Model)> = vec![];
    for (path, name) in list {
        opened.push((name, super::model::open_model(&path, max_bytes)?));
    }
    let models: Vec<(&str, &Model)> = opened.iter().map(|(n, m)| (n.as_str(), m)).collect();
    Ok(ifcnext_clash::run_in(&models, &tests, coordinates).to_json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_and_errors() {
        assert_eq!(model_name("a/b/Arch.IFC"), "Arch");
        assert_eq!(model_name(r"c:\x\mep.ifc.gz"), "mep");
        assert_eq!(run_files(&json!({"tests": []})).unwrap_err().code, ErrorCode::BadRequest);
        assert_eq!(run_files(&json!({"models": ["x.ifc"]})).unwrap_err().code, ErrorCode::BadRequest);
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");
        let e = run_files(&json!({"models": [p, p], "tests": [{"kind": "hard"}]})).unwrap_err();
        assert!(e.message.contains("two models"), "{}", e.message);
        let r = run_files(&json!({"models": [{"path": p, "name": "a"}, {"path": p, "name": "b"}], "tests": [{"kind": "duplicate", "ignore": {"same_model": true}}]})).unwrap();
        // the same file twice: each element is its own duplicate in the other model
        assert!(r["tests"][0]["count"].as_u64().unwrap() >= 2, "{r}");
        assert_eq!(r["models"], json!(["a", "b"]));
    }
}
