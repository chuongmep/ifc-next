//! Openings: reads which products they void and cuts them out of the parts.

use super::csg::{overlaps, Planes};
use super::{boolean, boxcut, tol, trim, ArgsExt, Kernel, BooleanOp, Part};
use crate::math::{v3, Transform, V3};
use crate::mesh::Mesh;
use crate::{FxMap, FxSet, Result};
use rayon::prelude::*;
use std::sync::Arc;

/// A part while its product is being built.
pub(super) struct WorkPart {
    pub(super) part: Part,
    /// Touched by an opening: boolean output needs [`repair`], not welding.
    pub(super) cut: bool,
    /// Set once the mesh is welded with the part tolerance: whether it was
    /// closed then (an open surface is trimmed instead of subtracted from).
    pub(super) closed: Option<bool>,
    /// The result of a boolean of solids: a solid too, also where rounding
    /// left a hole in its skin.
    pub(super) of_solids: bool,
}

impl WorkPart {
    pub(super) fn new(part: Part, closed: Option<bool>) -> WorkPart {
        WorkPart { part, cut: false, closed, of_solids: false }
    }

    /// Weld the mesh with the part tolerance `eps`, unless it is already;
    /// whether it is a solid.
    fn weld(&mut self, eps: f64) -> bool {
        let mesh = &mut self.part.mesh;
        let closed = *self.closed.get_or_insert_with(|| {
            let before = mesh.clone();
            mesh.weld(eps);
            if mesh.is_closed() {
                return true;
            }
            // the slivers of a boolean: welding them opens the mesh
            let was_closed = before.is_closed();
            if was_closed {
                *mesh = before;
            }
            was_closed
        });
        closed || self.of_solids || mesh.is_solid(tol::crack(eps))
    }
}

/// The closed body parts of an opening that several products are cut by, in
/// the opening's own coordinates, and the problems met while building them.
#[derive(Default)]
pub(super) struct SharedOpening {
    solids: Vec<Mesh>,
    warnings: Vec<String>,
}

impl Kernel<'_> {
    pub(super) fn read_openings(&mut self) {
        let rels: Vec<_> = self.model.by_type("IFCRELVOIDSELEMENT").collect();
        let pairs: Vec<(u64, u64)> = rels
            .par_iter()
            .filter_map(|e| {
                let a = e.args().ok()?;
                Some((a.opt_reference(4)?, a.opt_reference(5)?))
            })
            .collect();
        // in file order, as before
        for (host, op) in pairs {
            self.openings.entry(host).or_default().push(op);
        }
        self.inherit_openings();
    }

    /// An opening in an element also goes through the parts the element is
    /// made of (IfcRelAggregates, at any depth): a slab split into parts, a
    /// wall of layers, whose bodies are written whole.
    fn inherit_openings(&mut self) {
        if self.openings.is_empty() {
            return;
        }
        let rels: Vec<_> = self.model.by_type("IFCRELAGGREGATES").collect();
        let groups: Vec<(u64, Vec<u64>)> = rels.par_iter().filter_map(|e| e.args().ok().and_then(|a| Some((a.opt_reference(4)?, a.at(5).as_refs())))).collect();
        let mut parts: FxMap<u64, Vec<u64>> = FxMap::default();
        for (whole, p) in groups {
            parts.entry(whole).or_default().extend(p);
        }
        let hosts: Vec<u64> = self.openings.keys().copied().filter(|h| parts.contains_key(h)).collect();
        if hosts.is_empty() {
            return;
        }
        // a door or window in the opening is not cut by it, nor are its own parts
        let fillings: FxSet<u64> = self.model.by_type("IFCRELFILLSELEMENT").filter_map(|e| e.args().ok()?.opt_reference(5)).collect();
        let mut inherited: FxMap<u64, Vec<u64>> = FxMap::default();
        for host in hosts {
            let ops = &self.openings[&host];
            let mut seen: FxSet<u64> = [host].into_iter().collect();
            let mut todo = vec![host];
            while let Some(whole) = todo.pop() {
                for &p in parts.get(&whole).into_iter().flatten() {
                    if !fillings.contains(&p) && seen.insert(p) {
                        inherited.entry(p).or_default().extend(ops);
                        todo.push(p);
                    }
                }
            }
        }
        for (part, mut ops) in inherited {
            // in one order, whatever that of the hash map
            ops.sort_unstable();
            for op in ops {
                self.shared_openings.entry(op).or_default();
                let own = self.openings.entry(part).or_default();
                if !own.contains(&op) {
                    own.push(op);
                }
            }
        }
    }

    /// Subtract the openings voiding product `id` (placed at `placement`) from its parts.
    pub(super) fn subtract_openings(&self, id: u64, placement: &Transform, parts: &mut [WorkPart], weld_eps: f64, warnings: &mut Vec<String>) {
        let Some(ops) = self.openings.get(&id) else { return };
        let inv = placement.inverse().unwrap_or(Transform::IDENTITY);
        // all cutters first, so that each part can take the exact box path
        let mut cutters = vec![];
        let reach = parts.iter().filter_map(|w| w.part.mesh.bbox()).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        for &op in ops {
            if let Err(er) = self.opening_cutters(op, &inv, reach, weld_eps, &mut cutters, warnings) {
                warnings.push(format!("opening #{op}: {er}"));
            }
        }
        if cutters.is_empty() {
            return;
        }
        // an opening a part already has (exporters such as Revit's IFC4
        // Reference View write walls with their holes cut), or that does not
        // reach it, is not cut: see `cut_needed`. Each part on its own.
        let (mut skipped, mut tested) = (0, 0);
        for w in parts.iter_mut() {
            let closed = w.weld(weld_eps);
            let keep: Vec<boxcut::Cutter> = cutters.iter().filter(|c| cut_needed(c, &w.part.mesh, closed, weld_eps)).cloned().collect();
            tested += cutters.len();
            skipped += cutters.len() - keep.len();
            if !keep.is_empty() {
                subtract_cutters(w, &keep, weld_eps);
            }
        }
        if skipped > 0 {
            log::debug!(target: "ifcnext::geom", "#{id}: {skipped} of {tested} (part, opening) pairs need no cut");
        }
    }

    /// Push the body parts of opening `op` to `cutters`, in the host's
    /// object coordinates (`inv` maps world coordinates to them). An opening
    /// shared by several products is built once, and left out where it is
    /// away from the product's bounding box `reach`.
    fn opening_cutters(&self, op: u64, inv: &Transform, reach: Option<(V3, V3)>, weld_eps: f64, cutters: &mut Vec<boxcut::Cutter>, warnings: &mut Vec<String>) -> Result<()> {
        let oa = self.type_and_args(op)?.1;
        if let Some(issue) = self.placement_issue(oa.opt_reference(5)) {
            warnings.push(format!("opening #{op}: {issue}"));
        }
        let rel = inv.mul(&oa.opt_reference(5).map(|p| self.object_transform(p)).unwrap_or(Transform::IDENTITY));
        if let Some(shared) = self.shared_openings.get(&op) {
            let shared = shared.get_or_init(|| Arc::new(super::representation::one_thread(|| self.shared_opening(op, &oa, weld_eps))));
            let mut used = false;
            for m in &shared.solids {
                let m = m.clone().transformed(&rel);
                let (Some((lo, hi)), Some((rlo, rhi))) = (m.bbox(), reach) else { continue };
                let apart = lo.x > rhi.x || lo.y > rhi.y || lo.z > rhi.z || hi.x < rlo.x || hi.y < rlo.y || hi.z < rlo.z;
                if !apart {
                    used = true;
                    cutters.push(boxcut::Cutter::new(m, weld_eps));
                }
            }
            // once per product it could have cut, not for every part of a large slab
            if used || shared.solids.is_empty() {
                warnings.extend_from_slice(&shared.warnings);
            }
            return Ok(());
        }
        for p in self.body_parts(&oa, warnings)? {
            // `resolved`: an opening placed as a mapped item has its triangles in the instance
            let mut cutter = p.part.resolved().into_owned().transformed(&rel);
            cutter.weld(weld_eps);
            let solids = if p.of_solids || cutter.is_solid(tol::crack(weld_eps)) { vec![cutter] } else { closed_pieces(op, cutter, weld_eps, warnings) };
            for mut solid in solids {
                solid.orient_outward();
                cutters.push(boxcut::Cutter::new(solid, weld_eps));
            }
        }
        Ok(())
    }

    /// The solids of opening `op` (arguments `oa`) in its own coordinates.
    fn shared_opening(&self, op: u64, oa: &[crate::Value], weld_eps: f64) -> SharedOpening {
        let mut out = SharedOpening::default();
        let parts = self.body_parts(oa, &mut out.warnings).unwrap_or_else(|e| {
            out.warnings.push(format!("opening #{op}: {e}"));
            vec![]
        });
        for mut p in parts {
            p.part = p.part.materialized();
            let closed = p.weld(weld_eps);
            let solids = if closed { vec![p.part.mesh] } else { closed_pieces(op, p.part.mesh, weld_eps, &mut out.warnings) };
            out.solids.extend(solids.into_iter().map(|mut m| {
                m.orient_outward();
                m
            }));
        }
        out
    }
}

/// The solids among the separate pieces of `m`, the welded mesh of opening
/// `op` that is not closed as a whole, with a warning about the others.
fn closed_pieces(op: u64, m: Mesh, weld_eps: f64, warnings: &mut Vec<String>) -> Vec<Mesh> {
    let mut pieces = m.pieces();
    let all = pieces.len();
    pieces.retain(|piece| piece.is_solid(tol::crack(weld_eps)));
    if pieces.is_empty() {
        warnings.push(format!("opening #{op} is not a closed solid; skipped"));
    } else {
        warnings.push(format!("opening #{op}: {} of its {all} pieces are not closed solids; skipped", all - pieces.len()));
    }
    pieces
}

/// Whether cutter `c` changes part `m`: some triangle of the part enters
/// the cutter's box (shrunk a little, so that faces lying on its sides, as
/// those of a hole already cut, do not count), or, with no triangle in it,
/// the cutter lies wholly inside the part (a closed solid).
/// An open surface with no triangle in the box has nothing to trim there.
fn cut_needed(c: &boxcut::Cutter, m: &Mesh, closed: bool, eps: f64) -> bool {
    let (Some((lo, hi)), Some((part_lo, part_hi))) = (c.bbox, m.bbox()) else { return false };
    let (ext, part) = (hi - lo, part_hi - part_lo);
    // The faces of a round hole already cut may be other ones than those of its
    // cutter, up to 1 % beside them. Less for a thin part: 1 % of a deep
    // opening would hide a thin layer at its edge. The sides of a box have one
    // place: more than 1 mm beside them is a strip to cut off.
    let most = if c.is_box { tol::crack(eps) } else { f64::MAX };
    let border = |cutter: f64, part: f64| (cutter * 0.01).min(part * 0.25).min(most) + eps;
    let pad = v3(border(ext.x, part.x), border(ext.y, part.y), border(ext.z, part.z));
    let (blo, bhi) = (lo + pad, hi - pad);
    if blo.x >= bhi.x || blo.y >= bhi.y || blo.z >= bhi.z {
        return true; // too thin to tell: cut
    }
    let (centre, half) = ((blo + bhi) * 0.5, (bhi - blo) * 0.5);
    // a cutter that is not its box (an arched window): the faces in the box
    // must also meet the cutter itself, shrunk about its middle as its box is
    let mut shrunk: Option<Mesh> = None;
    for t in &m.tri {
        let q = t.map(|i| m.pos[i as usize]);
        let (tlo, thi) = (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]));
        if thi.x < blo.x || thi.y < blo.y || thi.z < blo.z || tlo.x > bhi.x || tlo.y > bhi.y || tlo.z > bhi.z {
            continue;
        }
        if !triangle_meets_box(centre, half, q) {
            continue;
        }
        if c.is_box {
            return true;
        }
        let k = shrunk.get_or_insert_with(|| {
            let mid = (lo + hi) * 0.5;
            let scale = v3((bhi.x - blo.x) / ext.x, (bhi.y - blo.y) / ext.y, (bhi.z - blo.z) / ext.z);
            let shrink = |p: V3| mid + v3((p.x - mid.x) * scale.x, (p.y - mid.y) * scale.y, (p.z - mid.z) * scale.z);
            Mesh { pos: c.mesh.pos.iter().map(|&p| shrink(p)).collect(), tri: c.mesh.tri.clone() }
        });
        if triangle_meets_solid(q, k) {
            return true;
        }
    }
    if !closed {
        return false;
    }
    // no face in the cutter: it is wholly inside the solid or wholly outside
    let within = if c.is_box { Some(centre + v3(ext.x * 0.0137, ext.y * 0.0071, ext.z * 0.0193)) } else { point_within(&c.mesh) };
    within.is_some_and(|p| inside(m, p))
}

/// A point inside the closed mesh `m`, which its middle need not be (an L):
/// halfway from its largest face to the one behind it.
fn point_within(m: &Mesh) -> Option<V3> {
    let corners = |t: &[u32; 3]| t.map(|i| m.pos[i as usize]);
    let from = m.tri.iter().max_by(|a, b| m.tri_normal(a).len().total_cmp(&m.tri_normal(b).len()))?;
    let n = m.tri_normal(from).normalized()?;
    let [a, b, c] = corners(from);
    // not on a line of symmetry, where the edges of the other side are
    let p = a * 0.31 + b * 0.32 + c * 0.37;
    let (lo, hi) = m.bbox()?;
    let depth = (hi - lo).len() * 2.0;
    let behind = m.tri.iter().filter(|&t| t != from).filter_map(|t| {
        let [q, r, s] = corners(t);
        segment_hit(p, p - n * depth, q, r, s).filter(|&at| at > 1e-9)
    });
    behind.min_by(f64::total_cmp).map(|at| p - n * (depth * at * 0.5))
}

/// Whether triangle `t` meets the closed mesh `k`: an edge of one crosses
/// a face of the other, or `t` lies inside `k`. Faces in one plane do not count.
fn triangle_meets_solid(t: [V3; 3], k: &Mesh) -> bool {
    // nearly every face of a wall ends here: the solid is on one side of it
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    let (mut above, mut below) = (false, false);
    for &p in &k.pos {
        let d = n.dot(p - t[0]);
        above |= d >= 0.0;
        below |= d <= 0.0;
        if above && below {
            break;
        }
    }
    if !(above && below) {
        return false;
    }
    let (tlo, thi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
    for f in k.tri.iter().map(|f| f.map(|i| k.pos[i as usize])) {
        let (flo, fhi) = (f[0].min(f[1]).min(f[2]), f[0].max(f[1]).max(f[2]));
        if flo.x > thi.x || flo.y > thi.y || flo.z > thi.z || fhi.x < tlo.x || fhi.y < tlo.y || fhi.z < tlo.z {
            continue;
        }
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if segment_hits_triangle(a, b, f[0], f[1], f[2]) {
                return true;
            }
        }
        for (a, b) in [(f[0], f[1]), (f[1], f[2]), (f[2], f[0])] {
            if segment_hits_triangle(a, b, t[0], t[1], t[2]) {
                return true;
            }
        }
    }
    inside(k, (t[0] + t[1] + t[2]) * (1.0 / 3.0))
}

/// Whether `p` is inside the closed mesh `m`: the parity of the faces a
/// ray from it along +x crosses.
fn inside(m: &Mesh, p: V3) -> bool {
    let Some((_, mhi)) = m.bbox() else { return false };
    let far = v3(mhi.x + 1.0 + (mhi.x - p.x).abs(), p.y, p.z);
    let mut hits = 0usize;
    for t in &m.tri {
        let q = t.map(|i| m.pos[i as usize]);
        let (tlo, thi) = (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]));
        if thi.x < p.x || tlo.y > p.y || thi.y < p.y || tlo.z > p.z || thi.z < p.z {
            continue;
        }
        hits += segment_hits_triangle(p, far, q[0], q[1], q[2]) as usize;
    }
    hits % 2 == 1
}

/// Whether triangle `t` meets the box at `c` with half sizes `h` (the
/// separating axis test of Akenine-Möller).
fn triangle_meets_box(c: V3, h: V3, t: [V3; 3]) -> bool {
    let v = [t[0] - c, t[1] - c, t[2] - c];
    let e = [v[1] - v[0], v[2] - v[1], v[0] - v[2]];
    let hs = [h.x, h.y, h.z];
    let comp = |p: V3, i: usize| [p.x, p.y, p.z][i];
    // the box's axes
    for (i, &hi) in hs.iter().enumerate() {
        let (a, b, d) = (comp(v[0], i), comp(v[1], i), comp(v[2], i));
        if a.min(b).min(d) > hi || a.max(b).max(d) < -hi {
            return false;
        }
    }
    // the triangle's normal
    let n = e[0].cross(e[1]);
    let r = h.x * n.x.abs() + h.y * n.y.abs() + h.z * n.z.abs();
    if n.dot(v[0]).abs() > r {
        return false;
    }
    // the nine cross products of the box's axes and the edges
    let axes = [v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0)];
    for ed in &e {
        for ax in &axes {
            let a = ax.cross(*ed);
            if a.dot(a) < 1e-24 {
                continue;
            }
            let (p0, p1, p2) = (a.dot(v[0]), a.dot(v[1]), a.dot(v[2]));
            let r = h.x * a.x.abs() + h.y * a.y.abs() + h.z * a.z.abs();
            if p0.min(p1).min(p2) > r || p0.max(p1).max(p2) < -r {
                return false;
            }
        }
    }
    true
}

/// Whether the segment `s0`-`s1` crosses triangle `p q r`.
fn segment_hits_triangle(s0: V3, s1: V3, p: V3, q: V3, r: V3) -> bool {
    segment_hit(s0, s1, p, q, r).is_some()
}

/// Where the segment `s0`-`s1` crosses triangle `p q r`: 0 at `s0`, 1 at `s1`
/// (Möller–Trumbore).
fn segment_hit(s0: V3, s1: V3, p: V3, q: V3, r: V3) -> Option<f64> {
    let d = s1 - s0;
    let (e1, e2) = (q - p, r - p);
    let h = d.cross(e2);
    let det = e1.dot(h);
    if det.abs() < 1e-14 {
        return None; // parallel
    }
    let f = 1.0 / det;
    let s = s0 - p;
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let qv = s.cross(e1);
    let v = f * d.dot(qv);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * e2.dot(qv);
    (0.0..=1.0).contains(&t).then_some(t)
}

/// Subtract the (non-empty) `cutters` of a product from one of its parts:
/// exactly with [`boxcut`] when it applies, else with one boolean for all that
/// are apart from each other. One boolean each goes through all faces of a wall
/// with many windows again for every window.
fn subtract_cutters(w: &mut WorkPart, cutters: &[boxcut::Cutter], weld_eps: f64) {
    // welded once up front (in subtract_openings): welding boolean output
    // again would collapse slivers and reopen the mesh.
    // an open surface (e.g. a TIN terrain) has no inside: it is trimmed,
    // never closed with the cutter's faces
    let solid = w.weld(weld_eps);
    let mesh = &mut w.part.mesh;
    if solid {
        match boxcut::subtract(mesh, cutters, weld_eps) {
            boxcut::Cut::Unchanged => return,
            boxcut::Cut::Mesh(res) => {
                // exact and watertight: the repair in finalize_part keeps it
                *mesh = res;
                w.cut = true;
                return;
            }
            boxcut::Cut::Fallback => {}
        }
    }
    for group in apart(cutters, tol::crack(weld_eps)) {
        let mut all = Mesh::default();
        // each on its own: what one of them may move by depends on its size
        let planes = if solid { Planes::of(mesh, tol::snap(weld_eps)) } else { None };
        for c in group {
            match &planes {
                Some(planes) => {
                    let mut cutter = Mesh::clone(&c.mesh);
                    planes.snap(&mut cutter);
                    all.append(&cutter);
                }
                None => all.append(&c.mesh),
            }
        }
        let res = if solid { boolean(mesh, &all, BooleanOp::Difference) } else { trim(mesh, &all) };
        if res != *mesh {
            *mesh = res;
            w.cut = true;
        }
    }
}

/// `cutters` in groups in which no two come nearer than `gap` to each other, so
/// that each group is one body. In the order given, but for that.
fn apart(cutters: &[boxcut::Cutter], gap: f64) -> Vec<Vec<&boxcut::Cutter>> {
    let mut groups: Vec<Vec<&boxcut::Cutter>> = Vec::new();
    for c in cutters {
        let Some(b) = c.bbox else { continue };
        let free = |g: &&mut Vec<&boxcut::Cutter>| g.iter().all(|o| o.bbox.is_some_and(|o| !overlaps(o, b, gap)));
        match groups.iter_mut().find(free) {
            Some(g) => g.push(c),
            None => groups.push(vec![c]),
        }
    }
    groups
}

#[cfg(test)]
mod voided_tests {
    use super::*;

    #[test]
    fn an_opening_the_body_already_has_is_not_cut_again() {
        // a wall 4 x 0.2 x 3 with a 1 x 2 hole from x 1.5 to 2.5: built as three blocks around it
        let (t, eps) = (1e-6, 1e-6);
        let left = Mesh::cuboid(v3(0.0, 0.0, 0.0), v3(1.5, 0.2, 3.0));
        let right = Mesh::cuboid(v3(2.5, 0.0, 0.0), v3(4.0, 0.2, 3.0));
        let top = Mesh::cuboid(v3(1.5, 0.0, 2.0), v3(2.5, 0.2, 3.0));
        let solid = Mesh::cuboid(v3(0.0, 0.0, 0.0), v3(4.0, 0.2, 3.0));
        let hole = boxcut::Cutter::new(Mesh::cuboid(v3(1.5, -0.1, 0.0), v3(2.5, 0.3, 2.0)), t);
        for part in [&left, &right, &top] {
            assert!(!cut_needed(&hole, part, true, eps));
        }
        assert!(cut_needed(&hole, &solid, true, eps));
        // an opening elsewhere: nothing to cut
        let away = boxcut::Cutter::new(Mesh::cuboid(v3(10.0, -0.1, 0.0), v3(11.0, 0.3, 2.0)), t);
        assert!(!cut_needed(&away, &solid, true, eps));
        // a box wholly inside a solid, no face in it: cut
        let block = Mesh::cuboid(v3(0.0, 0.0, 0.0), v3(10.0, 10.0, 10.0));
        let pocket = boxcut::Cutter::new(Mesh::cuboid(v3(4.0, 4.0, 4.0), v3(5.0, 5.0, 5.0)), t);
        assert!(cut_needed(&pocket, &block, true, eps));
        // the same, but the surface is open: nothing to trim inside the box
        assert!(!cut_needed(&pocket, &block, false, eps));
        // a slab-like opening through a slender column, along its length: cut
        let column = Mesh::cuboid(v3(0.0, 0.0, 0.0), v3(0.2, 0.3, 3.0));
        let through = boxcut::Cutter::new(Mesh::cuboid(v3(-0.4, -0.35, 1.0), v3(0.6, 0.65, 1.5)), t);
        assert!(cut_needed(&through, &column, true, eps));
        // a cutter that is not a box (a wedge: half of the box): a face in the
        // empty half of its box is not cut, one in the wedge is
        let wedge = Mesh {
            pos: vec![v3(0.0, 0.0, 0.0), v3(2.0, 0.0, 0.0), v3(0.0, 2.0, 0.0), v3(0.0, 0.0, 1.0), v3(2.0, 0.0, 1.0), v3(0.0, 2.0, 1.0)],
            tri: vec![[0, 2, 1], [3, 4, 5], [0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4], [2, 0, 3], [2, 3, 5]],
        };
        let w = boxcut::Cutter::new(wedge, t);
        let corner = Mesh { pos: vec![v3(1.7, 1.7, -1.0), v3(1.9, 1.7, 2.0), v3(1.7, 1.9, 2.0)], tri: vec![[0, 1, 2]] };
        let inner = Mesh { pos: vec![v3(0.3, 0.3, -1.0), v3(0.5, 0.3, 2.0), v3(0.3, 0.5, 2.0)], tri: vec![[0, 1, 2]] };
        assert!(!cut_needed(&w, &corner, false, eps));
        assert!(cut_needed(&w, &inner, false, eps));
    }

    /// The early exits of `triangle_meets_solid` must not change its answer.
    #[test]
    fn triangle_meets_solid_is_exact() {
        let k = Mesh::cuboid(v3(-1.0, -1.0, -1.0), v3(1.0, 1.0, 1.0)).transformed(&Transform::rotate(V3::ZERO, v3(1.0, 2.0, 3.0).normalized().unwrap(), 0.7));
        let every_pair = |t: [V3; 3]| {
            let edges = |q: [V3; 3]| [(q[0], q[1]), (q[1], q[2]), (q[2], q[0])];
            k.tri.iter().map(|f| f.map(|i| k.pos[i as usize])).any(|f| {
                edges(t).iter().any(|&(a, b)| segment_hits_triangle(a, b, f[0], f[1], f[2])) || edges(f).iter().any(|&(a, b)| segment_hits_triangle(a, b, t[0], t[1], t[2]))
            }) || inside(&k, (t[0] + t[1] + t[2]) * (1.0 / 3.0))
        };
        let mut seed = 1u64;
        let mut coord = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64 * 5.0 - 2.5
        };
        let mut hits = 0;
        for i in 0..4000 {
            let a = v3(coord(), coord(), coord());
            // large and small triangles
            let size = if i % 2 == 0 { 1.0 } else { 0.2 };
            let mut corner = || a + v3(coord(), coord(), coord()) * size;
            let t = [a, corner(), corner()];
            let want = every_pair(t);
            assert_eq!(triangle_meets_solid(t, &k), want, "{t:?}");
            hits += want as usize;
        }
        assert!((500..3500).contains(&hits), "{hits}");
    }

    #[test]
    fn triangle_box_overlap() {
        let (c, h) = (v3(0.0, 0.0, 0.0), v3(1.0, 1.0, 1.0));
        // crossing the box
        assert!(triangle_meets_box(c, h, [v3(-5.0, 0.0, -5.0), v3(5.0, 0.0, -5.0), v3(0.0, 0.0, 5.0)]));
        // its bounding box overlaps, the triangle passes by a corner
        assert!(!triangle_meets_box(c, h, [v3(1.5, -3.0, 0.0), v3(3.0, -1.5, 0.0), v3(3.0, -3.0, 0.0)]));
        assert!(!triangle_meets_box(c, h, [v3(0.0, 2.5, 0.0), v3(2.5, 0.0, 0.0), v3(2.5, 2.5, 0.0)]));
        // in a plane beside the box
        assert!(!triangle_meets_box(c, h, [v3(-5.0, -5.0, 1.5), v3(5.0, -5.0, 1.5), v3(0.0, 5.0, 1.5)]));
    }

    #[test]
    fn segment_triangle_crossing() {
        let (p, q, r) = (v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0));
        assert!(segment_hits_triangle(v3(0.2, 0.2, -1.0), v3(0.2, 0.2, 1.0), p, q, r));
        assert!(!segment_hits_triangle(v3(0.8, 0.8, -1.0), v3(0.8, 0.8, 1.0), p, q, r));
        assert!(!segment_hits_triangle(v3(0.2, 0.2, 0.5), v3(0.2, 0.2, 1.0), p, q, r));
    }

    #[test]
    fn a_thin_layer_at_the_edge_of_an_opening_is_cut() {
        // an opening 0.6 deep and the last 5 mm of the wall as a part of its own
        let layer = Mesh::cuboid(v3(0.0, 0.595, 0.0), v3(4.0, 0.6, 3.0));
        let hole = Mesh::cuboid(v3(1.0, 0.0, 1.0), v3(2.0, 0.6, 2.0));
        assert!(cut_needed(&boxcut::Cutter::new(hole, 1e-5), &layer, true, 1e-5));
    }

    /// A stud whose opening takes a strip off its side, thinner than 1 % of
    /// the opening is wide: it was left as it was.
    #[test]
    fn a_wide_opening_takes_a_thin_strip() {
        let eps = 0.01;
        let stud = Mesh::cuboid(v3(0., -60., 0.), v3(111., 60., 2220.));
        let strip = |x: f64| boxcut::Cutter::new(Mesh::cuboid(v3(-3005., -1829.5, -15.), v3(x, 1218.5, 2200.)), eps);
        assert!(cut_needed(&strip(15.), &stud, true, eps));
        assert!(!cut_needed(&strip(0.5), &stud, true, eps));
        let mut w = WorkPart::new(Part { mesh: stud, ..Part::default() }, Some(true));
        subtract_cutters(&mut w, &[strip(15.)], eps);
        assert!((w.part.mesh.volume() - (111. * 120. * 2220. - 15. * 120. * 2200.)).abs() < 1.0);
    }

    /// An opening as thick as its L-shaped slab, whose box has its middle in
    /// the notch of the slab.
    #[test]
    fn an_opening_whose_middle_is_beside_the_slab() {
        // an L of two boxes' outlines, 0.5 thick
        let l = |x: f64, y: f64, w: f64, a: f64| {
            let p = [[x, y], [x + a, y], [x + a, y + w], [x + w, y + w], [x + w, y + a], [x, y + a]];
            let mut m = Mesh::default();
            m.pos.extend([0.0, 0.5].iter().flat_map(|&z| p.iter().map(move |q| v3(q[0], q[1], z))));
            m.tri.extend((0..6u32).flat_map(|i| [[i, (i + 1) % 6, (i + 1) % 6 + 6], [i, (i + 1) % 6 + 6, i + 6]]));
            for [a, b, c] in [[0u32, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5]] {
                m.tri.extend([[a, c, b], [a + 6, b + 6, c + 6]]);
            }
            m
        };
        let (slab, hole) = (l(0., 0., 4., 20.), l(1., 1., 2., 18.));
        assert!((slab.volume() - 0.5 * (4. * 20. + 4. * 16.)).abs() < 1e-9);
        let c = boxcut::Cutter::new(hole, 1e-5);
        assert!(!c.is_box && cut_needed(&c, &slab, true, 1e-5));
        // the point tried is in the opening: in the slab, not in what is left of it
        let p = point_within(&c.mesh).unwrap();
        let cut = boolean(&slab, &c.mesh, BooleanOp::Difference);
        assert!((cut.volume() - (slab.volume() - c.mesh.volume())).abs() < 1e-9);
        assert!(inside(&c.mesh, p) && inside(&slab, p) && !inside(&cut, p));
        // an opening beside the slab is not cut
        let beside = boxcut::Cutter::new(l(30., 0., 2., 18.), 1e-5);
        assert!(!cut_needed(&beside, &slab, true, 1e-5));
    }
}
