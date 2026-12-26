//! The geometry of elements, and the cache that keeps it between runs.

use crate::bvh::Bvh;
use crate::geo::Aabb;
use ifcnext::geom::{Kernel, Settings};
use ifcnext::math::{Transform, V3};
use ifcnext::types::is_physical;
use ifcnext::Model;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

/// An element's geometry, in metres.
pub(crate) struct ElementGeometry {
    pub(crate) bounds: Aabb,
    /// Distinct vertices (for the inside test).
    pub(crate) vertices: Vec<V3>,
    pub(crate) volume: f64,
    pub(crate) closed: bool,
    pub(crate) bvh: Bvh,
}

/// A product's geometry: none for a product without any, or why meshing failed.
pub(crate) type Meshed = Result<Option<Arc<ElementGeometry>>, String>;

/// Element geometry kept between runs over one model, so that running the
/// tests again (another tolerance, another selection) does not mesh again.
/// Keep one per model, for as long as the model is open.
pub struct Cache {
    geometries: HashMap<u64, Meshed>,
    triangles: usize,
    budget: usize,
}

/// Triangles a [`Cache`] keeps by default (about 150 bytes each): past this,
/// the elements not kept are meshed again on each run.
pub const CACHE_TRIANGLES: usize = 2_000_000;

impl ElementGeometry {
    /// The same element, at another place.
    pub(crate) fn placed(&self, at: &Transform) -> ElementGeometry {
        let bvh = Bvh::new(self.bvh.tris.iter().map(|t| t.map(|p| at.point(p))).collect());
        let mut vertices: Vec<V3> = self.vertices.iter().map(|p| at.point(*p)).collect();
        vertices.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z)));
        ElementGeometry { bounds: bvh.bbox(), vertices, volume: self.volume * at.det().abs(), closed: self.closed, bvh }
    }
}

impl Default for Cache {
    fn default() -> Self {
        Cache::with_budget(CACHE_TRIANGLES)
    }
}

impl Cache {
    pub fn with_budget(triangles: usize) -> Cache {
        Cache { geometries: HashMap::new(), triangles: 0, budget: triangles }
    }
    /// Elements whose geometry is kept.
    pub fn len(&self) -> usize {
        self.geometries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.geometries.is_empty()
    }
    /// Whether the budget has no room left.
    pub fn is_full(&self) -> bool {
        self.triangles >= self.budget
    }
    pub(crate) fn get(&self, id: u64) -> Option<&Meshed> {
        self.geometries.get(&id)
    }
    /// Keep an element's geometry, unless it passes the budget.
    pub(crate) fn keep_if_room(&mut self, id: u64, g: &Meshed) {
        let n = match g {
            Ok(Some(g)) => g.bvh.tris.len(),
            _ => 0,
        };
        if self.triangles + n <= self.budget {
            self.triangles += n;
            self.geometries.insert(id, g.clone());
        }
    }
}

/// Geometry settings of the clash kernel: no type is left out, so a
/// selection naming `IfcSpace` (or openings) finds them. A selection that
/// names no types takes only the physical ones ([`is_physical`]).
pub(crate) fn kernel_settings() -> Settings {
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
        .filter(|id| !cache.geometries.contains_key(id) && model.type_of(*id).is_some_and(is_physical))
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
pub(crate) fn mesh_product(kernel: &Kernel, id: u64) -> Meshed {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kernel.shape(id)))
        .map_err(|_| "internal panic while meshing".to_string())
        .and_then(|r| r.map_err(|e| e.0))
        .map(|s| s.and_then(|s| element_geometry(&s.world_mesh(kernel.length_unit))).map(Arc::new))
}

pub(crate) fn element_geometry(m: &ifcnext::mesh::Mesh) -> Option<ElementGeometry> {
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
