//! Rules written as checks with names (`at least`, `in list`, `matches`, ...)
//! instead of formulas, as a table or as JSON objects. Every check becomes
//! a formula, so the engine, the report and the speed are the same.
//!
//! A table has one row per condition, the rows of a rule one after the
//! other (TSV, CSV with `,` or `;`, or a sheet saved from Excel):
//!
//! | Rule ID | Rule name | Severity | Logic | Property | Predicate | Value | Unit | Tolerance | Message |
//! |---|---|---|---|---|---|---|---|---|---|
//! | D-01 | Door sizes | error | WHERE | Class | equals | IfcDoor | | | |
//! | | | | AND | Pset_DoorCommon.IsExternal | equals | true | | | |
//! | | | | CHECK | OverallWidth | at least | 813 | mm | | |
//! | | | | AND | OverallHeight | between | 2000..2400 | mm | | |
//!
//! - `WHERE` and `AND` rows before the first `CHECK` choose the elements (a
//!   `Class` row gives the types); `CHECK` rows and the `AND` rows after
//!   one are the checks, which must all hold.
//! - A row with an empty rule id continues the rule above it.
//! - A property is an attribute (`OverallWidth`), `Set.Property`
//!   (`Pset_DoorCommon.FireRating`, `Identity Data.Mark`), a related
//!   element's (`@host.Pset_WallCommon.FireRating`, `@storey.Name`; on a list
//!   such as `@materials.Name` one item must match), or a formula
//!   (`[OverallWidth] + [OverallHeight]`).
//!
//! In JSON, `check` and `if` take the same conditions as objects:
//! `{"property": "OverallWidth", "op": "at least", "value": 813, "unit": "mm"}`
//! or a list of them.

use crate::graph::Rel;
use crate::rule::{Problem, RuleError};
use ifcnext::FxSet;
use serde_json::{Map, Value as J};

/// The predicates, by their names (case, spaces, `_` and `-` ignored).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Predicate {
    Exists,
    NotExists,
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
    Between,
    In,
    NotIn,
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
    Matches,
    Like,
    EqProp,
    Unique,
    Formula,
}

/// The predicate names, for "did you mean".
const OP_NAMES: &[&str] = &[
    "exists", "not exists", "equals", "not equals", "greater than", "at least", "less than", "at most", "between", "in list", "not in list", "contains", "not contains", "starts with", "ends with", "matches",
    "like", "equals property", "unique", "formula",
];

/// Relation names, for "did you mean".
const REL_NAMES: &[&str] = &[
    "host", "type", "storey", "space", "spaces", "container", "contains", "building", "site", "parent", "parts", "nested", "openings", "fillings", "boundaries", "groups", "system", "systems", "zones",
    "members", "ports", "connectedto", "materials", "material1", "classification", "classifications", "occurrences", "project",
];

/// Unit names, for "did you mean" and the error messages.
const UNIT_NAMES: &[&str] = &["mm", "cm", "m", "km", "in", "ft", "mm2", "cm2", "m2", "ft2", "in2", "mm3", "cm3", "m3", "ft3", "l", "deg", "rad", "kg", "t", "s", "min", "h", "W/(m2K)"];

/// Units spelt out, for "did you mean": (as written, the short name).
const UNIT_WORDS: &[(&str, &str)] = &[
    ("millimeter", "mm"), ("millimetre", "mm"), ("centimeter", "cm"), ("centimetre", "cm"), ("meter", "m"), ("metre", "m"), ("kilometer", "km"), ("inch", "in"), ("inches", "in"), ("foot", "ft"), ("feet", "ft"),
    ("square meter", "m2"), ("square metre", "m2"), ("cubic meter", "m3"), ("cubic metre", "m3"), ("degree", "deg"), ("radian", "rad"), ("kilogram", "kg"), ("second", "s"), ("minute", "min"), ("hour", "h"), ("liter", "l"), ("litre", "l"),
];

/// The unit meant by a misspelt one.
fn unit_guess(u: &str) -> Option<&'static str> {
    nearest(u, UNIT_NAMES).or_else(|| {
        let words: Vec<&str> = UNIT_WORDS.iter().map(|w| w.0).collect();
        nearest(u, &words).and_then(|w| UNIT_WORDS.iter().find(|x| x.0 == w).map(|x| x.1))
    })
}

/// The closest of `options` to `word` (case, spaces, `_` and `-` ignored).
pub(crate) fn nearest<'a>(word: &str, options: &[&'a str]) -> Option<&'a str> {
    let n = |s: &str| {
        let mut x = s.to_lowercase();
        x.retain(|c| c.is_alphanumeric() || "<>=!".contains(c));
        x
    };
    let w = n(word);
    if w.is_empty() {
        return None;
    }
    options
        .iter()
        .map(|o| (crate::compile::distance(&w, &n(o)), *o))
        .filter(|(d, o)| *d > 0 && *d <= 2.max(n(o).len() / 4) && *d < w.len())
        .min_by_key(|x| x.0)
        .map(|x| x.1)
}

/// ` (did you mean "x"?)`, or nothing.
pub(crate) fn did_you_mean(s: Option<&str>) -> String {
    s.map(|x| format!(" (did you mean {x:?}?)")).unwrap_or_default()
}

/// Where in a condition a mistake is: its column in a table, its key in JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Col {
    Whole,
    Property,
    Op,
    Value,
    Unit,
    Tolerance,
}

impl Col {
    fn name(self, table: bool) -> &'static str {
        match (self, table) {
            (Col::Whole, _) => "",
            (Col::Property, true) => "Property",
            (Col::Op, true) => "Predicate",
            (Col::Value, true) => "Value",
            (Col::Unit, true) => "Unit",
            (Col::Tolerance, true) => "Tolerance",
            (Col::Property, false) => "property",
            (Col::Op, false) => "op",
            (Col::Value, false) => "value",
            (Col::Unit, false) => "unit",
            (Col::Tolerance, false) => "tolerance",
        }
    }
}

type CondResult<T> = Result<T, (Col, String)>;

/// A formula written in a cell compiles, or says where it does not.
fn compiles(src: &str) -> Result<(), String> {
    crate::compile::Formula::compile(src).map(|_| ()).map_err(|e| format!("the formula does not compile: {}", e.render(src)))
}

/// The predicate names, as listed in error messages.
const OPS: &str = "exists, not exists, equals, not equals, greater than, at least, less than, at most, between, in list, not in list, contains, not contains, starts with, ends with, matches (regex), like (wildcards * and ?), equals property, unique, formula";

impl Predicate {
    fn named(s: &str) -> Option<Predicate> {
        let mut n = s.to_lowercase();
        n.retain(|c| !matches!(c, ' ' | '_' | '-'));
        Some(match n.as_str() {
            "exists" | "hasvalue" | "isset" | "notempty" | "isnotempty" | "required" => Predicate::Exists,
            "notexists" | "doesnotexist" | "missing" | "isempty" | "empty" | "notset" | "prohibited" => Predicate::NotExists,
            "equals" | "equal" | "is" | "=" | "==" | "eq" => Predicate::Eq,
            "notequals" | "notequal" | "isnot" | "!=" | "<>" | "ne" => Predicate::Ne,
            "greaterthan" | "morethan" | ">" | "gt" => Predicate::Gt,
            "atleast" | "min" | "minimum" | ">=" | "ge" | "notlessthan" => Predicate::Ge,
            "lessthan" | "<" | "lt" => Predicate::Lt,
            "atmost" | "max" | "maximum" | "<=" | "le" | "notmorethan" | "notgreaterthan" => Predicate::Le,
            "between" | "range" | "within" => Predicate::Between,
            "inlist" | "in" | "oneof" | "isoneof" => Predicate::In,
            "notinlist" | "notin" | "noneof" => Predicate::NotIn,
            "contains" | "includes" => Predicate::Contains,
            "notcontains" | "doesnotcontain" | "excludes" => Predicate::NotContains,
            "startswith" | "beginswith" => Predicate::StartsWith,
            "endswith" => Predicate::EndsWith,
            "matches" | "regex" | "matchesregex" | "pattern" => Predicate::Matches,
            "like" | "wildcard" | "matcheswildcard" => Predicate::Like,
            "equalsproperty" | "sameas" | "equalsfield" => Predicate::EqProp,
            "unique" | "isunique" | "noduplicates" => Predicate::Unique,
            "formula" | "expression" | "computed" => Predicate::Formula,
            _ => return None,
        })
    }

    /// Passes when the positive predicate does not (on a list: no item has it).
    fn positive(self) -> Option<Predicate> {
        match self {
            Predicate::Ne => Some(Predicate::Eq),
            Predicate::NotIn => Some(Predicate::In),
            Predicate::NotContains => Some(Predicate::Contains),
            _ => None,
        }
    }
}

/// A formula string literal (see `syntax`): backslashes are kept, so a
/// regular expression reads as written.
pub(crate) fn text_literal(s: &str) -> String {
    let plain = |s: &str| format!("'{}'", s.replace('\'', "''"));
    if !s.ends_with('\\') && !s.contains("\\'") {
        return plain(s);
    }
    let parts: Vec<String> = s.split('\\').map(plain).collect();
    format!("({})", parts.join(" & left('\\\\', 1) & "))
}

fn number_literal(x: f64) -> String {
    let s = format!("{x}");
    if s.contains('e') || s.contains("inf") || s.contains("NaN") {
        format!("{x:e}")
    } else {
        s
    }
}

/// A number written as text, with `.` as the decimal mark.
fn parse_number(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("nan") || s.to_ascii_lowercase().contains("inf") {
        return None;
    }
    s.parse::<f64>().ok()
}

/// `813 mm`, `813mm` → (813, Some("mm")).
fn number_with_unit(s: &str) -> Option<(f64, Option<String>)> {
    let s = s.trim();
    if let Some(x) = parse_number(s) {
        return Some((x, None));
    }
    let split = s.find(|c: char| c.is_alphabetic() || c == '°' || c == '"' || c == '\'')?;
    let (n, u) = s.split_at(split);
    let x = parse_number(n)?;
    let u = u.trim();
    crate::units::unit(u).map(|_| (x, Some(u.to_string())))
}

/// One step of a property path.
enum Segment {
    Rel(Rel, String),
    Name(String),
}

fn field_name(s: &str) -> String {
    format!("[{}]", s.replace(']', "]]"))
}

/// A property as written: a formula, or a path of `@relation`s and names.
enum Path {
    Expr(String),
    Segments(Vec<Segment>),
}

fn parse_path(p: &str) -> Result<Path, String> {
    let p = p.trim();
    if p.is_empty() {
        return Err("empty: write an attribute (OverallWidth), Set.Property (Pset_DoorCommon.FireRating), a related element's (@host.Name) or a formula ([A] + [B])".into());
    }
    if p.contains(['[', '(']) {
        compiles(p)?;
        return Ok(Path::Expr(p.to_string()));
    }
    let mut segs = Vec::new();
    for s in p.split('.') {
        let s = s.trim();
        if s.is_empty() {
            return Err(format!("property {p:?} has an empty part (write Set.Property, @host.Name, ...)"));
        }
        match s.strip_prefix('@') {
            Some(r) => match Rel::named(r) {
                Some(rel) => segs.push(Segment::Rel(rel, r.to_string())),
                None => return Err(format!("unknown relation @{r}{} (use @host, @type, @storey, @space, @container, @parent, @system, @materials, @ports, ...)", nearest(r, REL_NAMES).map(|n| format!(" (did you mean \"@{n}\"?)")).unwrap_or_default())),
            },
            None => segs.push(Segment::Name(s.to_string())),
        }
    }
    Ok(Path::Segments(segs))
}

impl Path {
    /// Whether a list relation is on the path (the value is not one value).
    fn many(&self) -> bool {
        matches!(self, Path::Segments(s) if s.iter().any(|x| matches!(x, Segment::Rel(r, _) if !r.single())))
    }

    /// The formula of `test` on the value; through a list relation, `any`.
    fn build(&self, test: &dyn Fn(&str) -> String, exists: bool) -> String {
        match self {
            Path::Expr(e) => test(&format!("({e})")),
            Path::Segments(s) => build(s, String::new(), test, exists),
        }
    }

    /// The value itself, when there is one value (for the failure message).
    fn single(&self) -> Option<String> {
        match self {
            Path::Expr(e) => Some(format!("({e})")),
            Path::Segments(_) if self.many() => None,
            Path::Segments(s) => Some(build(s, String::new(), &|x| x.to_string(), false)),
        }
    }
}

fn build(segs: &[Segment], prefix: String, test: &dyn Fn(&str) -> String, exists: bool) -> String {
    walk(segs, prefix, test, exists, false)
}

/// `on_rel`: the prefix ends at a related element (alone, it stands for its name).
fn walk(segs: &[Segment], prefix: String, test: &dyn Fn(&str) -> String, exists: bool, on_rel: bool) -> String {
    let dot = |p: &str, x: &str| if p.is_empty() { x.to_string() } else { format!("{p}.{x}") };
    match segs.split_first() {
        None if on_rel && !exists => test(&dot(&prefix, "[Name]")),
        None if prefix.is_empty() => test("[Name]"),
        None => test(&prefix),
        Some((Segment::Name(n), rest)) => walk(rest, dot(&prefix, &field_name(n)), test, exists, false),
        Some((Segment::Rel(r, name), rest)) if r.single() => walk(rest, dot(&prefix, &field_name(name)), test, exists, true),
        Some((Segment::Rel(_, name), rest)) => {
            let list = dot(&prefix, &field_name(name));
            if rest.is_empty() && exists {
                return format!("count({list}) > 0");
            }
            format!("any({list}, {})", walk(rest, String::new(), test, exists, true))
        }
    }
}

/// The values of a list predicate: a JSON list, or text split at `;` or `|`
/// (at `,` when there is neither).
fn list(v: &J) -> Vec<String> {
    match v {
        J::Array(a) => a.iter().map(|x| match x {
            J::String(s) => s.trim().to_string(),
            x => x.to_string(),
        }).collect(),
        J::String(s) => {
            let sep: &[char] = if s.contains([';', '|']) { &[';', '|'] } else { &[','] };
            s.split(sep).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
        }
        J::Null => Vec::new(),
        x => vec![x.to_string()],
    }
}

fn text_of(v: &J) -> Option<String> {
    match v {
        J::String(s) => Some(s.trim().to_string()),
        J::Number(n) => Some(n.to_string()),
        J::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// A number (and its unit) from a JSON value.
fn number(v: &J) -> Option<(f64, Option<String>)> {
    match v {
        J::Number(n) => n.as_f64().map(|x| (x, None)),
        J::String(s) => number_with_unit(s),
        _ => None,
    }
}

fn bool_of(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "y" | "1" | ".t." | "có" | "co" => Some(true),
        "false" | "no" | "n" | "0" | ".f." | "không" | "khong" => Some(false),
        _ => None,
    }
}

/// A wildcard pattern (`*`, `?`) as an anchored, case-insensitive regex.
fn wildcard(p: &str) -> String {
    let mut r = String::from("(?i)^");
    for c in p.chars() {
        match c {
            '*' => r.push_str(".*"),
            '?' => r.push('.'),
            c => r.push_str(&regex::escape(&c.to_string())),
        }
    }
    r.push('$');
    r
}

/// A number (in `unit`, or with its own: `813 mm`, which sets the unit).
fn take_num(v: &J, what: &str, op: &str, unit: &mut Option<String>) -> CondResult<f64> {
    let shown = text_of(v).unwrap_or_else(|| v.to_string());
    let (x, u) = number(v).ok_or_else(|| {
        let hint = if shown.is_empty() || v.is_null() { " (the value is empty)".to_string() } else if shown.contains(',') { " (write the decimal mark as a point: 0.8)".to_string() } else { String::new() };
        (Col::Value, format!("{op} needs a number, not {shown:?}{hint}"))
    })?;
    if let Some(u) = u {
        match unit {
            None => *unit = Some(u),
            Some(have) if crate::units::unit(have) == crate::units::unit(&u) => {}
            Some(have) => return Err((Col::Value, format!("{what} is in {u}, the unit is {have}"))),
        }
    }
    Ok(x)
}

/// A predicate over the formula of a value.
type Test = Box<dyn Fn(&str) -> String>;

/// One condition, built.
pub(crate) struct Condition {
    /// True passes, false fails, null: no value.
    pub check: String,
    /// What it asks, in words (`OverallWidth must be at least 813 mm`).
    pub description: String,
    /// Formula of the value shown after a failure (` (is 800 mm)`).
    pub value_formula: Option<String>,
}

const COND_KEYS: &[&str] = &["property", "field", "parameter", "op", "predicate", "operator", "condition", "value", "values", "unit", "tolerance", "row"];

/// One condition from `{"property": ..., "op": ..., "value": ..., "unit": ..., "tolerance": ...}`.
pub(crate) fn condition(c: &J) -> CondResult<Condition> {
    let J::Object(o) = c else { return Err((Col::Whole, "a condition is an object: {\"property\": \"OverallWidth\", \"op\": \"at least\", \"value\": 813, \"unit\": \"mm\"}".into())) };
    for k in o.keys() {
        if !COND_KEYS.contains(&k.as_str()) {
            return Err((Col::Whole, format!("unknown key {k:?}{} in a condition (use property, op, value, unit, tolerance)", did_you_mean(nearest(k, COND_KEYS)))));
        }
    }
    let get = |keys: &[&str]| keys.iter().find_map(|k| o.get(*k)).filter(|v| !v.is_null());
    let op_s = get(&["op", "predicate", "operator", "condition"]).and_then(text_of).filter(|s| !s.is_empty()).ok_or_else(|| (Col::Op, format!("empty: the predicate is one of {OPS}")))?;
    let op = Predicate::named(&op_s).ok_or_else(|| (Col::Op, format!("unknown predicate {op_s:?}{}: use {OPS}", did_you_mean(nearest(&op_s, OP_NAMES)))))?;
    let value = get(&["value", "values"]).cloned().unwrap_or(J::Null);
    let has_value = !matches!(&value, J::Null) && !matches!(&value, J::String(s) if s.trim().is_empty());
    let prop = get(&["property", "field", "parameter"]).and_then(text_of).unwrap_or_default();
    if op == Predicate::Formula {
        let f = text_of(&value).filter(|s| !s.is_empty()).or_else(|| Some(prop.clone()).filter(|s| !s.is_empty())).ok_or((Col::Value, "the formula predicate takes the formula as its value: [OverallWidth] + [OverallHeight] == 2000".to_string()))?;
        compiles(&f).map_err(|e| (Col::Value, e))?;
        return Ok(Condition { check: format!("({f})"), description: f, value_formula: None });
    }
    if matches!(op, Predicate::Exists | Predicate::NotExists | Predicate::Unique) && has_value {
        let v = text_of(&value).unwrap_or_else(|| value.to_string());
        return Err((Col::Value, format!("{op_s} takes no value; to compare with {v:?} use \"equals\" (or \"in list\", \"at least\", ...)")));
    }
    let path = parse_path(&prop).map_err(|e| (Col::Property, e))?;
    let mut unit = get(&["unit"]).and_then(text_of).filter(|s| !s.is_empty());
    if let Some(u) = &unit {
        if crate::units::unit(u).is_none() {
            return Err((Col::Unit, format!("unknown unit {u:?}{} (use {})", did_you_mean(unit_guess(u)), UNIT_NAMES.join(", "))));
        }
    }
    let tol = match get(&["tolerance"]) {
        None => None,
        Some(J::String(t)) if t.trim().is_empty() => None,
        Some(t) => match number(t) {
            Some((x, _)) if x >= 0.0 => Some(x),
            _ => return Err((Col::Tolerance, format!("{} is not a number >= 0 (in the unit of the value: 1 for 1 mm)", text_of(t).unwrap_or_else(|| t.to_string())))),
        },
    };
    // `30 min` may also be the text of a label: compared as text where the model has no number
    let mut or_text = false;
    let num = |v: &J, what: &str, unit: &mut Option<String>| take_num(v, what, &op_s, unit);
    let pname = prop.trim().to_string();
    let positive = op.positive().unwrap_or(op);
    // the value as compared: a number in the unit, or text
    let numeric = |x: &str, unit: &Option<String>| match unit {
        Some(u) => format!("convert(num({x}), {})", text_literal(u)),
        None => format!("num({x})"),
    };
    let (test, said): (Test, String) = match positive {
        Predicate::Exists | Predicate::NotExists => (Box::new(|x: &str| format!("exists({x})")), String::new()),
        Predicate::Gt | Predicate::Ge | Predicate::Lt | Predicate::Le => {
            let b = num(&value, "the value", &mut unit)?;
            let t = tol.unwrap_or(0.0);
            let (sym, words, bound) = match positive {
                Predicate::Gt => (">", "more than", b - t),
                Predicate::Ge => (">=", "at least", b - t),
                Predicate::Lt => ("<", "less than", b + t),
                _ => ("<=", "at most", b + t),
            };
            let u = unit.clone();
            (Box::new(move |x: &str| format!("{} {sym} {}", numeric(x, &u), number_literal(bound))), format!("{words} {}", number_literal(b)))
        }
        Predicate::Between => {
            let items = match &value {
                J::String(s) if s.contains("..") => s.splitn(2, "..").map(|x| J::from(x.trim())).collect(),
                v => list(v).into_iter().map(J::from).collect::<Vec<_>>(),
            };
            let [lo, hi] = items.as_slice() else { return Err((Col::Value, "between takes two values: 800..1200 (or 800; 1200)".into())) };
            let (lo, hi) = (num(lo, "the low value", &mut unit)?, num(hi, "the high value", &mut unit)?);
            if lo > hi {
                return Err((Col::Value, format!("between {lo} and {hi}: the low value is above the high one")));
            }
            let t = tol.unwrap_or(0.0);
            let u = unit.clone();
            (
                Box::new(move |x: &str| {
                    let v = numeric(x, &u);
                    format!("({v} >= {} and {v} <= {})", number_literal(lo - t), number_literal(hi + t))
                }),
                format!("between {} and {}", number_literal(lo), number_literal(hi)),
            )
        }
        Predicate::Eq | Predicate::In => {
            let items: Vec<String> = if positive == Predicate::In { list(&value) } else { text_of(&value).into_iter().collect() };
            if items.is_empty() {
                return Err((Col::Value, format!("empty: {op_s} needs a value")));
            }
            let all_num = items.iter().all(|s| number_with_unit(s).is_some());
            let all_bool = !all_num && items.iter().all(|s| bool_of(s).is_some());
            let shown_list = items.join(", ");
            let said = if positive == Predicate::In { format!("one of {shown_list}") } else { shown_list.clone() };
            if all_num {
                or_text = unit.is_none() && items.iter().any(|s| parse_number(s).is_none());
                let lows: Vec<String> = items.iter().map(|s| text_literal(&s.to_lowercase())).collect();
                let mut xs = Vec::new();
                for s in &items {
                    xs.push(num(&J::from(s.as_str()), "a value", &mut unit)?);
                }
                let u = unit.clone();
                (
                    Box::new(move |x: &str| {
                        let v = numeric(x, &u);
                        let one = |b: f64| format!("approx({v}, {}, {})", number_literal(b), number_literal(tol.unwrap_or(1e-6 * b.abs().max(1.0))));
                        let numbers = if xs.len() == 1 { one(xs[0]) } else { format!("or({})", xs.iter().map(|b| one(*b)).collect::<Vec<_>>().join(", ")) };
                        if or_text { format!("if(num({x}) is null, lower(text({x})) in ({}), {numbers})", lows.join(", ")) } else { numbers }
                    }),
                    said,
                )
            } else if all_bool {
                let bs: Vec<bool> = items.iter().filter_map(|s| bool_of(s)).collect();
                (Box::new(move |x: &str| if bs.iter().all(|b| *b == bs[0]) { format!("bool({x}) == {}", bs[0]) } else { format!("exists(bool({x}))") }), said)
            } else {
                if unit.is_some() {
                    return Err((Col::Unit, format!("a unit goes with numbers; {shown_list:?} is text (leave the unit empty)")));
                }
                let lows: Vec<String> = items.iter().map(|s| text_literal(&s.to_lowercase())).collect();
                let quoted = items.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(", ");
                let said = if positive == Predicate::In { format!("one of {quoted}") } else { quoted };
                (Box::new(move |x: &str| format!("lower(text({x})) in ({})", lows.join(", "))), said)
            }
        }
        Predicate::Contains | Predicate::StartsWith | Predicate::EndsWith => {
            let s = text_of(&value).filter(|s| !s.is_empty()).ok_or_else(|| (Col::Value, format!("empty: {op_s} needs a value")))?;
            let f = match positive {
                Predicate::Contains => "contains",
                Predicate::StartsWith => "starts_with",
                _ => "ends_with",
            };
            let l = text_literal(&s.to_lowercase());
            let words = match positive {
                Predicate::Contains => "contain",
                Predicate::StartsWith => "start with",
                _ => "end with",
            };
            (Box::new(move |x: &str| format!("{f}(lower(text({x})), {l})")), format!("{words} '{s}'"))
        }
        Predicate::Matches | Predicate::Like => {
            let p = text_of(&value).filter(|s| !s.is_empty()).ok_or_else(|| (Col::Value, format!("empty: {op_s} needs a pattern")))?;
            let re = if positive == Predicate::Like { wildcard(&p) } else { format!("^(?:{p})$") };
            regex::Regex::new(&re).map_err(|e| (Col::Value, format!("pattern '{p}' is not a valid regular expression: {}", e.to_string().lines().last().unwrap_or("").trim_start_matches("error: "))))?;
            let l = text_literal(&re);
            let words = if positive == Predicate::Like { format!("look like {p}") } else { format!("match {p}") };
            (Box::new(move |x: &str| format!("matches(text({x}), {l})")), words)
        }
        Predicate::EqProp => {
            let other = text_of(&value).filter(|s| !s.is_empty()).ok_or((Col::Value, "empty: equals property takes the other property as its value (@host.Pset_WallCommon.FireRating)".to_string()))?;
            let o = parse_path(&other).map_err(|e| (Col::Value, e))?;
            let Some(ox) = o.single() else { return Err((Col::Value, format!("{other}: equals property compares with one value, not a list"))) };
            let u = unit.clone();
            let words = format!("equal {other}");
            (
                Box::new(move |x: &str| match tol {
                    Some(t) => format!("approx({}, {}, {})", numeric(x, &u), numeric(&ox, &u), number_literal(t)),
                    None if u.is_some() => format!("approx({}, {}, 1e-6)", numeric(x, &u), numeric(&ox, &u)),
                    None => format!("same({x}, {ox})"),
                }),
                words,
            )
        }
        Predicate::Unique => {
            if path.many() {
                return Err((Col::Property, "unique compares one value per element, not a list".into()));
            }
            (Box::new(|x: &str| format!("is_unique({x})")), "unique".into())
        }
        Predicate::Ne | Predicate::NotIn | Predicate::NotContains | Predicate::Formula => unreachable!("handled above"),
    };
    let is_exists = matches!(op, Predicate::Exists | Predicate::NotExists);
    let mut check = path.build(&*test, is_exists);
    if op == Predicate::NotExists || op.positive().is_some() {
        check = format!("not({check})");
    }
    let u = unit.as_deref().map(|u| format!(" {u}")).unwrap_or_default();
    let tol_s = tol.filter(|t| *t > 0.0).map(|t| format!(" (± {}{u})", number_literal(t))).unwrap_or_default();
    // a value written with its unit already says it
    let u = if or_text { String::new() } else { u };
    let said = match op {
        Predicate::Exists => format!("{pname} is required"),
        Predicate::NotExists => format!("{pname} must be empty"),
        Predicate::Unique => format!("{pname} must be unique"),
        Predicate::Eq | Predicate::In | Predicate::Gt | Predicate::Ge | Predicate::Lt | Predicate::Le | Predicate::Between => format!("{pname} must be {said}{u}{tol_s}"),
        Predicate::Ne | Predicate::NotIn => format!("{pname} must not be {said}{u}"),
        Predicate::NotContains => format!("{pname} must not {said}"),
        _ => format!("{pname} must {said}{tol_s}"),
    };
    let shown = if op == Predicate::NotExists {
        None
    } else {
        path.single().map(|x| {
            let v = match &unit {
                Some(un) => format!("text(round(convert(num({x}), {}), 6)) & ' {un}'", text_literal(un)),
                None => format!("text({x})"),
            };
            let v = if or_text { format!("if(num({x}) is null, text({x}), {v})") } else { v };
            format!("if(exists({x}), ' (is ' & {v} & ')', ' (missing)')")
        })
    };
    Ok(Condition { check, description: said, value_formula: shown })
}

/// Longest description of one condition in a message.
const MAX_DESCRIPTION: usize = 1000;

/// `description`, cut when it lists very many values.
pub(crate) fn shortened(description: &str) -> String {
    if description.chars().count() <= MAX_DESCRIPTION {
        return description.to_string();
    }
    description.chars().take(MAX_DESCRIPTION).chain("...".chars()).collect()
}

/// The message template of a rule: the part of each condition that does not
/// hold. `says` are formulas that repeat the check; where that is too long
/// for a formula, the message names every condition (`texts`) instead.
pub(crate) fn message_template(says: &[String], texts: &[String]) -> String {
    let message = format!("{{regex_replace({}, '; $', '')}}", says.join(" & "));
    if message.len() <= crate::syntax::MAX_LEN {
        return message;
    }
    format!("{{{}}}", text_literal(&shortened(&texts.join("; "))))
}

/// Conditions (one object or a list): all must hold. With `message`, also a
/// message template that names each condition that does not.
pub(crate) fn conditions(v: &J) -> Result<(String, String), String> {
    let items: Vec<&J> = match v {
        J::Array(a) => a.iter().collect(),
        v => vec![v],
    };
    if items.is_empty() {
        return Err("no condition".into());
    }
    let mut checks = Vec::new();
    let mut says = Vec::new();
    let mut texts = Vec::new();
    for (i, c) in items.iter().enumerate() {
        let row = c.get("row").map(|r| match r {
            J::String(s) => s.clone(),
            r => format!("row {r}"),
        });
        let at = |(col, e): (Col, String)| {
            let col = col.name(row.is_some());
            let place = match (&row, col.is_empty()) {
                (Some(r), true) => r.clone(),
                (Some(r), false) => format!("{r}, {col}"),
                (None, _) if items.len() > 1 && col.is_empty() => format!("condition {}", i + 1),
                (None, _) if items.len() > 1 => format!("condition {}, {col}", i + 1),
                (None, _) => col.to_string(),
            };
            if place.is_empty() { e } else { format!("{place}: {e}") }
        };
        let c = condition(c).map_err(at)?;
        let text = shortened(&c.description);
        let said = match &c.value_formula {
            Some(s) => format!("{} & {s}", text_literal(&text)),
            None => text_literal(&text),
        };
        texts.push(text);
        says.push(format!("if(coalesce({}, false), '', {said} & '; ')", c.check));
        checks.push(c.check);
    }
    let check = if checks.len() == 1 { checks.remove(0) } else { checks.iter().map(|c| format!("({c})")).collect::<Vec<_>>().join(" and ") };
    Ok((check, message_template(&says, &texts)))
}

/// The column a header names, by its normalized name.
fn column_named(h: &str) -> Option<&'static str> {
    let mut n = h.trim().trim_start_matches('\u{feff}').to_lowercase();
    n.retain(|c| c.is_alphanumeric());
    Some(match n.as_str() {
        "id" | "ruleid" | "rule" | "code" | "no" => "id",
        "name" | "rulename" | "title" => "name",
        "description" | "note" | "notes" => "description",
        "severity" | "level" => "severity",
        "logic" | "clause" | "kind" | "step" => "logic",
        "property" | "field" | "parameter" | "attribute" | "propertypath" => "property",
        "predicate" | "op" | "operator" | "condition" | "comparison" => "op",
        "value" | "values" | "expected" => "value",
        "unit" | "units" => "unit",
        "tolerance" | "tol" => "tolerance",
        "message" | "failuremessage" => "message",
        "tags" | "tag" | "labels" => "tags",
        "enabled" | "active" => "enabled",
        _ => return None,
    })
}

/// Fields of one delimited line or more (quotes may hold delimiters,
/// newlines and `""`), and the line each record starts on.
fn records(t: &str, d: char) -> Vec<(usize, Vec<String>)> {
    let mut out = Vec::new();
    let (mut rec, mut cell, mut quoted, mut line, mut start) = (Vec::new(), String::new(), false, 1usize, 1usize);
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            c if c == d && !quoted => rec.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                rec.push(std::mem::take(&mut cell));
                out.push((start, std::mem::take(&mut rec)));
                line += 1;
                start = line;
            }
            c => {
                if c == '\n' {
                    line += 1;
                }
                cell.push(c);
            }
        }
    }
    if !cell.is_empty() || !rec.is_empty() {
        rec.push(cell);
        out.push((start, rec));
    }
    out
}

/// The delimiter of a table, when the first line is a table header.
pub(crate) fn delimiter(t: &str) -> Option<char> {
    let head = t.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#'))?;
    let d = if head.contains('\t') {
        '\t'
    } else if head.matches(';').count() >= head.matches(',').count() && head.contains(';') {
        ';'
    } else {
        ','
    };
    let cols: Vec<Option<&str>> = records(head, d).into_iter().next()?.1.iter().map(|h| column_named(h)).collect();
    (cols.len() >= 3 && cols.contains(&Some("property")) && cols.contains(&Some("op"))).then_some(d)
}

/// The columns a table may have, as shown in error messages.
const COLUMNS: &[&str] = &["Rule ID", "Rule name", "Description", "Severity", "Logic", "Property", "Predicate", "Value", "Unit", "Tolerance", "Message", "Tags", "Enabled"];

/// A table of rules (see the module) as a rule set object for
/// [`crate::rule::RuleSet::from_json`].
pub(crate) fn from_table(t: &str, d: char) -> Result<J, RuleError> {
    let mut set = Map::new();
    let rules = from_rows(&records(t, d), d, None, &mut set).map_err(|problems| RuleError { problems })?;
    if rules.is_empty() {
        return Err(RuleError::one(Problem::plain(None, None, "the table has a header but no rule: add rows under it (WHERE Class equals IfcDoor, CHECK OverallWidth at least 813 mm)")));
    }
    set.insert("rules".into(), J::from(rules));
    Ok(J::Object(set))
}

/// The rule tables of an Excel workbook: every sheet whose first row is a
/// table header (other sheets, such as instructions or lists, are left out).
pub(crate) fn from_workbook(b: &[u8]) -> Result<J, RuleError> {
    let sheets = crate::xlsx::sheets(b).map_err(|e| RuleError::one(Problem::plain(None, None, format!("cannot read the workbook: {e}"))))?;
    let mut set = Map::new();
    let mut rules = Vec::new();
    let mut problems = Vec::new();
    let mut tables = 0;
    for sh in &sheets {
        let head = sh.rows.iter().find(|(_, r)| r.iter().any(|c| !c.trim().is_empty()) && !r[0].trim_start().starts_with('#'));
        let is_table = head.is_some_and(|(_, h)| {
            let cols: Vec<Option<&str>> = h.iter().map(|c| column_named(c)).collect();
            cols.contains(&Some("property")) && cols.contains(&Some("op"))
        });
        if !is_table {
            continue;
        }
        tables += 1;
        match from_rows(&sh.rows, '\t', Some(&sh.name), &mut set) {
            Ok(r) => rules.extend(r),
            Err(p) => problems.extend(p),
        }
    }
    if !problems.is_empty() {
        return Err(RuleError { problems });
    }
    if tables == 0 {
        let names: Vec<String> = sheets.iter().map(|s| format!("{:?}", s.name)).collect();
        return Err(RuleError::one(Problem::plain(
            None,
            None,
            format!("no sheet of the workbook ({}) is a rule table: its first row names the columns, with at least Property and Predicate ({})", names.join(", "), COLUMNS.join(", ")),
        )));
    }
    if rules.is_empty() {
        return Err(RuleError::one(Problem::plain(None, None, "the workbook's rule tables have no rule: add rows under the header")));
    }
    set.insert("rules".into(), J::from(rules));
    Ok(J::Object(set))
}

/// Rows of a table (row number, cells) as rules. `sheet` names the sheet in
/// the messages; `# name: ...` lines go into `meta`.
fn from_rows(all: &[(usize, Vec<String>)], d: char, sheet: Option<&str>, meta: &mut Map<String, J>) -> Result<Vec<J>, Vec<Problem>> {
    let decimal_comma = d == ';';
    let place = |line: usize, col: Option<&str>| {
        let mut s = match sheet {
            Some(sh) => format!("sheet {sh:?}, row {line}"),
            None => format!("row {line}"),
        };
        if let Some(c) = col {
            s.push_str(", ");
            s.push_str(c);
        }
        s
    };
    // `# name: ...` and `# description: ...` lines name the set (Excel keeps them in the first cell)
    for (_, r) in all {
        let line = r.join(&d.to_string());
        if let Some(c) = line.trim_end_matches(|c: char| c == d || c.is_whitespace()).trim().strip_prefix('#') {
            if let Some((k, v)) = c.split_once(':') {
                let k = k.trim().to_lowercase();
                if (k == "name" || k == "description") && !v.trim().is_empty() {
                    meta.entry(k).or_insert(J::from(v.trim()));
                }
            }
        }
    }
    let recs: Vec<&(usize, Vec<String>)> = all.iter().filter(|(_, r)| r.iter().any(|c| !c.trim().is_empty()) && !r[0].trim_start().starts_with('#')).collect();
    let Some(((hline, head), rows)) = recs.split_first().map(|(h, r)| ((h.0, &h.1), r)) else {
        return Err(vec![Problem::plain(None, None, format!("the table is empty: its first row names the columns ({})", COLUMNS.join(", ")))]);
    };
    let cols: Vec<Option<&str>> = head.iter().map(|h| column_named(h)).collect();
    let mut problems = Vec::new();
    for (h, c) in head.iter().zip(&cols) {
        if c.is_none() && !h.trim().is_empty() {
            problems.push(Problem::plain(None, Some(&place(hline, None)), format!("unknown column {:?}{} (columns: {})", h.trim(), did_you_mean(nearest(h, COLUMNS)), COLUMNS.join(", "))));
        }
    }
    for need in ["property", "op"] {
        if !cols.contains(&Some(need)) {
            let n = if need == "op" { "Predicate" } else { "Property" };
            problems.push(Problem::plain(None, Some(&place(hline, None)), format!("the header has no {n} column (columns: {})", COLUMNS.join(", "))));
        }
    }
    for (i, c) in cols.iter().enumerate() {
        if c.is_some() && cols[..i].contains(c) {
            problems.push(Problem::plain(None, Some(&place(hline, None)), format!("two columns are {:?}: keep one", head[i].trim())));
        }
    }
    // without these the rows cannot be read; an unknown column is only reported
    if !cols.contains(&Some("property")) || !cols.contains(&Some("op")) || problems.iter().any(|p| p.message.starts_with("two columns")) {
        return Err(problems);
    }
    // `;` tables come from locales whose decimal mark is `,`
    let decimal = |s: &str| -> String {
        if decimal_comma && s.matches(',').count() == 1 && !s.contains('.') && s.replace(',', "").trim().chars().all(|c| c.is_ascii_digit() || c == '-' || c == '+') {
            s.replace(',', ".")
        } else {
            s.to_string()
        }
    };
    // a value written in quotes ('IfcDoor', "true") is the text inside
    let unquote = |s: String| -> String {
        let t = s.trim();
        let q = t.len() >= 2 && ((t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"')));
        if q { t[1..t.len() - 1].to_string() } else { s }
    };
    struct Building {
        rule: Map<String, J>,
        types: Vec<String>,
        when: Vec<J>,
        checks: Vec<J>,
        first_row: usize,
        /// A row of the rule was reported: "no CHECK row" would only repeat it.
        broken: bool,
    }
    let mut rules: Vec<Building> = Vec::new();
    let mut ids_used: FxSet<String> = FxSet::default();
    let mut last_logic = "check";
    // the rule of the row before, and the problems before it: a row reported breaks its rule
    let mut prev: Option<(usize, usize)> = None;
    for (line, r) in rows.iter().map(|x| (x.0, &x.1)) {
        if let Some((i, n)) = prev.take() {
            if problems.len() > n {
                rules[i].broken = true;
            }
        }
        let before = problems.len();
        let cell = |name: &str| cols.iter().position(|c| *c == Some(name)).and_then(|i| r.get(i)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if r.len() > head.len() && r[head.len()..].iter().any(|c| !c.trim().is_empty()) {
            problems.push(Problem::plain(None, Some(&place(line, None)), format!("{} cells, the header has {}: a value right of the last column (a comma in a value? put the value in quotes)", r.iter().rposition(|c| !c.trim().is_empty()).map_or(0, |i| i + 1), head.len())));
            continue;
        }
        let id = cell("id");
        let new_rule = match (&id, rules.last()) {
            (_, None) => true,
            (Some(id), Some(b)) => b.rule.get("id").and_then(|x| x.as_str()) != Some(id.as_str()),
            (None, Some(_)) => false,
        };
        if new_rule {
            if rules.len() == crate::rule::MAX_RULES {
                problems.push(Problem::plain(None, Some(&place(line, None)), format!("more than {} rules", crate::rule::MAX_RULES)));
                return Err(problems);
            }
            if let Some(id) = &id {
                if !ids_used.insert(id.clone()) {
                    problems.push(Problem::plain(Some(id), Some(&place(line, Some("Rule ID"))), "this rule id is used above: the rows of a rule follow one another (or leave the Rule ID empty to continue the rule above)"));
                }
            }
            let mut rule = Map::new();
            if let Some(id) = &id {
                rule.insert("id".into(), J::from(id.as_str()));
            }
            rules.push(Building { rule, types: Vec::new(), when: Vec::new(), checks: Vec::new(), first_row: line, broken: false });
            last_logic = "where";
        }
        prev = Some((rules.len() - 1, before));
        let b = rules.last_mut().expect("pushed above");
        let rid = b.rule.get("id").and_then(|x| x.as_str()).map(str::to_string);
        let rid = rid.as_deref();
        for k in ["name", "description", "severity", "message", "tags", "enabled"] {
            let Some(v) = cell(k) else { continue };
            let v = match k {
                "enabled" => match bool_of(&v) {
                    Some(x) => J::from(x),
                    None => {
                        problems.push(Problem::plain(rid, Some(&place(line, Some("Enabled"))), format!("{v:?}: use true or false")));
                        continue;
                    }
                },
                "severity" => match crate::rule::Severity::parse(&v) {
                    Some(s) => J::from(s.name()),
                    None => {
                        problems.push(Problem::plain(rid, Some(&place(line, Some("Severity"))), format!("{v:?}{}: use error, warning or info", did_you_mean(nearest(&v, &["error", "warning", "info"])))));
                        continue;
                    }
                },
                "message" => {
                    if let Err(e) = crate::rule::check_template(&v) {
                        problems.push(Problem::plain(rid, Some(&place(line, Some("Message"))), e));
                        continue;
                    }
                    J::from(v)
                }
                _ => J::from(v),
            };
            if let Some(had) = b.rule.get(k) {
                if had != &v {
                    let c = COLUMNS.iter().find(|c| column_named(c) == Some(k)).copied().unwrap_or(k);
                    problems.push(Problem::plain(rid, Some(&place(line, Some(c))), format!("{v} differs from {had} above in the same rule: give it once, on the rule's first row")));
                }
                continue;
            }
            b.rule.insert(k.to_string(), v);
        }
        let (prop, op) = (cell("property"), cell("op"));
        if prop.is_none() && op.is_none() {
            if cell("value").is_some() || cell("unit").is_some() || cell("logic").is_some() {
                problems.push(Problem::plain(rid, Some(&place(line, None)), "the row has no Property and no Predicate: fill them in (Property: OverallWidth, Predicate: at least)"));
            }
            continue;
        }
        // `WHERE Class equals IfcDoor`, `in list IfcWall; IfcSlab`, `like IfcWall*`: the types
        let class = prop.as_deref().map(|p| {
            let mut n = p.to_lowercase();
            n.retain(|c| c.is_alphanumeric());
            // not `Type` (the type object) nor `Category` (Revit's): the IFC class
            matches!(n.as_str(), "class" | "ifcclass" | "entity" | "ifcentity")
        });
        let logic_cell = cell("logic");
        let logic = match logic_cell.as_deref().map(str::to_lowercase) {
            // no logic: a class row chooses, the first other row checks
            None if class == Some(true) && b.checks.is_empty() => "where",
            None if b.checks.is_empty() && b.when.is_empty() => "check",
            None => last_logic,
            Some(l) => match l.as_str() {
                "where" | "if" | "when" | "filter" | "for" => "where",
                "and" | "also" | "&" => {
                    if b.checks.is_empty() {
                        "where"
                    } else {
                        "check"
                    }
                }
                "check" | "then" | "must" | "require" | "requires" | "assert" => "check",
                _ => {
                    problems.push(Problem::plain(rid, Some(&place(line, Some("Logic"))), format!("{:?}{}: use WHERE (choose the elements), AND (one more condition) or CHECK (what they must have)", logic_cell.as_deref().unwrap_or(&l), did_you_mean(nearest(&l, &["WHERE", "AND", "CHECK"])))));
                    continue;
                }
            },
        };
        if logic == "where" && !b.checks.is_empty() {
            problems.push(Problem::plain(rid, Some(&place(line, Some("Logic"))), "a WHERE row after a CHECK: the rows that choose the elements come first (or start a new rule with a new Rule ID)"));
            continue;
        }
        last_logic = logic;
        let value = cell("value").map(|v| unquote(decimal(&v)));
        let op_kind = op.as_deref().and_then(Predicate::named);
        if class == Some(true) && matches!(op_kind, Some(Predicate::Eq | Predicate::In | Predicate::Like)) {
            if logic != "where" {
                problems.push(Problem::plain(rid, Some(&place(line, Some("Logic"))), "the class chooses the elements: make this row a WHERE row (CHECK Class ... is not a check)"));
                continue;
            }
            let v = value.clone().unwrap_or_default();
            let ts = if op_kind == Some(Predicate::Eq) { vec![v] } else { list(&J::from(v)) };
            if ts.is_empty() || ts.iter().any(|t| t.is_empty()) {
                problems.push(Problem::plain(rid, Some(&place(line, Some("Value"))), "empty: the class, such as IfcDoor (or IfcWall; IfcSlab with in list)"));
                continue;
            }
            let mut ok = true;
            for t in &ts {
                let starts = t.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("ifc"));
                if !starts || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '*' || c == '?' || c == '_') {
                    let guess = format!("Ifc{}", t.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
                    problems.push(Problem::plain(rid, Some(&place(line, Some("Value"))), format!("{t:?} is not an IFC class name (IfcDoor, IfcWall*, ...){}", if starts { String::new() } else { format!(" (did you mean {guess:?}?)") })));
                    ok = false;
                }
            }
            if ok {
                b.types.extend(ts);
            }
            continue;
        }
        let mut c = Map::new();
        if let Some(p) = &prop {
            c.insert("property".into(), J::from(p.as_str()));
        }
        if let Some(o) = &op {
            c.insert("op".into(), J::from(o.as_str()));
        }
        if let Some(v) = value {
            c.insert("value".into(), J::from(v));
        }
        if let Some(u) = cell("unit") {
            c.insert("unit".into(), J::from(u));
        }
        if let Some(t) = cell("tolerance") {
            c.insert("tolerance".into(), J::from(decimal(&t)));
        }
        // the condition is checked here, so that its mistake names the row and the column
        if let Err((col, e)) = condition(&J::Object(c.clone())) {
            let col = col.name(true);
            problems.push(Problem::plain(rid, Some(&place(line, (!col.is_empty()).then_some(col))), e));
            continue;
        }
        c.insert("row".into(), J::from(place(line, None)));
        if logic == "where" {
            b.when.push(J::Object(c));
        } else {
            b.checks.push(J::Object(c));
        }
    }
    if let Some((i, n)) = prev {
        if problems.len() > n {
            rules[i].broken = true;
        }
    }
    let mut out = Vec::new();
    for b in rules {
        let mut r = b.rule;
        if b.checks.is_empty() && !b.broken {
            let id = r.get("id").and_then(|x| x.as_str()).map(str::to_string);
            problems.push(Problem::plain(id.as_deref(), Some(&place(b.first_row, None)), "the rule has no CHECK row: add one (CHECK, OverallWidth, at least, 813, mm)"));
            continue;
        }
        if !b.types.is_empty() {
            r.insert("types".into(), J::from(b.types));
        }
        if !b.when.is_empty() {
            r.insert("if".into(), J::from(b.when));
        }
        r.insert("check".into(), J::from(b.checks));
        out.push(J::Object(r));
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(c: J) -> String {
        condition(&c).map(|c| c.check).unwrap_or_else(|e| panic!("{}", e.1))
    }

    #[test]
    fn conditions_become_formulas() {
        assert_eq!(check(json!({"property": "OverallWidth", "op": "at least", "value": 813, "unit": "mm"})), "convert(num([OverallWidth]), 'mm') >= 813");
        assert_eq!(check(json!({"property": "OverallWidth", "op": ">=", "value": "813 mm"})), "convert(num([OverallWidth]), 'mm') >= 813");
        assert_eq!(check(json!({"property": "Pset_DoorCommon.FireRating", "op": "exists"})), "exists([Pset_DoorCommon].[FireRating])");
        assert_eq!(check(json!({"property": "Identity Data.Mark", "op": "not exists"})), "not(exists([Identity Data].[Mark]))");
        assert_eq!(check(json!({"property": "@host.Name", "op": "contains", "value": "Wall"})), "contains(lower(text([host].[Name])), 'wall')");
        assert_eq!(check(json!({"property": "@materials.Name", "op": "in list", "value": "Concrete; Steel"})), "any([materials], lower(text([Name])) in ('concrete', 'steel'))");
        assert_eq!(check(json!({"property": "@materials", "op": "exists"})), "count([materials]) > 0");
        assert_eq!(check(json!({"property": "Name", "op": "matches", "value": r"D-\d{3}"})), r"matches(text([Name]), '^(?:D-\d{3})$')");
        assert_eq!(check(json!({"property": "Name", "op": "like", "value": "D-*"})), r"matches(text([Name]), '(?i)^D\-.*$')");
        assert_eq!(check(json!({"property": "Tag", "op": "not in list", "value": ["A", "B"]})), "not(lower(text([Tag])) in ('a', 'b'))");
        assert_eq!(check(json!({"property": "IsExternal", "op": "equals", "value": "yes"})), "bool([IsExternal]) == true");
        assert_eq!(check(json!({"property": "[OverallWidth] + [OverallHeight]", "op": "equals", "value": 2000, "unit": "mm", "tolerance": 1})), "approx(convert(num(([OverallWidth] + [OverallHeight])), 'mm'), 2000, 1)");
        assert_eq!(check(json!({"property": "Height", "op": "between", "value": "2000..2400", "unit": "mm"})), "(convert(num([Height]), 'mm') >= 2000 and convert(num([Height]), 'mm') <= 2400)");
        assert_eq!(check(json!({"property": "Name", "op": "unique"})), "is_unique([Name])");
        assert_eq!(check(json!({"property": "Pset_DoorCommon.FireRating", "op": "equals property", "value": "@host.Pset_WallCommon.FireRating"})), "same([Pset_DoorCommon].[FireRating], [host].[Pset_WallCommon].[FireRating])");
        assert_eq!(check(json!({"op": "formula", "value": "[A] > [B]"})), "([A] > [B])");
    }

    #[test]
    fn bad_conditions_say_why() {
        let e = |c: J| condition(&c).err().unwrap_or_else(|| panic!("{c} should fail")).1;
        assert!(e(json!({"property": "A", "op": "at leest", "value": 1})).contains("unknown predicate"));
        assert!(e(json!({"property": "A", "op": "at least", "value": "wide"})).contains("needs a number"));
        assert!(e(json!({"property": "A", "op": "at least", "value": 1, "unit": "furlong"})).contains("unknown unit"));
        assert!(e(json!({"property": "@hots.Name", "op": "exists"})).contains("unknown relation"));
        assert!(e(json!({"property": "A", "op": "between", "value": "9..1"})).contains("above"));
        assert!(e(json!({"property": "A", "op": "matches", "value": "(("})).contains("pattern"));
        assert!(e(json!({"property": "A", "op": "exists", "vaule": 1})).contains("unknown key"));
        assert!(e(json!({"property": "A", "op": "equals", "value": "x", "unit": "mm"})).contains("unit goes with numbers"));
    }

    #[test]
    fn tables_read_as_rule_sets() {
        let t = "# name: Doors\t\t\n# description: sizes and marks\n\
                 Rule ID\tRule name\tSeverity\tLogic\tProperty\tPredicate\tValue\tUnit\n\
                 D-01\tDoor sizes\twarning\tWHERE\tClass\tequals\tIfcDoor\t\n\
                 \t\t\tAND\tPset_DoorCommon.IsExternal\tequals\ttrue\t\n\
                 \t\t\tCHECK\tOverallWidth\tat least\t813\tmm\n\
                 \t\t\tAND\tOverallHeight\tat most\t2400\tmm\n\
                 # a comment\n\
                 D-02\tMarks\t\tWHERE\tClass\tin list\tIfcDoor; IfcWindow\t\n\
                 D-02\t\t\tCHECK\tTag\tmatches\tD-\\d+\t\n";
        let d = delimiter(t).expect("a table");
        let j = from_table(t, d).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((j["name"].as_str(), j["description"].as_str()), (Some("Doors"), Some("sizes and marks")));
        let r = &j["rules"];
        assert_eq!(r[0]["id"], "D-01");
        assert_eq!(r[0]["severity"], "warning");
        assert_eq!(r[0]["types"], json!(["IfcDoor"]));
        assert_eq!(r[0]["if"].as_array().map(Vec::len), Some(1));
        assert_eq!(r[0]["check"].as_array().map(Vec::len), Some(2));
        assert_eq!(r[1]["types"], json!(["IfcDoor", "IfcWindow"]));
        assert_eq!(r[1]["check"][0]["value"], "D-\\d+");
    }

    #[test]
    fn tables_without_a_logic_column() {
        let t = "Rule ID,Property,Predicate,Value
A,Class,equals,IfcDoor
A,Width,at least,1
A,Tag,exists,
B,Name,exists,
";
        let j = from_table(t, ',').unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(j["rules"][0]["types"], json!(["IfcDoor"]));
        assert_eq!(j["rules"][0]["check"].as_array().map(Vec::len), Some(2));
        assert_eq!(j["rules"][1]["check"].as_array().map(Vec::len), Some(1));
        // `Type` is the type object, not the class
        let t = "Logic,Property,Predicate,Value
WHERE,Type,equals,Basic Wall
CHECK,Name,exists,
";
        let j = from_table(t, ',').unwrap();
        assert!(j["rules"][0].get("types").is_none());
        assert_eq!(check(json!({"property": "OverallWidth", "op": "equals", "value": "1000 mm"})), "if(num([OverallWidth]) is null, lower(text([OverallWidth])) in ('1000 mm'), approx(convert(num([OverallWidth]), 'mm'), 1000, 0.001))");
    }

    #[test]
    fn csv_quotes_and_decimal_commas() {
        let t = "Rule ID;Logic;Property;Predicate;Value;Unit\nW;CHECK;Width;at least;0,8;m\nN;CHECK;Name;in list;\"a;b\";\n";
        let j = from_table(t, delimiter(t).unwrap()).unwrap();
        assert_eq!(j["rules"][0]["check"][0]["value"], "0.8");
        assert_eq!(j["rules"][1]["check"][0]["value"], "a;b");
        let t = "Rule ID,Logic,Property,Predicate,Value\nM,CHECK,Name,in list,\"Door, single\"\n";
        assert_eq!(from_table(t, delimiter(t).unwrap()).unwrap()["rules"][0]["check"][0]["value"], "Door, single");
    }

    #[test]
    fn table_problems_name_the_row() {
        let t = "Rule ID,Logic,Property,Predicate,Value\nA,CHECK,Width,at least,1\nA,WHERE,Class,equals,IfcDoor\nB,WHERE,Class,equals,IfcWall\nC,MAYBE,Name,exists,\n";
        let e = from_table(t, ',').unwrap_err().to_string();
        assert!(e.contains("row 3") && e.contains("after a CHECK"), "{e}");
        assert!(e.contains("row 4") && e.contains("no CHECK row"), "{e}");
        assert!(e.contains("row 5, Logic: \"MAYBE\"") && e.contains("use WHERE"), "{e}");
        // broken tables are errors, never panics
        for t in ["Logic,Property,Predicate
", "Logic,Property,Predicate
CHECK", "Logic,Property,Predicate
\"CHECK,Name", "Logic,Property,Predicate
,,
,,,,,,,
CHECK,Name,exists,extra,cells", "Logic	Property	Predicate
CHECK	@	exists
CHECK	a..b	equals property
CHECK		formula"] {
            let _ = crate::rule::RuleSet::parse(t);
        }
        let e = crate::rule::RuleSet::parse("Logic,Property,Predicate
CHECK,Name,exists,extra,cells").unwrap_err().to_string();
        assert!(e.contains("row 2") && e.contains("right of the last column"), "{e}");
        assert_eq!(delimiter("IfcDoor: exists([Tag])"), None);
        assert_eq!(delimiter("[a], [b], [c] == 1"), None);
    }

    #[test]
    fn mistakes_say_where_and_how_to_fix() {
        let t = "Rule ID,Severity,Logic,Property,Predicate,Value,Unit,Mesage
M1,high,WHERE,Class,equals,Door,,
,,CHECK,OverallWidth,at leest,813,mm,
M2,,CHECK,OverallWidth,at least,wide,mm,
M3,,CHECK,OverallHeight,at most,2400,milimeter,
,,AND,@hots.Name,exists,,,
M4,,CHECK,lenn([Name]) + 1,greater than,3,,
M5,,CHEK,Name,exists,yes,,
M6,,CHECK,Tag,matches,D-(\\d+,,
M7,,CHECK,Tag,exists,,,
M8,,CHECK,Name,equals,'D 01',,
M7,,CHECK,Name,exists,,,
";
        let e = from_table(t, ',').unwrap_err();
        let all = e.to_string();
        let has = |row: &str, col: &str, text: &str| {
            let p = format!("{row}, {col}: ");
            assert!(e.problems.iter().any(|x| x.to_string().contains(&p) && x.to_string().contains(text)), "no {p}..{text} in\n{all}");
        };
        assert!(all.contains("row 1: unknown column \"Mesage\" (did you mean \"Message\"?)"), "{all}");
        has("row 2", "Severity", "use error, warning or info");
        has("row 2", "Value", "did you mean \"IfcDoor\"?");
        has("row 3", "Predicate", "did you mean \"at least\"?");
        has("row 4", "Value", "needs a number, not \"wide\"");
        has("row 5", "Unit", "did you mean \"mm\"?");
        has("row 6", "Property", "did you mean \"@host\"?");
        has("row 7", "Property", "did you mean \"len\"?");
        assert!(all.contains("lenn([Name]) + 1\n  ^^^^"), "the caret points at the cell's text:\n{all}");
        has("row 8", "Logic", "did you mean \"CHECK\"?");
        has("row 9", "Value", "unclosed group");
        has("row 12", "Rule ID", "used above");
        // a row reported does not also say "no CHECK row"
        assert!(!all.contains("no CHECK row"), "{all}");
        // a quoted value is the text inside
        let ok = from_table("Rule ID,Logic,Property,Predicate,Value\nQ,CHECK,Name,equals,'D 01'\n", ',').unwrap();
        let set = crate::rule::RuleSet::from_json(&ok).unwrap();
        assert!(set.rules[0].check.src.contains("'d 01'") || set.rules[0].check.src.contains("'D 01'"), "{}", set.rules[0].check.src);
        // exists with a value says to use equals
        let e = from_table("Logic,Property,Predicate,Value\nCHECK,Name,exists,yes\n", ',').unwrap_err().to_string();
        assert!(e.contains("row 2, Value: exists takes no value") && e.contains("\"equals\""), "{e}");
        // a header without Property says which columns there are
        let e = from_table("Rule,Logic,Field name,Predicate\nA,CHECK,Name,exists\n", ',').unwrap_err().to_string();
        assert!(e.contains("no Property column"), "{e}");
    }

    #[test]
    fn rule_files_as_bytes() {
        use crate::rule::RuleSet;
        let csv = "Rule ID,Logic,Property,Predicate,Value\nA,CHECK,Name,not contains,Café\n";
        let mut u16 = vec![0xFF, 0xFE];
        u16.extend(csv.encode_utf16().flat_map(|u| u.to_le_bytes()));
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend(csv.as_bytes());
        let cp: Vec<u8> = csv.chars().map(|c| if c == 'é' { 0xE9 } else { c as u8 }).collect();
        for b in [csv.as_bytes().to_vec(), u16, bom, cp] {
            let set = RuleSet::parse_bytes(&b).unwrap_or_else(|e| panic!("{e}"));
            assert!(set.rules[0].check.src.contains("café"), "{}", set.rules[0].check.src);
        }
        for (b, says) in [(&b""[..], "empty"), (b"  \n", "empty"), (b"# a comment\n", "no rule"), (&[0xD0, 0xCF, 0x11, 0xE0, 0, 0][..], ".xls"), (&[0u8, 1, 2, 3, 4, 5, 6, 7][..], "not a text file"), (b"PK\x03\x04broken", "workbook")] {
            let e = RuleSet::parse_bytes(b).unwrap_err().to_string();
            assert!(e.contains(says), "{says}: {e}");
        }
    }
}
