//! Request arguments shared by every front end (C ABI, HTTP, MCP, browser).
//!
//! A list argument (`types`, `select`, `by`, `sum`, `where`) is a JSON array
//! of strings or one string: a string is split on commas, except `where`,
//! whose filters may contain commas (one string is one filter). The HTTP query
//! string uses the same rules ([`LIST_ARGS`], [`split_list`]).

use crate::{ErrorCode, OpError, OpResult};
use serde_json::Value as Json;

/// Arguments that are lists; in a query string they take comma-separated
/// values and may repeat. `ids` holds integers.
pub const LIST_ARGS: &[&str] = &["types", "select", "by", "sum", "ids"];

/// The filter list: repeatable, never split on commas.
pub const FILTER_ARG: &str = "where";

/// The items of list argument `key` given as one string.
pub fn split_list(key: &str, s: &str) -> Vec<String> {
    if key == FILTER_ARG {
        return vec![s.to_string()];
    }
    s.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

/// List of strings `key`: None when absent or null; an array of strings or
/// a string (see the module docs). Anything else is a `bad_request`.
pub fn str_list(req: &Json, key: &str) -> OpResult<Option<Vec<String>>> {
    let bad = || OpError::new(ErrorCode::BadRequest, format!("{key:?} must be a list of strings (or one comma-separated string)"));
    match req.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(s)) => Ok(Some(split_list(key, s))),
        Some(Json::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(bad)).collect::<OpResult<Vec<_>>>().map(Some),
        Some(_) => Err(bad()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lists_are_arrays_or_strings() {
        let r = json!({"types": "IfcWall, IfcSlab,", "where": "name~a,b", "select": ["id", "name"], "by": null, "sum": 5, "x": ["a", 1]});
        assert_eq!(str_list(&r, "types").unwrap().unwrap(), ["IfcWall", "IfcSlab"]);
        assert_eq!(str_list(&r, "where").unwrap().unwrap(), ["name~a,b"]);
        assert_eq!(str_list(&r, "select").unwrap().unwrap(), ["id", "name"]);
        assert_eq!(str_list(&r, "by").unwrap(), None);
        assert_eq!(str_list(&r, "missing").unwrap(), None);
        assert_eq!(str_list(&r, "sum").unwrap_err().code, ErrorCode::BadRequest);
        assert_eq!(str_list(&r, "x").unwrap_err().code, ErrorCode::BadRequest);
    }
}
