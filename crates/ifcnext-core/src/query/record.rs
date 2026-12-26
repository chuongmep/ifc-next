//! [`Record`]: one object as flat fields, and its JSON.

use crate::meta::json_str;
use crate::Value;

/// Built-in fields, in output order.
pub const FIELDS: &[&str] = &["id", "type", "guid", "name", "description", "object_type", "tag", "storey", "container", "type_name", "material", "classification"];

/// Between the codes of an object that has several classifications.
pub(super) const CODE_SEPARATOR: &str = " / ";

/// A field value.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    /// No value (`$` or `*`).
    Null,
    /// Boolean (`.T.` / `.F.`).
    Bool(bool),
    /// Number (integers too, unless an `f64` would round them).
    Num(f64),
    /// An integer that an `f64` cannot hold, such as a long number in a
    /// property `IFCINTEGER(9007199254740993)`.
    Int(i64),
    /// Text: strings, enums (without dots), binaries and references (`#id`).
    Str(String),
    /// Pre-rendered JSON (lists, bounded values).
    Json(String),
}

impl FieldValue {
    /// Convert a decoded STEP value (typed values are unwrapped).
    pub fn from_value(v: &Value) -> FieldValue {
        match v {
            Value::Null | Value::Derived => FieldValue::Null,
            Value::Int(i) if (*i as f64) as i128 != i128::from(*i) => FieldValue::Int(*i),
            Value::Int(i) => FieldValue::Num(*i as f64),
            Value::Real(r) => FieldValue::Num(*r),
            Value::Str(_) => FieldValue::Str(v.as_str().unwrap_or_default().into_owned()),
            Value::Enum(_) => match v.as_bool() {
                Some(b) => FieldValue::Bool(b),
                None => match v.as_enum() {
                    Some("U") => FieldValue::Str("UNKNOWN".into()),
                    e => FieldValue::Str(e.unwrap_or_default().to_string()),
                },
            },
            Value::Binary(b) => FieldValue::Str(String::from_utf8_lossy(b).into_owned()),
            Value::Ref(r) => FieldValue::Str(format!("#{r}")),
            Value::List(_) => FieldValue::Json(crate::meta::value_json(v)),
            Value::Typed(_, inner) => FieldValue::from_value(inner),
        }
    }
    /// JSON rendering (`null` for nulls and non-finite numbers).
    pub fn to_json(&self) -> String {
        match self {
            FieldValue::Null => "null".into(),
            FieldValue::Bool(b) => b.to_string(),
            FieldValue::Num(n) if n.is_finite() => format!("{n}"),
            FieldValue::Num(_) => "null".into(),
            FieldValue::Int(i) => i.to_string(),
            FieldValue::Str(s) => json_str(s),
            FieldValue::Json(j) => j.clone(),
        }
    }
    /// Plain text (CSV cells, grouping keys).
    pub fn to_text(&self) -> String {
        match self {
            FieldValue::Null => String::new(),
            FieldValue::Bool(b) => b.to_string(),
            FieldValue::Num(n) => format!("{n}"),
            FieldValue::Int(i) => i.to_string(),
            FieldValue::Str(s) => s.clone(),
            FieldValue::Json(j) => j.clone(),
        }
    }
    /// Numeric value: numbers, numeric strings, booleans as 1 / 0. Text
    /// such as `NaN` or `inf` is not a number.
    pub fn as_num(&self) -> Option<f64> {
        match self {
            FieldValue::Num(n) => Some(*n),
            FieldValue::Int(i) => Some(*i as f64),
            FieldValue::Str(s) => parse_num(s),
            FieldValue::Bool(b) => Some(*b as u8 as f64),
            _ => None,
        }
    }
    /// Exact integer value: integral numbers, integer strings, booleans.
    pub(super) fn as_int(&self) -> Option<i128> {
        match self {
            FieldValue::Num(n) if n.fract() == 0.0 && n.abs() < 9.0e18 => Some(*n as i128),
            FieldValue::Int(i) => Some(i128::from(*i)),
            FieldValue::Str(s) => s.trim().parse().ok(),
            FieldValue::Bool(b) => Some(*b as i128),
            _ => None,
        }
    }
}

/// A finite number written as text (`NaN`, `inf`, `infinity` are text).
pub(super) fn parse_num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

/// One object as flat fields.
#[derive(Clone, Debug)]
pub struct Record {
    /// STEP id (`#id`) of the object.
    pub id: u64,
    /// Built-in fields (see [`FIELDS`]) as `(name, value)`.
    pub fields: Vec<(&'static str, FieldValue)>,
    /// `(property set, property, value)`.
    pub props: Vec<(String, String, FieldValue)>,
}

impl Record {
    /// Built-in field, or `Pset.Prop` (exact first, then case-insensitive:
    /// `Name` is `name`). Both names may contain dots: the longest set name
    /// that fits is taken.
    pub fn get(&self, field: &str) -> Option<&FieldValue> {
        if let Some((_, v)) = self.fields.iter().find(|f| f.0 == field).or_else(|| self.fields.iter().find(|f| f.0.eq_ignore_ascii_case(field))) {
            return Some(v);
        }
        // (set, property) for every dot of the field, the last one first
        let splits = || field.rmatch_indices('.').map(|(dot, _)| (&field[..dot], &field[dot + 1..]));
        splits()
            .find_map(|(ps, p)| self.props.iter().find(|x| x.0 == ps && x.1 == p))
            .or_else(|| splits().find_map(|(ps, p)| self.props.iter().find(|x| x.0.eq_ignore_ascii_case(ps) && x.1.eq_ignore_ascii_case(p))))
            .map(|x| &x.2)
    }

    /// Full JSON object (`props` nested by set), or only `select`ed fields.
    pub fn to_json(&self, select: Option<&[String]>) -> String {
        let mut s = String::with_capacity(256);
        s.push('{');
        let mut first = true;
        let mut put = |s: &mut String, k: &str, v: String| {
            if !std::mem::take(&mut first) {
                s.push(',');
            }
            s.push_str(&json_str(k));
            s.push(':');
            s.push_str(&v);
        };
        match select {
            Some(sel) => {
                for f in sel {
                    if f == "props" {
                        put(&mut s, "props", self.props_json());
                    } else {
                        put(&mut s, f, self.get(f).map(FieldValue::to_json).unwrap_or_else(|| "null".into()));
                    }
                }
            }
            None => {
                for (k, v) in &self.fields {
                    if *v != FieldValue::Null || matches!(*k, "id" | "type" | "guid" | "name") {
                        put(&mut s, k, v.to_json());
                    }
                }
                if !self.props.is_empty() {
                    put(&mut s, "props", self.props_json());
                }
            }
        }
        s.push('}');
        s
    }

    fn props_json(&self) -> String {
        let mut s = String::from("{");
        let mut i = 0;
        while i < self.props.len() {
            let set = &self.props[i].0;
            if i > 0 {
                s.push(',');
            }
            s.push_str(&json_str(set));
            s.push_str(":{");
            let mut j = i;
            while j < self.props.len() && &self.props[j].0 == set {
                if j > i {
                    s.push(',');
                }
                s.push_str(&json_str(&self.props[j].1));
                s.push(':');
                s.push_str(&self.props[j].2.to_json());
                j += 1;
            }
            s.push('}');
            i = j;
        }
        s.push('}');
        s
    }
}
