//! What to check: tests, their selections and ignore rules, and reading them from JSON.

use ifcnext::query::{wildcard, Filter, Record};
use serde_json::{json, Value as Json};

/// What a test looks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hard,
    Clearance,
    Duplicate,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Hard => "hard",
            Kind::Clearance => "clearance",
            Kind::Duplicate => "duplicate",
        }
    }
    /// `tolerance` when a test does not give one (metres).
    pub fn default_tolerance(self) -> f64 {
        match self {
            Kind::Hard => 0.001,
            Kind::Clearance => 0.05,
            Kind::Duplicate => 0.001,
        }
    }
}

/// One side of a test.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    /// Model names; empty = every model.
    pub models: Vec<String>,
    /// Entity types, case-insensitive, `*` and `?` wildcards; empty = every
    /// element except [`NOT_ELEMENTS`].
    pub types: Vec<String>,
    /// Filters every element must pass (`field OP value`, see [`Filter`]).
    pub filters: Vec<Filter>,
}

/// Types left out of a selection that names no types: they are not physical
/// elements (or, as the site, enclose everything).
pub const NOT_ELEMENTS: &[&str] = &[
    "IFCSPACE",
    "IFCOPENINGELEMENT",
    "IFCOPENINGSTANDARDCASE",
    "IFCSITE",
    "IFCBUILDING",
    "IFCBUILDINGSTOREY",
    "IFCANNOTATION",
    "IFCGRID",
    "IFCVIRTUALELEMENT",
    "IFCSPATIALZONE",
    "IFCEXTERNALSPATIALELEMENT",
];

impl Selection {
    pub(crate) fn matches(&self, model: &str, ty: &str, rec: &Record) -> bool {
        if !self.models.is_empty() && !self.models.iter().any(|m| m.eq_ignore_ascii_case(model)) {
            return false;
        }
        let ty_ok = if self.types.is_empty() { !NOT_ELEMENTS.contains(&ty) } else { self.types.iter().any(|t| wildcard(&ty.to_lowercase(), &t.to_lowercase())) };
        ty_ok && self.filters.iter().all(|f| f.matches(rec))
    }
}

/// Pairs a test leaves out.
#[derive(Clone, Debug)]
pub struct Ignore {
    /// Fields (built-in or `Pset.Property`) that, when equal and set on both
    /// elements, drop the pair: `["type"]`, `["storey"]`, `["Pset_X.System"]`.
    pub same: Vec<String>,
    /// Drop pairs related in the model: an element and the one whose opening
    /// it fills (a door and its wall), an assembly and its parts, and parts of
    /// one assembly (the panels and mullions of a curtain wall).
    pub related: bool,
    /// Drop pairs from the same model (to check models only against each other).
    pub same_model: bool,
}

impl Default for Ignore {
    fn default() -> Self {
        Ignore { same: vec![], related: true, same_model: false }
    }
}

/// One clash test.
#[derive(Clone, Debug)]
pub struct Test {
    pub name: String,
    pub kind: Kind,
    /// Metres. Hard: overlaps up to this deep are ignored. Clearance: the
    /// distance elements must keep. Duplicate: how far boxes may differ.
    pub tolerance: f64,
    pub a: Selection,
    /// `None`: the same elements as `a` (every pair within one set).
    pub b: Option<Selection>,
    pub ignore: Ignore,
    /// Most clashes reported (the deepest / closest first).
    pub limit: usize,
}

/// Clashes a test reports when it gives no `limit`.
pub const DEFAULT_LIMIT: usize = 10_000;

/// Most tests [`tests_from_json`] takes in one request.
pub const MAX_TESTS: usize = 1000;

fn boolean(v: Option<&Json>, default: bool) -> Result<bool, String> {
    match v {
        None | Some(Json::Null) => Ok(default),
        Some(Json::Bool(b)) => Ok(*b),
        Some(x) => Err(format!("expected true or false, got {x}")),
    }
}

fn string<'a>(v: Option<&'a Json>, default: &'a str) -> Result<&'a str, String> {
    match v {
        None | Some(Json::Null) => Ok(default),
        Some(Json::String(s)) => Ok(s),
        Some(x) => Err(format!("expected text, got {x}")),
    }
}

fn strings(v: Option<&Json>) -> Result<Vec<String>, String> {
    match v {
        None | Some(Json::Null) => Ok(vec![]),
        Some(Json::String(s)) => Ok(vec![s.clone()]),
        Some(Json::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(|| format!("expected text, got {x}"))).collect(),
        Some(x) => Err(format!("expected text or a list of text, got {x}")),
    }
}

impl Selection {
    /// `{"models"?: [..], "types"?: [..], "where"?: [..]}` (each also a single string).
    pub fn from_json(v: &Json) -> Result<Selection, String> {
        if !v.is_object() {
            return Err(format!("a selection is an object, got {v}"));
        }
        let filters = strings(v.get("where"))?.iter().map(|f| Filter::parse(f).map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
        Ok(Selection { models: strings(v.get("models"))?, types: strings(v.get("types"))?, filters })
    }
    pub fn to_json(&self) -> Json {
        json!({"models": self.models, "types": self.types, "where": self.filters.iter().map(filter_text).collect::<Vec<_>>()})
    }
}

fn filter_text(f: &Filter) -> String {
    use ifcnext::query::Op::*;
    let op = match f.op {
        Eq => "=",
        Ne => "!=",
        Contains => "~",
        Gt => ">",
        Ge => ">=",
        Lt => "<",
        Le => "<=",
        Exists => return format!("{}?", f.field),
        Missing => return format!("!{}?", f.field),
    };
    format!("{}{}{}", f.field, op, f.value)
}

impl Test {
    /// A test from JSON:
    /// `{"name","kind":"hard|clearance|duplicate","tolerance"?,"a"?,"b"?,
    ///   "ignore"?:{"same"?,"related"?,"same_model"?},"limit"?}`.
    pub fn from_json(v: &Json) -> Result<Test, String> {
        let kind = match string(v.get("kind"), "hard").map_err(|e| format!("kind: {e}"))?.to_ascii_lowercase().as_str() {
            "hard" => Kind::Hard,
            "clearance" => Kind::Clearance,
            "duplicate" | "duplicates" => Kind::Duplicate,
            k => return Err(format!("unknown kind {k:?} (hard, clearance or duplicate)")),
        };
        let tolerance = match v.get("tolerance") {
            None | Some(Json::Null) => kind.default_tolerance(),
            Some(t) => t.as_f64().filter(|t| t.is_finite() && *t >= 0.0).ok_or_else(|| format!("tolerance must be a number of metres >= 0, got {t}"))?,
        };
        let a = match v.get("a") {
            None | Some(Json::Null) => Selection::default(),
            Some(s) => Selection::from_json(s).map_err(|e| format!("a: {e}"))?,
        };
        let b = match v.get("b") {
            None | Some(Json::Null) => None,
            Some(s) => Some(Selection::from_json(s).map_err(|e| format!("b: {e}"))?),
        };
        let mut ignore = Ignore::default();
        if let Some(i) = v.get("ignore").filter(|i| !i.is_null()) {
            if !i.is_object() {
                return Err(format!("ignore is an object, got {i}"));
            }
            ignore.same = strings(i.get("same")).map_err(|e| format!("ignore.same: {e}"))?;
            ignore.related = boolean(i.get("related"), ignore.related).map_err(|e| format!("ignore.related: {e}"))?;
            ignore.same_model = boolean(i.get("same_model"), ignore.same_model).map_err(|e| format!("ignore.same_model: {e}"))?;
        }
        let limit = match v.get("limit") {
            None | Some(Json::Null) => DEFAULT_LIMIT,
            Some(l) => l.as_u64().filter(|l| *l > 0).ok_or_else(|| format!("limit must be a whole number > 0, got {l}"))? as usize,
        };
        let name = string(v.get("name"), kind.name()).map_err(|e| format!("name: {e}"))?.to_string();
        Ok(Test { name, kind, tolerance, a, b, ignore, limit })
    }

    pub fn to_json(&self) -> Json {
        json!({
            "name": self.name, "kind": self.kind.name(), "tolerance": self.tolerance,
            "a": self.a.to_json(), "b": self.b.as_ref().map(Selection::to_json),
            "ignore": {"same": self.ignore.same, "related": self.ignore.related, "same_model": self.ignore.same_model},
            "limit": self.limit,
        })
    }

    pub(crate) fn fields(&self) -> impl Iterator<Item = &str> {
        let sides = std::iter::once(&self.a).chain(self.b.as_ref());
        sides.flat_map(|s| s.filters.iter().map(|f| f.field.as_str())).chain(self.ignore.same.iter().map(String::as_str))
    }
}

/// Tests from JSON: a list of tests, `{"tests": [..]}`, or one test.
pub fn tests_from_json(v: &Json) -> Result<Vec<Test>, String> {
    let list = match v.get("tests") {
        Some(t) => t,
        None => v,
    };
    match list {
        Json::Array(a) if a.is_empty() => Err("no tests given".into()),
        Json::Array(a) if a.len() > MAX_TESTS => Err(format!("{} tests given, at most {MAX_TESTS} fit in one request", a.len())),
        Json::Array(a) => a.iter().enumerate().map(|(i, t)| Test::from_json(t).map_err(|e| format!("test {}: {e}", i + 1))).collect(),
        Json::Object(_) => Ok(vec![Test::from_json(list)?]),
        x => Err(format!("tests are a list of objects, got {x}")),
    }
}
