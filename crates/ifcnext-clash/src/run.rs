//! A run: choose the elements, mesh them, find the pairs near each other and check those.

use crate::bvh;
use crate::cache::{kernel_settings, mesh_product, Cache, ElementGeometry, Meshed};
use crate::geo::Aabb;
use crate::narrow::{is_duplicate, overlap};
use crate::relations::{ordered_pair, read_relations, Related};
use crate::report::{Clash, Item, Report, TestResult};
use crate::rules::{Kind, Test};
use ifcnext::geom::Kernel;
use ifcnext::query::{Index, Need, Record, Val};
use ifcnext::Model;
use rayon::prelude::*;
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

/// Most pairs of elements with boxes that meet that one test looks at (each
/// takes 16 bytes). Models give far fewer; a clearance of hundreds of metres gives all.
const MAX_CANDIDATES: usize = 20_000_000;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::element_geometry;
    use ifcnext::math::v3;
    use ifcnext::mesh::Mesh;
    use serde_json::json;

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
