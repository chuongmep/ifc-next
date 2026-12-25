//! What the evaluator reads: the model with its indices, and the per-thread
//! caches.

use crate::compile::Reads;
use crate::graph::Graph;
use crate::value::Value;
use ifcnext::geom::{Kernel, Settings};
use ifcnext::query::{wildcard, RecordBuilder, Record, StandIns};
use ifcnext::units::Units;
use ifcnext::{FxMap, Model};
use std::cell::RefCell;
use std::sync::{Arc, Mutex, OnceLock};

/// Everything about one model that the evaluator reads, built once per run.
pub struct Ctx<'m> {
    pub model: &'m Model,
    pub index: RecordBuilder<'m>,
    pub graph: Graph,
    pub units: Units,
    pub schema: String,
    kernel: OnceLock<Kernel<'m>>,
    elements: Mutex<FxMap<String, Arc<Vec<u64>>>>,
    object_types: OnceLock<Vec<String>>,
    stand_ins: OnceLock<StandIns>,
    /// Values of the element-independent parts ([`Expr::Once`]).
    pub(super) once: Mutex<FxMap<usize, Value>>,
    /// The relationships of IDS facets.
    ids: OnceLock<crate::ids::check::Index>,
}

impl<'m> Ctx<'m> {
    pub fn new(model: &'m Model, index: RecordBuilder<'m>, graph: Graph) -> Ctx<'m> {
        Ctx { model, index, graph, units: Units::of(model), schema: model.schema(), kernel: OnceLock::new(), elements: Mutex::new(FxMap::default()), object_types: OnceLock::new(), stand_ins: OnceLock::new(), once: Mutex::new(FxMap::default()), ids: OnceLock::new() }
    }

    pub(super) fn kernel(&self) -> &Kernel<'m> {
        self.kernel.get_or_init(|| Kernel::new(self.model, Settings::default()))
    }

    /// Build what is shared and built lazily before the parallel passes. Their
    /// builders run rayon themselves: built from inside a rayon task, the task
    /// building can steal another that waits on the same `OnceLock`, and every
    /// worker ends up waiting (a deadlock seen with `location()` on ports).
    pub fn warm(&self, reads: Reads) {
        self.object_types();
        self.stand_ins();
        if reads.ids {
            self.ids_index();
        }
        if reads.geometry {
            self.kernel();
        }
    }

    /// The relationships IDS facets follow.
    pub fn ids_index(&self) -> &crate::ids::check::Index {
        self.ids.get_or_init(|| crate::ids::check::Index::build(self.model))
    }

    /// The entity types type globs can select: the object types, and the
    /// types named without a wildcard (`IfcMaterial`, `IfcPerson`: entities
    /// without a GlobalId, which an IDS may name).
    pub fn types_for<'a>(&self, globs: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut out: Vec<String> = self.object_types().to_vec();
        for g in globs {
            let g = g.trim().to_ascii_uppercase();
            if !g.is_empty() && !g.contains(['*', '?']) && !out.contains(&g) && self.model.count_of(&g) > 0 {
                out.push(g);
            }
        }
        out
    }

    /// IFC2X3: every occurrence typed for an IFC4 class IFC2X3 lacks
    /// (`IfcFlowSegment` typed by `IfcDuctSegmentType` for `IfcDuctSegment`).
    pub fn stand_ins(&self) -> &StandIns {
        self.stand_ins.get_or_init(|| StandIns::find(self.model, &["*".to_string()]))
    }

    /// Whether element `id`, of entity type `ty`, is of one of `globs` (upper
    /// case; none: every element is): by its own type, or in IFC2X3 by the
    /// IFC4 class it stands for.
    pub fn is_of(&self, id: u64, ty: &str, globs: &[String]) -> bool {
        globs.is_empty() || globs.iter().any(|g| type_glob(ty, g)) || self.stand_ins().class_of(id).is_some_and(|c| globs.iter().any(|g| type_glob(c, g)))
    }

    /// The entity types of the stand-ins for classes `globs` match.
    pub fn stand_in_types(&self, globs: &[String]) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = self.stand_ins().summary().into_iter().filter(|x| globs.iter().any(|g| type_glob(x.0, g))).map(|x| x.1).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Object entity types (rooted, not relationships or property sets).
    pub fn object_types(&self) -> &[String] {
        self.object_types.get_or_init(|| ifcnext::query::object_types(self.model))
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
        let chosen: Vec<&String> = types.iter().filter(|t| globs.iter().any(|g| type_glob(t, g))).collect();
        let mut ids: Vec<u64> = chosen.iter().flat_map(|t| self.model.by_type(t).map(|e| e.id())).collect();
        // IFC2X3: the occurrences typed for an IFC4 class the globs name (IfcFlowSegment for IfcDuctSegment)
        let s = self.stand_ins();
        ids.extend(s.ids().filter(|&id| s.class_of(id).is_some_and(|c| globs.iter().any(|g| type_glob(c, g))) && self.model.type_of(id).is_some_and(|t| !chosen.iter().any(|c| *c == t))));
        ids.sort_unstable();
        let v = Arc::new(ids);
        let mut elements = self.elements.lock().unwrap_or_else(|e| e.into_inner());
        if elements.len() >= CACHE_PATTERNS {
            elements.clear();
        }
        elements.insert(key, v.clone());
        v
    }
}

/// Per-thread caches: records of the elements a formula looks at (the
/// current one, its type, its host) and their bounding boxes.
#[derive(Default)]
pub struct Cache {
    pub(super) recs: RefCell<FxMap<u64, Arc<Record>>>,
    pub(super) boxes: RefCell<FxMap<u64, Option<[f64; 6]>>>,
}

/// Type patterns whose elements are kept: one computed per element (`elements([Name])`) has no end.
const CACHE_PATTERNS: usize = 64;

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
