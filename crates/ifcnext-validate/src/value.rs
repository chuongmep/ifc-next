//! Values of the formula language and the rules that compare and convert them.
//!
//! * `Null` is "no value": a missing property, `$` in the file, an unknown
//!   logical. Comparisons and arithmetic with `Null` give `Null`, `and` / `or`
//!   follow three-valued (Kleene) logic, so a missing value never passes a
//!   check by accident.
//! * Numbers are `f64`; `==` treats two numbers as equal within a relative
//!   tolerance of 1e-9 (so `0.1 + 0.2 == 0.3`).
//! * Text that reads as a number compares as a number with a number. A whole
//!   number that `f64` would round (9007199254740993) is held as such text, so
//!   that two of them are compared, counted and shown with all their digits.
//! * `Elem` is an entity of the model (a type object, a host wall, a storey,
//!   a material). Compared with text or turned into text it is its name.

use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

/// A value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// No value.
    Null,
    /// `true` / `false`.
    Bool(bool),
    /// A number.
    Num(f64),
    /// Text.
    Str(Arc<str>),
    /// A list (of elements, of names, of numbers).
    List(Arc<Vec<Value>>),
    /// An entity of the model, by STEP id.
    Elem(u64),
}

/// Short name of [`Value`].
pub type V = Value;

/// Relative tolerance of `==` between two numbers.
pub const NUM_EQ_TOL: f64 = 1e-9;

impl Value {
    /// Text value.
    pub fn str(s: impl Into<Arc<str>>) -> Value {
        Value::Str(s.into())
    }
    /// List value.
    pub fn list(v: Vec<Value>) -> Value {
        Value::List(Arc::new(v))
    }
    /// Whether this is `Null`.
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
    /// `Null`, empty text (spaces only included) or an empty list.
    pub fn is_empty(&self) -> bool {
        match self {
            Value::Null => true,
            Value::Str(s) => s.trim().is_empty(),
            Value::List(l) => l.is_empty(),
            _ => false,
        }
    }
    /// Name of the kind of value, for messages.
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "true/false",
            Value::Num(_) => "number",
            Value::Str(_) => "text",
            Value::List(_) => "list",
            Value::Elem(_) => "element",
        }
    }
    /// Numeric value: numbers, text that reads as a number, `true` = 1.
    pub fn as_num(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            Value::Str(s) => parse_num(s),
            Value::Bool(b) => Some(*b as u8 as f64),
            _ => None,
        }
    }
    /// Boolean value of a condition: booleans, numbers (non-zero), text
    /// `true/false`, `yes/no`, `y/n`, `1/0`, `.T./.F.` (any case; Revit exports
    /// Yes/No parameters as text), elements (true), lists (non-empty).
    /// `Ok(None)` is null; `Err` is text that is not a truth value.
    pub fn truth(&self) -> Result<Option<bool>, String> {
        Ok(Some(match self {
            Value::Null => return Ok(None),
            Value::Bool(b) => *b,
            Value::Num(n) => *n != 0.0 && !n.is_nan(),
            Value::Elem(_) => true,
            Value::List(l) => !l.is_empty(),
            Value::Str(s) => match parse_bool(s) {
                Some(b) => b,
                None => return Err(format!("{:?} is not true or false", &**s)),
            },
        }))
    }
}

/// `true/false`, `yes/no`, `y/n`, `t/f`, `1/0`, `.T./.F.`, `on/off`; empty
/// text is false.
pub fn parse_bool(s: &str) -> Option<bool> {
    let t = s.trim();
    let t = t.strip_prefix('.').and_then(|x| x.strip_suffix('.')).unwrap_or(t);
    match t.to_ascii_lowercase().as_str() {
        "true" | "yes" | "y" | "t" | "1" | "on" => Some(true),
        "false" | "no" | "n" | "f" | "0" | "off" | "" => Some(false),
        _ => None,
    }
}

/// A finite number written as text (`NaN`, `inf` are text). Leading and
/// trailing spaces are allowed, thousands separators are not.
pub fn parse_num(s: &str) -> Option<f64> {
    let t = s.trim();
    // `1e5` and `.5` are numbers; words that Rust parses (`inf`, `nan`) are not
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E')) {
        return None;
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Whether `s` is a whole number that `f64` would round.
pub(crate) fn is_long_integer(s: &str) -> bool {
    s.parse::<i128>().is_ok_and(|i| (i as f64) as i128 != i)
}

/// Order of two whole numbers one of which `f64` would round (see
/// [`is_long_integer`]); `None` for all others.
pub(crate) fn cmp_long(a: &Value, b: &Value) -> Option<Ordering> {
    let long = |v: &Value| matches!(v, Value::Str(s) if is_long_integer(s));
    let whole = |v: &Value| match v {
        Value::Num(n) if n.fract() == 0.0 && n.abs() < 1e38 => Some(*n as i128),
        Value::Str(s) => s.trim().parse().ok(),
        _ => None,
    };
    if long(a) || long(b) { Some(whole(a)?.cmp(&whole(b)?)) } else { None }
}

/// A number as text: integers without a fraction, others in the shortest
/// form that reads back to the same number.
pub fn num_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// Two numbers equal within [`NUM_EQ_TOL`] (relative) or 1e-12 (absolute,
/// near zero). Two whole numbers are equal only when they are the same:
/// tags and counts like 1234567890123 and 1234567890124 differ.
/// A whole number that f64 holds exactly (below 2^53).
fn whole(n: f64) -> bool {
    n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0
}

pub fn num_eq(a: f64, b: f64) -> bool {
    if a == b {
        return true;
    }
    // an infinity would make the tolerance infinite
    if (whole(a) && whole(b)) || a.is_infinite() || b.is_infinite() {
        return false;
    }
    (a - b).abs() <= NUM_EQ_TOL * a.abs().max(b.abs()) || (a - b).abs() <= 1e-12
}

/// Order of two numbers with the tolerance of [`num_eq`].
pub fn num_cmp(a: f64, b: f64) -> Option<Ordering> {
    if num_eq(a, b) {
        Some(Ordering::Equal)
    } else {
        a.partial_cmp(&b)
    }
}

impl fmt::Display for Value {
    /// Plain text: `Null` is empty, lists are `a, b, c`, elements `#id`
    /// (the evaluator renders elements by name, see `Env::text`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => Ok(()),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Num(n) => f.write_str(&num_text(*n)),
            Value::Str(s) => f.write_str(s),
            Value::Elem(id) => write!(f, "#{id}"),
            Value::List(l) => {
                for (i, v) in l.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{v}")?;
                }
                Ok(())
            }
        }
    }
}

impl Value {
    /// JSON form: numbers, strings, booleans, `null`, arrays; elements as
    /// `"#id"`.
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::Value as J;
        match self {
            Value::Null => J::Null,
            Value::Bool(b) => J::Bool(*b),
            // whole numbers as integers: 124, not 124.0
            Value::Num(n) if n.fract() == 0.0 && n.abs() < 9.0e15 => J::from(*n as i64),
            Value::Num(n) => serde_json::Number::from_f64(*n).map(J::Number).unwrap_or(J::Null),
            Value::Str(s) => J::String(s.to_string()),
            Value::Elem(id) => J::String(format!("#{id}")),
            Value::List(l) => J::Array(l.iter().map(Value::to_json).collect()),
        }
    }
}

/// Key of a value in a tally (`count_of`, `is_unique`, `distinct_of`): text
/// trimmed and without case, numbers by value (so `"3"` and `3` share a
/// key), `Null` and empty text share one key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// `Null` and empty text.
    Empty,
    /// `true` / `false`.
    Bool(bool),
    /// A number (bit pattern of the value: a whole number as it is, others
    /// rounded to 9 significant digits).
    Num(u64),
    /// Text, trimmed, lower case.
    Text(String),
    /// An element.
    Elem(u64),
    /// A list of keys.
    List(Vec<Key>),
}

impl Key {
    /// The key of `v` (elements by id; the evaluator turns them into names
    /// first where names are wanted).
    pub fn of(v: &Value) -> Key {
        Key::make(v, false)
    }

    /// The key of `v` with text kept as it is: case and spaces count
    /// (GlobalIds, or `is_unique(x, true)`).
    pub fn exact(v: &Value) -> Key {
        Key::make(v, true)
    }

    fn make(v: &Value, exact: bool) -> Key {
        match v {
            Value::Null => Key::Empty,
            Value::Bool(b) => Key::Bool(*b),
            Value::Num(n) => Key::Num(round_sig(*n).to_bits()),
            Value::Str(s) if exact => if s.is_empty() { Key::Empty } else { Key::Text(s.to_string()) },
            Value::Str(s) => {
                let t = s.trim();
                if t.is_empty() {
                    Key::Empty
                } else if let Some(n) = parse_num(t).filter(|&n| num_text(n) == t) {
                    // text that is a number as the number would print ('10', '2.5'):
                    // the same value as the number; '007', '1e3', '10.0' stay text
                    Key::Num(round_sig(n).to_bits())
                } else {
                    Key::Text(t.to_lowercase())
                }
            }
            Value::Elem(id) => Key::Elem(*id),
            Value::List(l) => Key::List(l.iter().map(|x| Key::make(x, exact)).collect()),
        }
    }
}

/// `n` rounded to 9 significant digits (`-0` is `0`), so that exporter noise
/// does not split one value into two keys.
fn round_sig(n: f64) -> f64 {
    if whole(n) {
        // whole numbers stay distinct (and -0 is 0)
        return n + 0.0;
    }
    if !n.is_finite() {
        return if n == 0.0 { 0.0 } else { n };
    }
    let mag = n.abs().log10().floor() as i32;
    let scale = 10f64.powi(8 - mag);
    if !scale.is_finite() || scale == 0.0 {
        return n;
    }
    let r = (n * scale).round() / scale;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_from_text() {
        assert_eq!(parse_num(" 12.5 "), Some(12.5));
        assert_eq!(parse_num("1e3"), Some(1000.0));
        assert_eq!(parse_num("-.5"), Some(-0.5));
        assert_eq!(parse_num("inf"), None);
        assert_eq!(parse_num("NaN"), None);
        assert_eq!(parse_num("1,000"), None);
        assert_eq!(parse_num(""), None);
        assert_eq!(parse_num("D-001"), None);
        assert_eq!(parse_num("1e999"), None, "not finite");
    }

    #[test]
    fn truth_values() {
        assert_eq!(V::Bool(true).truth(), Ok(Some(true)));
        assert_eq!(V::Null.truth(), Ok(None));
        assert_eq!(V::Num(0.0).truth(), Ok(Some(false)));
        assert_eq!(V::Num(f64::NAN).truth(), Ok(Some(false)));
        assert_eq!(V::str("Yes").truth(), Ok(Some(true)));
        assert_eq!(V::str(" no ").truth(), Ok(Some(false)));
        assert_eq!(V::str(".T.").truth(), Ok(Some(true)));
        assert_eq!(V::str("").truth(), Ok(Some(false)));
        assert!(V::str("maybe").truth().is_err());
        assert_eq!(V::list(vec![]).truth(), Ok(Some(false)));
        assert_eq!(V::Elem(3).truth(), Ok(Some(true)));
    }

    #[test]
    fn number_equality_has_a_tolerance() {
        assert!(num_eq(0.1 + 0.2, 0.3));
        assert!(num_eq(1e20, 1e20 * (1.0 + 1e-12)));
        assert!(!num_eq(1.0, 1.000001));
        assert!(num_eq(0.0, -0.0));
        assert!(num_eq(1e-13, 0.0));
        // whole numbers (tags, counts) are equal only when they are the same
        assert!(!num_eq(1_000_000_000.0, 1_000_000_001.0));
        assert!(!num_eq(1_234_567_890_123.0, 1_234_567_890_124.0));
        assert!(num_eq(900.0, 900.0 + 1e-10));
        assert_ne!(Key::of(&V::str("1234567890123")), Key::of(&V::str("1234567890124")));
        assert_ne!(Key::of(&V::str("007")), Key::of(&V::str("7")));
        assert_eq!(Key::of(&V::str(" 10 ")), Key::of(&V::Num(10.0)));
        assert_eq!(Key::of(&V::Num(899.99999999999)), Key::of(&V::Num(900.0)));
        assert_eq!(Key::of(&V::Num(-0.0)), Key::of(&V::Num(0.0)));
        assert_eq!(num_cmp(2.0, 1.0), Some(Ordering::Greater));
        assert_eq!(num_cmp(f64::NAN, 1.0), None);
    }

    #[test]
    fn text_forms() {
        assert_eq!(num_text(3.0), "3");
        assert_eq!(num_text(-0.0), "0");
        assert_eq!(num_text(2.5), "2.5");
        assert_eq!(num_text(1e20), "100000000000000000000");
        assert_eq!(V::list(vec![V::Num(1.0), V::str("a"), V::Null]).to_string(), "1, a, ");
        assert_eq!(V::Null.to_string(), "");
        assert_eq!(V::Num(f64::NAN).to_json(), serde_json::Value::Null);
    }

    #[test]
    fn tally_keys() {
        assert_eq!(Key::of(&V::str(" D-01 ")), Key::of(&V::str("d-01")));
        assert_eq!(Key::of(&V::str("3")), Key::of(&V::Num(3.0)));
        assert_eq!(Key::of(&V::Null), Key::of(&V::str("  ")));
        assert_eq!(Key::of(&V::Num(0.1 + 0.2)), Key::of(&V::Num(0.3)));
        assert_eq!(Key::of(&V::Num(-0.0)), Key::of(&V::Num(0.0)));
        assert_ne!(Key::of(&V::Num(1.0)), Key::of(&V::Num(1.0001)));
        assert_ne!(Key::of(&V::Bool(true)), Key::of(&V::Num(1.0)));
        assert!(round_sig(f64::MAX).is_finite());
        assert!((round_sig(1e-300) - 1e-300).abs() < 1e-308);
    }
}
