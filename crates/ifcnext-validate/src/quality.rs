//! What a file may say and still be wrong or a burden: checks that need no rule and that
//! the IFC schema does not make.
//!
//! * the stated volume of an element against the volume of its shape;
//! * shapes that cannot be built, and elements far away from all others;
//! * values in a unit that the project does not declare;
//! * elements whose type is one of another class;
//! * geometry that nothing uses, and the elements that make the model heavy.
//!
//! The file is valid IFC all the same, so these are warnings (the heavy elements: info) and
//! [`Report::ok`] stays true. The result is a [`Report`] like that of a rule set.

use crate::report::{Failure, Outcome, Report, RuleReport, Status};
use crate::rule::Severity;
use crate::run::Options;
use ifcnext::geom::{Kernel, Settings};
use ifcnext::math::V3;
use ifcnext::query::{materials::stated_volume, Query};
use ifcnext::types::is_physical;
use ifcnext::units::{measure_unit_type, own_unit, Units};
use ifcnext::{FxMap, FxSet, Model, Value};
use ifcnext_write::schema::tables::{self, Tables};
use rayon::prelude::*;
use std::collections::BTreeMap;

/// A stated volume may differ this much from the shape: rounding, and round shapes made of flat faces.
const VOLUME_TOLERANCE: f64 = 0.02;
/// An element is far away from this many times the usual distance to the middle of the model ...
const FAR_TIMES: f64 = 20.0;
/// ... and from this many metres on.
const FAR_METRES: f64 = 100.0;
/// With fewer elements there is no telling which one is astray.
const FAR_ELEMENTS: usize = 4;
/// An element is heavy with this many triangles ...
const HEAVY_TRIANGLES: usize = 1000;
/// ... that are this part of the whole model.
const HEAVY_SHARE: f64 = 0.02;

/// The checks: id, name, severity, in the order of the report.
const CHECKS: [(&str, &str, Severity); 7] = [
    ("quality.volume", "Stated volumes are those of the shapes", Severity::Warning),
    ("quality.shape", "Shapes can be built", Severity::Warning),
    ("quality.far", "Elements are near each other", Severity::Warning),
    ("quality.units", "The project declares the units of the values", Severity::Warning),
    ("quality.type", "Types are of the class of their elements", Severity::Warning),
    ("quality.unused", "All geometry is used", Severity::Warning),
    ("quality.heavy", "No element has a large part of all triangles", Severity::Info),
];

/// The ids of the checks.
pub(crate) fn ids() -> impl Iterator<Item = &'static str> {
    CHECKS.iter().map(|c| c.0)
}

/// What a check looked at, and what it found: STEP id and message.
#[derive(Default)]
struct Found {
    scope: usize,
    hits: Vec<(u64, String)>,
}

/// Check the quality of `m`. `o` chooses the checks (`only`, `min_severity`), the
/// instances (`ids`) and how many failures to list.
pub fn check_quality(m: &Model, o: &Options) -> Report {
    #[cfg(not(target_arch = "wasm32"))]
    let start = std::time::Instant::now();
    let wanted: Vec<bool> = CHECKS.iter().map(|(id, _, severity)| o.min_severity.is_none_or(|least| *severity >= least) && o.only.as_ref().is_none_or(|only| only.iter().any(|x| x.eq_ignore_ascii_case(id)))).collect();
    let schema = tables::of(&m.schema());
    // the shapes take most of the time
    let shapes = if wanted[0] || wanted[1] || wanted[2] || wanted[6] { measure(m) } else { vec![] };
    let mut rules = vec![];
    for (i, &(id, name, severity)) in CHECKS.iter().enumerate().filter(|(i, _)| wanted[*i]) {
        let mut found = match i {
            0 => volumes(m, &shapes),
            1 => Found { scope: shapes.len(), hits: shapes.iter().filter_map(|s| Some((s.id, format!("has a shape that cannot be built: {}", s.size.as_ref().err()?)))).collect() },
            2 => far(&shapes),
            3 => units(m),
            4 => types(m, schema),
            5 => unused(m, schema),
            _ => heavy(&shapes),
        };
        if let Some(ids) = &o.ids {
            found.hits.retain(|h| ids.contains(&h.0));
        }
        rules.push(entry(m, schema, (id, name, severity), found, o.max_failures.unwrap_or(usize::MAX)));
    }
    #[cfg(not(target_arch = "wasm32"))]
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    #[cfg(target_arch = "wasm32")]
    let ms = 0.0;
    Report { name: "Model quality".into(), schema: m.schema(), elements: m.len(), rules, ms }
}

fn entry(m: &Model, schema: &Tables, (id, name, severity): (&str, &str, Severity), found: Found, max: usize) -> RuleReport {
    let failed = found.hits.len();
    let scope = found.scope.max(failed);
    let failure = |(id, message): &(u64, String)| {
        let class = m.type_of(*id).unwrap_or("").to_string();
        let args = if schema.is_a(&class, "IFCROOT") { m.args(*id).unwrap_or_default() } else { vec![] };
        let text = |i: usize| args.get(i).and_then(Value::as_str).map(|s| s.into_owned());
        Failure { id: *id, guid: text(0), class, name: text(2), outcome: Outcome::Fail, message: message.clone(), values: vec![] }
    };
    RuleReport {
        id: id.into(),
        name: name.into(),
        description: String::new(),
        severity,
        status: if failed > 0 { Status::Failed } else if scope == 0 { Status::Empty } else { Status::Passed },
        model: false,
        scope,
        applicable: scope,
        passed: scope - failed,
        failed,
        missing: 0,
        errors: 0,
        failures: found.hits.iter().take(max).map(failure).collect(),
        truncated: failed > max,
        fields_without_value: vec![],
        hints: vec![],
        check: String::new(),
        tags: vec![],
    }
}

/// What the checks need of a shape.
struct Size {
    /// In m³; `None` when it encloses none.
    volume: Option<f64>,
    triangles: usize,
    /// The middle of its box, in metres.
    middle: V3,
}

struct Measured {
    id: u64,
    size: Result<Size, String>,
}

/// The shapes of the physical elements, by id.
fn measure(m: &Model) -> Vec<Measured> {
    let kernel = Kernel::new(m, Settings::default());
    let scale = kernel.length_unit;
    let ids: Vec<u64> = kernel.products().into_iter().filter(|&id| m.type_of(id).is_some_and(is_physical)).collect();
    let mut out: Vec<Measured> = ids
        .par_iter()
        .filter_map(|&id| {
            let shape = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kernel.shape(id)));
            let shape = match shape {
                Ok(Ok(shape)) => shape?,
                Ok(Err(e)) => return Some(Measured { id, size: Err(e.0) }),
                Err(_) => return Some(Measured { id, size: Err("internal error".into()) }),
            };
            let (lo, hi) = shape.world_mesh(scale).bbox()?;
            let size = Size { volume: shape.solid_volume().map(|v| v * scale.powi(3)), triangles: shape.triangle_count(), middle: (lo + hi) * 0.5 };
            Some(Measured { id, size: Ok(size) })
        })
        .collect();
    out.sort_unstable_by_key(|s| s.id);
    out
}

/// A number as a person reads it: three digits, more only before the point.
fn short(x: f64) -> String {
    let digits = (2 - x.abs().max(1e-6).log10().floor() as i32).clamp(0, 9) as usize;
    let text = format!("{x:.digits$}");
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_string() } else { text }
}

fn volumes(m: &Model, shapes: &[Measured]) -> Found {
    let real: FxMap<u64, f64> = shapes.iter().filter_map(|s| Some((s.id, s.size.as_ref().ok()?.volume.filter(|v| *v > 0.0)?))).collect();
    let unit = Units::of(m).si_scale("VOLUMEUNIT").map_or(1.0, |s| s.factor);
    let mut found = Found::default();
    let mut add = |id: u64, stated: f64| {
        let Some(&real) = real.get(&id) else { return };
        found.scope += 1;
        if (stated - real).abs() > VOLUME_TOLERANCE * real {
            let ratio = stated / real;
            let how = if ratio >= 10.0 {
                format!("{} times", short(ratio))
            } else {
                format!("{} %", short(ratio * 100.0))
            };
            found.hits.push((id, format!("NetVolume says {} m³, its shape has {} m³ ({how})", short(stated), short(real))));
        }
    };
    // every field may be in a set: the whole records
    let done = Query::default().run(m, |r| {
        if let Some(stated) = stated_volume(r) {
            add(r.id, stated * unit);
        }
        true
    });
    if let Err(e) = done {
        log::warn!(target: "ifcnext::validate", "the quantities cannot be read: {e}");
    }
    found
}

fn median(mut values: Vec<f64>) -> f64 {
    let middle = values.len() / 2;
    *values.select_nth_unstable_by(middle, f64::total_cmp).1
}

fn far(shapes: &[Measured]) -> Found {
    let at: Vec<(u64, V3)> = shapes.iter().filter_map(|s| Some((s.id, s.size.as_ref().ok()?.middle))).filter(|(_, p)| p.is_finite()).collect();
    let mut found = Found { scope: at.len(), hits: vec![] };
    if at.len() < FAR_ELEMENTS {
        return found;
    }
    let of = |axis: fn(&V3) -> f64| median(at.iter().map(|(_, p)| axis(p)).collect());
    let middle = ifcnext::math::v3(of(|p| p.x), of(|p| p.y), of(|p| p.z));
    let limit = (FAR_TIMES * median(at.iter().map(|(_, p)| (*p - middle).len()).collect())).max(FAR_METRES);
    for (id, p) in &at {
        let distance = (*p - middle).len();
        if distance > limit {
            found.hits.push((*id, format!("is {} m from the middle of the model: a view of everything shows the others as a dot", short(distance))));
        }
    }
    found
}

/// The unit types that the values of a property or quantity are in.
fn unit_type_of(ty: &str, a: &[Value]) -> Option<String> {
    let kind = match ty {
        "IFCQUANTITYLENGTH" => "LENGTHUNIT",
        "IFCQUANTITYAREA" => "AREAUNIT",
        "IFCQUANTITYVOLUME" => "VOLUMEUNIT",
        "IFCQUANTITYWEIGHT" => "MASSUNIT",
        "IFCQUANTITYTIME" => "TIMEUNIT",
        // NominalValue, UpperBoundValue, ListValues
        _ => return a[2..].iter().find_map(measure_of),
    };
    Some(kind.into())
}

fn measure_of(v: &Value) -> Option<String> {
    match v {
        Value::Typed(..) => measure_unit_type(v.type_name()?),
        Value::List(items) => items.iter().find_map(measure_of),
        _ => None,
    }
}

fn units(m: &Model) -> Found {
    const VALUES: [&str; 8] = ["IFCPROPERTYSINGLEVALUE", "IFCPROPERTYBOUNDEDVALUE", "IFCPROPERTYLISTVALUE", "IFCQUANTITYLENGTH", "IFCQUANTITYAREA", "IFCQUANTITYVOLUME", "IFCQUANTITYWEIGHT", "IFCQUANTITYTIME"];
    let units = Units::of(m);
    let mut found = Found::default();
    // unit type: the first value and how many there are
    let mut missing: BTreeMap<String, (u64, usize)> = BTreeMap::new();
    for ty in VALUES {
        for e in m.by_type(ty) {
            let Ok(a) = e.args() else { continue };
            if a.len() < 4 || own_unit(m, ty, &a).is_some() {
                continue;
            }
            let Some(kind) = unit_type_of(ty, &a) else { continue };
            found.scope += 1;
            if units.symbol(&kind).is_none() {
                missing.entry(kind).or_insert((e.id(), 0)).1 += 1;
            }
        }
    }
    for (kind, (first, n)) in missing {
        let (values, are) = if n == 1 { ("value", "is") } else { ("values", "are") };
        found.hits.push((first, format!("{n} {values}, this one first, {are} in the {kind} of the project, which declares none")));
    }
    found
}

/// The class whose types an element of `class` has: `IFCWALL` for `IFCWALLSTANDARDCASE`.
fn plain(class: &str) -> &str {
    class.strip_suffix("STANDARDCASE").or_else(|| class.strip_suffix("ELEMENTEDCASE")).unwrap_or(class)
}

fn types(m: &Model, schema: &Tables) -> Found {
    let mut found = Found::default();
    let two = m.schema().to_ascii_uppercase().starts_with("IFC2X");
    for rel in m.by_type("IFCRELDEFINESBYTYPE") {
        let Ok(a) = rel.args() else { continue };
        let Some(ty) = a.get(5).and_then(Value::as_ref) else { continue };
        let Some(type_class) = m.type_of(ty) else { continue };
        for id in a.get(4).map(Value::as_refs).unwrap_or_default() {
            let Some(class) = m.type_of(id) else { continue };
            let own: Vec<String> = ["TYPE", "STYLE"].iter().map(|end| format!("{}{end}", plain(class))).filter(|t| schema.has(t)).collect();
            // a class without types of its own takes any, and so does a type of no class
            if own.is_empty() || matches!(type_class, "IFCTYPEPRODUCT" | "IFCTYPEOBJECT") || !schema.has(type_class) {
                continue;
            }
            found.scope += 1;
            // IFC2X3 says what a flow segment is by its type
            let fits = own.iter().any(|t| t == type_class || (two && schema.is_a(type_class, t)));
            if !fits {
                found.hits.push((id, format!("is an {class} but its type #{ty} is an {type_class}: some programs drop the element or the type")));
            }
        }
    }
    found.hits.sort();
    found.hits.dedup();
    found
}

/// Entities that dress geometry and do not use it.
fn dresses(ty: &str) -> bool {
    matches!(ty, "IFCSTYLEDITEM" | "IFCPRESENTATIONLAYERASSIGNMENT" | "IFCPRESENTATIONLAYERWITHSTYLE" | "IFCINDEXEDCOLOURMAP" | "IFCSHAPEASPECT" | "IFCTEXTUREMAP" | "IFCTEXTURECOORDINATEGENERATOR") || ty.starts_with("IFCINDEXEDTEXTURE") || ty.starts_with("IFCINDEXEDTRIANGLETEXTURE") || ty.starts_with("IFCINDEXEDPOLYGONALTEXTURE")
}

fn unused(m: &Model, schema: &Tables) -> Found {
    let is_any = |ty: &str, of: &[&str]| of.iter().any(|s| schema.is_a(ty, s));
    // a loose point or placement is a line of text: many files have some, and nobody minds
    let geometry = m.type_names().iter().filter(|ty| {
        !dresses(ty)
            && is_any(ty, &["IFCREPRESENTATIONITEM", "IFCREPRESENTATION", "IFCPRODUCTDEFINITIONSHAPE", "IFCREPRESENTATIONMAP"])
            && !is_any(ty, &["IFCPOINT", "IFCDIRECTION", "IFCVECTOR", "IFCPLACEMENT"])
    });
    let used = m
        .par_iter()
        .filter(|e| !dresses(e.type_name()))
        .fold(FxSet::default, |mut used: FxSet<u64>, e| {
            if let Ok(a) = e.args() {
                a.iter().for_each(|v| references(v, &mut used));
            }
            used
        })
        .reduce(FxSet::default, |mut a, mut b| {
            if a.len() < b.len() {
                std::mem::swap(&mut a, &mut b);
            }
            a.extend(b);
            a
        });
    let mut found = Found::default();
    for ty in geometry {
        let (mut first, mut n) = (0, 0);
        for id in m.by_type(ty).map(|e| e.id()) {
            found.scope += 1;
            if !used.contains(&id) {
                n += 1;
                first = if n == 1 { id } else { id.min(first) };
            }
        }
        if n > 0 {
            found.hits.push((first, if n == 1 { "is used by nothing: it only makes the file larger".into() } else { format!("and {} more {ty} are used by nothing: they only make the file larger", n - 1) }));
        }
    }
    found.hits.sort();
    found
}

fn references(v: &Value, out: &mut FxSet<u64>) {
    match v {
        Value::Ref(r) => {
            out.insert(*r);
        }
        Value::List(l) => l.iter().for_each(|x| references(x, out)),
        Value::Typed(_, x) => references(x, out),
        _ => {}
    }
}

/// The heaviest first.
fn heavy(shapes: &[Measured]) -> Found {
    let mut triangles: Vec<(usize, u64)> = shapes.iter().filter_map(|s| Some((s.size.as_ref().ok()?.triangles, s.id))).collect();
    let all: usize = triangles.iter().map(|t| t.0).sum();
    triangles.sort_unstable_by_key(|&(n, id)| (std::cmp::Reverse(n), id));
    let share = |n: usize| n as f64 / all as f64;
    let hits = triangles.iter().filter(|(n, _)| *n >= HEAVY_TRIANGLES && share(*n) >= HEAVY_SHARE);
    Found { scope: triangles.len(), hits: hits.map(|&(n, id)| (id, format!("has {n} triangles, {} % of the model", short(share(n) * 100.0)))).collect() }
}
