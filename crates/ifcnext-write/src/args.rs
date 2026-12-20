//! Reading the arguments of JSON requests (feature `json`): the writer
//! operations ([`crate::json`]), the building operations ([`crate::shapes`])
//! and the editor operations of `ifcnext-edit` all read their arguments with
//! these helpers, so a missing or malformed argument is reported the same way
//! everywhere.

use crate::{Error, Result};
use serde_json::Value as Json;

/// String argument `k` (`None` when absent or not a string).
pub fn str<'a>(v: &'a Json, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Json::as_str)
}

/// String argument `k`, owned.
pub fn string(v: &Json, k: &str) -> Option<String> {
    str(v, k).map(str::to_string)
}

/// Number argument `k`: `None` when absent or `null`, an error (`"k" must be
/// a number`) when it is anything else but a finite number.
pub fn num(v: &Json, k: &str) -> Result<Option<f64>> {
    match v.get(k) {
        None | Some(Json::Null) => Ok(None),
        Some(x) => match x.as_f64() {
            Some(f) if f.is_finite() => Ok(Some(f)),
            _ => Err(Error::refused(format!("{k:?} must be a number"))),
        },
    }
}

/// List argument `k`: empty when absent or `null`, an error when it is
/// anything else but an array.
pub fn list<'a>(v: &'a Json, k: &str) -> Result<&'a [Json]> {
    match v.get(k) {
        None | Some(Json::Null) => Ok(&[]),
        Some(Json::Array(a)) => Ok(a),
        Some(_) => Err(Error::refused(format!("{k:?} must be an array"))),
    }
}

/// Required number argument `k` of operation `op` (`op needs "k"`).
pub fn need(v: &Json, k: &str, op: &str) -> Result<f64> {
    num(v, k)?.ok_or_else(|| Error::refused(format!("{op} needs {k:?}")))
}

/// Required positive number argument `k` of operation `op`.
pub fn positive(v: &Json, k: &str, op: &str) -> Result<f64> {
    let x = need(v, k, op)?;
    if x > 0.0 {
        Ok(x)
    } else {
        Err(Error::refused(format!("{op}: {k:?} must be positive")))
    }
}

/// `v` as an array of exactly `N` finite numbers; `what` names it in errors
/// (`what must be an array of N numbers`, `what must contain numbers`).
pub fn point<const N: usize>(v: &Json, what: &str) -> Result<[f64; N]> {
    numbers(v, || format!("{what} must be an array of {N} numbers"), || format!("{what} must contain numbers"))
}

/// As [`point`], with the caller's error messages: `shape` when `v` is not
/// an array of `N` items, `content` when an item is not a finite number.
pub fn numbers<const N: usize>(v: &Json, shape: impl FnOnce() -> String, content: impl Fn() -> String) -> Result<[f64; N]> {
    let a = v.as_array().filter(|a| a.len() == N).ok_or_else(|| Error::refused(shape()))?;
    let mut o = [0.0; N];
    for (i, x) in a.iter().enumerate() {
        o[i] = x.as_f64().filter(|f| f.is_finite()).ok_or_else(|| Error::refused(content()))?;
    }
    Ok(o)
}

/// Required argument `k` (any value, `null` included); `missing` is the
/// error when it is absent.
pub fn req<'a>(v: &'a Json, k: &str, missing: &str) -> Result<&'a Json> {
    v.get(k).ok_or_else(|| Error::refused(missing.to_string()))
}

/// Required string argument `k`; `missing` is the error when it is absent
/// or not a string.
pub fn req_str<'a>(v: &'a Json, k: &str, missing: &str) -> Result<&'a str> {
    str(v, k).ok_or_else(|| Error::refused(missing.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn arguments() {
        let v = json!({"s": "x", "n": 2, "z": 0, "p": [1, 2], "bad": [1, "x"], "nul": null});
        assert_eq!(str(&v, "s"), Some("x"));
        assert_eq!(str(&v, "n"), None);
        assert_eq!(string(&v, "s").as_deref(), Some("x"));
        assert_eq!(num(&v, "n").unwrap(), Some(2.0));
        assert_eq!(num(&v, "nul").unwrap(), None);
        assert_eq!(num(&v, "s").unwrap_err().message, "\"s\" must be a number");
        assert_eq!(need(&v, "m", "wall").unwrap_err().message, "wall needs \"m\"");
        assert_eq!(positive(&v, "z", "wall").unwrap_err().message, "wall: \"z\" must be positive");
        assert_eq!(point::<2>(&v["p"], "at").unwrap(), [1.0, 2.0]);
        assert_eq!(point::<3>(&v["p"], "at").unwrap_err().message, "at must be an array of 3 numbers");
        assert_eq!(point::<2>(&v["bad"], "at").unwrap_err().message, "at must contain numbers");
        assert!(req(&v, "nul", "needs nul").unwrap().is_null());
        assert_eq!(req_str(&v, "n", "needs a string").unwrap_err().message, "needs a string");
    }
}
