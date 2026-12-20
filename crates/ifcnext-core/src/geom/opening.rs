//! Openings: reads which products they void and cuts them out of the parts.

use super::{boolean, boxcut, trim, ArgsExt, Kernel, BooleanOp, Part};
use crate::math::{v3, Transform, V3};
use crate::mesh::Mesh;
use crate::Result;
use rayon::prelude::*;

/// A part while its product is being built.
pub(super) struct WorkPart {
    pub(super) part: Part,
    /// Touched by an opening: boolean output needs [`repair`], not welding.
    pub(super) cut: bool,
    /// Whether the welded mesh was closed, decided by the first opening that
    /// reaches it (an open surface is trimmed instead of subtracted from).
    pub(super) closed: Option<bool>,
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
    }

    /// Subtract the openings voiding product `id` (placed at `placement`) from its parts.
    pub(super) fn subtract_openings(&self, id: u64, placement: &Transform, parts: &mut [WorkPart], weld_eps: f64, warnings: &mut Vec<String>) {
        let Some(ops) = self.openings.get(&id) else { return };
        let inv = placement.inverse().unwrap_or(Transform::IDENTITY);
        // all cutters first, so that each part can take the exact box path
        let mut cutters = vec![];
        for &op in ops {
            if let Err(er) = self.opening_cutters(op, &inv, weld_eps, &mut cutters, warnings) {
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
            w.part.mesh.weld(weld_eps);
            let closed = w.part.mesh.is_closed();
            w.closed = Some(closed);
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
    /// object coordinates (`inv` maps world coordinates to them).
    fn opening_cutters(&self, op: u64, inv: &Transform, weld_eps: f64, cutters: &mut Vec<boxcut::Cutter>, warnings: &mut Vec<String>) -> Result<()> {
        let oa = self.type_and_args(op)?.1;
        if let Some(issue) = self.placement_issue(oa.opt_reference(5)) {
            warnings.push(format!("opening #{op}: {issue}"));
        }
        let rel = inv.mul(&oa.opt_reference(5).map(|p| self.object_transform(p)).unwrap_or(Transform::IDENTITY));
        for p in self.body_parts(&oa, warnings)? {
            // `resolved`: an opening placed as a mapped item has its triangles in the instance
            let mut cutter = p.resolved().into_owned().transformed(&rel);
            cutter.weld(weld_eps);
            if !cutter.is_closed() {
                warnings.push(format!("opening #{op} is not a closed solid; skipped"));
                continue;
            }
            cutter.orient_outward();
            cutters.push(boxcut::Cutter::new(cutter, weld_eps));
        }
        Ok(())
    }
}

/// Whether cutter `c` changes part `m`: some triangle of the part enters
/// the cutter's box (shrunk by 1 % and `eps`, so that faces lying on its
/// sides, as those of a hole already cut, do not count), or, with no
/// triangle in it, the box lies wholly inside the part (a closed solid).
/// An open surface with no triangle in the box has nothing to trim there.
fn cut_needed(c: &boxcut::Cutter, m: &Mesh, closed: bool, eps: f64) -> bool {
    let (Some((lo, hi)), Some((part_lo, part_hi))) = (c.bbox, m.bbox()) else { return false };
    let (ext, part) = (hi - lo, part_hi - part_lo);
    // less for a thin part: 1 % of a deep opening would hide a thin layer at its edge
    let border = |cutter: f64, part: f64| (cutter * 0.01).min(part * 0.25) + eps;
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
    // no face in the box: it is wholly inside the solid or wholly outside
    closed && inside(m, centre + v3(ext.x * 0.0137, ext.y * 0.0071, ext.z * 0.0193))
}

/// Whether triangle `t` meets the closed mesh `k`: an edge of one crosses
/// a face of the other, or `t` lies inside `k`. Faces in one plane do not count.
fn triangle_meets_solid(t: [V3; 3], k: &Mesh) -> bool {
    let faces = || k.tri.iter().map(|f| f.map(|i| k.pos[i as usize]));
    for f in faces() {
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

/// Whether the segment `s0`-`s1` crosses triangle `p q r` (Möller–Trumbore).
fn segment_hits_triangle(s0: V3, s1: V3, p: V3, q: V3, r: V3) -> bool {
    let d = s1 - s0;
    let (e1, e2) = (q - p, r - p);
    let h = d.cross(e2);
    let det = e1.dot(h);
    if det.abs() < 1e-14 {
        return false; // parallel
    }
    let f = 1.0 / det;
    let s = s0 - p;
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let qv = s.cross(e1);
    let v = f * d.dot(qv);
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    let t = f * e2.dot(qv);
    (0.0..=1.0).contains(&t)
}

/// Subtract the (non-empty) `cutters` of a product from one of its parts:
/// exactly with [`boxcut`] when it applies, else one BSP boolean each.
fn subtract_cutters(w: &mut WorkPart, cutters: &[boxcut::Cutter], weld_eps: f64) {
    let mesh = &mut w.part.mesh;
    // welded once up front (in subtract_openings): welding boolean output
    // again would collapse slivers and reopen the mesh
    if w.closed.is_none() {
        mesh.weld(weld_eps);
    }
    // an open surface (e.g. a TIN terrain) has no inside: it is trimmed,
    // never closed with the cutter's faces
    let solid = *w.closed.get_or_insert_with(|| mesh.is_closed());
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
    for c in cutters {
        let res = if solid { boolean(mesh, &c.mesh, BooleanOp::Difference) } else { trim(mesh, &c.mesh) };
        if res != *mesh {
            *mesh = res;
            w.cut = true;
        }
    }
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
}
