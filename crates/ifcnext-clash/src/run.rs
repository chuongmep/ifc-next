//! A run: choose the elements, mesh them, find the pairs near each other and check those.

use crate::bvh::BoxTree;
use crate::cache::{kernel_settings, mesh_product, Cache, ElementGeometry, Meshed};
use crate::narrow::find_contact;
use crate::place::{place, Coordinates, Placement};
use crate::relations::{ordered_pair, read_relations, Related};
use crate::report::{Clash, Item, Report, TestResult};
use crate::rules::{Kind, Test};
use ifcnext::geom::Kernel;
use ifcnext::query::{RecordBuilder, NeededFields, Record, FieldValue, StandIns};
use ifcnext::Model;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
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
    let mut uncached: Vec<(&str, &Model, Option<&mut Cache>)> = models.iter().map(|&(name, model)| (name, model, None)).collect();
    run_cached(&mut uncached, tests)
}

/// [`run`], choosing how models with a place on the map are compared.
pub fn run_in(models: &[(&str, &Model)], tests: &[Test], coordinates: Coordinates) -> Report {
    let mut uncached: Vec<(&str, &Model, Option<&mut Cache>)> = models.iter().map(|&(name, model)| (name, model, None)).collect();
    run_cached_in(&mut uncached, tests, coordinates)
}

/// [`run`], with the geometry of each model taken from, and kept in, its
/// [`Cache`] when it has one.
pub fn run_cached(models: &mut [(&str, &Model, Option<&mut Cache>)], tests: &[Test]) -> Report {
    run_cached_in(models, tests, Coordinates::default())
}

/// [`run_cached`], choosing how models with a place on the map are compared.
pub fn run_cached_in(models: &mut [(&str, &Model, Option<&mut Cache>)], tests: &[Test], coordinates: Coordinates) -> Report {
    let same_fields = all_same_fields(tests);
    let clock = Clock::start();
    let mut elements = Elements::default();
    let mut errors = vec![];
    let named: Vec<(&str, &Model)> = models.iter().map(|(name, model, _)| (*name, *model)).collect();
    let Placement { moves, mut warnings } = place(&named, coordinates);
    for (model_index, (name, model, cache)) in models.iter_mut().enumerate() {
        let kernel = Kernel::new(model, kernel_settings());
        // read before any meshing
        let chosen = choose_elements(name, model, &kernel, tests, &same_fields);
        let mut meshed = mesh_elements(&kernel, chosen, cache.as_deref_mut());
        if let Some(at) = &moves[model_index] {
            meshed.par_iter_mut().for_each(|(_, geometry)| {
                if let Ok(Some(g)) = geometry {
                    *g = Arc::new(g.placed(at));
                }
            });
        }
        for (element, geometry) in meshed {
            match geometry {
                Ok(Some(geometry)) => elements.add(element.item(model_index, model, &same_fields), geometry, element.sides),
                Ok(None) => {}
                Err(e) => errors.push((model_index, element.id, e)),
            }
        }
        if tests.iter().any(|t| t.ignore.related) {
            read_relations(model, model_index, &mut elements.related, &mut elements.parent);
        }
    }
    let mesh_ms = clock.ms();
    let triangles = elements.geometries.iter().map(|g| g.bvh.tris.len()).sum();
    let results = run_tests(&elements, tests, &same_fields, &mut errors, &mut warnings);
    Report { models: models.iter().map(|m| m.0.to_string()).collect(), items: elements.items, tests: results, errors, warnings, mesh_ms, triangles }
}

/// The `ignore.same` fields of all tests, each once.
fn all_same_fields(tests: &[Test]) -> Vec<String> {
    let mut fields: Vec<String> = tests.iter().flat_map(|t| t.ignore.same.iter().cloned()).collect();
    fields.sort();
    fields.dedup();
    fields
}

/// One side of one of the tests of a run.
#[derive(Clone, Copy, PartialEq)]
enum TestSide {
    A(usize),
    B(usize),
}

/// The elements of a run, from all models.
#[derive(Default)]
struct Elements {
    items: Vec<Item>,
    /// Per item, its geometry.
    geometries: Vec<Arc<ElementGeometry>>,
    /// Per item, the sides of the tests that select it.
    sides_of_item: Vec<Vec<TestSide>>,
    related: Related,
    /// The assembly an element is part of, by (model, id).
    parent: HashMap<(usize, u64), u64>,
}

impl Elements {
    fn add(&mut self, item: Item, geometry: Arc<ElementGeometry>, sides: Vec<TestSide>) {
        self.items.push(item);
        self.geometries.push(geometry);
        self.sides_of_item.push(sides);
    }

    /// The items on a side of a test.
    fn on_side(&self, side: TestSide) -> Vec<usize> {
        (0..self.items.len()).filter(|&i| self.sides_of_item[i].contains(&side)).collect()
    }
}

/// An element that some test selects.
struct ChosenElement {
    id: u64,
    record: Record,
    sides: Vec<TestSide>,
}

impl ChosenElement {
    fn item(&self, model_index: usize, model: &Model, same_fields: &[String]) -> Item {
        let text = |field: &str| self.record.get(field).filter(|v| **v != FieldValue::Null).map(FieldValue::to_text);
        Item {
            model: model_index,
            id: self.id,
            guid: text("guid").unwrap_or_default(),
            ty: model.type_of(self.id).unwrap_or_default().to_string(),
            name: text("name").unwrap_or_default(),
            storey: text("storey").unwrap_or_default(),
            same: same_fields.iter().map(|f| text(f).filter(|v| !v.is_empty())).collect(),
        }
    }
}

/// The products of a model that some test selects.
fn choose_elements(model_name: &str, model: &Model, kernel: &Kernel, tests: &[Test], same_fields: &[String]) -> Vec<ChosenElement> {
    let fields: Vec<&str> = BASE_FIELDS.iter().copied().chain(tests.iter().flat_map(Test::fields)).chain(same_fields.iter().map(String::as_str)).collect();
    let index = RecordBuilder::new(model, NeededFields::for_fields(Some(fields.iter().copied()))).comparable();
    // IFC2X3: the IFC4 classes occurrences stand for (IfcDuctSegment for an IfcFlowSegment typed so)
    let patterns: Vec<String> = tests.iter().flat_map(|t| t.a.types.iter().chain(t.b.iter().flat_map(|b| b.types.iter()))).cloned().collect();
    let stand_ins = StandIns::find(model, &patterns);
    let choose = |id: u64| {
        let entity = model.get(id)?;
        let record = index.record(&entity);
        let ty = entity.type_name();
        let class = stand_ins.class_of(id);
        let mut sides = vec![];
        for (i, test) in tests.iter().enumerate() {
            if test.a.matches(model_name, ty, class, &record) {
                sides.push(TestSide::A(i));
            }
            if test.b.as_ref().is_some_and(|b| b.matches(model_name, ty, class, &record)) {
                sides.push(TestSide::B(i));
            }
        }
        (!sides.is_empty()).then_some(ChosenElement { id, record, sides })
    };
    kernel.products().into_par_iter().filter_map(choose).collect()
}

/// The geometry of each element, from the cache or meshed now (and then kept in the cache).
fn mesh_elements(kernel: &Kernel, chosen: Vec<ChosenElement>, cache: Option<&mut Cache>) -> Vec<(ChosenElement, Meshed)> {
    let kept = cache.as_deref();
    let in_cache = |id: u64| kept.and_then(|c| c.get(id));
    let meshed: Vec<(ChosenElement, Meshed)> = chosen
        .into_par_iter()
        .map(|element| {
            let geometry = in_cache(element.id).cloned().unwrap_or_else(|| mesh_product(kernel, element.id));
            (element, geometry)
        })
        .collect();
    if let Some(cache) = cache {
        for (element, geometry) in &meshed {
            if cache.get(element.id).is_none() {
                cache.keep_if_room(element.id, geometry);
            }
        }
    }
    meshed
}

/// Run every test over the elements.
fn run_tests(elements: &Elements, tests: &[Test], same_fields: &[String], errors: &mut Vec<(usize, u64, String)>, warnings: &mut Vec<String>) -> Vec<TestResult> {
    let clash_run = ClashRun { items: &elements.items, geometries: &elements.geometries, related: &elements.related, parent: &elements.parent, same_fields, max_candidates: MAX_CANDIDATES };
    let mut results = vec![];
    for (i, test) in tests.iter().enumerate() {
        let a = elements.on_side(TestSide::A(i));
        let b = if test.b.is_some() { elements.on_side(TestSide::B(i)) } else { a.clone() };
        // 0 clashes then say nothing about the building
        let empty = [("a", a.is_empty()), ("b", test.b.is_some() && b.is_empty())];
        warnings.extend(empty.iter().filter(|e| e.1).map(|(side, _)| format!("test {:?}: {side} selects no element with a shape, so there was nothing to check", test.name)));
        results.push(clash_run.run_test(test, &a, &b, errors));
    }
    results
}

struct ClashRun<'a> {
    items: &'a [Item],
    geometries: &'a [Arc<ElementGeometry>],
    related: &'a Related,
    parent: &'a HashMap<(usize, u64), u64>,
    same_fields: &'a [String],
    /// [`MAX_CANDIDATES`] (tests use a small number).
    max_candidates: usize,
}

impl ClashRun<'_> {
    /// Run one test. One with too many candidates finds nothing and says so in `errors`.
    fn run_test(&self, t: &Test, a: &[usize], b: &[usize], errors: &mut Vec<(usize, u64, String)>) -> TestResult {
        let clock = Clock::start();
        let pad = match t.kind {
            Kind::Hard => 0.0,
            Kind::Clearance | Kind::Duplicate => t.tolerance,
        };
        let Some(pairs) = self.candidates(a, b, pad) else {
            let max = self.max_candidates;
            errors.push((0, 0, format!("test {:?} was not run: more than {max} pairs of elements are near each other; choose fewer elements in a and b, or a smaller tolerance", t.name)));
            return TestResult { test: t.clone(), clashes: vec![], candidates: max, checked: 0, dropped: 0, ms: clock.ms() };
        };
        let candidates = pairs.len();
        let pairs: Vec<(usize, usize)> = pairs.into_iter().filter(|&(i, j)| !self.is_ignored(t, i, j)).collect();
        let checked = pairs.len();
        let mut clashes: Vec<Clash> = pairs.par_iter().filter_map(|&(i, j)| self.check_pair(t, i, j)).collect();
        clashes.sort_by(|x, y| x.distance.total_cmp(&y.distance).then(x.a.cmp(&y.a)).then(x.b.cmp(&y.b)));
        let dropped = clashes.len().saturating_sub(t.limit);
        clashes.truncate(t.limit);
        TestResult { test: t.clone(), clashes, candidates, checked, dropped, ms: clock.ms() }
    }

    /// Pairs `(i, j)`, `i` from `a` and `j` from `b` (or the other way when
    /// both sets hold both), whose boxes grown by `pad` meet.
    /// `None` when there are more than `max_candidates`.
    fn candidates(&self, a: &[usize], b: &[usize], pad: f64) -> Option<Vec<(usize, usize)>> {
        let in_a: HashSet<usize> = a.iter().copied().collect();
        let in_b: HashSet<usize> = b.iter().copied().collect();
        let tree = BoxTree::new(b.iter().map(|&j| (self.geometries[j].bounds, j)).collect());
        let found = AtomicUsize::new(0);
        let near = |&i: &usize| {
            let mut pairs = vec![];
            tree.near(&self.geometries[i].bounds, pad, |j| {
                // a pair that both sets hold is met from both ends: once is enough
                let again = i > j && in_a.contains(&j) && in_b.contains(&i);
                if i != j && !again {
                    pairs.push(ordered_pair(i, j));
                    return found.fetch_add(1, Ordering::Relaxed) < self.max_candidates;
                }
                true
            });
            pairs
        };
        let mut out: Vec<(usize, usize)> = a.par_iter().flat_map_iter(near).collect();
        if out.len() > self.max_candidates {
            return None;
        }
        out.par_sort_unstable();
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
        let contact = find_contact(&self.geometries[i], &self.geometries[j], t.kind, t.tolerance)?;
        Some(Clash { a: i, b: j, distance: contact.distance, point: contact.point, region: contact.region })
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
            let clash_run = ClashRun { items: &items, geometries: &boxes, related: &HashSet::new(), parent: &HashMap::new(), same_fields: &[], max_candidates };
            let mut errors = vec![];
            let result = clash_run.run_test(&t, &[0, 1, 2], &[0, 1, 2], &mut errors);
            (result.clashes.len(), result.candidates, errors)
        };
        assert_eq!(run(3), (3, 3, vec![]));
        let (clashes, _, errors) = run(2);
        assert_eq!((clashes, errors.len()), (0, 1));
        assert!(errors[0].2.contains("\"all\" was not run: more than 2 pairs"), "{}", errors[0].2);
    }

    /// Boxes in a tower, a street and all over: the pairs are those that trying every pair gives.
    #[test]
    fn candidates_are_all_pairs_that_meet() {
        // numbers that look random and are the same in every run
        let mut seed = 7u32;
        let mut next = |below: f64| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(seed >> 8) / f64::from(1 << 24) * below
        };
        for spread in [v3(1., 1., 90.), v3(1., 90., 1.), v3(9., 9., 9.)] {
            let boxes: Vec<_> = (0..200)
                .map(|_| {
                    let at = v3(next(spread.x), next(spread.y), next(spread.z));
                    Arc::new(element_geometry(&Mesh::cuboid(at, at + v3(0.1 + next(1.), 0.1 + next(1.), 0.1 + next(1.)))).unwrap())
                })
                .collect();
            let run = ClashRun { items: &[], geometries: &boxes, related: &HashSet::new(), parent: &HashMap::new(), same_fields: &[], max_candidates: 100_000 };
            // all against all, and two sets that share a part
            for (a, b) in [((0..200).collect::<Vec<_>>(), (0..200).collect::<Vec<_>>()), ((0..120).collect(), (80..200).collect())] {
                for pad in [0.0, 0.5] {
                    let mut expected = vec![];
                    for i in 0..200 {
                        for j in i + 1..200 {
                            let chosen = (a.contains(&i) && b.contains(&j)) || (a.contains(&j) && b.contains(&i));
                            if chosen && boxes[i].bounds.overlaps(&boxes[j].bounds, pad) {
                                expected.push((i, j));
                            }
                        }
                    }
                    assert!(expected.len() > 20, "{}", expected.len());
                    assert_eq!(run.candidates(&a, &b, pad).unwrap(), expected);
                }
            }
        }
    }
}
