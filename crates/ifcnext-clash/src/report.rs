//! What a run found, and its JSON form.

use crate::geo::Aabb;
use crate::relations::ordered_pair;
use crate::rules::Test;
use ifcnext::math::V3;
use serde_json::{json, Value as Json};

/// An element taking part in a run.
#[derive(Clone, Debug)]
pub struct Item {
    /// Index into the models given to [`run`](crate::run()).
    pub model: usize,
    pub id: u64,
    pub guid: String,
    /// Upper-case entity type.
    pub ty: String,
    pub name: String,
    pub storey: String,
    /// Values of the `ignore.same` fields, in the order of `ClashRun::same_fields`.
    pub(crate) same: Vec<Option<String>>,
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
