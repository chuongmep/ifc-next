//! The evaluator: a compiled formula against one element.
//!
//! Evaluation is free of shared mutable state (the current element, the
//! list item and the record cache are passed in), so elements are checked
//! in parallel.

use crate::compile::{Access, Agg, AggKind, BuiltinField, Pattern, Reads, Expr, F, L};
use crate::graph::{Graph, Rel};
use crate::syntax::{BinOp, UnOp};
use crate::units;
use crate::value::{num_cmp, num_eq, num_text, parse_bool, parse_num, Key, Value};
use ifcnext::geom::{Kernel, Settings};
use ifcnext::query::{wildcard, Index, Record, Val};
use ifcnext::units::Units;
use ifcnext::{FxMap, Model};
use regex::Regex;
use std::cell::RefCell;
use std::cmp::Ordering;

use std::sync::atomic::{AtomicBool, Ordering as AtOrd};
use std::sync::{Arc, Mutex, OnceLock};

/// An evaluation error: shown on the element's row, the run goes on.
pub type EvalResult = Result<Value, String>;

/// Longest text a formula may build (`repeat`, `padleft`, `&`).
const MAX_TEXT: usize = 1 << 20;

/// Everything about one model that the evaluator reads, built once per run.
pub struct Ctx<'m> {
    pub m: &'m Model,
    pub ix: Index<'m>,
    pub g: Graph,
    pub units: Units,
    pub schema: String,
    kernel: OnceLock<Kernel<'m>>,
    elements: Mutex<FxMap<String, Arc<Vec<u64>>>>,
    object_types: OnceLock<Vec<String>>,
    /// Values of the element-independent parts ([`Expr::Once`]).
    once: Mutex<FxMap<usize, Value>>,
    /// The relationships of IDS facets.
    ids: OnceLock<crate::ids::check::Index>,
}

impl<'m> Ctx<'m> {
    pub fn new(m: &'m Model, ix: Index<'m>, g: Graph) -> Ctx<'m> {
        Ctx { m, ix, g, units: Units::of(m), schema: m.schema(), kernel: OnceLock::new(), elements: Mutex::new(FxMap::default()), object_types: OnceLock::new(), once: Mutex::new(FxMap::default()), ids: OnceLock::new() }
    }

    fn kernel(&self) -> &Kernel<'m> {
        self.kernel.get_or_init(|| Kernel::new(self.m, Settings::default()))
    }

    /// Build what is shared and built lazily before the parallel passes. Their
    /// builders run rayon themselves: built from inside a rayon task, the task
    /// building can steal another that waits on the same `OnceLock`, and every
    /// worker ends up waiting (a deadlock seen with `location()` on ports).
    pub fn warm(&self, reads: Reads) {
        self.object_types();
        if reads.ids {
            self.ids_index();
        }
        if reads.geometry {
            self.kernel();
        }
    }

    /// The relationships IDS facets follow.
    pub fn ids_index(&self) -> &crate::ids::check::Index {
        self.ids.get_or_init(|| crate::ids::check::Index::build(self.m))
    }

    /// The entity types type globs can select: the object types, and the
    /// types named without a wildcard (`IfcMaterial`, `IfcPerson`: entities
    /// without a GlobalId, which an IDS may name).
    pub fn types_for<'a>(&self, globs: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut out: Vec<String> = self.object_types().to_vec();
        for g in globs {
            let g = g.trim().to_ascii_uppercase();
            if !g.is_empty() && !g.contains(['*', '?']) && !out.contains(&g) && self.m.count_of(&g) > 0 {
                out.push(g);
            }
        }
        out
    }

    /// Object entity types (rooted, not relationships or property sets).
    pub fn object_types(&self) -> &[String] {
        self.object_types.get_or_init(|| ifcnext::query::object_types(self.m))
    }

    /// Ids of the objects whose type matches `pattern`: globs separated by
    /// commas, as in `is_a` (cached).
    pub fn elements_of(&self, pattern: &str) -> Arc<Vec<u64>> {
        let key = pattern.trim().to_ascii_uppercase();
        if let Some(v) = self.elements.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return v.clone();
        }
        let globs: Vec<&str> = key.split(',').map(str::trim).filter(|g| !g.is_empty()).collect();
        let types = self.types_for(globs.iter().copied());
        let mut ids: Vec<u64> = types.iter().filter(|t| globs.iter().any(|g| type_glob(t, g))).flat_map(|t| self.m.by_type(t).map(|e| e.id())).collect();
        ids.sort_unstable();
        let v = Arc::new(ids);
        self.elements.lock().unwrap_or_else(|e| e.into_inner()).insert(key, v.clone());
        v
    }
}

/// Per-thread caches: records of the elements a formula looks at (the
/// current one, its type, its host) and their bounding boxes.
#[derive(Default)]
pub struct Cache {
    recs: RefCell<FxMap<u64, Arc<Record>>>,
    boxes: RefCell<FxMap<u64, Option<[f64; 6]>>>,
}

/// Records kept per thread before the cache is cleared.
const CACHE_RECORDS: usize = 4096;

impl Cache {
    /// Drop the records (between elements of a batch, keeping types and
    /// hosts that the next elements share would need a smarter policy: the
    /// size cap keeps memory bounded either way).
    pub fn trim(&self) {
        let mut r = self.recs.borrow_mut();
        if r.len() > CACHE_RECORDS {
            r.clear();
        }
        let mut b = self.boxes.borrow_mut();
        if b.len() > CACHE_RECORDS {
            b.clear();
        }
    }
}

/// Data an aggregate computed over the scope.
#[derive(Clone, Debug)]
pub enum AggData {
    /// Key → number of elements, and the scope size.
    Tally(FxMap<Key, usize>, usize),
    /// A single value (sum, min, max, mean).
    Scalar(Value),
}

/// The state of one evaluation.
#[derive(Clone)]
pub struct Env<'a, 'm> {
    pub cx: &'a Ctx<'m>,
    pub cache: &'a Cache,
    /// The element being checked (`None` in model-level rules).
    pub cur: Option<u64>,
    /// The item of a list function.
    pub it: Option<Value>,
    /// The element a list function was called on.
    pub outer: Option<u64>,
    pub aggs: &'a [Agg],
    pub agg_data: &'a [AggData],
    /// Set when a field access finds a value (by slot), for the report of
    /// fields never found.
    pub found: Option<&'a [AtomicBool]>,
}

/// Named attributes of entity types that are not `IfcRoot` fields, or that
/// are read by position: `(entity type, name, attribute)`.
const NAMED_ATTRS: &[(&str, &str, usize)] = &[
    ("IFCBUILDINGSTOREY", "elevation", 9),
    ("IFCBUILDINGSTOREY", "longname", 7),
    ("IFCSPACE", "longname", 7),
    ("IFCSITE", "longname", 7),
    ("IFCSITE", "refelevation", 11),
    ("IFCBUILDING", "longname", 7),
    ("IFCBUILDING", "elevationofrefheight", 9),
    ("IFCPROJECT", "longname", 5),
    ("IFCPROJECT", "phase", 6),
    ("IFCDOOR", "overallheight", 8),
    ("IFCDOOR", "overallwidth", 9),
    ("IFCWINDOW", "overallheight", 8),
    ("IFCWINDOW", "overallwidth", 9),
    ("IFCDISTRIBUTIONPORT", "flowdirection", 7),
    ("IFCCLASSIFICATIONREFERENCE", "location", 0),
    ("IFCCLASSIFICATIONREFERENCE", "identification", 1),
    ("IFCCLASSIFICATIONREFERENCE", "itemreference", 1),
    ("IFCCLASSIFICATIONREFERENCE", "code", 1),
    ("IFCCLASSIFICATIONREFERENCE", "name", 2),
    ("IFCCLASSIFICATIONREFERENCE", "source", 3),
    ("IFCCLASSIFICATIONREFERENCE", "referencedsource", 3),
    ("IFCCLASSIFICATIONREFERENCE", "description", 4),
    ("IFCCLASSIFICATION", "source", 0),
    ("IFCCLASSIFICATION", "edition", 1),
    ("IFCCLASSIFICATION", "editiondate", 2),
    ("IFCCLASSIFICATION", "name", 3),
    ("IFCCLASSIFICATION", "description", 4),
    ("IFCCLASSIFICATION", "location", 5),
    ("IFCMATERIAL", "name", 0),
    ("IFCMATERIAL", "description", 1),
    ("IFCMATERIAL", "category", 2),
];

fn named_attr(ty: &str, lower: &str) -> Option<usize> {
    let key: String = lower.chars().filter(|c| *c != ' ' && *c != '_').collect();
    NAMED_ATTRS.iter().find(|(t, n, _)| *t == ty && *n == key).map(|x| x.2)
}

/// Attribute names a rule may misspell, for "did you mean".
const COMMON_ATTRS: &[&str] = &[
    "GlobalId", "Name", "Description", "ObjectType", "Tag", "LongName", "PredefinedType", "OverallWidth", "OverallHeight", "OperationType", "PartitioningType", "UserDefinedOperationType", "UserDefinedPartitioningType",
    "Elevation", "ElevationWithFlooring", "ElevationOfRefHeight", "ElevationOfTerrain", "RefElevation", "LandTitleNumber", "CompositionType", "ElementType", "ApplicableOccurrence", "ParameterTakesPrecedence",
];

/// The attributes of COMMON_ATTRS an entity of type `ty` has.
pub(crate) fn known_attrs(ty: &str, schema: &str) -> Vec<&'static str> {
    COMMON_ATTRS.iter().copied().filter(|a| a.eq_ignore_ascii_case("predefinedtype") || named_attr(ty, &a.to_lowercase()).is_some() || schema_attr(ty, &a.to_lowercase(), true, schema).is_some()).collect()
}

/// Whether the entity type `ty` matches the type glob `pat` (both upper
/// case). A glob with `*` or `?` leaves type objects out unless it names
/// them: `IfcDoor*` is the doors, not `IFCDOORTYPE`; `IfcDoorType` and
/// `Ifc*Type` are types.
pub fn type_glob(ty: &str, pat: &str) -> bool {
    if !wildcard(ty, pat) {
        return false;
    }
    let glob = pat.contains('*') || pat.contains('?');
    !glob || !ifcnext_write::schema::is_type_name(ty) || pat.contains("TYPE") || pat.contains("STYLE")
}

/// Position of the attribute `lower` (lower case) of an entity of type `ty`,
/// from the schema tables (the `IfcRoot` / `IfcObject` / `IfcElement` /
/// `IfcTypeObject` attributes, spatial elements, materials, ...), plus the
/// IFC4 door and window operation types the tables leave out.
fn schema_attr(ty: &str, lower: &str, rooted: bool, schema: &str) -> Option<usize> {
    use ifcnext_write::schema as s;
    let sch = ifcnext_write::Schema::parse(schema).unwrap_or_default();
    if let Some((i, _)) = s::attribute(ty, s::family(ty, rooted, true), lower, sch) {
        return Some(i);
    }
    if sch != ifcnext_write::Schema::Ifc4 {
        return None;
    }
    match (ty, lower) {
        ("IFCDOOR", "operationtype") | ("IFCWINDOW", "partitioningtype") => Some(11),
        ("IFCDOOR", "userdefinedoperationtype") | ("IFCWINDOW", "userdefinedpartitioningtype") => Some(12),
        ("IFCDOORTYPE", "operationtype") | ("IFCWINDOWTYPE", "partitioningtype") => Some(10),
        ("IFCDOORTYPE" | "IFCWINDOWTYPE", "parametertakesprecedence") => Some(11),
        ("IFCDOORTYPE", "userdefinedoperationtype") | ("IFCWINDOWTYPE", "userdefinedpartitioningtype") => Some(12),
        _ => None,
    }
}

/// Position of the `PredefinedType` attribute of an entity of type `ty`
/// with `n` attributes: from the schema tables where they know the entity,
/// else the last attribute (where IFC4 puts it for most elements and types).
fn predefined_index(ty: &str, n: usize, schema: &str) -> Option<usize> {
    use ifcnext_write::schema::{self as s, Family};
    let sch = ifcnext_write::Schema::parse(schema).unwrap_or_default();
    let fam = if s::SPATIAL.contains(&ty) {
        Family::Spatial
    } else if s::is_type_name(ty) {
        Family::TypeObject
    } else {
        Family::Element
    };
    if let Some((i, _)) = s::attribute(ty, fam, "PredefinedType", sch) {
        return Some(i);
    }
    match ty {
        // spatial elements without one (storeys, buildings, sites in IFC4)
        _ if fam == Family::Spatial => None,
        // FlowDirection, PredefinedType, SystemType
        "IFCDISTRIBUTIONPORT" => Some(8),
        // PredefinedType, then OperationType / PartitioningType, ...
        "IFCDOOR" | "IFCWINDOW" => Some(10),
        "IFCDOORTYPE" | "IFCWINDOWTYPE" => Some(9),
        _ => n.checked_sub(1),
    }
}

/// Whether entities of this type have the `IfcRoot` attributes (GlobalId
/// first): non-rooted entities (materials, classification references) have
/// no record fields but `id` and `class`.
fn rooted(r: &Record) -> bool {
    matches!(r.get("guid"), Some(Val::Str(s)) if s.len() == 22)
}

/// A record value as a formula value. Lists become lists; a bounded value
/// becomes the list `(lower, upper)`.
fn from_val(v: &Val) -> Value {
    match v {
        Val::Null => Value::Null,
        Val::Bool(b) => Value::Bool(*b),
        Val::Num(n) => Value::Num(*n),
        Val::Str(s) => Value::str(s.as_str()),
        Val::Json(j) => match serde_json::from_str::<serde_json::Value>(j) {
            Ok(serde_json::Value::Object(o)) if o.contains_key("upper") || o.contains_key("lower") => {
                Value::list(vec![from_json(o.get("lower").unwrap_or(&serde_json::Value::Null)), from_json(o.get("upper").unwrap_or(&serde_json::Value::Null))])
            }
            Ok(x) => from_json(&x),
            Err(_) => Value::str(j.as_str()),
        },
    }
}

fn from_json(j: &serde_json::Value) -> Value {
    use serde_json::Value as J;
    match j {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => n.as_f64().map(Value::Num).unwrap_or(Value::Null),
        J::String(s) => match s.strip_prefix('#').and_then(|d| d.parse::<u64>().ok()) {
            Some(id) => Value::Elem(id),
            None => Value::str(s.as_str()),
        },
        J::Array(a) => Value::list(a.iter().map(from_json).collect()),
        J::Object(_) => Value::str(j.to_string()),
    }
}

fn num_v(n: f64) -> EvalResult {
    if n.is_finite() {
        Ok(Value::Num(n))
    } else {
        Err("the result is not a finite number".into())
    }
}

/// Kleene `and` / `or` on known-or-null booleans.
fn and3(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}
fn or3(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}
fn opt(b: Option<bool>) -> Value {
    b.map_or(Value::Null, Value::Bool)
}

thread_local! {
    static REGEX_CACHE: RefCell<FxMap<(String, String), Arc<Regex>>> = RefCell::new(FxMap::default());
}

/// A pattern computed per element, compiled at most once per thread.
fn dynamic_regex(pattern: &str, flags: &str) -> Result<Arc<Regex>, String> {
    REGEX_CACHE.with(|c| {
        let key = (pattern.to_string(), flags.to_string());
        if let Some(r) = c.borrow().get(&key) {
            return Ok(r.clone());
        }
        let r = Arc::new(crate::compile::regex_with_flags(pattern, flags, false)?);
        let mut c = c.borrow_mut();
        if c.len() > 512 {
            c.clear();
        }
        c.insert(key, r.clone());
        Ok(r)
    })
}

/// Round half away from zero to `d` decimals (negative: tens, hundreds).
fn round_to(x: f64, d: i32, mode: i8) -> f64 {
    let p = 10f64.powi(d);
    let y = x * p;
    if !y.is_finite() || y.abs() >= 4_503_599_627_370_496.0 {
        // 2^52 and up: already whole at this scale, nothing to round
        return x;
    }
    // nudge by a few ULPs so that 2.675 (stored as 2.67499999...) rounds like it reads
    let y = y + y.signum() * y.abs() * 4.0 * f64::EPSILON;
    let r = match mode {
        0 => y.round(),
        1 => {
            if y >= 0.0 {
                y.ceil()
            } else {
                y.floor()
            }
        }
        _ => y.trunc(),
    };
    r / p
}

/// `YYYY-MM-DD`, optionally followed by `T` or a space and a time.
fn is_date(s: &str) -> bool {
    let s = s.trim();
    let date = s.split(['T', ' ']).next().unwrap_or("");
    let p: Vec<&str> = date.split('-').collect();
    if p.len() != 3 || p[0].len() != 4 || p[1].len() != 2 || p[2].len() != 2 || !date.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (p[0].parse::<u32>(), p[1].parse::<u32>(), p[2].parse::<u32>()) else { return false };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&m) || d == 0 || d > days[m as usize - 1] {
        return false;
    }
    let rest = &s[date.len()..];
    if rest.is_empty() {
        return true;
    }
    let t = &rest[1..];
    let hms: Vec<&str> = t.trim_end_matches('Z').split(['+']).next().unwrap_or("").split(':').collect();
    if hms.len() < 2 || hms.len() > 3 {
        return false;
    }
    // hours 0-23 (24:00 is midnight), minutes 0-59, seconds 0-60 (leap second), with a fraction
    let max = [24.0, 59.0, 60.999_999];
    hms.iter().zip(max).all(|(x, max)| {
        let whole = x.split('.').next().unwrap_or("");
        whole.len() == 2 && whole.bytes().all(|b| b.is_ascii_digit()) && x.parse::<f64>().is_ok_and(|n| n <= max)
    }) && !(hms[0] == "24" && hms[1..].iter().any(|x| x.parse::<f64>().unwrap_or(1.0) != 0.0))
}

/// Today as `YYYY-MM-DD` (UTC).
fn today() -> EvalResult {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    return Err("today() has no clock in the browser".into());
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs() as i64;
        Ok(Value::str(ifcnext_write::calendar::UtcTime::from_unix(secs).date()))
    }
}

/// An IFC GlobalId: 22 characters of the IFC base-64 alphabet, the first
/// one `0`-`3` (128 bits).
fn is_guid(s: &str) -> bool {
    s.len() == 22 && s.as_bytes()[0].is_ascii_digit() && s.as_bytes()[0] <= b'3' && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

impl<'a, 'm> Env<'a, 'm> {
    /// The same environment with another current element and item.
    fn with(&self, item: &Value) -> Env<'a, 'm> {
        let mut e = self.clone();
        e.it = Some(item.clone());
        if let Value::Elem(id) = item {
            // `outer` is the element checked, however deep the list functions nest
            e.outer = self.outer.or(self.cur);
            e.cur = Some(*id);
        }
        e
    }

    fn cur(&self) -> Result<u64, String> {
        self.cur.ok_or_else(|| "this rule checks the model, not elements: fields cannot be read here".to_string())
    }

    /// The record of entity `id`, from the per-thread cache.
    pub fn record(&self, id: u64) -> Result<Arc<Record>, String> {
        if let Some(r) = self.cache.recs.borrow().get(&id) {
            return Ok(r.clone());
        }
        let e = self.cx.m.get(id).ok_or_else(|| format!("#{id} is not in the model"))?;
        let r = Arc::new(self.cx.ix.record(&e));
        self.cache.recs.borrow_mut().insert(id, r.clone());
        Ok(r)
    }

    fn raw(&self, id: u64, i: usize) -> EvalResult {
        let a = self.cx.m.args(id).map_err(|e| e.to_string())?;
        Ok(match a.get(i) {
            None => Value::Null,
            Some(v) => match v {
                ifcnext::Value::Ref(r) => Value::Elem(*r),
                v if v.as_list().is_some() => {
                    let refs = v.as_refs();
                    if !refs.is_empty() && refs.len() == v.as_list().map_or(0, |l| l.len()) {
                        Value::list(refs.into_iter().map(Value::Elem).collect())
                    } else {
                        from_val(&Val::from_value(v))
                    }
                }
                v => from_val(&Val::from_value(v)),
            },
        })
    }

    /// Read a field of entity `id`.
    fn get(&self, id: u64, a: &Access) -> EvalResult {
        let v = self.lookup(id, a)?;
        if !v.is_null() {
            if let Some(f) = self.found.and_then(|f| f.get(a.slot)) {
                f.store(true, AtOrd::Relaxed);
            }
        }
        Ok(v)
    }

    fn lookup(&self, id: u64, a: &Access) -> EvalResult {
        let ty = self.cx.m.type_of(id).unwrap_or("");
        if a.pset.is_none() && a.lower == "predefinedtype" {
            return self.predefined_type(id, true);
        }
        if a.pset.is_none() {
            if let Some(i) = named_attr(ty, &a.lower) {
                return self.raw(id, i);
            }
        }
        let r = self.record(id)?;
        if let Some(f) = a.builtin {
            if !matches!(f, BuiltinField::Id | BuiltinField::Class) && !rooted(&r) {
                return Ok(Value::Null);
            }
            return Ok(r.get(f.record_key()).map(from_val).unwrap_or(Value::Null));
        }
        let props = &r.props;
        if let Some((set, p)) = &a.pset {
            let hit = props.iter().find(|x| x.0 == *set && x.1 == *p).or_else(|| props.iter().find(|x| x.0.eq_ignore_ascii_case(set) && x.1.eq_ignore_ascii_case(p)));
            if let Some(x) = hit {
                return Ok(from_val(&x.2));
            }
            // no such set: `[Source].[Name]` where Source is an attribute that
            // points at another entity (a classification reference's source)
            if let Value::Elem(e) = self.attr_by_name(id, &set.to_ascii_lowercase())? {
                let sub = Access { name: p.clone(), lower: p.to_lowercase(), pset: None, builtin: BuiltinField::named(p), slot: a.slot };
                return self.lookup(e, &sub);
            }
            return Ok(Value::Null);
        }
        // `Set.Property` with the dot anywhere (set names may hold dots), then the property in any set
        let n = &a.name;
        let full = |x: &(String, String, Val), ci: bool| {
            let (s, p) = (&x.0, &x.1);
            n.len() == s.len() + 1 + p.len() && n.as_bytes().get(s.len()) == Some(&b'.') && {
                let (ns, np) = (&n[..s.len()], &n[s.len() + 1..]);
                if ci {
                    ns.eq_ignore_ascii_case(s) && np.eq_ignore_ascii_case(p)
                } else {
                    ns == s && np == p
                }
            }
        };
        let hit = props
            .iter()
            .find(|x| n.is_char_boundary(x.0.len().min(n.len())) && full(x, false))
            .or_else(|| props.iter().find(|x| n.is_char_boundary(x.0.len().min(n.len())) && full(x, true)))
            // occurrence sets come after type sets: the last match wins
            .or_else(|| props.iter().rev().find(|x| x.1 == *n))
            .or_else(|| props.iter().rev().find(|x| x.1.eq_ignore_ascii_case(n)));
        Ok(hit.map(|x| from_val(&x.2)).unwrap_or(Value::Null))
    }

    /// An attribute by its (lower-case) name: the named attributes of
    /// storeys, doors, ports, ..., `PredefinedType`, and the `IfcRoot` /
    /// `IfcObject` / `IfcElement` / `IfcTypeObject` ones by position. Null
    /// for a name it does not know.
    fn attr_by_name(&self, id: u64, lower: &str) -> EvalResult {
        let ty = self.cx.m.type_of(id).unwrap_or("");
        if lower == "predefinedtype" {
            return self.predefined_type(id, false);
        }
        if let Some(i) = named_attr(ty, lower) {
            return self.raw(id, i);
        }
        let a = self.cx.m.args(id).map_err(|e| e.to_string())?;
        let rooted = matches!(a.first().and_then(|v| v.as_str()), Some(g) if g.len() == 22);
        match schema_attr(ty, lower, rooted, &self.cx.schema) {
            Some(i) => self.raw(id, i),
            None => Ok(Value::Null),
        }
    }

    /// `[PredefinedType]`: the element's predefined type (its last
    /// attribute, an enumeration); `USERDEFINED` gives the ObjectType (of a
    /// type object: its ElementType), and `NOTDEFINED` or none the type
    /// object's, as IDS reads it.
    fn predefined_type(&self, id: u64, from_type: bool) -> EvalResult {
        let a = self.cx.m.args(id).map_err(|e| e.to_string())?;
        let ty = self.cx.m.type_of(id).unwrap_or("");
        let own = match predefined_index(ty, a.len(), &self.cx.schema).and_then(|i| a.get(i)) {
            Some(ifcnext::Value::Enum(e)) => Some(String::from_utf8_lossy(e).into_owned()),
            _ => None,
        };
        match own.as_deref() {
            Some("USERDEFINED") => {
                let ty = self.cx.m.type_of(id).unwrap_or("");
                // IfcObject.ObjectType is attribute 4; IfcElementType.ElementType is 8
                let i = if ty.ends_with("TYPE") || ty.ends_with("STYLE") { 8 } else { 4 };
                let v = self.raw(id, i)?;
                Ok(if v.is_empty() { Value::str("USERDEFINED") } else { v })
            }
            Some("NOTDEFINED") | None if from_type => {
                let t = self.cx.g.follow(self.cx.m, id, Rel::Type);
                match t.first() {
                    Some(&t) => match self.predefined_type(t, false)? {
                        Value::Null => Ok(own.map_or(Value::Null, Value::str)),
                        v => Ok(v),
                    },
                    None => Ok(own.map_or(Value::Null, Value::str)),
                }
            }
            Some(s) => Ok(Value::str(s)),
            None => Ok(Value::Null),
        }
    }

    /// Name of an entity: its Name attribute (materials, classification
    /// references: their own name attribute, else the identification).
    pub fn elem_name(&self, id: u64) -> String {
        let ty = self.cx.m.type_of(id).unwrap_or("");
        if let Some(i) = named_attr(ty, "name") {
            let v = self.raw(id, i).unwrap_or(Value::Null);
            if !v.is_empty() {
                return v.to_string();
            }
            if let Some(j) = named_attr(ty, "identification") {
                return self.raw(id, j).unwrap_or(Value::Null).to_string();
            }
            return String::new();
        }
        self.cx.m.args(id).ok().and_then(|a| a.get(2).and_then(|v| v.as_str()).map(|s| s.into_owned())).unwrap_or_default()
    }

    /// Elements as their names (inside lists too), for comparison and text.
    pub(crate) fn named(&self, v: Value) -> Value {
        match v {
            Value::Elem(id) => Value::str(self.elem_name(id)),
            Value::List(l) if l.iter().any(|x| matches!(x, Value::Elem(_) | Value::List(_))) => Value::list(l.iter().map(|x| self.named(x.clone())).collect()),
            v => v,
        }
    }

    /// A value as text (elements by name).
    pub fn text(&self, v: &Value) -> String {
        match v {
            Value::Elem(_) | Value::List(_) => self.named(v.clone()).to_string(),
            v => v.to_string(),
        }
    }

    fn eval_text(&self, c: &Expr) -> Result<Option<String>, String> {
        let v = self.eval(c)?;
        Ok(if v.is_null() { None } else { Some(self.text(&v)) })
    }

    fn eval_num(&self, c: &Expr, what: &str) -> Result<Option<f64>, String> {
        let v = self.eval(c)?;
        self.num(&v, what)
    }

    fn num(&self, v: &Value, what: &str) -> Result<Option<f64>, String> {
        match v {
            Value::Null => Ok(None),
            Value::Str(s) if s.trim().is_empty() => Ok(None),
            v => v.as_num().map(Some).ok_or_else(|| format!("{what}: {} is {}, not a number", self.show(v), v.kind())),
        }
    }

    /// A value for a message: text in quotes.
    fn show(&self, v: &Value) -> String {
        match v {
            Value::Str(s) => format!("{:?}", &**s),
            v => self.text(v),
        }
    }

    fn truth(&self, c: &Expr) -> Result<Option<bool>, String> {
        let v = self.eval(c)?;
        v.truth()
    }

    /// `a == b`: `None` when either side is null.
    pub fn eq(&self, a: &Value, b: &Value) -> Result<Option<bool>, String> {
        let (a, b) = (self.named(a.clone()), self.named(b.clone()));
        Ok(Some(match (&a, &b) {
            (Value::Null, _) | (_, Value::Null) => return Ok(None),
            (Value::List(x), Value::List(y)) => {
                if x.len() != y.len() {
                    return Ok(Some(false));
                }
                for (p, q) in x.iter().zip(y.iter()) {
                    match self.eq(p, q)? {
                        Some(true) => {}
                        Some(false) => return Ok(Some(false)),
                        None if p.is_null() && q.is_null() => {}
                        None => return Ok(Some(false)),
                    }
                }
                true
            }
            (Value::List(_), _) | (_, Value::List(_)) => return Err("a list cannot be compared with a single value: use \"x in list\", any(list, ...) or count(list)".into()),
            (Value::Bool(x), o) | (o, Value::Bool(x)) => match o {
                Value::Bool(y) => x == y,
                Value::Num(n) => (*n != 0.0) == *x,
                Value::Str(s) => parse_bool(s) == Some(*x),
                _ => false,
            },
            (Value::Num(x), Value::Num(y)) => num_eq(*x, *y),
            (Value::Num(x), Value::Str(s)) | (Value::Str(s), Value::Num(x)) => parse_num(s).is_some_and(|y| num_eq(*x, y)),
            (Value::Str(x), Value::Str(y)) => x == y,
            _ => false,
        }))
    }

    /// Order of `a` and `b`: numbers as numbers (text that reads as a
    /// number too), text as text. `None` when either side is null.
    fn ord(&self, a: &Value, b: &Value) -> Result<Option<Ordering>, String> {
        let (a, b) = (self.named(a.clone()), self.named(b.clone()));
        if a.is_null() || b.is_null() {
            return Ok(None);
        }
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
            if !matches!((&a, &b), (Value::Str(_), Value::Str(_))) || (parse_num(&a.to_string()).is_some() && parse_num(&b.to_string()).is_some()) {
                return num_cmp(x, y).map(Some).ok_or_else(|| "cannot order NaN".into());
            }
        }
        match (&a, &b) {
            (Value::Str(x), Value::Str(y)) => Ok(Some(x.cmp(y))),
            (Value::List(_), _) | (_, Value::List(_)) => Err("a list cannot be ordered against a value: use min(), max() or any()".into()),
            _ => Err(format!("cannot compare {} ({}) with {} ({})", self.show(&a), a.kind(), self.show(&b), b.kind())),
        }
    }

    fn list_of(&self, v: Value) -> Vec<Value> {
        match v {
            Value::Null => Vec::new(),
            Value::List(l) => l.as_ref().clone(),
            v => vec![v],
        }
    }

    /// Evaluate.
    pub fn eval(&self, c: &Expr) -> EvalResult {
        match c {
            Expr::Const(v) => Ok(v.clone()),
            Expr::Get(a) => {
                let id = self.cur()?;
                self.get(id, a)
            }
            Expr::Raw(i) => {
                let id = self.cur()?;
                self.raw(id, *i)
            }
            Expr::Rel(r) => {
                let id = self.cur()?;
                let v = self.cx.g.follow(self.cx.m, id, *r);
                Ok(if r.single() {
                    v.first().map_or(Value::Null, |x| Value::Elem(*x))
                } else {
                    Value::list(v.into_iter().map(Value::Elem).collect())
                })
            }
            Expr::On(base, inner) => {
                let b = self.eval(base)?;
                match b {
                    Value::Null => Ok(Value::Null),
                    Value::Elem(id) => {
                        let mut e = self.clone();
                        e.cur = Some(id);
                        e.eval(inner)
                    }
                    Value::List(l) => {
                        let mut out = Vec::with_capacity(l.len());
                        for x in l.iter() {
                            match x {
                                Value::Elem(id) => {
                                    let mut e = self.clone();
                                    e.cur = Some(*id);
                                    out.push(e.eval(inner)?);
                                }
                                Value::Null => out.push(Value::Null),
                                v => return Err(format!("{} is {}, not an element: \".[...]\" reads fields of elements", self.show(v), v.kind())),
                            }
                        }
                        Ok(Value::list(out))
                    }
                    v => Err(format!("{} is {}, not an element: \".[...]\" reads fields of elements", self.show(&v), v.kind())),
                }
            }
            Expr::It => self.it.clone().ok_or_else(|| "\"it\" is the item inside any(), all(), count(), filter(), map(), ...".into()),
            Expr::Outer => self.outer.map(Value::Elem).ok_or_else(|| "\"outer\" is the element a list function is called on, inside any(), all(), ...".into()),
            Expr::Un(op, x) => {
                let v = self.eval(x)?;
                match op {
                    UnOp::Not => Ok(opt(v.truth()?.map(|b| !b))),
                    UnOp::Neg => Ok(self.num(&v, "-x")?.map_or(Value::Null, |n| Value::Num(-n))),
                    UnOp::Plus => Ok(self.num(&v, "+x")?.map_or(Value::Null, Value::Num)),
                }
            }
            Expr::Bin(op, a, b) => self.bin(*op, a, b),
            Expr::In(x, list, neg) => {
                let x = self.eval(x)?;
                if x.is_null() {
                    return Ok(Value::Null);
                }
                let l = self.eval(list)?;
                // `x in ('a')` is one item in parentheses: a list of one
                let items = match l {
                    Value::List(l) => l,
                    Value::Null => return Ok(Value::Null),
                    v => Arc::new(vec![v]),
                };
                let mut hit = false;
                for i in items.iter() {
                    if self.eq(&x, i)? == Some(true) {
                        hit = true;
                        break;
                    }
                }
                Ok(Value::Bool(hit != *neg))
            }
            Expr::Between(x, lo, hi, neg) => {
                let (x, lo, hi) = (self.eval(x)?, self.eval(lo)?, self.eval(hi)?);
                let (Some(a), Some(b)) = (self.ord(&x, &lo)?, self.ord(&x, &hi)?) else { return Ok(Value::Null) };
                let inside = a != Ordering::Less && b != Ordering::Greater;
                Ok(Value::Bool(inside != *neg))
            }
            Expr::Is(x, empty, neg) => {
                let v = self.eval(x)?;
                let r = if *empty { v.is_empty() } else { v.is_null() };
                Ok(Value::Bool(r != *neg))
            }
            Expr::Re(f, text, pat, extra) => self.regex(*f, text, pat, extra),
            Expr::Call(f, args) => self.call(*f, args),
            Expr::Lazy(l, args) => self.lazy(*l, args),
            Expr::Agg(slot) => self.agg(*slot),
            Expr::Once(x) => {
                // keyed by the node's address: the formula lives as long as the run
                let key = &**x as *const Expr as usize;
                if let Some(v) = self.cx.once.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
                    return Ok(v.clone());
                }
                let model = Env { cur: None, it: None, outer: None, ..self.clone() };
                let v = model.eval(x)?;
                self.cx.once.lock().unwrap_or_else(|e| e.into_inner()).insert(key, v.clone());
                Ok(v)
            }
        }
    }

    fn bin(&self, op: BinOp, a: &Expr, b: &Expr) -> EvalResult {
        match op {
            BinOp::And => {
                let x = self.truth(a)?;
                if x == Some(false) {
                    return Ok(Value::Bool(false));
                }
                Ok(opt(and3(x, self.truth(b)?)))
            }
            BinOp::Or => {
                let x = self.truth(a)?;
                if x == Some(true) {
                    return Ok(Value::Bool(true));
                }
                Ok(opt(or3(x, self.truth(b)?)))
            }
            BinOp::Implies => {
                let x = self.truth(a)?;
                if x == Some(false) {
                    return Ok(Value::Bool(true));
                }
                Ok(opt(or3(x.map(|v| !v), self.truth(b)?)))
            }
            BinOp::Xor => {
                let (x, y) = (self.truth(a)?, self.truth(b)?);
                Ok(match (x, y) {
                    (Some(x), Some(y)) => Value::Bool(x != y),
                    _ => Value::Null,
                })
            }
            BinOp::Concat => {
                let (x, y) = (self.eval(a)?, self.eval(b)?);
                let s = self.text(&x) + &self.text(&y);
                if s.len() > MAX_TEXT {
                    return Err("text longer than 1 MiB".into());
                }
                Ok(Value::str(s))
            }
            BinOp::Eq | BinOp::Ne => {
                let (x, y) = (self.eval(a)?, self.eval(b)?);
                let r = self.eq(&x, &y)?;
                Ok(opt(if op == BinOp::Ne { r.map(|v| !v) } else { r }))
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let (x, y) = (self.eval(a)?, self.eval(b)?);
                let Some(o) = self.ord(&x, &y)? else { return Ok(Value::Null) };
                Ok(Value::Bool(match op {
                    BinOp::Lt => o == Ordering::Less,
                    BinOp::Le => o != Ordering::Greater,
                    BinOp::Gt => o == Ordering::Greater,
                    _ => o != Ordering::Less,
                }))
            }
            BinOp::Match | BinOp::NotMatch => unreachable!("compiled into Expr::Re"),
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow => {
                let (xv, yv) = (self.eval(a)?, self.eval(b)?);
                let hint = if op == BinOp::Add { " (join text with &)" } else { "" };
                let x = self.num(&xv, &format!("arithmetic{hint}"))?;
                let y = self.num(&yv, &format!("arithmetic{hint}"))?;
                let (Some(x), Some(y)) = (x, y) else { return Ok(Value::Null) };
                match op {
                    BinOp::Add => num_v(x + y),
                    BinOp::Sub => num_v(x - y),
                    BinOp::Mul => num_v(x * y),
                    BinOp::Div if y == 0.0 => Err("division by zero".into()),
                    BinOp::Div => num_v(x / y),
                    BinOp::Mod if y == 0.0 => Err("modulo by zero".into()),
                    BinOp::Mod => num_v(x - y * (x / y).floor()),
                    _ => num_v(x.powf(y)),
                }
            }
        }
    }

    fn regex(&self, f: F, text: &Expr, pat: &Pattern, extra: &[Expr]) -> EvalResult {
        let re = match pat {
            Pattern::Fixed(r) => r.clone(),
            Pattern::Dynamic(p, flags) => {
                let Some(p) = self.eval_text(p)? else { return Ok(Value::Null) };
                let fl = match flags {
                    Some(f) => self.eval_text(f)?.unwrap_or_default(),
                    None => String::new(),
                };
                dynamic_regex(&p, &fl)?
            }
        };
        let tv = self.eval(text)?;
        if tv.is_null() {
            return Ok(Value::Null);
        }
        let t = self.text(&tv);
        Ok(match f {
            F::Matches | F::RegexCi => Value::Bool(re.is_match(&t)),
            F::Capture => {
                let Some(caps) = re.captures(&t) else { return Ok(Value::Null) };
                let m = match extra.first() {
                    None => caps.get(if caps.len() > 1 { 1 } else { 0 }),
                    Some(g) => match self.eval(g)? {
                        Value::Num(n) if n >= 0.0 && n.fract() == 0.0 => caps.get(n as usize),
                        Value::Str(name) => match parse_num(&name) {
                            Some(n) if n >= 0.0 && n.fract() == 0.0 => caps.get(n as usize),
                            _ => caps.name(&name),
                        },
                        v => return Err(format!("capture(): the group is a number or a name, not {}", self.show(&v))),
                    },
                };
                m.map_or(Value::Null, |m| Value::str(m.as_str()))
            }
            F::Captures => match re.captures(&t) {
                None => Value::list(vec![]),
                Some(caps) => Value::list(caps.iter().skip(1).map(|m| m.map_or(Value::Null, |m| Value::str(m.as_str()))).collect()),
            },
            F::RegexReplace => {
                let rep = match extra.first() {
                    Some(r) => self.eval_text(r)?.unwrap_or_default(),
                    None => String::new(),
                };
                let s = re.replace_all(&t, rep.as_str()).into_owned();
                if s.len() > MAX_TEXT {
                    return Err("text longer than 1 MiB".into());
                }
                Value::str(s)
            }
            F::RegexSplit => Value::list(re.split(&t).map(Value::str).collect()),
            F::RegexCount => Value::Num(re.find_iter(&t).count() as f64),
            F::RegexFindAll => Value::list(re.find_iter(&t).map(|m| Value::str(m.as_str())).collect()),
            _ => unreachable!("not a regex function"),
        })
    }

    fn agg(&self, slot: usize) -> EvalResult {
        let (Some(agg), Some(data)) = (self.aggs.get(slot), self.agg_data.get(slot)) else {
            return Err("aggregates (count_of, is_unique, sum_of, ...) are computed over a rule's scope and cannot be used here".into());
        };
        match (data, agg.kind) {
            (AggData::Tally(_, n), AggKind::CountOf) if agg.key.is_none() => Ok(Value::Num(*n as f64)),
            (AggData::Tally(t, _), AggKind::CountOf | AggKind::IsUnique) => {
                let key = agg.key.as_ref().expect("count_of with a key");
                let v = self.key_value(key)?;
                let k = if agg.exact { Key::exact(&v) } else { Key::of(&v) };
                let c = t.get(&k).copied().unwrap_or(0);
                if agg.kind == AggKind::IsUnique && k == Key::Empty {
                    // a missing value is neither unique nor shared: the check is missing
                    return Ok(Value::Null);
                }
                Ok(if agg.kind == AggKind::CountOf { Value::Num(c as f64) } else { Value::Bool(c <= 1) })
            }
            (AggData::Tally(t, _), AggKind::DistinctOf) => Ok(Value::Num(t.keys().filter(|k| **k != Key::Empty).count() as f64)),
            (AggData::Scalar(v), _) => Ok(v.clone()),
            (AggData::Tally(..), _) => Err("internal: aggregate data of the wrong kind".into()),
        }
    }

    /// The tally key value of an element: elements and lists of elements by name.
    pub fn key_value(&self, c: &Expr) -> EvalResult {
        let v = self.eval(c)?;
        Ok(self.named(v))
    }

    fn lambda_list(&self, args: &[Expr]) -> Result<Vec<Value>, String> {
        let v = self.eval(&args[0])?;
        Ok(self.list_of(v))
    }

    fn lazy(&self, l: L, args: &[Expr]) -> EvalResult {
        match l {
            L::If => {
                if self.truth(&args[0])? == Some(true) {
                    self.eval(&args[1])
                } else {
                    args.get(2).map_or(Ok(Value::Null), |e| self.eval(e))
                }
            }
            L::Ifs => {
                let mut i = 0;
                while i + 1 < args.len() {
                    if self.truth(&args[i])? == Some(true) {
                        return self.eval(&args[i + 1]);
                    }
                    i += 2;
                }
                args.get(i).map_or(Ok(Value::Null), |e| self.eval(e))
            }
            L::Switch => {
                let x = self.eval(&args[0])?;
                let mut i = 1;
                while i + 1 < args.len() {
                    let k = self.eval(&args[i])?;
                    if self.eq(&x, &k)? == Some(true) {
                        return self.eval(&args[i + 1]);
                    }
                    i += 2;
                }
                args.get(i).map_or(Ok(Value::Null), |e| self.eval(e))
            }
            L::And => {
                let mut acc = Some(true);
                for a in args {
                    acc = and3(acc, self.truth(a)?);
                    if acc == Some(false) {
                        break;
                    }
                }
                Ok(opt(acc))
            }
            L::Or => {
                let mut acc = Some(false);
                for a in args {
                    acc = or3(acc, self.truth(a)?);
                    if acc == Some(true) {
                        break;
                    }
                }
                Ok(opt(acc))
            }
            L::Coalesce => {
                for a in args {
                    let v = self.eval(a)?;
                    if !v.is_empty() {
                        return Ok(v);
                    }
                }
                Ok(Value::Null)
            }
            L::IfError => match self.eval(&args[0]) {
                Ok(v) => Ok(v),
                Err(_) => self.eval(&args[1]),
            },
            L::Elements => {
                let pat = self.eval_text(&args[0])?.unwrap_or_default();
                let ids = self.cx.elements_of(&pat);
                let mut out = Vec::new();
                for &id in ids.iter() {
                    let item = Value::Elem(id);
                    if let Some(cond) = args.get(1) {
                        if self.with(&item).truth(cond)? != Some(true) {
                            continue;
                        }
                    }
                    out.push(item);
                }
                Ok(Value::list(out))
            }
            L::Any | L::All | L::NoneOf | L::Count | L::First | L::Filter => {
                let items = self.lambda_list(args)?;
                let test = |e: &Self, x: &Value| -> Result<bool, String> {
                    Ok(match args.get(1) {
                        Some(c) => e.with(x).truth(c)? == Some(true),
                        // count() and first() without a test: the values that are there
                        None if matches!(l, L::Count | L::First) => !x.is_null(),
                        None => x.truth()? == Some(true),
                    })
                };
                match l {
                    L::Any => {
                        for x in &items {
                            if test(self, x)? {
                                return Ok(Value::Bool(true));
                            }
                        }
                        Ok(Value::Bool(false))
                    }
                    L::NoneOf => {
                        for x in &items {
                            if test(self, x)? {
                                return Ok(Value::Bool(false));
                            }
                        }
                        Ok(Value::Bool(true))
                    }
                    L::All => {
                        for x in &items {
                            if !test(self, x)? {
                                return Ok(Value::Bool(false));
                            }
                        }
                        Ok(Value::Bool(true))
                    }
                    L::Count => {
                        let mut n = 0usize;
                        for x in &items {
                            if test(self, x)? {
                                n += 1;
                            }
                        }
                        Ok(Value::Num(n as f64))
                    }
                    L::First => {
                        for x in &items {
                            if test(self, x)? {
                                return Ok(x.clone());
                            }
                        }
                        Ok(Value::Null)
                    }
                    _ => {
                        let mut out = Vec::new();
                        for x in items {
                            if test(self, &x)? {
                                out.push(x);
                            }
                        }
                        Ok(Value::list(out))
                    }
                }
            }
            L::Map => {
                let items = self.lambda_list(args)?;
                let mut out = Vec::with_capacity(items.len());
                for x in &items {
                    out.push(self.with(x).eval(&args[1])?);
                }
                Ok(Value::list(out))
            }
            L::Sum | L::Avg => {
                let items = self.lambda_list(args)?;
                let mut s = 0.0;
                let mut n = 0usize;
                for x in &items {
                    let v = match args.get(1) {
                        Some(c) => self.with(x).eval(c)?,
                        None => x.clone(),
                    };
                    if let Some(k) = self.num(&v, if l == L::Sum { "sum()" } else { "avg()" })? {
                        s += k;
                        n += 1;
                    }
                }
                if l == L::Sum {
                    num_v(s)
                } else if n == 0 {
                    Ok(Value::Null)
                } else {
                    num_v(s / n as f64)
                }
            }
            L::MinBy | L::MaxBy => {
                let items = self.lambda_list(args)?;
                let mut best: Option<(f64, Value)> = None;
                for x in items {
                    let Some(k) = self.num(&self.with(&x).eval(&args[1])?, "minby()/maxby()")? else { continue };
                    let better = match &best {
                        None => true,
                        Some((b, _)) => (l == L::MinBy && k < *b) || (l == L::MaxBy && k > *b),
                    };
                    if better {
                        best = Some((k, x));
                    }
                }
                Ok(best.map_or(Value::Null, |b| b.1))
            }
        }
    }

    fn arg_text(&self, args: &[Expr], i: usize) -> Result<Option<String>, String> {
        match args.get(i) {
            Some(c) => self.eval_text(c),
            None => Ok(None),
        }
    }

    fn arg_int(&self, args: &[Expr], i: usize, what: &str) -> Result<Option<i64>, String> {
        let Some(c) = args.get(i) else { return Ok(None) };
        let Some(n) = self.eval_num(c, what)? else { return Ok(None) };
        if n.fract() != 0.0 || n.abs() > 1e12 {
            return Err(format!("{what}: {n} is not a whole number"));
        }
        Ok(Some(n as i64))
    }

    /// Element argument `i`, or the current element.
    fn arg_elem(&self, args: &[Expr], i: usize) -> Result<Option<u64>, String> {
        match args.get(i) {
            None => self.cur().map(Some),
            Some(c) => match self.eval(c)? {
                Value::Elem(id) => Ok(Some(id)),
                Value::Null => Ok(None),
                v => Err(format!("{} is {}, not an element", self.show(&v), v.kind())),
            },
        }
    }

    fn bbox(&self, id: u64) -> Result<Option<[f64; 6]>, String> {
        if let Some(b) = self.cache.boxes.borrow().get(&id) {
            return Ok(*b);
        }
        let k = self.cx.kernel();
        let b = k.shape(id).map_err(|e| e.to_string())?.and_then(|s| s.world_mesh(1.0).bbox()).map(|(a, b)| [a.x, a.y, a.z, b.x, b.y, b.z]);
        self.cache.boxes.borrow_mut().insert(id, b);
        Ok(b)
    }

    fn call(&self, f: F, args: &[Expr]) -> EvalResult {
        let v = |i: usize| self.eval(&args[i]);
        let t = |i: usize| self.arg_text(args, i);
        let n = |i: usize, w: &str| self.eval_num(&args[i], w);
        macro_rules! math1 {
            ($name:expr, $op:expr) => {{
                let Some(x) = n(0, $name)? else { return Ok(Value::Null) };
                num_v($op(x))
            }};
        }
        macro_rules! text1 {
            ($op:expr) => {{
                let Some(s) = t(0)? else { return Ok(Value::Null) };
                Ok(Value::str($op(&s)))
            }};
        }
        match f {
            F::Not => Ok(opt(v(0)?.truth()?.map(|b| !b))),
            F::Xor => {
                let (a, b) = (v(0)?.truth()?, v(1)?.truth()?);
                Ok(match (a, b) {
                    (Some(a), Some(b)) => Value::Bool(a != b),
                    _ => Value::Null,
                })
            }
            F::IsNull => Ok(Value::Bool(v(0)?.is_null())),
            F::IsEmpty => Ok(Value::Bool(v(0)?.is_empty())),
            F::Exists => Ok(Value::Bool(!v(0)?.is_empty())),
            F::TypeOf => Ok(Value::str(v(0)?.kind())),
            F::IsNumber => Ok(Value::Bool(matches!(v(0)?, Value::Num(_)) || matches!(v(0)?, Value::Str(s) if parse_num(&s).is_some()))),
            F::IsInteger => Ok(Value::Bool(v(0)?.as_num().is_some_and(|x| x.fract() == 0.0) && !matches!(v(0)?, Value::Bool(_)))),
            F::IsText => Ok(Value::Bool(matches!(v(0)?, Value::Str(_)))),
            F::IsBool => Ok(Value::Bool(match v(0)? {
                Value::Bool(_) => true,
                Value::Str(s) => !s.trim().is_empty() && parse_bool(&s).is_some(),
                _ => false,
            })),
            F::Len => match v(0)? {
                Value::Null => Ok(Value::Null),
                Value::List(l) => Ok(Value::Num(l.len() as f64)),
                x => Ok(Value::Num(self.text(&x).chars().count() as f64)),
            },
            F::Upper => text1!(|s: &str| s.to_uppercase()),
            F::Lower => text1!(|s: &str| s.to_lowercase()),
            F::Trim => text1!(|s: &str| s.trim().to_string()),
            F::LTrim => text1!(|s: &str| s.trim_start().to_string()),
            F::RTrim => text1!(|s: &str| s.trim_end().to_string()),
            F::Contains | F::StartsWith | F::EndsWith => {
                let a = v(0)?;
                let ci = match args.get(2) {
                    Some(c) => self.eval(c)?.truth()?.unwrap_or(false),
                    None => false,
                };
                if let (Value::List(l), F::Contains) = (&a, f) {
                    let b = v(1)?;
                    for x in l.iter() {
                        let hit = if ci { Key::of(&self.named(x.clone())) == Key::of(&self.named(b.clone())) } else { self.eq(x, &b)? == Some(true) };
                        if hit {
                            return Ok(Value::Bool(true));
                        }
                    }
                    return Ok(Value::Bool(false));
                }
                if a.is_null() {
                    return Ok(Value::Null);
                }
                let Some(sub) = t(1)? else { return Ok(Value::Null) };
                let (s, sub) = if ci { (self.text(&a).to_lowercase(), sub.to_lowercase()) } else { (self.text(&a), sub) };
                Ok(Value::Bool(match f {
                    F::Contains => s.contains(&sub),
                    F::StartsWith => s.starts_with(&sub),
                    _ => s.ends_with(&sub),
                }))
            }
            F::Substring | F::Mid | F::Left | F::Right => {
                let Some(s) = t(0)? else { return Ok(Value::Null) };
                let chars: Vec<char> = s.chars().collect();
                let len = chars.len() as i64;
                let (start, count) = match f {
                    F::Substring => {
                        let st = self.arg_int(args, 1, "substring() start")?.unwrap_or(0);
                        let st = if st < 0 { (len + st).max(0) } else { st.min(len) };
                        (st, self.arg_int(args, 2, "substring() length")?.unwrap_or(len - st))
                    }
                    F::Mid => (self.arg_int(args, 1, "mid() start")?.unwrap_or(1).max(1) - 1, self.arg_int(args, 2, "mid() length")?.unwrap_or(0)),
                    F::Left => (0, self.arg_int(args, 1, "left() count")?.unwrap_or(0)),
                    _ => {
                        let c = self.arg_int(args, 1, "right() count")?.unwrap_or(0).clamp(0, len);
                        (len - c, c)
                    }
                };
                let start = start.clamp(0, len) as usize;
                let end = (start as i64 + count.max(0)).min(len) as usize;
                Ok(Value::str(chars[start..end.max(start)].iter().collect::<String>()))
            }
            F::Replace => {
                let Some(s) = t(0)? else { return Ok(Value::Null) };
                let from = t(1)?.unwrap_or_default();
                let to = t(2)?.unwrap_or_default();
                if from.is_empty() {
                    return Ok(Value::str(s));
                }
                let r = s.replace(&from, &to);
                if r.len() > MAX_TEXT {
                    return Err("text longer than 1 MiB".into());
                }
                Ok(Value::str(r))
            }
            F::Concat => {
                let mut s = String::new();
                for a in args {
                    let x = self.eval(a)?;
                    s.push_str(&self.text(&x));
                    if s.len() > MAX_TEXT {
                        return Err("text longer than 1 MiB".into());
                    }
                }
                Ok(Value::str(s))
            }
            F::Text => {
                let x = v(0)?;
                Ok(if x.is_null() { Value::Null } else { Value::str(self.text(&x)) })
            }
            F::Num => {
                let x = v(0)?;
                Ok(match x {
                    Value::Num(_) => x,
                    Value::Bool(b) => Value::Num(b as u8 as f64),
                    Value::Str(s) => parse_num(&s).map_or(Value::Null, Value::Num),
                    _ => Value::Null,
                })
            }
            F::Bool => Ok(match v(0)? {
                Value::Str(s) => parse_bool(&s).map_or(Value::Null, Value::Bool),
                x => opt(x.truth().unwrap_or(None)),
            }),
            F::IndexOf => {
                let Some(s) = t(0)? else { return Ok(Value::Null) };
                let sub = t(1)?.unwrap_or_default();
                Ok(Value::Num(s.find(&sub).map_or(-1.0, |b| s[..b].chars().count() as f64)))
            }
            F::Split => {
                let Some(s) = t(0)? else { return Ok(Value::Null) };
                let sep = t(1)?.unwrap_or_default();
                Ok(Value::list(if sep.is_empty() { s.chars().map(|c| Value::str(c.to_string())).collect() } else { s.split(sep.as_str()).map(Value::str).collect() }))
            }
            F::Join => {
                let l = self.list_of(v(0)?);
                let sep = if args.len() > 1 { t(1)?.unwrap_or_default() } else { ", ".into() };
                let s = l.iter().map(|x| self.text(x)).collect::<Vec<_>>().join(&sep);
                if s.len() > MAX_TEXT {
                    return Err("text longer than 1 MiB".into());
                }
                Ok(Value::str(s))
            }
            F::Repeat => {
                let Some(s) = t(0)? else { return Ok(Value::Null) };
                let k = self.arg_int(args, 1, "repeat() count")?.unwrap_or(0).max(0) as usize;
                if s.len().saturating_mul(k) > MAX_TEXT {
                    return Err("text longer than 1 MiB".into());
                }
                Ok(Value::str(s.repeat(k)))
            }
            F::PadLeft | F::PadRight => {
                let Some(s) = t(0)? else { return Ok(Value::Null) };
                let w = self.arg_int(args, 1, "pad width")?.unwrap_or(0).clamp(0, 100_000) as usize;
                let pad = t(2)?.and_then(|p| p.chars().next()).unwrap_or(' ');
                let have = s.chars().count();
                if have >= w {
                    return Ok(Value::str(s));
                }
                let fill: String = std::iter::repeat_n(pad, w - have).collect();
                Ok(Value::str(if f == F::PadLeft { fill + &s } else { s + &fill }))
            }
            F::Same => {
                let (a, b) = (v(0)?, v(1)?);
                if a.is_null() || b.is_null() {
                    return Ok(Value::Null);
                }
                Ok(Value::Bool(Key::of(&self.named(a)) == Key::of(&self.named(b))))
            }
            F::Format => {
                let Some(x) = n(0, "format()")? else { return Ok(Value::Null) };
                let d = self.arg_int(args, 1, "format() decimals")?.unwrap_or(0).clamp(0, 15) as usize;
                Ok(Value::str(format!("{:.*}", d, round_to(x, d as i32, 0))))
            }
            F::IsGuid => Ok(match t(0)? {
                None => Value::Null,
                Some(s) => Value::Bool(is_guid(&s)),
            }),
            F::IsDate => Ok(match t(0)? {
                None => Value::Null,
                Some(s) => Value::Bool(is_date(&s)),
            }),
            F::Today => today(),
            F::Rank => {
                let x = v(0)?;
                if x.is_null() {
                    return Ok(Value::Null);
                }
                let scale = match v(1)? {
                    Value::Str(s) => s.split(',').map(|p| Value::str(p.trim())).collect::<Vec<_>>(),
                    other => self.list_of(other),
                };
                let k = Key::of(&self.named(x));
                Ok(scale.iter().position(|s| Key::of(&self.named(s.clone())) == k).map_or(Value::Null, |p| Value::Num(p as f64 + 1.0)))
            }
            F::RegexEscape => text1!(|s: &str| regex::escape(s)),
            F::Abs => math1!("abs()", f64::abs),
            F::Round | F::RoundUp | F::RoundDown => {
                let Some(x) = n(0, "round()")? else { return Ok(Value::Null) };
                let d = self.arg_int(args, 1, "round() decimals")?.unwrap_or(0).clamp(-15, 15) as i32;
                num_v(round_to(x, d, match f {
                    F::Round => 0,
                    F::RoundUp => 1,
                    _ => 2,
                }))
            }
            F::Floor => math1!("floor()", f64::floor),
            F::Ceil => math1!("ceil()", f64::ceil),
            F::Trunc => math1!("trunc()", f64::trunc),
            F::Sqrt => {
                let Some(x) = n(0, "sqrt()")? else { return Ok(Value::Null) };
                if x < 0.0 {
                    return Err(format!("sqrt() of a negative number ({})", num_text(x)));
                }
                num_v(x.sqrt())
            }
            F::Pow => {
                let (Some(a), Some(b)) = (n(0, "pow()")?, n(1, "pow()")?) else { return Ok(Value::Null) };
                num_v(a.powf(b))
            }
            F::Exp => math1!("exp()", f64::exp),
            F::Ln | F::Log | F::Log10 => {
                let Some(x) = n(0, "log()")? else { return Ok(Value::Null) };
                if x <= 0.0 {
                    return Err(format!("logarithm of {} (must be > 0)", num_text(x)));
                }
                match f {
                    F::Ln => num_v(x.ln()),
                    F::Log10 => num_v(x.log10()),
                    _ => match args.get(1) {
                        None => num_v(x.log10()),
                        Some(_) => {
                            let Some(b) = n(1, "log() base")? else { return Ok(Value::Null) };
                            if b <= 0.0 || b == 1.0 {
                                return Err(format!("log() base {} (must be > 0 and not 1)", num_text(b)));
                            }
                            num_v(x.log(b))
                        }
                    },
                }
            }
            F::Sin => math1!("sin()", f64::sin),
            F::Cos => math1!("cos()", f64::cos),
            F::Tan => math1!("tan()", f64::tan),
            F::Asin => math1!("asin()", f64::asin),
            F::Acos => math1!("acos()", f64::acos),
            F::Atan => math1!("atan()", f64::atan),
            F::Atan2 => {
                let (Some(y), Some(x)) = (n(0, "atan2()")?, n(1, "atan2()")?) else { return Ok(Value::Null) };
                num_v(y.atan2(x))
            }
            F::Pi => Ok(Value::Num(std::f64::consts::PI)),
            F::Min | F::Max => {
                let mut best: Option<f64> = None;
                for a in args {
                    for x in self.list_of(self.eval(a)?) {
                        let Some(k) = self.num(&x, if f == F::Min { "min()" } else { "max()" })? else { continue };
                        best = Some(match best {
                            None => k,
                            Some(b) if f == F::Min => b.min(k),
                            Some(b) => b.max(k),
                        });
                    }
                }
                Ok(best.map_or(Value::Null, Value::Num))
            }
            F::Sign => math1!("sign()", |x: f64| if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { 0.0 }),
            F::Mod => {
                let (Some(a), Some(b)) = (n(0, "mod()")?, n(1, "mod()")?) else { return Ok(Value::Null) };
                if b == 0.0 {
                    return Err("mod() by zero".into());
                }
                num_v(a - b * (a / b).floor())
            }
            F::Clamp => {
                let (Some(x), Some(lo), Some(hi)) = (n(0, "clamp()")?, n(1, "clamp()")?, n(2, "clamp()")?) else { return Ok(Value::Null) };
                if lo > hi {
                    return Err("clamp(): the low bound is above the high bound".into());
                }
                num_v(x.clamp(lo, hi))
            }
            F::Approx => {
                let (Some(a), Some(b), Some(tol)) = (n(0, "approx()")?, n(1, "approx()")?, n(2, "approx()")?) else { return Ok(Value::Null) };
                // the bounds b - tol and b + tol, widened by a few ULPs: |a - b|
                // and the bounds themselves round, so a value written on the
                // bound (1.000002 for 1 within 2e-6) would fall just outside it
                let tol = tol.abs();
                let (lo, hi) = (b - tol, b + tol);
                let ulps = |x: f64| x.abs() * 8.0 * f64::EPSILON;
                Ok(Value::Bool(a >= lo - ulps(lo) && a <= hi + ulps(hi)))
            }
            F::Degrees => math1!("degrees()", f64::to_degrees),
            F::Radians => math1!("radians()", f64::to_radians),
            F::List => Ok(Value::list(args.iter().map(|a| self.eval(a)).collect::<Result<_, _>>()?)),
            F::At => {
                let l = self.list_of(v(0)?);
                let Some(i) = self.arg_int(args, 1, "at() index")? else { return Ok(Value::Null) };
                let i = if i < 0 { l.len() as i64 + i } else { i };
                Ok(if i < 0 { Value::Null } else { l.get(i as usize).cloned().unwrap_or(Value::Null) })
            }
            F::Last => Ok(self.list_of(v(0)?).pop().unwrap_or(Value::Null)),
            F::Distinct => {
                let mut seen = std::collections::HashSet::new();
                let mut out = Vec::new();
                for x in self.list_of(v(0)?) {
                    if seen.insert(Key::of(&self.named(x.clone()))) {
                        out.push(x);
                    }
                }
                Ok(Value::list(out))
            }
            F::Sort => {
                let mut l: Vec<Value> = self.list_of(v(0)?).into_iter().map(|x| self.named(x)).collect();
                let all_num = l.iter().all(|x| x.is_null() || x.as_num().is_some());
                l.sort_by(|a, b| {
                    if all_num {
                        a.as_num().unwrap_or(f64::NEG_INFINITY).partial_cmp(&b.as_num().unwrap_or(f64::NEG_INFINITY)).unwrap_or(Ordering::Equal)
                    } else {
                        a.to_string().cmp(&b.to_string())
                    }
                });
                Ok(Value::list(l))
            }
            F::Convert => {
                let Some(x) = n(0, "convert()")? else { return Ok(Value::Null) };
                let (from, to) = if args.len() == 3 {
                    (t(1)?.unwrap_or_default(), t(2)?.unwrap_or_default())
                } else {
                    let to = t(1)?.unwrap_or_default();
                    let (dim, _) = units::unit(&to).ok_or_else(|| format!("unknown unit {to:?}"))?;
                    let from = self.cx.units.symbol(dim.ifc_unit_type()).map(str::to_string).unwrap_or_else(|| si_symbol(dim).to_string());
                    (from, to)
                };
                num_v(units::convert(x, &from, &to)?)
            }
            F::Unit => {
                let Some(k) = t(0)? else { return Ok(Value::Null) };
                let ty = k.trim().to_ascii_uppercase();
                let ty = if ty.ends_with("UNIT") { ty } else { format!("{ty}UNIT") };
                Ok(self.cx.units.symbol(&ty).map_or(Value::Null, Value::str))
            }
            F::Schema => Ok(Value::str(self.cx.schema.as_str())),
            F::IdsFacet => {
                let id = self.cur()?;
                let Some(src) = t(0)? else { return Ok(Value::Null) };
                let c = crate::ids::check::parsed(&src)?;
                Ok(Value::Bool(crate::ids::check::eval(self.cx, id, &c)))
            }
            F::IsA => {
                let (id, pat) = if args.len() == 2 { (self.arg_elem(args, 0)?, t(1)?) } else { (Some(self.cur()?), t(0)?) };
                let (Some(id), Some(pat)) = (id, pat) else { return Ok(Value::Null) };
                let ty = self.cx.m.type_of(id).unwrap_or("");
                Ok(Value::Bool(pat.split(',').any(|p| wildcard(ty, &p.trim().to_ascii_uppercase()))))
            }
            F::HasPset | F::Psets => {
                let id = if (f == F::HasPset && args.len() == 2) || (f == F::Psets && args.len() == 1) { self.arg_elem(args, args.len() - 1)? } else { Some(self.cur()?) };
                let Some(id) = id else { return Ok(Value::Null) };
                let r = self.record(id)?;
                if f == F::HasPset {
                    let Some(name) = t(0)? else { return Ok(Value::Null) };
                    Ok(Value::Bool(r.props.iter().any(|p| p.0.eq_ignore_ascii_case(&name) || wildcard(&p.0.to_lowercase(), &name.to_lowercase()))))
                } else {
                    let mut names: Vec<Value> = Vec::new();
                    for p in &r.props {
                        if !names.iter().any(|n| matches!(n, Value::Str(s) if **s == *p.0)) {
                            names.push(Value::str(p.0.as_str()));
                        }
                    }
                    Ok(Value::list(names))
                }
            }
            F::Attr => {
                // attr('OverallHeight'): an attribute by name, never a property
                if let Value::Str(s) = self.eval(&args[0])? {
                    if parse_num(&s).is_none() {
                        let Some(id) = self.arg_elem(args, 1)? else { return Ok(Value::Null) };
                        return self.attr_by_name(id, &s.to_ascii_lowercase());
                    }
                }
                let Some(i) = self.arg_int(args, 0, "attr() position")? else { return Ok(Value::Null) };
                let Some(id) = self.arg_elem(args, 1)? else { return Ok(Value::Null) };
                if i < 0 {
                    return Err("attr(): positions start at 0".into());
                }
                self.raw(id, i as usize)
            }
            F::Location | F::BboxMin | F::BboxMax | F::BboxSize => {
                let id = self.cur()?;
                let axis = t(0)?.unwrap_or_default().to_ascii_lowercase();
                let ax = match axis.as_str() {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    a => return Err(format!("axis {a:?}: use 'x', 'y' or 'z'")),
                };
                if f == F::Location {
                    let pl = self.cx.m.args(id).ok().and_then(|a| a.get(5).and_then(|v| v.as_ref()));
                    let Some(pl) = pl else { return Ok(Value::Null) };
                    let tf = self.cx.kernel().object_transform(pl);
                    return num_v([tf.t.x, tf.t.y, tf.t.z][ax]);
                }
                let Some(b) = self.bbox(id)? else { return Ok(Value::Null) };
                num_v(match f {
                    F::BboxMin => b[ax],
                    F::BboxMax => b[ax + 3],
                    _ => b[ax + 3] - b[ax],
                })
            }
            F::RegexCi | F::Matches | F::Capture | F::Captures | F::RegexReplace | F::RegexSplit | F::RegexCount | F::RegexFindAll => unreachable!("regex functions compile to Expr::Re"),
        }
    }
}

/// The SI unit of a kind, when the model gives none.
fn si_symbol(d: units::Dim) -> &'static str {
    match d {
        units::Dim::Length => "m",
        units::Dim::Area => "m2",
        units::Dim::Volume => "m3",
        units::Dim::Angle => "rad",
        units::Dim::Mass => "kg",
        units::Dim::Time => "s",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::V;

    #[test]
    fn dates() {
        assert!(is_date("2026-12-13"));
        assert!(is_date("2024-02-29"));
        assert!(!is_date("2023-02-29"));
        assert!(!is_date("2026-13-01"));
        assert!(!is_date("2026-1-01"));
        assert!(is_date("2026-12-13T10:20:30Z"));
        assert!(is_date("2026-12-13 10:20"));
        assert!(!is_date("2026-12-13Tnoon"));
        assert!(!is_date(""));
        assert!(matches!(today(), Ok(V::Str(s)) if is_date(&s)));
    }

    #[test]
    fn guids() {
        assert!(is_guid("1Ri6dAvFvEOxun_An4x7pU"));
        assert!(is_guid("3$$$$$$$$$$$$$$$$$$$$$"));
        assert!(!is_guid("4Ri6dAvFvEOxun_An4x7pU"), "more than 128 bits");
        assert!(!is_guid("1Ri6dAvFvEOxun_An4x7p"));
        assert!(!is_guid("1Ri6dAvFvEOxun-An4x7pU"));
    }

    #[test]
    fn rounding() {
        assert_eq!(round_to(2.5, 0, 0), 3.0);
        assert_eq!(round_to(-2.5, 0, 0), -3.0);
        assert_eq!(round_to(2.675, 2, 0), 2.68);
        assert_eq!(round_to(1234.0, -2, 0), 1200.0);
        assert_eq!(round_to(1.01, 0, 1), 2.0);
        assert_eq!(round_to(-1.01, 0, 1), -2.0);
        assert_eq!(round_to(1.99, 0, 2), 1.0);
        assert_eq!(round_to(-1.99, 0, 2), -1.0);
    }

    #[test]
    fn kleene() {
        assert_eq!(and3(None, Some(false)), Some(false));
        assert_eq!(and3(None, Some(true)), None);
        assert_eq!(or3(None, Some(true)), Some(true));
        assert_eq!(or3(None, Some(false)), None);
    }
}
