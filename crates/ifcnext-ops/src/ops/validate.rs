//! `validate`: rule-based data checks (see the `ifcnext-validate` crate).
//!
//! On a model: `{"rules": .., "max_failures"?, "values"?, "ids"?, "only"?,
//! "severity"?, "format"?}` runs a rule set and returns its report. `rules`
//! is a rule set (`{"name"?, "rules": [..]}`), a list of rules, or text (JSON,
//! an IDS file, a check table in CSV, or one formula per line); `rules_file`
//! reads it from a file instead (the same, or an Excel workbook of check
//! tables).
//! `"rules": "schema"` checks the model against its IFC schema instead, with
//! the same report. `"rules": "quality"` checks what is valid IFC and may be wrong all
//! the same: stated volumes against the shapes, elements far away, units and types.
//! A file that is cut off (no `END-ISO-10303-21;`) is said in `"warnings"`, and
//! next to the schema or quality checks also elements in no storey or other place.
//! `"format": "csv"` or `"text"` returns `{"text": ..}` in place of the
//! JSON report.
//!
//! `evaluate` on a model: `{"formula", "types"?, "where"?, "limit"?}`, the
//! formula's value on each element (or once, for a model formula).
//!
//! Static: `validate` takes `path` and opens the model; `validate_check`
//! takes `formula` and needs no model: `{"ok": true, "fields"}` or
//! `{"ok": false, "problem"}`; with no formula, the function names.

use super::model::open_model;
use crate::args::str_list;
use crate::{ErrorCode, OpError, OpResult};
use ifcnext::query::Filter;
use ifcnext::Model;
use ifcnext_validate::only::{unknown_ids, Source};
use ifcnext_validate::{evaluate as eval_formula, Formula, Options, RuleSet};
use ifcnext_write::names::unknown_keys;
use serde_json::{json, Value as Json};

fn bad(e: impl Into<String>) -> OpError {
    OpError::new(ErrorCode::BadRequest, e)
}

/// The checks that are built in, and need no rules.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BuiltIn {
    /// `"rules": "schema"`
    Schema,
    /// `"rules": "quality"`
    Quality,
}

impl BuiltIn {
    fn of(req: &Json) -> Option<BuiltIn> {
        match req.get("rules")?.as_str()?.trim().to_ascii_lowercase().as_str() {
            "schema" => Some(BuiltIn::Schema),
            "quality" => Some(BuiltIn::Quality),
            _ => None,
        }
    }
}

/// Whether `req` asks for checks that are built in, and has no rules to read.
pub fn is_built_in(req: &Json) -> bool {
    BuiltIn::of(req).is_some()
}

/// The rule set of `req`: `rules` (JSON or text) or `rules_file`.
pub fn rule_set(req: &Json) -> OpResult<RuleSet> {
    let parsed = match (req.get("rules").filter(|r| !r.is_null()), req.get("rules_file").and_then(Json::as_str)) {
        (Some(_), Some(_)) => return Err(bad("give \"rules\" or \"rules_file\", not both")),
        (Some(Json::String(text)), None) => RuleSet::parse(text),
        (Some(v), None) => RuleSet::from_json(v),
        (None, Some(path)) => {
            let bytes = std::fs::read(path).map_err(|e| OpError::io(format!("{path}: {e}"), &e))?;
            RuleSet::parse_bytes(&bytes).map(|mut set| {
                if set.name.is_empty() {
                    set.name = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                }
                set
            })
        }
        (None, None) => return Err(bad("missing \"rules\": a rule set, a list of rules or one formula per line")),
    };
    parsed.map_err(|e| bad(format!("bad rules: {e}")))
}

/// Run the rules of `req` on `m`.
pub fn run(m: &Model, req: &Json) -> OpResult<Json> {
    let o = Options::from_json(req).map_err(bad)?;
    let built_in = BuiltIn::of(req);
    let unknown = |source: Source| unknown_ids(o.only.as_deref().unwrap_or_default(), &[source]).map_err(bad);
    let (report, unknown) = match built_in {
        Some(BuiltIn::Schema) => {
            let unknown = unknown(Source::Schema(m))?;
            (ifcnext_validate::check_schema(m, &o).map_err(bad)?, unknown)
        }
        Some(BuiltIn::Quality) => {
            let unknown = unknown(Source::Quality)?;
            (ifcnext_validate::check_quality(m, &o), unknown)
        }
        None => {
            let set = rule_set(req)?;
            let unknown = unknown(Source::Rules(&set))?;
            (ifcnext_validate::validate(m, &set, &o), unknown)
        }
    };
    match req.get("format").and_then(Json::as_str).unwrap_or("json") {
        "json" => {
            let mut out = report.to_json();
            let mut warnings = warnings(m, built_in.is_some());
            warnings.extend(unknown);
            if !warnings.is_empty() {
                out["warnings"] = json!(warnings);
            }
            add_unknown_options(req, &mut out);
            Ok(out)
        }
        "csv" => Ok(json!({"ok": report.ok(), "text": report.to_csv()})),
        "text" => Ok(json!({"ok": report.ok(), "text": report.to_text(o.max_failures.unwrap_or(10))})),
        f => Err(bad(format!("format is \"json\", \"csv\" or \"text\", not {f:?}"))),
    }
}

/// Every key a request has besides the rules.
const KEYS: &[&str] = &["op", "path", "model", "max_bytes", "rules", "rules_file", "format", "max_failures", "values", "ids", "only", "rule_ids", "severity"];

/// Name the keys of `req` that are no option in the `warnings` of `report`: they were ignored.
fn add_unknown_options(req: &Json, report: &mut Json) {
    // (a null is an option not given: SDKs send those)
    let keys = req.as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()).map(|(k, _)| k.as_str());
    let unknown = unknown_keys("options", keys, KEYS);
    if !unknown.is_empty() {
        let before = report["warnings"].as_array().cloned().unwrap_or_default();
        report["warnings"] = before.into_iter().chain(unknown.into_iter().map(Json::from)).collect();
    }
}

/// What no rule says about the file: that it is cut off or has lines that cannot be read, and, next to the checks
/// that are built in, that elements are in no place (the schema allows it).
pub fn warnings(m: &Model, built_in: bool) -> Vec<String> {
    let unplaced = if built_in { super::model::unplaced_warning(m) } else { None };
    super::model::file_warnings(m).into_iter().chain(unplaced).collect()
}

/// The static `validate`: open `path`, run the rules.
pub fn run_file(req: &Json) -> OpResult<Json> {
    let path = super::arg_str(req, "path")?;
    let m = open_model(path, super::model::max_bytes(req)?)?;
    run(&m, req)
}

/// A formula's value on the elements of `req` (`formula`, `types`, `where`, `limit`).
pub fn evaluate(m: &Model, req: &Json) -> OpResult<Json> {
    let src = super::arg_str(req, "formula")?;
    let f = Formula::compile(src).map_err(|e| bad(e.render(src)))?;
    let types = str_list(req, "types")?.unwrap_or_default();
    let filters = str_list(req, "where")?.unwrap_or_default().iter().map(|f| Filter::parse(f).map_err(|e| bad(e.0))).collect::<OpResult<Vec<_>>>()?;
    let limit = match req.get("limit") {
        None | Some(Json::Null) => 100,
        Some(l) => l.as_u64().ok_or_else(|| bad("limit is a whole number"))? as usize,
    };
    let values: Vec<Json> = eval_formula(m, &f, &types, &filters, limit)
        .into_iter()
        .map(|e| {
            let mut o = json!({"id": e.id, "type": e.class, "name": e.name});
            match e.value {
                Ok(v) => o["value"] = v.to_json(),
                Err(msg) => o["error"] = Json::from(msg),
            }
            o
        })
        .collect();
    Ok(json!({"formula": src, "values": values}))
}

/// The static `validate_check`: compile a formula without a model.
pub fn check(req: &Json) -> OpResult<Json> {
    match req.get("formula").filter(|f| !f.is_null()) {
        None => Ok(json!({"functions": ifcnext_validate::function_names()})),
        Some(f) => {
            let src = f.as_str().ok_or_else(|| bad("formula is text"))?;
            Ok(match ifcnext_validate::check_formula(src) {
                Ok(fields) => json!({"ok": true, "fields": fields}),
                Err(p) => json!({"ok": false, "problem": p.to_json()}),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = "ISO-10303-21;HEADER;FILE_SCHEMA(('IFC4'));ENDSEC;DATA;\n\
        #1=IFCDOOR('0000000000000000000001',$,'D1',$,$,$,$,'A',2100.,900.,$,$,$);\n\
        #2=IFCDOOR('0000000000000000000002',$,'D2',$,$,$,$,$,2100.,800.,$,$,$);\n\
        ENDSEC;END-ISO-10303-21;";

    fn model() -> Model {
        Model::from_bytes(DATA.as_bytes().to_vec()).unwrap()
    }

    #[test]
    fn runs_rules_in_every_form() {
        let m = model();
        for rules in [json!(["IfcDoor: exists([Tag])"]), json!({"rules": ["IfcDoor: exists([Tag])"]}), json!("IfcDoor: exists([Tag])\n# comment")] {
            let r = run(&m, &json!({"rules": rules})).unwrap();
            assert_eq!(r["ok"], false, "{rules}");
            assert_eq!(r["rules"][0]["failures"][0]["name"], "D2");
        }
        let r = run(&m, &json!({"rules": ["IfcDoor: false"], "format": "csv", "max_failures": 1})).unwrap();
        assert_eq!(r["text"].as_str().unwrap().lines().count(), 2);
        assert!(run(&m, &json!({"rules": ["IfcDoor: true"], "format": "xml"})).is_err());
        let e = run(&m, &json!({"rules": ["IfcDoor: [Tag] =="]})).unwrap_err();
        assert!(e.message.starts_with("bad rules:"), "{}", e.message);
        assert!(run(&m, &json!({})).is_err());
        // ids that no rule has: some are said, only those are refused
        let r = run(&m, &json!({"rules": "quality", "only": ["quality.type", "quality.far1"]})).unwrap();
        assert!(r["warnings"].to_string().contains("no rule has the id"), "{r}");
        for rules in [json!("quality"), json!("schema"), json!(["IfcDoor: true"])] {
            let e = run(&m, &json!({"rules": rules, "only": ["quality.far1"]})).unwrap_err();
            assert!(e.message.ends_with("Nothing would be checked"), "{}", e.message);
        }
        assert!(run(&m, &json!({"rules": [], "rules_file": "x"})).is_err());
    }

    #[test]
    fn a_cut_off_file_is_said() {
        let cut = Model::from_bytes(DATA.split("ENDSEC;END-ISO").next().unwrap().as_bytes().to_vec()).unwrap();
        let req = json!({"rules": ["IfcDoor: exists([Name])"]});
        let r = run(&cut, &req).unwrap();
        assert!(r["ok"] == true && r["warnings"][0].as_str().unwrap().contains("may be cut off"), "{r}");
        assert!(run(&model(), &req).unwrap().get("warnings").is_none());
    }

    #[test]
    fn evaluates_and_checks() {
        let m = model();
        let r = evaluate(&m, &json!({"formula": "[OverallWidth] / 100", "types": "IfcDoor", "limit": 1})).unwrap();
        assert_eq!(r["values"], json!([{"id": 1, "type": "IFCDOOR", "name": "D1", "value": 9}]));
        let r = evaluate(&m, &json!({"formula": "[Name] + 1", "types": ["IfcDoor"], "where": "name=D2"})).unwrap();
        assert!(r["values"][0]["error"].as_str().unwrap().contains("not a number"));
        assert!(evaluate(&m, &json!({"formula": "(("})).is_err());
        assert_eq!(check(&json!({"formula": "[A] == 1 and [B.C] > 2"})).unwrap(), json!({"ok": true, "fields": ["A", "B.C"]}));
        let p = check(&json!({"formula": "lenn([A])"})).unwrap();
        assert_eq!(p["ok"], false);
        assert!(p["problem"]["message"].as_str().unwrap().contains("len"));
        assert!(check(&json!({})).unwrap()["functions"].as_array().unwrap().len() > 100);
    }
}
