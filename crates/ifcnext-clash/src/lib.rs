//! Clash detection for IFC models.
//!
//! A [`Test`] checks one set of elements (`a`) against another (`b`), in one
//! model or across several, the way Navisworks' Clash Detective does:
//!
//! * [`Kind::Hard`]: the elements' solids overlap by more than `tolerance`.
//! * [`Kind::Clearance`]: they come closer than `tolerance` (overlaps included).
//! * [`Kind::Duplicate`]: they have the same box and volume, within `tolerance`.
//!
//! Each side selects elements by model, type (with `*` wildcards) and the same
//! filters as `ifcnext elements -w` (`Pset_WallCommon.IsExternal=true`,
//! `storey=Level 1`, `name~duct`). [`Ignore`] rules drop the pairs a checker
//! does not want to see: same value of a field (same system, same storey,
//! same type), elements related in the model (a door and the wall it fills,
//! parts of one assembly), or elements from the same model.
//!
//! The work is a box sweep along x, then an exact check on the triangles of
//! each candidate pair through a [`bvh::Bvh`] per element, in parallel.
//! Coordinates are metres in the models' shared world space.

pub mod bvh;
pub mod geo;

use bvh::Bvh;
use geo::{triangle_crossings, Aabb};
use ifcnext::geom::{Kernel, Settings};
use ifcnext::math::V3;
use ifcnext::query::{wildcard, Filter, Index, Need, Record, Val};
use ifcnext::Model;
use rayon::prelude::*;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Milliseconds since a step started; 0 where there is no clock (the plain
/// browser module, where `Instant::now` panics: the host times the call).
struct Clock {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    t: std::time::Instant,
}

impl Clock {
    fn start() -> Clock {
        Clock {
            #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
            t: std::time::Instant::now(),
        }
    }
    fn ms(&self) -> f64 {
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        return self.t.elapsed().as_secs_f64() * 1e3;
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        return 0.0;
    }
}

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
    fn matches(&self, model: &str, ty: &str, rec: &Record) -> bool {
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

/// Most pairs of elements with boxes that meet that one test looks at (each
/// takes 16 bytes). Models give far fewer; a clearance of hundreds of metres gives all.
const MAX_CANDIDATES: usize = 20_000_000;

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

    fn fields(&self) -> impl Iterator<Item = &str> {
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

/// An element taking part in a run.
#[derive(Clone, Debug)]
pub struct Item {
    /// Index into the models given to [`run`].
    pub model: usize,
    pub id: u64,
    pub guid: String,
    /// Upper-case entity type.
    pub ty: String,
    pub name: String,
    pub storey: String,
    /// Values of the `ignore.same` fields, in the order of [`Run::same_fields`].
    same: Vec<Option<String>>,
}

/// An element's geometry, in metres.
struct ElementGeometry {
    bounds: Aabb,
    /// Distinct vertices (for the inside test).
    vertices: Vec<V3>,
    volume: f64,
    closed: bool,
    bvh: Bvh,
}

/// One clash.
#[derive(Clone, Debug)]
pub struct Clash {
    /// Index into [`Report::items`].
    pub a: usize,
    pub b: usize,
    /// Metres; negative: how deep the elements overlap (hard), else the gap.
    pub distance: f64,
    /// A point of the clash (centre of the overlap, or midway across the gap).
    pub point: V3,
    /// The region of the clash, to zoom to.
    pub region: Aabb,
}

/// The result of one test.
#[derive(Clone, Debug)]
pub struct TestResult {
    pub test: Test,
    pub clashes: Vec<Clash>,
    /// Pairs whose boxes met (before ignore rules).
    pub candidates: usize,
    /// Pairs checked on their triangles (after ignore rules).
    pub checked: usize,
    /// Clashes found beyond `limit`, not listed.
    pub dropped: usize,
    pub ms: f64,
}

/// Everything a run found.
pub struct Report {
    pub models: Vec<String>,
    pub items: Vec<Item>,
    pub tests: Vec<TestResult>,
    /// Elements whose geometry failed: `(model, id, message)`. A test that was
    /// not run because too many elements are near each other is here too, with id 0.
    pub errors: Vec<(usize, u64, String)>,
    pub mesh_ms: f64,
    pub triangles: usize,
}

/// Element geometry kept between runs over one model, so that running the
/// tests again (another tolerance, another selection) does not mesh again.
/// Keep one per model, for as long as the model is open.
pub struct Cache {
    geos: HashMap<u64, Meshed>,
    triangles: usize,
    budget: usize,
}

/// Triangles a [`Cache`] keeps by default (about 150 bytes each): past this,
/// the elements not kept are meshed again on each run.
pub const CACHE_TRIANGLES: usize = 2_000_000;

impl Default for Cache {
    fn default() -> Self {
        Cache::with_budget(CACHE_TRIANGLES)
    }
}

impl Cache {
    pub fn with_budget(triangles: usize) -> Cache {
        Cache { geos: HashMap::new(), triangles: 0, budget: triangles }
    }
    /// Elements whose geometry is kept.
    pub fn len(&self) -> usize {
        self.geos.len()
    }
    pub fn is_empty(&self) -> bool {
        self.geos.is_empty()
    }
    /// Whether the budget has no room left.
    pub fn is_full(&self) -> bool {
        self.triangles >= self.budget
    }
    fn keep_if_room(&mut self, id: u64, g: &Meshed) {
        let n = match g {
            Ok(Some(g)) => g.bvh.tris.len(),
            _ => 0,
        };
        if self.triangles + n <= self.budget {
            self.triangles += n;
            self.geos.insert(id, g.clone());
        }
    }
}

/// Geometry settings of the clash kernel: no type is left out, so a
/// selection naming `IfcSpace` (or openings) finds them. A selection that
/// names no types leaves out [`NOT_ELEMENTS`] itself.
fn kernel_settings() -> Settings {
    Settings { exclude: vec![], ..Settings::default() }
}

/// Products meshed at once by [`prepare`], between checks of the budget.
const PREPARE_BATCH: usize = 2048;

/// Mesh the elements of `model` into `cache` ahead of the first run (while
/// the user sets up the tests): that run then only checks. Stops when the
/// cache is full. Returns the elements meshed.
pub fn prepare(model: &Model, cache: &mut Cache) -> usize {
    let kernel = Kernel::new(model, kernel_settings());
    let todo: Vec<u64> = kernel
        .products()
        .into_iter()
        .filter(|id| !cache.geos.contains_key(id) && model.type_of(*id).is_some_and(|t| !NOT_ELEMENTS.contains(&t)))
        .collect();
    let mut n = 0;
    for batch in todo.chunks(PREPARE_BATCH) {
        if cache.is_full() {
            break;
        }
        let meshed: Vec<(u64, Meshed)> = batch.par_iter().map(|&id| (id, mesh_product(&kernel, id))).collect();
        for (id, g) in &meshed {
            cache.keep_if_room(*id, g);
        }
        n += meshed.len();
    }
    n
}

/// One product's geometry, for the checks.
fn mesh_product(kernel: &Kernel, id: u64) -> Meshed {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kernel.shape(id)))
        .map_err(|_| "internal panic while meshing".to_string())
        .and_then(|r| r.map_err(|e| e.0))
        .map(|s| s.and_then(|s| element_geometry(&s.world_mesh(kernel.length_unit))).map(Arc::new))
}

/// Fields every item carries, whatever the tests filter on.
const BASE_FIELDS: &[&str] = &["type", "guid", "name", "storey"];

/// Run `tests` over `models` (`(name, model)`; names are what `models` in a
/// selection refers to).
pub fn run(models: &[(&str, &Model)], tests: &[Test]) -> Report {
    let mut m: Vec<(&str, &Model, Option<&mut Cache>)> = models.iter().map(|&(n, m)| (n, m, None)).collect();
    run_cached(&mut m, tests)
}

/// [`run`], with the geometry of each model taken from, and kept in, its
/// [`Cache`] when it has one.
pub fn run_cached(models: &mut [(&str, &Model, Option<&mut Cache>)], tests: &[Test]) -> Report {
    let same_fields: Vec<String> = {
        let mut f: Vec<String> = tests.iter().flat_map(|t| t.ignore.same.iter().cloned()).collect();
        f.sort();
        f.dedup();
        f
    };
    let t0 = Clock::start();
    let mut items: Vec<Item> = vec![];
    let mut geos: Vec<Arc<ElementGeometry>> = vec![];
    // per item: (test, side) membership, as test * 2 + side
    let mut sides_of_item: Vec<Vec<usize>> = vec![];
    let mut errors = vec![];
    // related pairs and assembly parent, by (model, id)
    let mut related: Related = HashSet::new();
    let mut parent: HashMap<(usize, u64), u64> = HashMap::new();

    for (mi, (mname, model, cache)) in models.iter_mut().enumerate() {
        let (mname, model): (&str, &Model) = (mname, model);
        let fields: Vec<&str> = BASE_FIELDS.iter().copied().chain(tests.iter().flat_map(Test::fields)).chain(same_fields.iter().map(String::as_str)).collect();
        let index = Index::new(model, Need::for_fields(Some(fields.iter().copied())));
        let kernel = Kernel::new(model, kernel_settings());
        // which products some test selects, read before any meshing
        let chosen: Vec<(u64, Record, Vec<usize>)> = kernel
            .products()
            .into_par_iter()
            .filter_map(|id| {
                let e = model.get(id)?;
                let rec = index.record(&e);
                let ty = e.type_name();
                let mut on = vec![];
                for (ti, t) in tests.iter().enumerate() {
                    if t.a.matches(mname, ty, &rec) {
                        on.push(ti * 2);
                    }
                    if t.b.as_ref().is_some_and(|b| b.matches(mname, ty, &rec)) {
                        on.push(ti * 2 + 1);
                    }
                }
                (!on.is_empty()).then_some((id, rec, on))
            })
            .collect();
        let kept = cache.as_deref();
        let meshed: Vec<(u64, Record, Vec<usize>, Meshed, bool)> = chosen
            .into_par_iter()
            .map(|(id, rec, on)| {
                if let Some(g) = kept.and_then(|c| c.geos.get(&id)) {
                    return (id, rec, on, g.clone(), false);
                }
                (id, rec, on, mesh_product(&kernel, id), true)
            })
            .collect();
        if let Some(c) = cache.as_deref_mut() {
            for (id, _, _, g, new) in &meshed {
                if *new {
                    c.keep_if_room(*id, g);
                }
            }
        }
        for (id, rec, on, g, _) in meshed {
            match g {
                Ok(Some(g)) => {
                    let text = |f: &str| rec.get(f).filter(|v| **v != Val::Null).map(Val::to_text);
                    items.push(Item {
                        model: mi,
                        id,
                        guid: text("guid").unwrap_or_default(),
                        ty: model.type_of(id).unwrap_or_default().to_string(),
                        name: text("name").unwrap_or_default(),
                        storey: text("storey").unwrap_or_default(),
                        same: same_fields.iter().map(|f| text(f).filter(|v| !v.is_empty())).collect(),
                    });
                    geos.push(g);
                    sides_of_item.push(on);
                }
                Ok(None) => {}
                Err(e) => errors.push((mi, id, e)),
            }
        }
        if tests.iter().any(|t| t.ignore.related) {
            read_relations(model, mi, &mut related, &mut parent);
        }
    }
    let mesh_ms = t0.ms();
    let triangles = geos.iter().map(|g| g.bvh.tris.len()).sum();

    let clash_run = ClashRun { items: &items, geos: &geos, related: &related, parent: &parent, same_fields: &same_fields, max_candidates: MAX_CANDIDATES };
    let results = tests
        .iter()
        .enumerate()
        .map(|(ti, t)| {
            let side = |s: usize| -> Vec<usize> { (0..items.len()).filter(|&i| sides_of_item[i].contains(&s)).collect() };
            let a = side(ti * 2);
            let b = if t.b.is_some() { side(ti * 2 + 1) } else { a.clone() };
            clash_run.run_test(t, &a, &b, &mut errors)
        })
        .collect();
    Report { models: models.iter().map(|m| m.0.to_string()).collect(), items, tests: results, errors, mesh_ms, triangles }
}

fn element_geometry(m: &ifcnext::mesh::Mesh) -> Option<ElementGeometry> {
    if m.tri.is_empty() {
        return None;
    }
    let tris: Vec<[V3; 3]> = m.tri.iter().map(|t| [m.pos[t[0] as usize], m.pos[t[1] as usize], m.pos[t[2] as usize]]).collect();
    let bvh = Bvh::new(tris);
    let bounds = bvh.bbox();
    if bounds.is_empty() || !bounds.lo.is_finite() || !bounds.hi.is_finite() {
        return None;
    }
    let mut vertices = m.pos.clone();
    vertices.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z)));
    vertices.dedup();
    Some(ElementGeometry { bounds, vertices, volume: m.volume().abs(), closed: m.is_closed(), bvh })
}

/// A product's geometry: none for a product without any, or why meshing failed.
type Meshed = Result<Option<Arc<ElementGeometry>>, String>;
/// Pairs of `(model, STEP id)` that belong together.
type Related = HashSet<((usize, u64), (usize, u64))>;

/// Spatial structure types (IFC2X3 to IFC4X3): what is aggregated under them,
/// such as the rooms of a storey, is no assembly.
const SPATIAL_STRUCTURE: &[&str] = &[
    "IFCPROJECT",
    "IFCSITE",
    "IFCBUILDING",
    "IFCBUILDINGSTOREY",
    "IFCSPACE",
    "IFCSPATIALZONE",
    "IFCEXTERNALSPATIALELEMENT",
    "IFCFACILITY",
    "IFCFACILITYPART",
    "IFCFACILITYPARTCOMMON",
    "IFCBRIDGE",
    "IFCBRIDGEPART",
    "IFCROAD",
    "IFCROADPART",
    "IFCRAILWAY",
    "IFCRAILWAYPART",
    "IFCTUNNEL",
    "IFCTUNNELPART",
    "IFCMARINEFACILITY",
    "IFCMARINEPART",
];

/// Element pairs the model relates: fillings and their hosts, assemblies and their parts.
fn read_relations(model: &Model, mi: usize, related: &mut Related, parent: &mut HashMap<(usize, u64), u64>) {
    let refs = |e: &ifcnext::Entity, i: usize| -> Vec<u64> { e.args().ok().and_then(|a| a.get(i).map(|v| v.as_refs())).unwrap_or_default() };
    let one = |e: &ifcnext::Entity, i: usize| -> Option<u64> { e.args().ok()?.get(i)?.as_ref() };
    // opening -> host
    let mut host: HashMap<u64, u64> = HashMap::new();
    for e in model.by_type("IFCRELVOIDSELEMENT") {
        if let (Some(h), Some(o)) = (one(&e, 4), one(&e, 5)) {
            host.insert(o, h);
        }
    }
    for e in model.by_type("IFCRELFILLSELEMENT") {
        if let (Some(o), Some(f)) = (one(&e, 4), one(&e, 5)) {
            if let Some(&h) = host.get(&o) {
                related.insert(ordered_pair((mi, h), (mi, f)));
            }
        }
    }
    for ty in ["IFCRELAGGREGATES", "IFCRELNESTS"] {
        for e in model.by_type(ty) {
            if let Some(p) = one(&e, 4) {
                let assembly = !model.type_of(p).is_some_and(|t| SPATIAL_STRUCTURE.contains(&t));
                for c in refs(&e, 5) {
                    if assembly {
                        parent.insert((mi, c), p);
                    }
                    related.insert(ordered_pair((mi, p), (mi, c)));
                }
            }
        }
    }
}

fn ordered_pair<T: Ord>(a: T, b: T) -> (T, T) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

struct ClashRun<'a> {
    items: &'a [Item],
    geos: &'a [Arc<ElementGeometry>],
    related: &'a Related,
    parent: &'a HashMap<(usize, u64), u64>,
    same_fields: &'a [String],
    /// [`MAX_CANDIDATES`] (tests use a small number).
    max_candidates: usize,
}

impl ClashRun<'_> {
    /// Run one test. One with too many candidates finds nothing and says so in `errors`.
    fn run_test(&self, t: &Test, a: &[usize], b: &[usize], errors: &mut Vec<(usize, u64, String)>) -> TestResult {
        let t0 = Clock::start();
        let pad = match t.kind {
            Kind::Hard => 0.0,
            Kind::Clearance | Kind::Duplicate => t.tolerance,
        };
        let Some(pairs) = self.candidates(a, b, pad) else {
            let max = self.max_candidates;
            errors.push((0, 0, format!("test {:?} was not run: more than {max} pairs of elements are near each other; choose fewer elements in a and b, or a smaller tolerance", t.name)));
            return TestResult { test: t.clone(), clashes: vec![], candidates: max, checked: 0, dropped: 0, ms: t0.ms() };
        };
        let candidates = pairs.len();
        let pairs: Vec<(usize, usize)> = pairs.into_iter().filter(|&(i, j)| !self.is_ignored(t, i, j)).collect();
        let checked = pairs.len();
        let mut clashes: Vec<Clash> = pairs.par_iter().filter_map(|&(i, j)| self.check_pair(t, i, j)).collect();
        clashes.sort_by(|x, y| x.distance.total_cmp(&y.distance).then(x.a.cmp(&y.a)).then(x.b.cmp(&y.b)));
        let dropped = clashes.len().saturating_sub(t.limit);
        clashes.truncate(t.limit);
        TestResult { test: t.clone(), clashes, candidates, checked, dropped, ms: t0.ms() }
    }

    /// Pairs `(i, j)`, `i` from `a` and `j` from `b` (or the other way when
    /// both sets hold both), whose boxes grown by `pad` meet: a sweep along x.
    /// `None` when there are more than `max_candidates`.
    fn candidates(&self, a: &[usize], b: &[usize], pad: f64) -> Option<Vec<(usize, usize)>> {
        let in_a: HashSet<usize> = a.iter().copied().collect();
        let in_b: HashSet<usize> = b.iter().copied().collect();
        let mut all: Vec<usize> = in_a.union(&in_b).copied().collect();
        all.sort_by(|&i, &j| self.geos[i].bounds.lo.x.total_cmp(&self.geos[j].bounds.lo.x));
        let mut active: Vec<usize> = vec![];
        // each pair is met once, when its second element is reached
        let mut out = vec![];
        for &i in &all {
            let gi = &self.geos[i];
            active.retain(|&j| self.geos[j].bounds.hi.x + pad >= gi.bounds.lo.x);
            for &j in &active {
                let cross = (in_a.contains(&i) && in_b.contains(&j)) || (in_b.contains(&i) && in_a.contains(&j));
                if cross && gi.bounds.overlaps(&self.geos[j].bounds, pad) {
                    if out.len() == self.max_candidates {
                        return None;
                    }
                    out.push(ordered_pair(i, j));
                }
            }
            active.push(i);
        }
        out.sort_unstable();
        Some(out)
    }

    fn is_ignored(&self, t: &Test, i: usize, j: usize) -> bool {
        let (x, y) = (&self.items[i], &self.items[j]);
        if t.ignore.same_model && x.model == y.model {
            return true;
        }
        if t.ignore.related {
            let (kx, ky) = ((x.model, x.id), (y.model, y.id));
            if self.related.contains(&ordered_pair(kx, ky)) {
                return true;
            }
            if let (Some(p), Some(q)) = (self.parent.get(&kx), self.parent.get(&ky)) {
                if p == q && x.model == y.model {
                    return true;
                }
            }
        }
        // `same` values are stored for all fields of the run; test only this test's
        t.ignore.same.iter().any(|f| {
            let k = self.same_index(f);
            matches!((x.same.get(k), y.same.get(k)), (Some(Some(u)), Some(Some(v))) if u.eq_ignore_ascii_case(v))
        })
    }

    fn same_index(&self, f: &str) -> usize {
        self.same_fields.iter().position(|x| x == f).unwrap_or(usize::MAX)
    }

    fn check_pair(&self, t: &Test, i: usize, j: usize) -> Option<Clash> {
        let (a, b) = (&self.geos[i], &self.geos[j]);
        match t.kind {
            Kind::Duplicate => is_duplicate(a, b, t.tolerance).then(|| Clash { a: i, b: j, distance: 0.0, point: a.bounds.center(), region: a.bounds }),
            Kind::Hard => overlap(a, b).filter(|(d, _)| *d > t.tolerance).map(|(d, r)| Clash { a: i, b: j, distance: -d, point: r.center(), region: r }),
            Kind::Clearance => {
                // an element inside another is closer than any gap, though its faces are not
                // (only a closed mesh has an inside)
                let inside = (b.closed && b.bounds.contains(a.vertices[0]) && b.bvh.inside(a.vertices[0])) || (a.closed && a.bounds.contains(b.vertices[0]) && a.bvh.inside(b.vertices[0]));
                let near = if inside { None } else { a.bvh.distance(&b.bvh, t.tolerance) };
                // nothing nearer than the tolerance: apart. Not so with a tolerance of
                // about 0: `distance` finds nothing below 0, so look for an overlap
                if near.is_none() && !inside && t.tolerance > bvh::CONTACT {
                    return None;
                }
                match near {
                    Some((d, p, q)) if d > bvh::CONTACT => Some(Clash { a: i, b: j, distance: d, point: (p + q) * 0.5, region: Aabb::of(&[p, q]) }),
                    // touching or overlapping: report the overlap, if any, like a hard clash
                    near => match overlap(a, b).filter(|(d, _)| *d > 1e-6) {
                        Some((d, r)) => Some(Clash { a: i, b: j, distance: -d, point: r.center(), region: r }),
                        None => near.map(|(_, p, _)| Clash { a: i, b: j, distance: 0.0, point: p, region: Aabb::of(&[p]) }),
                    },
                }
            }
        }
    }
}

/// How deep two elements overlap, and the region where they do; `None`
/// when they do not (touching faces give a depth of about 0).
///
/// The overlap is sampled by the points where the triangles of one cross
/// the other and by the vertices of each that lie inside the other (closed
/// meshes only). The depth is the overlap's thinnest extent over the normals
/// of the crossing faces and the three axes: the distance one element would
/// have to move to clear the other. A pipe through a wall gives the wall's
/// thickness, a beam pushed into a column how far it goes in, a roof cutting
/// a wall on a slope the roof's thickness, not the length of the cut.
fn overlap(a: &ElementGeometry, b: &ElementGeometry) -> Option<(f64, Aabb)> {
    if !a.bounds.overlaps(&b.bounds, 0.0) {
        return None;
    }
    // each thread keeps its sample buffer: in the browser every large allocation
    // takes the allocator's one lock, which threads checking pairs would queue on
    thread_local!(static PTS: std::cell::RefCell<Vec<V3>> = const { std::cell::RefCell::new(Vec::new()) });
    PTS.with(|pts| {
        let mut pts = pts.borrow_mut();
        pts.clear();
        let r = sample_overlap(a, b, &mut pts);
        if pts.capacity() > 1 << 16 {
            *pts = Vec::new();
        }
        r
    })
}

fn sample_overlap(a: &ElementGeometry, b: &ElementGeometry, pts: &mut Vec<V3>) -> Option<(f64, Aabb)> {
    let mut normals: Vec<V3> = vec![V3::X, V3::Y, V3::Z];
    a.bvh.pairs(&b.bvh, 0.0, |i, j| {
        let (t, u) = (&a.bvh.tris[i], &b.bvh.tris[j]);
        if triangle_crossings(t, u, pts) && normals.len() < 64 {
            for tri in [t, u] {
                if let Some(n) = (tri[1] - tri[0]).cross(tri[2] - tri[0]).norm() {
                    if !normals.iter().any(|m| m.dot(n).abs() > 0.9995) {
                        normals.push(n);
                    }
                }
            }
        }
        pts.len() < 50_000
    });
    let common = a.bounds.intersect(&b.bounds, 0.0);
    let crossed = !pts.is_empty();
    for (from, into) in [(a, b), (b, a)] {
        if !into.closed {
            continue;
        }
        if !crossed {
            // no faces cross: the elements are apart, or one lies wholly inside
            // the other, which one of its vertices tells
            let Some(&v) = from.vertices.iter().find(|&&v| common.contains(v)) else { continue };
            if !into.bvh.inside(v) {
                continue;
            }
            let step = (from.vertices.len() / 256).max(1);
            pts.extend(from.vertices.iter().step_by(step).copied());
            continue;
        }
        // the vertices of each inside the other give the depth where faces cross:
        // a budget of inside tests per element, spread over its vertices in the overlap
        let inner = || from.vertices.iter().copied().filter(|&v| common.contains(v));
        let step = (inner().count() / 256).max(1);
        pts.extend(inner().step_by(step).filter(|&v| into.bvh.inside(v)));
    }
    if pts.is_empty() {
        return None;
    }
    let depth = normals
        .iter()
        .map(|n| {
            let (lo, hi) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                let d = p.dot(*n);
                (lo.min(d), hi.max(d))
            });
            hi - lo
        })
        .fold(f64::INFINITY, f64::min);
    Some((depth, Aabb::of(pts)))
}

fn is_duplicate(a: &ElementGeometry, b: &ElementGeometry, tol: f64) -> bool {
    let close = |p: V3, q: V3| (p.x - q.x).abs() <= tol && (p.y - q.y).abs() <= tol && (p.z - q.z).abs() <= tol;
    if !close(a.bounds.lo, b.bounds.lo) || !close(a.bounds.hi, b.bounds.hi) {
        return false;
    }
    let (va, vb) = (a.volume, b.volume);
    (va - vb).abs() <= 0.01 * va.max(vb) + 1e-9
}

impl Report {
    fn item_json(&self, i: usize) -> Json {
        let it = &self.items[i];
        json!({"model": self.models[it.model], "id": it.id, "guid": it.guid, "type": it.ty, "name": it.name, "storey": it.storey})
    }

    /// `{"units":"m","models","mesh_ms","elements","triangles","errors","tests":[..]}`.
    pub fn to_json(&self) -> Json {
        let round_micro = |x: f64| (x * 1e6).round() / 1e6;
        let p = |v: V3| json!([round_micro(v.x), round_micro(v.y), round_micro(v.z)]);
        let tests: Vec<Json> = self
            .tests
            .iter()
            .map(|t| {
                let clashes: Vec<Json> = t
                    .clashes
                    .iter()
                    .map(|c| {
                        let (x, y) = (&self.items[c.a], &self.items[c.b]);
                        json!({
                            "key": clash_key(x, y),
                            "a": self.item_json(c.a), "b": self.item_json(c.b),
                            "distance": round_micro(c.distance), "point": p(c.point), "box": [p(c.region.lo), p(c.region.hi)],
                        })
                    })
                    .collect();
                json!({
                    "test": t.test.to_json(), "count": t.clashes.len() + t.dropped, "listed": t.clashes.len(),
                    "candidates": t.candidates, "checked": t.checked, "ms": (t.ms * 10.0).round() / 10.0, "clashes": clashes,
                })
            })
            .collect();
        json!({
            "units": "m", "models": self.models, "elements": self.items.len(), "triangles": self.triangles,
            "mesh_ms": (self.mesh_ms * 10.0).round() / 10.0,
            "errors": self.errors.iter().map(|(m, id, e)| json!({"model": self.models[*m], "id": id, "error": e})).collect::<Vec<_>>(),
            "tests": tests,
        })
    }
}

/// A key that stays the same for the same two elements across runs (their
/// GlobalIds, in order), so a later run can tell new clashes from old ones.
pub fn clash_key(x: &Item, y: &Item) -> String {
    let id = |i: &Item| if i.guid.is_empty() { format!("#{}", i.id) } else { i.guid.clone() };
    let (p, q) = ordered_pair(id(x), id(y));
    format!("{p}|{q}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ifcnext::math::v3;
    use ifcnext::mesh::Mesh;

    #[test]
    fn a_test_with_too_many_candidates_is_refused() {
        // three boxes that all overlap: three pairs
        let boxes = [0.0, 0.1, 0.2].map(|x| Arc::new(element_geometry(&Mesh::cuboid(v3(x, 0., 0.), v3(x + 1., 1., 1.))).unwrap()));
        let item = |id: u64| Item { model: 0, id, guid: String::new(), ty: "IFCWALL".into(), name: String::new(), storey: String::new(), same: vec![] };
        let items = [item(1), item(2), item(3)];
        let t = Test::from_json(&json!({"name": "all"})).unwrap();
        let run = |max_candidates: usize| {
            let clash_run = ClashRun { items: &items, geos: &boxes, related: &HashSet::new(), parent: &HashMap::new(), same_fields: &[], max_candidates };
            let mut errors = vec![];
            let result = clash_run.run_test(&t, &[0, 1, 2], &[0, 1, 2], &mut errors);
            (result.clashes.len(), result.candidates, errors)
        };
        assert_eq!(run(3), (3, 3, vec![]));
        let (clashes, _, errors) = run(2);
        assert_eq!((clashes, errors.len()), (0, 1));
        assert!(errors[0].2.contains("\"all\" was not run: more than 2 pairs"), "{}", errors[0].2);
    }
}
