//! The JSON form of [`Options`] and [`Report`]: the request and the reply of
//! the `convert` operation in every front end (C ABI, HTTP, MCP, browser).

use crate::{Activities, Error, Format, Options, Report, Result, Table, FORMATS};
use serde_json::{json, Map, Value as Json};

/// Every option key [`Options::from_json`] reads.
pub const OPTION_KEYS: &[&str] = &[
    "format", "overwrite", "types", "where", "tables", "wide", "select", "properties", "source", "exclude", "openings", "segments", "y_up", "center", "split_mb", "embed", "instances", "for_excel", "activities", "duckdb",
];

fn wrong_type(key: &str, what: &str) -> Error {
    Error::option(format!("{key:?} must be {what}"))
}

/// A list of strings: an array, or one string split on commas (`where`: one
/// string is one filter, since filters may hold commas).
fn list(req: &Map<String, Json>, key: &str) -> Result<Option<Vec<String>>> {
    match req.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(s)) if key == "where" => Ok(Some(vec![s.clone()])),
        Some(Json::String(s)) => Ok(Some(s.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect())),
        Some(Json::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(|| wrong_type(key, "a list of strings"))).filter(|s| !matches!(s, Ok(s) if s.is_empty())).collect::<Result<Vec<_>>>().map(Some),
        Some(_) => Err(wrong_type(key, "a list of strings (or one comma-separated string)")),
    }
}

fn boolean(req: &Map<String, Json>, key: &str) -> Result<Option<bool>> {
    match req.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(wrong_type(key, "true or false")),
    }
}

fn string(req: &Map<String, Json>, key: &str) -> Result<Option<String>> {
    match req.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(wrong_type(key, "a string")),
    }
}

impl Options {
    /// Options from a JSON object. Keys: `format` (name or extension),
    /// `overwrite`, `types`, `where`, `tables`, `wide`, `select`, `properties`,
    /// `source`, `exclude`, `openings`, `segments`, `y_up`, `center`,
    /// `split_mb` (GLB part size in MB), `embed`, `instances` (GLB / glTF:
    /// shared geometry written once, see [`Options::instances`]), `for_excel` (CSV / TSV, see
    /// [`Options::for_excel`]), `activities` (`tasks` or
    /// `elements`), `duckdb` (the program). Other keys are left alone (the
    /// request's `op`, `path`, `output`, ...); a known key with a wrong type
    /// is an error.
    pub fn from_json(req: &Json) -> Result<Options> {
        let empty = Map::new();
        let r = match req {
            Json::Object(r) => r,
            Json::Null => &empty,
            _ => return Err(Error::option("the options must be a JSON object")),
        };
        // other keys are left alone, but a near miss (`yUp`, `splitMb`, `Format`) is a mistake
        let norm = |k: &str| k.chars().filter(|c| *c != '_' && *c != '-').collect::<String>().to_ascii_lowercase();
        for k in r.keys() {
            if let Some(known) = OPTION_KEYS.iter().find(|o| **o != k && norm(o) == norm(k)) {
                return Err(Error::option(format!("unknown option {k:?}: did you mean {known:?}?")));
            }
        }
        let mut o = Options::default();
        if let Some(f) = string(r, "format")? {
            o.format = Some(Format::parse(&f)?);
        }
        o.overwrite = boolean(r, "overwrite")?.unwrap_or(false);
        o.types = list(r, "types")?.unwrap_or_default();
        o.filters = list(r, "where")?.unwrap_or_default();
        if let Some(t) = list(r, "tables")? {
            o.tables = Some(t.iter().map(|s| Table::parse(s)).collect::<Result<_>>()?);
        }
        o.wide = boolean(r, "wide")?;
        o.select = list(r, "select")?;
        o.properties = boolean(r, "properties")?.unwrap_or(true);
        o.source = string(r, "source")?;
        o.exclude = list(r, "exclude")?;
        o.openings = boolean(r, "openings")?.unwrap_or(true);
        if let Some(v) = r.get("segments").filter(|v| !v.is_null()) {
            o.segments = v.as_u64().filter(|n| (3..=1024).contains(n)).ok_or_else(|| wrong_type("segments", "an integer from 3 to 1024"))? as usize;
        }
        o.y_up = boolean(r, "y_up")?;
        o.center = boolean(r, "center")?.unwrap_or(false);
        if let Some(v) = r.get("split_mb").filter(|v| !v.is_null()) {
            let mb = v.as_u64().filter(|n| *n > 0 && *n <= 4095).ok_or_else(|| wrong_type("split_mb", "an integer from 1 to 4095"))?;
            o.split_bytes = Some((mb as usize) << 20);
        }
        o.embed = boolean(r, "embed")?.unwrap_or(false);
        if let Some(v) = r.get("instances").filter(|v| !v.is_null()) {
            o.instances = v.as_u64().ok_or_else(|| wrong_type("instances", "an integer (0: a copy per product)"))? as usize;
        }
        o.for_excel = boolean(r, "for_excel")?.unwrap_or(false);
        if let Some(a) = string(r, "activities")? {
            o.activities = match a.to_ascii_lowercase().as_str() {
                "tasks" => Activities::Tasks,
                "elements" => Activities::Elements,
                _ => return Err(wrong_type("activities", "\"tasks\" or \"elements\"")),
            };
        }
        o.duckdb = string(r, "duckdb")?.map(Into::into);
        Ok(o)
    }
}

impl Report {
    /// The report as JSON: `format`, `files`, `bytes`, `tables`
    /// (`[{name, rows, columns}]`), `geometry` (`{products, triangles, failed,
    /// errors: [{id, error}], warnings}`, geometry formats only), `warnings`, `seconds`.
    pub fn to_json(&self) -> Json {
        let mut v = json!({
            "format": self.format.name(),
            "files": self.files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "bytes": self.bytes,
            "tables": self.tables.iter().map(|t| json!({"name": t.name, "rows": t.rows, "columns": t.columns})).collect::<Vec<_>>(),
            "warnings": self.warnings,
            "seconds": self.seconds,
        });
        if let Some(g) = &self.geometry {
            v["geometry"] = json!({
                "products": g.products,
                "triangles": g.triangles,
                "failed": g.failed.len(),
                "errors": g.failed.iter().map(|(id, e)| json!({"id": id, "error": e})).collect::<Vec<_>>(),
                "warnings": g.warnings,
            });
        }
        v
    }
}

/// Every format as JSON: `[{name, extensions, kind, multi_table, bytes, description}]`.
pub fn formats_json() -> Json {
    Json::Array(
        FORMATS
            .iter()
            .map(|i| {
                json!({
                    "name": i.name,
                    "extensions": i.extensions,
                    "kind": match i.kind { crate::Kind::Data => "data", crate::Kind::Schedule => "schedule", crate::Kind::Geometry => "geometry" },
                    "multi_table": i.multi_table,
                    "bytes": i.bytes,
                    "description": i.description,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_from_json() {
        let o = Options::from_json(&json!({"op": "convert", "format": ".DB", "types": "IfcWall, IfcSlab", "where": "name~a,b", "tables": ["elements", "model"], "wide": true, "segments": 12, "split_mb": 100, "instances": 2, "activities": "Elements"})).unwrap();
        assert_eq!(o.format, Some(Format::Sqlite));
        assert_eq!(o.types, ["IfcWall", "IfcSlab"]);
        assert_eq!(o.filters, ["name~a,b"]);
        assert_eq!(o.tables, Some(vec![Table::Elements, Table::Model]));
        assert_eq!(o.wide, Some(true));
        assert_eq!(o.segments, 12);
        assert_eq!(o.instances, 2);
        assert_eq!(o.split_bytes, Some(100 << 20));
        assert_eq!(o.activities, Activities::Elements);
        assert!(o.properties && o.openings && !o.overwrite);
        for bad in [json!({"format": "dwg"}), json!({"types": 5}), json!({"segments": 2}), json!({"tables": ["rooms"]}), json!({"activities": "x"}), json!({"wide": "yes"}), json!({"split_mb": 0}), json!({"instances": -1}), json!({"instances": "2"}), json!(["csv"]), json!("csv"), json!({"yUp": true}), json!({"splitMb": 5}), json!({"Format": "csv"})] {
            assert!(Options::from_json(&bad).is_err(), "{bad}");
        }
        assert!(Options::from_json(&Json::Null).is_ok());
        assert!(Options::from_json(&json!({"op": "convert", "path": "a.ifc", "output": "a.csv", "model": "m"})).is_ok());
        assert_eq!(formats_json().as_array().unwrap().len(), FORMATS.len());
    }
}
