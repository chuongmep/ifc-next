//! Representations: their items as parts, and mapped representations, built
//! once and placed many times.

use super::opening::WorkPart;
use super::{ArgsExt, Instance, Kernel, Look, Part, TRIANGLES_MAX, WARNINGS_MAX};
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

/// Bytes of item text past which the items of a representation are built in
/// parallel: below it, splitting the work costs more than it saves.
const PARALLEL_ITEMS_TEXT: usize = 64 << 10;

thread_local! {
    /// Set while a thread builds something other threads may be waiting for
    /// (see [`one_thread`]).
    static ONE_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` without splitting its work across threads: for work done inside
/// `OnceLock::get_or_init`. A thread that waits for its subtasks may meanwhile
/// take up any other task, and one that needs the same `OnceLock` on the same
/// thread would wait for itself forever.
pub(super) fn one_thread<T>(f: impl FnOnce() -> T) -> T {
    /// Puts the flag back, also when `f` panics.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ONE_THREAD.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(ONE_THREAD.with(|c| c.replace(true)));
    f()
}

/// Whether the current thread is inside [`one_thread`].
pub(super) fn in_one_thread() -> bool {
    ONE_THREAD.with(|c| c.get())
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

    /// A budget for one of several items built side by side: the room left
    /// and the representations around, nothing taken yet.
    fn child(&self) -> Budget {
        Budget { room: self.room, exceeded: false, cyclic: false, too_deep: false, maps: self.maps.clone() }
    }

    /// Take what the [`child`](Budget::child) `b`, made when there was
    /// `start` room, took, and its failures.
    fn absorb(&mut self, b: &Budget, start: usize) -> Result<()> {
        self.cyclic |= b.cyclic;
        self.too_deep |= b.too_deep;
        if b.exceeded {
            return Err(self.exceed());
        }
        self.take(start.saturating_sub(b.room))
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
        // bodies said to be of the plan: some programs name the wrong context
        let mut plan = vec![];
        // the faces of an analysis model (IfcStructuralSurfaceMember)
        let mut topology = vec![];
        for r in a.at(2).as_refs() {
            let (ty, ra) = self.type_and_args(r)?;
            let ident = ra.at(1).as_str().map(|s| s.to_ascii_lowercase());
            let rtype = ra.at(2).as_str().map(|s| s.to_ascii_lowercase()).unwrap_or_default();
            let flat = matches!(rtype.as_str(), "curve2d" | "curve3d" | "curve" | "geometriccurveset" | "annotation2d" | "point" | "pointcloud" | "boundingbox");
            if let Some(ctx) = ra.opt_reference(0) {
                if let Ok((_, ca)) = self.type_and_args(ctx) {
                    if ca.at(1).as_str().is_some_and(|t| t.eq_ignore_ascii_case("plan")) {
                        if ident.as_deref() == Some("body") && !flat {
                            plan.push(r);
                        }
                        continue;
                    }
                }
            }
            if ty == "IFCTOPOLOGYREPRESENTATION" {
                match rtype.as_str() {
                    "face" | "shell" => {
                        topology.push(r);
                        continue;
                    }
                    // these have no surface
                    "vertex" | "edge" | "path" => continue,
                    _ => {}
                }
            }
            match ident.as_deref() {
                Some("body") => body.push(r),
                Some("facetation") | Some("body-fallback") => facet.push(r),
                // terrain, and other products that are no more than a surface
                Some("surface" | "tessellation") => surface.push(r),
                None | Some("") if !flat => other.push(r),
                _ => {}
            }
        }
        Ok([body, facet, other, surface, plan, topology].into_iter().find(|r| !r.is_empty()).unwrap_or_default())
    }

    /// Parts of representation `rep`, taken from `budget`. An item that fails
    /// is skipped with a warning; going past the budget fails the whole
    /// representation.
    fn rep_parts(&self, rep: u64, warnings: &mut Vec<String>, depth: usize, budget: &mut Budget) -> Result<Vec<WorkPart>> {
        let (_, a) = self.type_and_args(rep)?;
        let items = a.at(3).as_refs();
        let mut out = vec![];
        // the size of their text tells big items from small ones before they are built
        let big = !in_one_thread() && items.len() > 1 && items.iter().map(|&i| self.model.get(i).map_or(0, |e| e.raw_args().len())).sum::<usize>() >= PARALLEL_ITEMS_TEXT;
        if !big {
            for it in items {
                if let Err(e) = self.item(it, &Transform::IDENTITY, None, &mut out, warnings, depth, budget) {
                    if budget.fatal() {
                        return Err(e);
                    }
                    warnings.push(format!("#{it}: {e}"));
                }
            }
            return Ok(out);
        }
        // the items are independent: built in parallel, each on a budget of its
        // own, then taken in order as if built one after the other
        let start = budget.room;
        let built: Vec<_> = items
            .par_iter()
            .map(|&it| {
                let mut b = budget.child();
                let (mut parts, mut w) = (vec![], vec![]);
                let r = self.item(it, &Transform::IDENTITY, None, &mut parts, &mut w, depth, &mut b);
                (it, r, parts, w, b)
            })
            .collect();
        for (it, r, parts, w, b) in built {
            extend_warnings(warnings, &w);
            let r = budget.absorb(&b, start).and(r);
            if let Err(e) = r {
                if budget.fatal() {
                    return Err(e);
                }
                warnings.push(format!("#{it}: {e}"));
            }
            out.extend(parts);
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
    fn item(&self, id: u64, tf: &Transform, look: Option<&Look>, out: &mut Vec<WorkPart>, warnings: &mut Vec<String>, depth: usize, budget: &mut Budget) -> Result<()> {
        if depth > 16 {
            budget.too_deep = true;
            bail!("mapped item nesting too deep");
        }
        let (ty, a) = self.type_and_args(id)?;
        let look = self.styles.get(&id).or(look);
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
                // computed before it is set, not in `get_or_init`: the parts are cleaned in
                // parallel, and a thread that waits for them may meanwhile take up
                // another product that places this representation (two threads may
                // then both clean it; they get the same meshes)
                let meshes = match m.shared.get() {
                    Some(v) => v,
                    None => {
                        let v = m.parts.par_iter().map(|w| Arc::new(self.clean(w.part.mesh.clone(), w.closed, w.of_solids))).collect();
                        let _ = m.shared.set(v);
                        m.shared.get().expect("set just now")
                    }
                };
                for (i, (w, mesh)) in m.parts.iter().zip(meshes).enumerate() {
                    if !mesh.tri.is_empty() {
                        let instance = Instance { key: rep << 16 | i as u64, mesh: mesh.clone(), transform: t };
                        let part = w.part.placed(Mesh::default(), Some(instance), &t).drawn_with(look);
                        out.push(WorkPart { of_solids: w.of_solids, ..WorkPart::new(part, None) });
                    }
                }
                return Ok(());
            }
            for WorkPart { part: p, of_solids, .. } in &m.parts {
                // placed elsewhere on the weld grid: it is welded again
                let part = p.placed(p.mesh.clone().transformed(&t), None, &t).drawn_with(look);
                out.push(WorkPart { of_solids: *of_solids, ..WorkPart::new(part, None) });
            }
            return Ok(());
        }
        if ty == "IFCGEOMETRICCURVESET" || is_curve_or_point(ty) {
            return Ok(());
        }
        if ty == "IFCGEOMETRICSET" {
            // its surfaces; its points and curves have nothing to draw, which is no failure
            let faces: Vec<u64> = a.at(0).as_refs().into_iter().filter(|e| self.model.type_of(*e).is_some_and(|t| t.contains("SURFACE") || t == "IFCPLANE" || t == "IFCCURVEBOUNDEDPLANE")).collect();
            for e in faces {
                if let Err(err) = self.item(e, tf, look, out, warnings, depth + 1, budget) {
                    if budget.fatal() {
                        return Err(err);
                    }
                    warnings.push(format!("#{e}: {err}"));
                }
            }
            return Ok(());
        }
        let (mut m, closed, of_solids) = self.solid(id, warnings)?;
        if m.is_empty() {
            bail!("nothing is left of it: it has no volume or area");
        }
        budget.take(m.tri.len())?;
        m.transform(tf);
        let closed = closed.filter(|_| tf.is_identity());
        out.push(WorkPart { of_solids, ..WorkPart::new(Part { mesh: m, faces: self.face_colours(id).map(|f| f.placed(tf)), ..Part::default() }.drawn_with(look), closed) });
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

/// Whether `ty` is an IfcCurve, a piece of one or an IfcPoint: such an item has
/// no surface to draw, which is no failure.
fn is_curve_or_point(ty: &str) -> bool {
    matches!(
        ty,
        "IFCPOLYLINE" | "IFCINDEXEDPOLYCURVE" | "IFCCOMPOSITECURVE" | "IFCCOMPOSITECURVEONSURFACE" | "IFC2DCOMPOSITECURVE" | "IFCBOUNDARYCURVE" | "IFCOUTERBOUNDARYCURVE" | "IFCTRIMMEDCURVE"
            | "IFCLINE" | "IFCCIRCLE" | "IFCELLIPSE" | "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" | "IFCBEZIERCURVE" | "IFCRATIONALBEZIERCURVE"
            | "IFCSURFACECURVE" | "IFCINTERSECTIONCURVE" | "IFCSEAMCURVE" | "IFCPCURVE" | "IFCOFFSETCURVE2D" | "IFCOFFSETCURVE3D" | "IFCOFFSETCURVEBYDISTANCES"
            | "IFCGRADIENTCURVE" | "IFCSEGMENTEDREFERENCECURVE" | "IFCCURVESEGMENT" | "IFCPOLYNOMIALCURVE" | "IFCCLOTHOID" | "IFCCOSINESPIRAL" | "IFCSINESPIRAL"
            | "IFCSECONDORDERPOLYNOMIALSPIRAL" | "IFCTHIRDORDERPOLYNOMIALSPIRAL" | "IFCSEVENTHORDERPOLYNOMIALSPIRAL"
            | "IFCCARTESIANPOINT" | "IFCPOINTONCURVE" | "IFCPOINTONSURFACE" | "IFCPOINTBYDISTANCEEXPRESSION"
    )
}

/// Whether `t` moves and turns (or mirrors) without scaling: a mesh cleaned
/// up before it is placed is then the mesh cleaned up after.
fn is_rigid(t: &Transform) -> bool {
    const TOL: f64 = 1e-9;
    [t.x, t.y, t.z].iter().all(|c| (c.dot(*c) - 1.0).abs() <= TOL) && t.x.dot(t.y).abs() <= TOL && t.y.dot(t.z).abs() <= TOL && t.x.dot(t.z).abs() <= TOL
}
