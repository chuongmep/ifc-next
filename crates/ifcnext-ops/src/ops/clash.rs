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
use ifcnext::query::Query;
use ifcnext::Model;
use ifcnext_clash::{Coordinates, Report};
use ifcnext_write::names::unknown_keys;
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
    let mut report = ifcnext_clash::run_in(models, &tests, coordinates(req, Coordinates::Map)?);
    add_hints(&mut report, models, req);
    Ok(report.to_json())
}

/// Add to the warnings of `report` what in the tests of `req` changes nothing or selects
/// nothing by mistake: keys that are not known, and models, classes and fields that none
/// of the `models` has. Without this such a test ends with 0 clashes like a good building.
pub fn add_hints(report: &mut Report, models: &[(&str, &Model)], req: &Json) {
    let mut hints = req.get("tests").map(unknown_test_keys).unwrap_or_default();
    for r in &report.tests {
        let (t, found) = (&r.test, !r.clashes.is_empty());
        for (side, s) in [("a", Some(&t.a)), ("b", t.b.as_ref())].into_iter().filter_map(|(n, s)| Some((n, s?))) {
            let place = format!("test {:?}, {side}", t.name);
            for name in s.models.iter().filter(|n| !models.iter().any(|(m, _)| m.eq_ignore_ascii_case(n))) {
                let names: Vec<&str> = models.iter().map(|m| m.0).collect();
                hints.push(format!("{place}: there is no model {name:?} (models: {})", names.join(", ")));
            }
            let chosen: Vec<&Model> = models.iter().filter(|(m, _)| s.models.is_empty() || s.models.iter().any(|n| n.eq_ignore_ascii_case(m))).map(|m| m.1).collect();
            let names = [
                s.types.iter().map(|t| Query { types: vec![t.clone()], ..Query::default() }).collect::<Vec<_>>(),
                s.filters.iter().map(|f| Query { filters: vec![f.clone()], ..Query::default() }).collect(),
            ];
            hints.extend(names.iter().flatten().filter_map(|q| in_no_model(&chosen, q, &[], found)).map(|h| format!("{place}: {h}")));
        }
        for field in &t.ignore.same {
            let all: Vec<&Model> = models.iter().map(|m| m.1).collect();
            hints.extend(in_no_model(&all, &Query::default(), std::slice::from_ref(field), true).map(|h| format!("test {:?}, ignore.same: {h}", t.name)));
        }
    }
    for h in hints {
        if !report.warnings.contains(&h) {
            report.warnings.push(h);
        }
    }
}

/// A warning for each key of the tests in `v` that [`ifcnext_clash::tests_from_json`] does not read: a
/// test with `type` in place of `kind` runs as a hard one.
fn unknown_test_keys(v: &Json) -> Vec<String> {
    let mut out = vec![];
    let mut check = |place: &str, v: Option<&Json>, known: &[&str]| {
        if let Some(Json::Object(o)) = v {
            out.extend(unknown_keys(place, o.keys().map(String::as_str), known));
        }
    };
    let list = v.get("tests").unwrap_or(v);
    let tests = list.as_array().map_or(std::slice::from_ref(list), Vec::as_slice);
    for (i, t) in tests.iter().enumerate() {
        let place = format!("test {}", i + 1);
        check(&place, Some(t), &["name", "kind", "tolerance", "a", "b", "ignore", "limit"]);
        for side in ["a", "b"] {
            check(&format!("{place}, {side}"), t.get(side), &["models", "types", "where"]);
        }
        check(&format!("{place}, ignore"), t.get("ignore"), &["same", "related", "same_model"]);
    }
    out
}

/// The hint on the one name in `q` or `fields`, when every model has one: a class that
/// one of them has is no mistake. The first that knows what was meant, else the first.
fn in_no_model(models: &[&Model], q: &Query, fields: &[String], found: bool) -> Option<String> {
    let mut hints = Vec::new();
    for m in models {
        hints.push(super::model::name_hints(m, q, fields, found).into_iter().next()?);
    }
    let best = hints.iter().position(|h| h.contains("Did you mean")).unwrap_or(0);
    (!hints.is_empty()).then(|| hints.swap_remove(best))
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
    let mut report = ifcnext_clash::run_in(&models, &tests, coordinates);
    add_hints(&mut report, &models, req);
    Ok(report.to_json())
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
