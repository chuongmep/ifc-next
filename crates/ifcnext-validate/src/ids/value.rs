//! IDS values (`simpleValue`, `xs:restriction`) and how a model value
//! matches one, as the IDS 1.0 documentation and test cases define it:
//!
//! * text is compared exactly (case and length);
//! * a number in the IDS must be written as a number (`42`, `4.2`, `1e3`,
//!   not `4,2`); an integer attribute needs an integer (`42`, not `42.0`);
//!   reals are equal within 1e-6 relative plus 1e-6 absolute, while bounds
//!   (`minInclusive`, ...) compare exactly;
//! * booleans are `true` / `false` (or `1` / `0`), lower case;
//! * patterns apply to text and to `true` / `false`, bounds to numbers and, with the base
//!   `xs:date`, `xs:dateTime`, `xs:time` or `xs:duration`, to text that is
//!   one, lengths to text.

use super::temporal::Temporal;
use regex::Regex;
use serde_json::{json, Value as J};
use std::cmp::Ordering;

/// An IDS value.
#[derive(Debug, Clone)]
pub enum Val {
    Simple(String),
    Restriction(Restriction),
}

/// An `xs:restriction`.
#[derive(Debug, Clone, Default)]
pub struct Restriction {
    pub base: String,
    pub enumeration: Vec<String>,
    pub patterns: Vec<String>,
    /// Compiled, anchored patterns.
    pub regexes: Vec<Regex>,
    /// `(">=", "0")` ...
    pub bounds: Vec<(&'static str, String)>,
    /// `("==", "3")` ...
    pub lengths: Vec<(&'static str, String)>,
}

impl Restriction {
    /// What its bounds are, when they are not numbers.
    pub fn temporal(&self) -> Option<Temporal> {
        Temporal::of(&self.base)
    }
}

/// A value of the model, to match against an IDS value.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelValue {
    Text(String),
    Int(i64),
    Real(f64),
    Bool(bool),
}

/// Whether `s` is a number as XSD writes one: `42`, `-4.2`, `1.`, `.5`, `1e3`.
pub fn is_number(s: &str) -> bool {
    let s = s.trim();
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    let (mant, exp) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    };
    let (int, frac) = match mant.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (mant, None),
    };
    let digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
    let mant_ok = digits(int) && frac.is_none_or(digits) && !(int.is_empty() && frac.is_none_or(str::is_empty));
    let exp_ok = exp.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && digits(e)
    });
    mant_ok && exp_ok
}

/// Whether `s` is a whole number: `42`, not `42.0`.
pub fn is_integer(s: &str) -> bool {
    let s = s.trim();
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// IDS equality of reals: within 1e-6 relative plus 1e-6 absolute, the
/// bounds widened by a few ULPs so that a value written on the bound passes.
pub fn real_eq(x: f64, v: f64) -> bool {
    let tol = v.abs() * 1e-6 + 1e-6;
    let (lo, hi) = (v - tol, v + tol);
    let ulps = |a: f64| a.abs() * 8.0 * f64::EPSILON;
    x >= lo - ulps(lo) && x <= hi + ulps(hi)
}

/// Whether model value `x` equals the IDS text `s`.
fn simple_eq(s: &str, x: &ModelValue) -> bool {
    match x {
        ModelValue::Text(t) => t == s,
        ModelValue::Bool(b) => match s {
            "true" | "1" => *b,
            "false" | "0" => !*b,
            _ => false,
        },
        ModelValue::Int(i) => is_integer(s) && s.trim().parse::<i64>().is_ok_and(|n| n == *i),
        ModelValue::Real(r) => is_number(s) && s.trim().parse::<f64>().is_ok_and(|v| real_eq(*r, v)),
    }
}

fn num(x: &ModelValue) -> Option<f64> {
    match x {
        ModelValue::Int(i) => Some(*i as f64),
        ModelValue::Real(r) => Some(*r),
        _ => None,
    }
}

impl Val {
    /// Whether model value `x` matches.
    pub fn matches(&self, x: &ModelValue) -> bool {
        match self {
            Val::Simple(s) => simple_eq(s, x),
            Val::Restriction(r) => {
                if !r.enumeration.is_empty() && !r.enumeration.iter().any(|e| simple_eq(e, x)) {
                    return false;
                }
                if !r.regexes.is_empty() {
                    let text = match x {
                        ModelValue::Text(t) => t.as_str(),
                        ModelValue::Bool(true) => "true",
                        ModelValue::Bool(false) => "false",
                        ModelValue::Int(_) | ModelValue::Real(_) => return false,
                    };
                    if !r.regexes.iter().any(|re| re.is_match(text)) {
                        return false;
                    }
                }
                let temporal = r.temporal();
                for (op, bound) in &r.bounds {
                    let order = match (temporal, x) {
                        (Some(ty), ModelValue::Text(t)) => ty.order(t, bound),
                        (Some(_), _) => None,
                        (None, _) => num(x).zip(bound.trim().parse::<f64>().ok()).and_then(|(v, b)| v.partial_cmp(&b)),
                    };
                    let Some(order) = order else { return false };
                    let ok = match *op {
                        ">" => order == Ordering::Greater,
                        ">=" => order != Ordering::Less,
                        "<" => order == Ordering::Less,
                        _ => order != Ordering::Greater,
                    };
                    if !ok {
                        return false;
                    }
                }
                for (op, n) in &r.lengths {
                    let ModelValue::Text(t) = x else { return false };
                    let (l, Ok(n)) = (t.chars().count(), n.trim().parse::<usize>()) else { return false };
                    let ok = match *op {
                        "==" => l == n,
                        ">=" => l >= n,
                        _ => l <= n,
                    };
                    if !ok {
                        return false;
                    }
                }
                true
            }
        }
    }

    /// Whether this is a range (bounds), which every value of a list must
    /// respect, where a single value needs only one value to match.
    pub fn is_range(&self) -> bool {
        matches!(self, Val::Restriction(r) if !r.bounds.is_empty())
    }

    /// Whether `s` matches as a name (the IDS name of an attribute, a
    /// property, a set, a class): text, exactly.
    pub fn matches_name(&self, s: &str) -> bool {
        self.matches(&ModelValue::Text(s.to_string()))
    }

    /// The one name this value gives, if it is a simple value.
    pub fn simple(&self) -> Option<&str> {
        match self {
            Val::Simple(s) => Some(s),
            Val::Restriction(_) => None,
        }
    }

    pub fn to_json(&self) -> J {
        match self {
            Val::Simple(s) => J::from(s.as_str()),
            Val::Restriction(r) => json!({
                "base": r.base,
                "enumeration": r.enumeration,
                "patterns": r.patterns,
                "bounds": r.bounds.iter().map(|(o, b)| json!([o, b])).collect::<Vec<_>>(),
                "lengths": r.lengths.iter().map(|(o, b)| json!([o, b])).collect::<Vec<_>>(),
            }),
        }
    }

    pub fn from_json(j: &J) -> Result<Val, String> {
        if let Some(s) = j.as_str() {
            return Ok(Val::Simple(s.to_string()));
        }
        let o = j.as_object().ok_or("an IDS value is text or a restriction")?;
        let strs = |k: &str| -> Vec<String> { o.get(k).and_then(J::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default() };
        let ops = |k: &str| -> Result<Vec<(&'static str, String)>, String> {
            let mut out = Vec::new();
            for x in o.get(k).and_then(J::as_array).into_iter().flatten() {
                let op = match x.get(0).and_then(J::as_str) {
                    Some(">") => ">",
                    Some(">=") => ">=",
                    Some("<") => "<",
                    Some("<=") => "<=",
                    Some("==") => "==",
                    other => return Err(format!("unknown bound {other:?}")),
                };
                out.push((op, x.get(1).and_then(J::as_str).unwrap_or("").to_string()));
            }
            Ok(out)
        };
        let mut r = Restriction { base: o.get("base").and_then(J::as_str).unwrap_or("").to_string(), enumeration: strs("enumeration"), patterns: strs("patterns"), bounds: ops("bounds")?, lengths: ops("lengths")?, regexes: Vec::new() };
        r.regexes = r.patterns.iter().map(|p| xsd_regex(p)).collect::<Result<_, _>>()?;
        Ok(Val::Restriction(r))
    }
}

/// An XSD pattern as an anchored regex (XSD patterns match the whole value).
/// XSD's `\i` and `\c` (XML name characters) are rewritten.
pub fn xsd_regex(p: &str) -> Result<Regex, String> {
    let p = p.replace("\\i", "[_:A-Za-z]").replace("\\c", "[-._:A-Za-z0-9]");
    regex::RegexBuilder::new(&format!("^(?:{p})$")).size_limit(1 << 20).build().map_err(|e| format!("the pattern {p:?} is not a valid regular expression: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        for s in ["42", "-4.2", "1.", ".5", "1e3", "+2E-4"] {
            assert!(is_number(s), "{s}");
        }
        for s in ["4,2", "123,4.5", "", ".", "e3", "1e", "1.2.3", "TRUE"] {
            assert!(!is_number(s), "{s}");
        }
    }

    #[test]
    fn matching() {
        let s = |v: &str| Val::Simple(v.into());
        assert!(s("42").matches(&ModelValue::Int(42)));
        assert!(!s("42.0").matches(&ModelValue::Int(42)));
        assert!(s("42").matches(&ModelValue::Real(42.0)));
        assert!(!s("42,3").matches(&ModelValue::Real(42.3)));
        assert!(s("1.").matches(&ModelValue::Real(1.000002)));
        assert!(!s("1.").matches(&ModelValue::Real(1.0000021)));
        assert!(s("false").matches(&ModelValue::Bool(false)));
        assert!(!s("FALSE").matches(&ModelValue::Bool(false)));
        assert!(!s("foo").matches(&ModelValue::Text("Foo".into())));
        let r = Val::from_json(&json!({"patterns": ["A.*"], "bounds": []})).unwrap();
        assert!(r.matches(&ModelValue::Text("AB".into())));
        assert!(!r.matches(&ModelValue::Real(1.0)), "no pattern on a number");
        let t = Val::from_json(&json!({"base": "xs:boolean", "patterns": ["tru.*"]})).unwrap();
        assert!(t.matches(&ModelValue::Bool(true)) && !t.matches(&ModelValue::Bool(false)));
        let b = Val::from_json(&json!({"bounds": [[">", "0"], ["<=", "10"]]})).unwrap();
        assert!(b.matches(&ModelValue::Real(10.0)) && !b.matches(&ModelValue::Real(0.0)) && !b.matches(&ModelValue::Text("5".into())));
        let d = Val::from_json(&json!({"base": "xs:date", "bounds": [[">=", "2024-01-01"], ["<", "2025-01-01"]]})).unwrap();
        for (day, ok) in [("2024-01-01", true), ("2024-12-31", true), ("2025-01-01", false), ("2023-12-31", false), ("soon", false)] {
            assert_eq!(d.matches(&ModelValue::Text(day.into())), ok, "{day}");
        }
        assert!(!d.matches(&ModelValue::Int(2024)));
    }
}
