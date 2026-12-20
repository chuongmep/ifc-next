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

/// From the formula of a value to the formula of a test on it.
type Test = Box<dyn Fn(&str) -> String>;

/// What a predicate asks of the value.
struct ValueTest {
    /// Of a negative predicate, the test of its positive one.
    formula: Test,
    /// The test in words (`at least 813`).
    words: String,
    /// Values such as `30 min` may also be the text of a label: compared as
    /// text where the model has no number.
    or_text: bool,
}

impl ValueTest {
    fn new(formula: impl Fn(&str) -> String + 'static, words: impl Into<String>) -> ValueTest {
        ValueTest { formula: Box::new(formula), words: words.into(), or_text: false }
    }
}

/// One condition, built.
pub(crate) struct Condition {
    /// True passes, false fails, null: no value.
    pub check: String,
    /// What it asks, in words (`OverallWidth must be at least 813 mm`).
    pub description: String,
    /// Formula of the value shown after a failure (` (is 800 mm)`).
    pub value_formula: Option<String>,
}

const CONDITION_KEYS: &[&str] = &["property", "field", "parameter", "op", "predicate", "operator", "condition", "value", "values", "unit", "tolerance", "row"];

/// One condition from `{"property": ..., "op": ..., "value": ..., "unit": ..., "tolerance": ...}`.
pub(crate) fn condition(c: &J) -> CondResult<Condition> {
    let object = condition_object(c)?;
    let (op, op_name) = read_predicate(object)?;
    let value = given(object, &["value", "values"]).cloned().unwrap_or(J::Null);
    let property = given(object, &["property", "field", "parameter"]).and_then(text_of).unwrap_or_default();
    if op == Predicate::Formula {
        return formula_condition(&value, property);
    }
    if matches!(op, Predicate::Exists | Predicate::NotExists | Predicate::Unique) && has_value(&value) {
        let v = text_of(&value).unwrap_or_else(|| value.to_string());
        return Err((Col::Value, format!("{op_name} takes no value; to compare with {v:?} use \"equals\" (or \"in list\", \"at least\", ...)")));
    }
    let path = parse_path(&property).map_err(|e| (Col::Property, e))?;
    let mut input = ConditionInput { op, op_name, value, unit: read_unit(object)?, tolerance: read_tolerance(object)? };
    let test = input.test(&path)?;
    Ok(Condition { check: input.check(&path, &test), description: input.description(&property, &test), value_formula: input.value_formula(&path, &test) })
}

/// The object of a condition, when it has only the keys of one.
fn condition_object(c: &J) -> CondResult<&Map<String, J>> {
    let J::Object(object) = c else { return Err((Col::Whole, "a condition is an object: {\"property\": \"OverallWidth\", \"op\": \"at least\", \"value\": 813, \"unit\": \"mm\"}".into())) };
    match object.keys().find(|k| !CONDITION_KEYS.contains(&k.as_str())) {
        Some(k) => Err((Col::Whole, format!("unknown key {k:?}{} in a condition (use property, op, value, unit, tolerance)", did_you_mean(nearest(k, CONDITION_KEYS))))),
        None => Ok(object),
    }
}

/// The value of the first of these keys there is; `null` is the same as no value.
fn given<'a>(object: &'a Map<String, J>, names: &[&str]) -> Option<&'a J> {
    names.iter().find_map(|name| object.get(*name)).filter(|v| !v.is_null())
}

/// Whether `v` is more than `null` or blank text.
fn has_value(v: &J) -> bool {
    match v {
        J::Null => false,
        J::String(s) => !s.trim().is_empty(),
        _ => true,
    }
}

/// The predicate, and its name as written.
fn read_predicate(object: &Map<String, J>) -> CondResult<(Predicate, String)> {
    let Some(name) = given(object, &["op", "predicate", "operator", "condition"]).and_then(text_of).filter(|s| !s.is_empty()) else {
        return Err((Col::Op, format!("empty: the predicate is one of {OPS}")));
    };
    match Predicate::named(&name) {
        Some(op) => Ok((op, name)),
        None => Err((Col::Op, format!("unknown predicate {name:?}{}: use {OPS}", did_you_mean(nearest(&name, OP_NAMES))))),
    }
}

fn read_unit(object: &Map<String, J>) -> CondResult<Option<String>> {
    let Some(unit) = given(object, &["unit"]).and_then(text_of).filter(|s| !s.is_empty()) else { return Ok(None) };
    if crate::units::unit(&unit).is_none() {
        return Err((Col::Unit, format!("unknown unit {unit:?}{} (use {})", did_you_mean(unit_guess(&unit)), UNIT_NAMES.join(", "))));
    }
    Ok(Some(unit))
}

fn read_tolerance(object: &Map<String, J>) -> CondResult<Option<f64>> {
    let Some(t) = given(object, &["tolerance"]).filter(|t| has_value(t)) else { return Ok(None) };
    match number(t) {
        Some((x, _)) if x >= 0.0 => Ok(Some(x)),
        _ => Err((Col::Tolerance, format!("{} is not a number >= 0 (in the unit of the value: 1 for 1 mm)", text_of(t).unwrap_or_else(|| t.to_string())))),
    }
}

/// The condition of the predicate `formula`: its value, or else its property, is the check.
fn formula_condition(value: &J, property: String) -> CondResult<Condition> {
    let formula = text_of(value).filter(|s| !s.is_empty()).unwrap_or(property);
    if formula.is_empty() {
        return Err((Col::Value, "the formula predicate takes the formula as its value: [OverallWidth] + [OverallHeight] == 2000".into()));
    }
    compiles(&formula).map_err(|e| (Col::Value, e))?;
    Ok(Condition { check: format!("({formula})"), description: formula, value_formula: None })
}

/// The formula of `x` as a number, in `unit`.
fn number_formula(x: &str, unit: Option<&str>) -> String {
    match unit {
        Some(u) => format!("convert(num({x}), {})", text_literal(u)),
        None => format!("num({x})"),
    }
}

/// The items as text literals in lower case, separated by commas.
fn lower_literals(items: &[String]) -> String {
    items.iter().map(|s| text_literal(&s.to_lowercase())).collect::<Vec<_>>().join(", ")
}

/// A predicate and what it compares the property with.
struct ConditionInput {
    op: Predicate,
    /// The predicate as written, for the messages.
    op_name: String,
    value: J,
    /// The unit given, or that of the first value written with one (`813 mm`).
    unit: Option<String>,
    tolerance: Option<f64>,
}

impl ConditionInput {
    /// The test of the predicate, or of its positive one.
    fn test(&mut self, path: &Path) -> CondResult<ValueTest> {
        match self.op.positive().unwrap_or(self.op) {
            Predicate::Exists | Predicate::NotExists => Ok(ValueTest::new(|x| format!("exists({x})"), "")),
            Predicate::Gt => self.comparison(">", "more than"),
            Predicate::Ge => self.comparison(">=", "at least"),
            Predicate::Lt => self.comparison("<", "less than"),
            Predicate::Le => self.comparison("<=", "at most"),
            Predicate::Between => self.between(),
            Predicate::Eq => self.one_of(text_of(&self.value).into_iter().collect()),
            Predicate::In => self.one_of(list(&self.value)),
            Predicate::Contains => self.text_part("contains", "contain"),
            Predicate::StartsWith => self.text_part("starts_with", "start with"),
            Predicate::EndsWith => self.text_part("ends_with", "end with"),
            Predicate::Matches => {
                let pattern = self.text_value("a pattern")?;
                text_matches(&format!("^(?:{pattern})$"), &pattern, "match")
            }
            Predicate::Like => {
                let pattern = self.text_value("a pattern")?;
                text_matches(&wildcard(&pattern), &pattern, "look like")
            }
            Predicate::EqProp => self.equal_to_property(),
            Predicate::Unique if path.many() => Err((Col::Property, "unique compares one value per element, not a list".into())),
            Predicate::Unique => Ok(ValueTest::new(|x| format!("is_unique({x})"), "unique")),
            Predicate::Ne | Predicate::NotIn | Predicate::NotContains | Predicate::Formula => unreachable!("handled above"),
        }
    }

    /// The number `v` in the unit, or with its own: `813 mm`, which sets the unit.
    fn number(&mut self, v: &J, what: &str) -> CondResult<f64> {
        let Some((x, own_unit)) = number(v) else {
            let shown = text_of(v).unwrap_or_else(|| v.to_string());
            let hint = if shown.is_empty() || v.is_null() {
                " (the value is empty)"
            } else if shown.contains(',') {
                " (write the decimal mark as a point: 0.8)"
            } else {
                ""
            };
            return Err((Col::Value, format!("{} needs a number, not {shown:?}{hint}", self.op_name)));
        };
        let Some(own_unit) = own_unit else { return Ok(x) };
        match &self.unit {
            None => self.unit = Some(own_unit),
            Some(unit) if crate::units::unit(unit) == crate::units::unit(&own_unit) => {}
            Some(unit) => return Err((Col::Value, format!("{what} is in {own_unit}, the unit is {unit}"))),
        }
        Ok(x)
    }

    /// The value as text, which may not be empty.
    fn text_value(&self, what: &str) -> CondResult<String> {
        text_of(&self.value).filter(|s| !s.is_empty()).ok_or_else(|| (Col::Value, format!("empty: {} needs {what}", self.op_name)))
    }

    fn comparison(&mut self, operator: &'static str, words: &str) -> CondResult<ValueTest> {
        let limit = self.number(&self.value.clone(), "the value")?;
        let tolerance = self.tolerance.unwrap_or(0.0);
        let bound = if operator.starts_with('>') { limit - tolerance } else { limit + tolerance };
        let unit = self.unit.clone();
        let formula = move |x: &str| format!("{} {operator} {}", number_formula(x, unit.as_deref()), number_literal(bound));
        Ok(ValueTest::new(formula, format!("{words} {}", number_literal(limit))))
    }

    fn between(&mut self) -> CondResult<ValueTest> {
        let limits: Vec<J> = match &self.value {
            J::String(s) if s.contains("..") => s.splitn(2, "..").map(|x| J::from(x.trim())).collect(),
            v => list(v).into_iter().map(J::from).collect(),
        };
        let [low, high] = limits.as_slice() else { return Err((Col::Value, "between takes two values: 800..1200 (or 800; 1200)".into())) };
        let (low, high) = (self.number(low, "the low value")?, self.number(high, "the high value")?);
        if low > high {
            return Err((Col::Value, format!("between {low} and {high}: the low value is above the high one")));
        }
        let tolerance = self.tolerance.unwrap_or(0.0);
        let unit = self.unit.clone();
        let formula = move |x: &str| {
            let v = number_formula(x, unit.as_deref());
            format!("({v} >= {} and {v} <= {})", number_literal(low - tolerance), number_literal(high + tolerance))
        };
        Ok(ValueTest::new(formula, format!("between {} and {}", number_literal(low), number_literal(high))))
    }

    /// The value is one of `items`: as numbers, as yes or no, or else as text.
    fn one_of(&mut self, items: Vec<String>) -> CondResult<ValueTest> {
        if items.is_empty() {
            return Err((Col::Value, format!("empty: {} needs a value", self.op_name)));
        }
        if items.iter().all(|s| number_with_unit(s).is_some()) {
            return self.one_of_numbers(&items);
        }
        let all = items.join(", ");
        if let Some(wanted) = items.iter().map(|s| bool_of(s)).collect::<Option<Vec<bool>>>() {
            let both = wanted.contains(&true) && wanted.contains(&false);
            let formula = move |x: &str| if both { format!("exists(bool({x}))") } else { format!("bool({x}) == {}", wanted[0]) };
            return Ok(ValueTest::new(formula, self.list_in_words(&all)));
        }
        if self.unit.is_some() {
            return Err((Col::Unit, format!("a unit goes with numbers; {all:?} is text (leave the unit empty)")));
        }
        let quoted: Vec<String> = items.iter().map(|s| format!("'{s}'")).collect();
        let lower = lower_literals(&items);
        Ok(ValueTest::new(move |x| format!("lower(text({x})) in ({lower})"), self.list_in_words(&quoted.join(", "))))
    }

    fn one_of_numbers(&mut self, items: &[String]) -> CondResult<ValueTest> {
        let or_text = self.unit.is_none() && items.iter().any(|s| parse_number(s).is_none());
        let mut wanted = Vec::new();
        for s in items {
            wanted.push(self.number(&J::from(s.as_str()), "a value")?);
        }
        let lower = lower_literals(items);
        let (unit, tolerance) = (self.unit.clone(), self.tolerance);
        let formula = move |x: &str| {
            let v = number_formula(x, unit.as_deref());
            let equal = |n: &f64| format!("approx({v}, {}, {})", number_literal(*n), number_literal(tolerance.unwrap_or(1e-6 * n.abs().max(1.0))));
            let numbers = match wanted.as_slice() {
                [n] => equal(n),
                all => format!("or({})", all.iter().map(equal).collect::<Vec<_>>().join(", ")),
            };
            if or_text { format!("if(num({x}) is null, lower(text({x})) in ({lower}), {numbers})") } else { numbers }
        };
        Ok(ValueTest { or_text, ..ValueTest::new(formula, self.list_in_words(&items.join(", "))) })
    }

    fn list_in_words(&self, items: &str) -> String {
        match self.op {
            Predicate::In | Predicate::NotIn => format!("one of {items}"),
            _ => items.to_string(),
        }
    }

    /// `function(value, text)`, without case.
    fn text_part(&self, function: &'static str, words: &str) -> CondResult<ValueTest> {
        let part = self.text_value("a value")?;
        let lower = text_literal(&part.to_lowercase());
        Ok(ValueTest::new(move |x| format!("{function}(lower(text({x})), {lower})"), format!("{words} '{part}'")))
    }

    fn equal_to_property(&self) -> CondResult<ValueTest> {
        let other = text_of(&self.value).filter(|s| !s.is_empty()).ok_or((Col::Value, "empty: equals property takes the other property as its value (@host.Pset_WallCommon.FireRating)".to_string()))?;
        let path = parse_path(&other).map_err(|e| (Col::Value, e))?;
        let Some(y) = path.single() else { return Err((Col::Value, format!("{other}: equals property compares with one value, not a list"))) };
        let unit = self.unit.clone();
        let tolerance = self.tolerance.map(number_literal).or_else(|| unit.is_some().then(|| "1e-6".to_string()));
        let formula = move |x: &str| match &tolerance {
            Some(t) => format!("approx({}, {}, {t})", number_formula(x, unit.as_deref()), number_formula(&y, unit.as_deref())),
            None => format!("same({x}, {y})"),
        };
        Ok(ValueTest::new(formula, format!("equal {other}")))
    }

    fn check(&self, path: &Path, test: &ValueTest) -> String {
        let check = path.build(&*test.formula, matches!(self.op, Predicate::Exists | Predicate::NotExists));
        if self.op == Predicate::NotExists || self.op.positive().is_some() {
            return format!("not({check})");
        }
        check
    }

    /// The condition in words.
    fn description(&self, property: &str, test: &ValueTest) -> String {
        let words = &test.words;
        let unit = self.unit.as_deref().map(|u| format!(" {u}")).unwrap_or_default();
        let tolerance = self.tolerance.filter(|t| *t > 0.0).map(|t| format!(" (± {}{unit})", number_literal(t))).unwrap_or_default();
        // a value written with its unit already says it
        let unit = if test.or_text { String::new() } else { unit };
        match self.op {
            Predicate::Exists => format!("{property} is required"),
            Predicate::NotExists => format!("{property} must be empty"),
            Predicate::Unique => format!("{property} must be unique"),
            Predicate::Eq | Predicate::In | Predicate::Gt | Predicate::Ge | Predicate::Lt | Predicate::Le | Predicate::Between => format!("{property} must be {words}{unit}{tolerance}"),
            Predicate::Ne | Predicate::NotIn => format!("{property} must not be {words}{unit}"),
            Predicate::NotContains => format!("{property} must not {words}"),
            _ => format!("{property} must {words}{tolerance}"),
        }
    }

    /// The formula of the value a failure shows, when there is one value.
    fn value_formula(&self, path: &Path, test: &ValueTest) -> Option<String> {
        if self.op == Predicate::NotExists {
            return None;
        }
        let x = path.single()?;
        let mut value = match &self.unit {
            Some(unit) => format!("text(round({}, 6)) & ' {unit}'", number_formula(&x, Some(unit))),
            None => format!("text({x})"),
        };
        if test.or_text {
            value = format!("if(num({x}) is null, text({x}), {value})");
        }
        Some(format!("if(exists({x}), ' (is ' & {value} & ')', ' (missing)')"))
    }
}

/// The text matches `regex`, made from the pattern as `written`.
fn text_matches(regex: &str, written: &str, words: &str) -> CondResult<ValueTest> {
    regex::Regex::new(regex).map_err(|e| (Col::Value, format!("pattern '{written}' is not a valid regular expression: {}", e.to_string().lines().last().unwrap_or("").trim_start_matches("error: "))))?;
    let regex = text_literal(regex);
    Ok(ValueTest::new(move |x| format!("matches(text({x}), {regex})"), format!("{words} {written}")))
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

/// Whether a row holds anything but a comment.
fn is_content(cells: &[String]) -> bool {
    cells.iter().any(|c| !c.trim().is_empty()) && !cells[0].trim_start().starts_with('#')
}

/// `# name: ...` and `# description: ...` lines name the set (Excel keeps them in the first cell).
fn read_set_names(all: &[(usize, Vec<String>)], delimiter: char, meta: &mut Map<String, J>) {
    for (_, cells) in all {
        let line = cells.join(&delimiter.to_string());
        let Some(comment) = line.trim_end_matches(|c: char| c == delimiter || c.is_whitespace()).trim().strip_prefix('#') else { continue };
        let Some((key, text)) = comment.split_once(':') else { continue };
        let key = key.trim().to_lowercase();
        if (key == "name" || key == "description") && !text.trim().is_empty() {
            meta.entry(key).or_insert(J::from(text.trim()));
        }
    }
}

/// Rows of a table (row number, cells) as rules. `sheet` names the sheet in
/// the messages; `# name: ...` lines go into `meta`.
fn from_rows(all: &[(usize, Vec<String>)], delimiter: char, sheet: Option<&str>, meta: &mut Map<String, J>) -> Result<Vec<J>, Vec<Problem>> {
    read_set_names(all, delimiter, meta);
    let mut rows = all.iter().filter(|(_, cells)| is_content(cells)).map(|(line, cells)| Row { line: *line, cells });
    let Some(header) = rows.next() else {
        return Err(vec![Problem::plain(None, None, format!("the table is empty: its first row names the columns ({})", COLUMNS.join(", ")))]);
    };
    // `;` tables come from locales whose decimal mark is `,`
    let mut table = Table::new(header, sheet, delimiter == ';')?;
    for row in rows {
        table.read_row(&row)?;
    }
    table.finish()
}

/// One row of a table.
struct Row<'t> {
    line: usize,
    cells: &'t [String],
}

/// Which part of its rule a row is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowPart {
    /// The row chooses elements.
    Where,
    /// The row is a check.
    Check,
}

/// A rule whose rows are being read.
struct RuleRows {
    /// The JSON keys of the rule as a whole: id, name, severity, ...
    fields: Map<String, J>,
    types: Vec<String>,
    when: Vec<J>,
    checks: Vec<J>,
    first_row: usize,
    /// A row of the rule was reported: "no CHECK row" would only repeat it.
    broken: bool,
}

impl RuleRows {
    fn id(&self) -> Option<&str> {
        self.fields.get("id").and_then(J::as_str)
    }
}

/// A table being read: its columns, and the rules so far (the last one goes on).
struct Table<'t> {
    sheet: Option<&'t str>,
    decimal_comma: bool,
    header: &'t [String],
    columns: Vec<Option<&'static str>>,
    rules: Vec<RuleRows>,
    ids_used: FxSet<String>,
    /// The part of the row before: a row with an empty Logic cell continues it.
    last_part: RowPart,
    problems: Vec<Problem>,
}

impl<'t> Table<'t> {
    /// A table with this header, unless the rows cannot be read with it.
    fn new(header: Row<'t>, sheet: Option<&'t str>, decimal_comma: bool) -> Result<Table<'t>, Vec<Problem>> {
        let columns = header.cells.iter().map(|h| column_named(h)).collect();
        let mut table = Table { sheet, decimal_comma, header: header.cells, columns, rules: Vec::new(), ids_used: FxSet::default(), last_part: RowPart::Check, problems: Vec::new() };
        // an unknown column is only reported, the rows can be read without it
        table.report_unknown_columns(header.line);
        let unknown = table.problems.len();
        table.report_missing_columns(header.line);
        table.report_repeated_columns(header.line);
        if table.problems.len() > unknown {
            return Err(table.problems);
        }
        Ok(table)
    }

    fn report_unknown_columns(&mut self, line: usize) {
        for (name, column) in self.header.iter().zip(self.columns.clone()) {
            if column.is_none() && !name.trim().is_empty() {
                self.report_row(line, format!("unknown column {:?}{} (columns: {})", name.trim(), did_you_mean(nearest(name, COLUMNS)), COLUMNS.join(", ")));
            }
        }
    }

    fn report_missing_columns(&mut self, line: usize) {
        for (column, name) in [("property", "Property"), ("op", "Predicate")] {
            if !self.columns.contains(&Some(column)) {
                self.report_row(line, format!("the header has no {name} column (columns: {})", COLUMNS.join(", ")));
            }
        }
    }

    fn report_repeated_columns(&mut self, line: usize) {
        for i in 0..self.columns.len() {
            if self.columns[i].is_some() && self.columns[..i].contains(&self.columns[i]) {
                self.report_row(line, format!("two columns are {:?}: keep one", self.header[i].trim()));
            }
        }
    }

    /// The row (and the column) a message is about.
    fn place(&self, line: usize, column: Option<&str>) -> String {
        let sheet = self.sheet.map(|s| format!("sheet {s:?}, ")).unwrap_or_default();
        let column = column.map(|c| format!(", {c}")).unwrap_or_default();
        format!("{sheet}row {line}{column}")
    }

    /// A problem of a row that belongs to no rule.
    fn report_row(&mut self, line: usize, message: impl Into<String>) {
        self.problems.push(Problem::plain(None, Some(&self.place(line, None)), message));
    }

    /// A problem of the rule being read, in a column or in the row as a whole.
    fn report(&mut self, line: usize, column: Option<&str>, message: impl Into<String>) {
        let id = self.rules.last().and_then(RuleRows::id);
        self.problems.push(Problem::plain(id, Some(&self.place(line, column)), message));
    }

    /// The text of the row in a column; `None` when empty.
    fn cell(&self, row: &Row, column: &str) -> Option<String> {
        let at = self.columns.iter().position(|c| *c == Some(column))?;
        row.cells.get(at).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn current_rule(&mut self) -> &mut RuleRows {
        self.rules.last_mut().expect("the first row starts a rule")
    }

    /// Read one row. An error (too many rules) ends the table, with every problem so far.
    fn read_row(&mut self, row: &Row) -> Result<(), Vec<Problem>> {
        let before = self.problems.len();
        let cells = row.cells.iter().rposition(|c| !c.trim().is_empty()).map_or(0, |last| last + 1);
        if cells > self.header.len() {
            self.report_row(row.line, format!("{cells} cells, the header has {}: a value right of the last column (a comma in a value? put the value in quotes)", self.header.len()));
            return Ok(());
        }
        let id = self.cell(row, "id");
        if self.starts_rule(id.as_deref()) {
            if self.rules.len() == crate::rule::MAX_RULES {
                self.report_row(row.line, format!("more than {} rules", crate::rule::MAX_RULES));
                return Err(std::mem::take(&mut self.problems));
            }
            self.start_rule(row.line, id);
        }
        self.read_rule_fields(row);
        self.read_condition(row);
        if self.problems.len() > before {
            self.current_rule().broken = true;
        }
        Ok(())
    }

    /// Whether a row with this rule id starts a rule: the first row, and one with another id.
    fn starts_rule(&self, id: Option<&str>) -> bool {
        match self.rules.last() {
            None => true,
            Some(rule) => id.is_some() && id != rule.id(),
        }
    }

    fn start_rule(&mut self, line: usize, id: Option<String>) {
        let mut fields = Map::new();
        if let Some(id) = &id {
            fields.insert("id".into(), J::from(id.as_str()));
        }
        self.rules.push(RuleRows { fields, types: Vec::new(), when: Vec::new(), checks: Vec::new(), first_row: line, broken: false });
        self.last_part = RowPart::Where;
        if id.is_some_and(|id| !self.ids_used.insert(id)) {
            self.report(line, Some("Rule ID"), "this rule id is used above: the rows of a rule follow one another (or leave the Rule ID empty to continue the rule above)");
        }
    }

    /// The cells about the rule as a whole: its name, severity, message, ...
    fn read_rule_fields(&mut self, row: &Row) {
        for key in ["name", "description", "severity", "message", "tags", "enabled"] {
            let Some(text) = self.cell(row, key) else { continue };
            let column = COLUMNS.iter().find(|c| column_named(c) == Some(key)).copied().unwrap_or(key);
            let value = match rule_field(key, text) {
                Ok(value) => value,
                Err(message) => {
                    self.report(row.line, Some(column), message);
                    continue;
                }
            };
            let fields = &mut self.current_rule().fields;
            let Some(had) = fields.get(key) else {
                fields.insert(key.to_string(), value);
                continue;
            };
            if *had != value {
                let message = format!("{value} differs from {had} above in the same rule: give it once, on the rule's first row");
                self.report(row.line, Some(column), message);
            }
        }
    }

    /// The condition of a row: the types of the rule, a part of its `if`, or a check.
    fn read_condition(&mut self, row: &Row) {
        let (property, op) = (self.cell(row, "property"), self.cell(row, "op"));
        if property.is_none() && op.is_none() {
            if ["value", "unit", "logic"].iter().any(|c| self.cell(row, c).is_some()) {
                self.report(row.line, None, "the row has no Property and no Predicate: fill them in (Property: OverallWidth, Predicate: at least)");
            }
            return;
        }
        let is_class = property.as_deref().is_some_and(is_class_property);
        let Some(part) = self.read_part(row, is_class) else { return };
        self.last_part = part;
        let value = self.cell(row, "value").map(|v| unquoted(self.with_decimal_point(v)));
        if is_class {
            if let Some(op @ (Predicate::Eq | Predicate::In | Predicate::Like)) = op.as_deref().and_then(Predicate::named) {
                let value = value.unwrap_or_default();
                let types = if op == Predicate::Eq { vec![value] } else { list(&J::from(value)) };
                self.read_types(row.line, part, types);
                return;
            }
        }
        let tolerance = self.cell(row, "tolerance").map(|t| self.with_decimal_point(t));
        let cells = [("property", property), ("op", op), ("value", value), ("unit", self.cell(row, "unit")), ("tolerance", tolerance)];
        let mut fields: Map<String, J> = cells.into_iter().filter_map(|(key, cell)| Some((key.to_string(), J::from(cell?)))).collect();
        let checked = condition(&J::Object(fields.clone()));
        // the condition is checked here, so that its mistake names the row and the column
        if let Err((column, message)) = checked {
            let column = column.name(true);
            self.report(row.line, (!column.is_empty()).then_some(column), message);
            return;
        }
        fields.insert("row".into(), J::from(self.place(row.line, None)));
        match part {
            RowPart::Where => self.current_rule().when.push(J::Object(fields)),
            RowPart::Check => self.current_rule().checks.push(J::Object(fields)),
        }
    }

    /// The part of the rule a row is, by its Logic cell and the rows before it.
    fn read_part(&mut self, row: &Row, is_class: bool) -> Option<RowPart> {
        let rule = self.current_rule();
        let (no_check, no_condition) = (rule.checks.is_empty(), rule.when.is_empty());
        let part = match self.cell(row, "logic") {
            // no logic: a class row chooses, the first other row checks
            None if is_class && no_check => RowPart::Where,
            None if no_check && no_condition => RowPart::Check,
            None => self.last_part,
            Some(logic) => match logic.to_lowercase().as_str() {
                "where" | "if" | "when" | "filter" | "for" => RowPart::Where,
                "and" | "also" | "&" if no_check => RowPart::Where,
                "and" | "also" | "&" | "check" | "then" | "must" | "require" | "requires" | "assert" => RowPart::Check,
                lower => {
                    self.report(row.line, Some("Logic"), format!("{logic:?}{}: use WHERE (choose the elements), AND (one more condition) or CHECK (what they must have)", did_you_mean(nearest(lower, &["WHERE", "AND", "CHECK"]))));
                    return None;
                }
            },
        };
        if part == RowPart::Where && !no_check {
            self.report(row.line, Some("Logic"), "a WHERE row after a CHECK: the rows that choose the elements come first (or start a new rule with a new Rule ID)");
            return None;
        }
        Some(part)
    }

    /// `WHERE Class equals IfcDoor`, `in list IfcWall; IfcSlab`, `like IfcWall*`: the types of the rule.
    fn read_types(&mut self, line: usize, part: RowPart, types: Vec<String>) {
        if part != RowPart::Where {
            self.report(line, Some("Logic"), "the class chooses the elements: make this row a WHERE row (CHECK Class ... is not a check)");
            return;
        }
        if types.is_empty() || types.iter().any(|t| t.is_empty()) {
            self.report(line, Some("Value"), "empty: the class, such as IfcDoor (or IfcWall; IfcSlab with in list)");
            return;
        }
        let mistakes: Vec<String> = types.iter().filter_map(|t| class_mistake(t)).collect();
        if mistakes.is_empty() {
            self.current_rule().types.extend(types);
        }
        for mistake in mistakes {
            self.report(line, Some("Value"), mistake);
        }
    }

    /// `0,8` as `0.8`, in a table whose decimal mark is `,`.
    fn with_decimal_point(&self, s: String) -> String {
        let is_decimal = s.matches(',').count() == 1 && !s.contains('.') && s.replace(',', "").trim().chars().all(|c| c.is_ascii_digit() || c == '-' || c == '+');
        if self.decimal_comma && is_decimal { s.replace(',', ".") } else { s }
    }

    /// The rules, or every problem of the table.
    fn finish(mut self) -> Result<Vec<J>, Vec<Problem>> {
        let mut out = Vec::new();
        for rule in std::mem::take(&mut self.rules) {
            if rule.checks.is_empty() && !rule.broken {
                let place = self.place(rule.first_row, None);
                self.problems.push(Problem::plain(rule.id(), Some(&place), "the rule has no CHECK row: add one (CHECK, OverallWidth, at least, 813, mm)"));
                continue;
            }
            let mut fields = rule.fields;
            if !rule.types.is_empty() {
                fields.insert("types".into(), J::from(rule.types));
            }
            if !rule.when.is_empty() {
                fields.insert("if".into(), J::from(rule.when));
            }
            fields.insert("check".into(), J::from(rule.checks));
            out.push(J::Object(fields));
        }
        if self.problems.is_empty() { Ok(out) } else { Err(self.problems) }
    }
}

/// The JSON value of a cell about the rule as a whole.
fn rule_field(key: &str, text: String) -> Result<J, String> {
    match key {
        "enabled" => bool_of(&text).map(J::from).ok_or_else(|| format!("{text:?}: use true or false")),
        "severity" => match crate::rule::Severity::parse(&text) {
            Some(severity) => Ok(J::from(severity.name())),
            None => Err(format!("{text:?}{}: use error, warning or info", did_you_mean(nearest(&text, &["error", "warning", "info"])))),
        },
        "message" => crate::rule::check_template(&text).map(|()| J::from(text)),
        _ => Ok(J::from(text)),
    }
}

/// Whether the property is the IFC class: not `Type` (the type object) nor `Category` (Revit's).
fn is_class_property(property: &str) -> bool {
    let mut name = property.to_lowercase();
    name.retain(|c| c.is_alphanumeric());
    matches!(name.as_str(), "class" | "ifcclass" | "entity" | "ifcentity")
}

/// What is wrong with a class name (or a pattern of class names), if anything.
fn class_mistake(name: &str) -> Option<String> {
    let has_prefix = name.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("ifc"));
    if has_prefix && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '*' | '?' | '_')) {
        return None;
    }
    let guess = format!("Ifc{}", name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
    let hint = did_you_mean((!has_prefix).then_some(guess.as_str()));
    Some(format!("{name:?} is not an IFC class name (IfcDoor, IfcWall*, ...){hint}"))
}

/// A value written in quotes (`'IfcDoor'`, `"true"`) is the text inside.
fn unquoted(s: String) -> String {
    let t = s.trim();
    let inside = ['\'', '"'].iter().find_map(|quote| t.strip_prefix(*quote)?.strip_suffix(*quote));
    inside.map(str::to_string).unwrap_or(s)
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
