//! Representations: their items as parts, and mapped representations, built
//! once and placed many times.

use super::opening::WorkPart;
use super::{ArgsExt, Instance, Kernel, Part, Rgba, TRIANGLES_MAX, WARNINGS_MAX};
use crate::math::Transform;
use crate::mesh::Mesh;
use crate::{bail, FxMap, Result, Value};
use rayon::prelude::*;
use std::sync::{Arc, OnceLock};

/// A mapped representation (IfcRepresentationMap), tessellated once and
/// shared by all the mapped items that place it.
pub(super) struct MappedRep {
    parts: Vec<WorkPart>,
    /// Triangles over all parts.
    triangles: usize,
    /// It went past [`TRIANGLES_MAX`]: `parts` is empty and every use fails.
    over_budget: bool,
    /// Problems met while building it, repeated for every product using it.
    warnings: Vec<String>,
    /// The parts' meshes cleaned up once, for the products that place the
    /// representation as it is (see [`Kernel::item`]).
    shared: OnceLock<Vec<Arc<Mesh>>>,
}

/// Parts per shared representation (instance keys keep the part index in 16 bits).
const SHARED_PARTS_MAX: usize = 1 << 16;

/// Triangles a product (or a mapped representation) may still take, see
/// [`TRIANGLES_MAX`].
struct Budget {
    room: usize,
    /// Set once the budget is exceeded: the whole representation fails
    /// instead of losing the offending item with a warning.
    exceeded: bool,
    /// Set once a mapped representation is found to map itself (through
    /// any chain of maps): like `exceeded`, the whole representation fails.
    cyclic: bool,
    /// Set once mapped items are nested too deep: like `cyclic`. Nothing is
    /// cached then, as the same representation may be whole nearer the top.
    too_deep: bool,
    /// The mapped representations being built around this one, outermost first.
    maps: Vec<u64>,
}

impl Budget {
    fn new() -> Budget {
        Budget { room: TRIANGLES_MAX, exceeded: false, cyclic: false, too_deep: false, maps: vec![] }
    }

    /// Whether an item failing must fail the whole representation.
    fn fatal(&self) -> bool {
        self.exceeded || self.cyclic || self.too_deep
    }

    /// Take `n` triangles, or fail and mark the budget exceeded.
    fn take(&mut self, n: usize) -> Result<()> {
        if n > self.room {
            return Err(self.exceed());
        }
        self.room -= n;
        Ok(())
    }

    fn exceed(&mut self) -> crate::Error {
        if !self.exceeded {
            log::warn!(target: "ifcnext::geom", "geometry exceeds TRIANGLES_MAX ({TRIANGLES_MAX} triangles): the representation fails");
        }
        self.exceeded = true;
        crate::Error(format!("geometry exceeds the limit of {TRIANGLES_MAX} triangles"))
    }
}

/// Append `more` to `warnings`, keeping at most [`WARNINGS_MAX`] of them
/// (plus one note that the rest were dropped).
fn extend_warnings(warnings: &mut Vec<String>, more: &[String]) {
    let room = WARNINGS_MAX.saturating_sub(warnings.len());
    if more.len() <= room {
        warnings.extend_from_slice(more);
        return;
    }
    warnings.extend_from_slice(&more[..room]);
    if warnings.len() == WARNINGS_MAX {
        log::warn!(target: "ifcnext::geom", "more than WARNINGS_MAX ({WARNINGS_MAX}) warnings for one product: the rest are dropped");
        warnings.push(format!("more than {WARNINGS_MAX} warnings; the rest are not reported"));
    }
}

impl Kernel<'_> {
    /// Mapped representations placed at least `settings.min_uses_to_share` times.
    pub(super) fn read_shared_reps(&mut self) {
        let min = self.settings.min_uses_to_share;
        if min == 0 {
            return;
        }
        let items: Vec<_> = self.model.by_type("IFCMAPPEDITEM").collect();
        let reps: Vec<u64> = items.par_iter().filter_map(|e| e.args().ok()?.opt_reference(0).and_then(|map| self.type_and_args(map).ok()).and_then(|(_, ma)| ma.opt_reference(1))).collect();
        let mut uses: FxMap<u64, usize> = FxMap::default();
        for rep in reps {
            *uses.entry(rep).or_default() += 1;
        }
        self.shared_reps = uses.into_iter().filter(|&(_, n)| n >= min).map(|(r, _)| r).collect();
    }

    fn select_reps(&self, pds: u64) -> Result<Vec<u64>> {
        let (_, a) = self.type_and_args(pds)?;
        let mut body = vec![];
        let mut facet = vec![];
        let mut other = vec![];
        let mut surface = vec![];
        for r in a.at(2).as_refs() {
            let (_, ra) = self.type_and_args(r)?;
            let ident = ra.at(1).as_str().map(|s| s.to_ascii_lowercase());
            let rtype = ra.at(2).as_str().map(|s| s.to_ascii_lowercase()).unwrap_or_default();
            if let Some(ctx) = ra.opt_reference(0) {
                if let Ok((_, ca)) = self.type_and_args(ctx) {
                    if ca.at(1).as_str().is_some_and(|t| t.eq_ignore_ascii_case("plan")) {
                        continue;
                    }
                }
            }
            match ident.as_deref() {
                Some("body") => body.push(r),
                Some("facetation") | Some("body-fallback") => facet.push(r),
                // terrain, and other products that are no more than a surface
                Some("surface" | "tessellation") => surface.push(r),
                None | Some("")
                    if !matches!(rtype.as_str(), "curve2d" | "curve3d" | "curve" | "geometriccurveset" | "annotation2d" | "point" | "pointcloud" | "boundingbox") => {
                        other.push(r)
                    }
                _ => {}
            }
        }
        Ok([body, facet, other, surface].into_iter().find(|r| !r.is_empty()).unwrap_or_default())
    }

    /// Parts of representation `rep`, taken from `budget`. An item that fails
    /// is skipped with a warning; going past the budget fails the whole
    /// representation.
    fn rep_parts(&self, rep: u64, warnings: &mut Vec<String>, depth: usize, budget: &mut Budget) -> Result<Vec<WorkPart>> {
        let (_, a) = self.type_and_args(rep)?;
        let mut out = vec![];
        for it in a.at(3).as_refs() {
            if let Err(e) = self.item(it, &Transform::IDENTITY, None, &mut out, warnings, depth, budget) {
                if budget.fatal() {
                    return Err(e);
                }
                warnings.push(format!("#{it}: {e}"));
            }
        }
        Ok(out)
    }

    /// Parts of a mapped representation, built once per kernel (with a
    /// budget of its own, so that it does not depend on its first user). Its
    /// warnings are cached with it and reported to every product that uses it.
    /// A representation that maps itself, directly or through other maps,
    /// fails (and marks `parent` cyclic) instead of being copied into itself.
    fn mapped_parts(&self, rep: u64, warnings: &mut Vec<String>, depth: usize, parent: &mut Budget) -> Result<Arc<MappedRep>> {
        let cached = self.map_cache.read().unwrap().get(&rep).cloned();
        let m = match cached {
            Some(m) => m,
            None => {
                if parent.maps.contains(&rep) {
                    parent.cyclic = true;
                    bail!("cyclic mapped representation #{rep}");
                }
                let mut w = vec![];
                let mut budget = Budget::new();
                budget.maps = parent.maps.iter().copied().chain([rep]).collect();
                let (parts, over_budget) = match self.rep_parts(rep, &mut w, depth, &mut budget) {
                    Ok(parts) => (parts, false),
                    // cached as well: every later use fails at once
                    Err(_) if budget.exceeded => (vec![], true),
                    // not cached: any later use finds the cycle again at once
                    Err(e) if budget.cyclic => {
                        parent.cyclic = true;
                        return Err(e);
                    }
                    Err(e) => {
                        parent.too_deep = budget.too_deep;
                        return Err(e);
                    }
                };
                let triangles = parts.iter().map(|w| w.part.triangle_count()).sum();
                let m = Arc::new(MappedRep { parts, triangles, over_budget, warnings: w, shared: OnceLock::new() });
                self.map_cache.write().unwrap().insert(rep, m.clone());
                m
            }
        };
        extend_warnings(warnings, &m.warnings);
        Ok(m)
    }

    /// Tessellate one representation item into `out` (transformed by `tf`),
    /// taking its triangles from `budget`.
    #[allow(clippy::too_many_arguments)]
    fn item(&self, id: u64, tf: &Transform, color: Option<Rgba>, out: &mut Vec<WorkPart>, warnings: &mut Vec<String>, depth: usize, budget: &mut Budget) -> Result<()> {
        if depth > 16 {
            budget.too_deep = true;
            bail!("mapped item nesting too deep");
        }
        let (ty, a) = self.type_and_args(id)?;
        let color = self.styles.get(&id).copied().or(color);
        if ty == "IFCMAPPEDITEM" {
            let (_, ma) = self.type_and_args(a.reference(0)?)?;
            let origin = self.placement(ma.at(0))?;
            let target = self.transform_op(a.at(1))?;
            let t = tf.mul(&target).mul(&origin);
            let rep = ma.reference(1)?;
            let m = self.mapped_parts(rep, warnings, depth + 1, budget)?;
            if m.over_budget {
                return Err(budget.exceed());
            }
            // checked before copying: nested maps would copy the limit again at every level
            budget.take(m.triangles)?;
            // only a product's own items are shared: nested maps are part of their parent's mesh.
            // A representation placed without scaling is cleaned up once for all the products
            // that place it, shared or not: `shape_of` gives each product its copy at the end.
            let key_fits = rep <= u64::MAX >> 16; // a key holds the representation and the part
            if depth == 0 && key_fits && (self.shared_reps.contains(&rep) || is_rigid(&t)) && m.parts.len() <= SHARED_PARTS_MAX {
                let meshes = m.shared.get_or_init(|| m.parts.iter().map(|w| Arc::new(self.clean(w.part.mesh.clone(), w.closed))).collect());
                for (i, (w, mesh)) in m.parts.iter().zip(meshes).enumerate() {
                    if !mesh.tri.is_empty() {
                        let instance = Instance { key: rep << 16 | i as u64, mesh: mesh.clone(), transform: t };
                        out.push(WorkPart::new(Part { mesh: Mesh::default(), color: w.part.color.or(color), instance: Some(instance) }, None));
                    }
                }
                return Ok(());
            }
            for WorkPart { part: p, .. } in &m.parts {
                // placed elsewhere on the weld grid: it is welded again
                out.push(WorkPart::new(Part { mesh: p.mesh.clone().transformed(&t), color: p.color.or(color), instance: None }, None));
            }
            return Ok(());
        }
        if ty == "IFCGEOMETRICSET" {
            // its surfaces; its points and curves have nothing to draw
            let faces: Vec<u64> = a.at(0).as_refs().into_iter().filter(|e| self.model.type_of(*e).is_some_and(|t| t.contains("SURFACE") || t == "IFCPLANE" || t == "IFCCURVEBOUNDEDPLANE")).collect();
            if faces.is_empty() {
                bail!("a geometric set without a surface");
            }
            for e in faces {
                if let Err(err) = self.item(e, tf, color, out, warnings, depth + 1, budget) {
                    if budget.fatal() {
                        return Err(err);
                    }
                    warnings.push(format!("#{e}: {err}"));
                }
            }
            return Ok(());
        }
        let (mut m, closed) = self.solid(id, warnings)?;
        if m.is_empty() {
            bail!("nothing is left of it: it has no volume or area");
        }
        budget.take(m.tri.len())?;
        m.transform(tf);
        out.push(WorkPart::new(Part { mesh: m, color, instance: None }, closed.filter(|_| tf.is_identity())));
        Ok(())
    }

    /// Merged mesh of a single representation item (in its own coordinates).
    pub fn item_mesh(&self, id: u64) -> Result<Mesh> {
        let mut parts = vec![];
        let mut w = vec![];
        self.item(id, &Transform::IDENTITY, None, &mut parts, &mut w, 0, &mut Budget::new())?;
        let mut m = Mesh::default();
        parts.iter().for_each(|w| m.append(&w.part.resolved()));
        Ok(m)
    }

    /// Body geometry of a product (or opening), merged, in object coordinates.
    /// Fails when it has more than [`TRIANGLES_MAX`] triangles.
    pub(super) fn body_parts(&self, a: &[Value], warnings: &mut Vec<String>) -> Result<Vec<WorkPart>> {
        let Some(pds) = a.opt_reference(6) else { return Ok(vec![]) };
        let mut parts = vec![];
        let mut budget = Budget::new();
        for rep in self.select_reps(pds)? {
            parts.extend(self.rep_parts(rep, warnings, 0, &mut budget)?);
        }
        Ok(parts)
    }
}

/// Whether `t` moves and turns (or mirrors) without scaling: a mesh cleaned
/// up before it is placed is then the mesh cleaned up after.
fn is_rigid(t: &Transform) -> bool {
    const TOL: f64 = 1e-9;
    [t.x, t.y, t.z].iter().all(|c| (c.dot(*c) - 1.0).abs() <= TOL) && t.x.dot(t.y).abs() <= TOL && t.y.dot(t.z).abs() <= TOL && t.x.dot(t.z).abs() <= TOL
}
