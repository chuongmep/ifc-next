//! Mesh booleans with BSP trees (arena-based and iterative: no recursion
//! depth limits). Polygons of the first operand that lie outside the second
//! operand's bounding box bypass clipping entirely, which makes the common
//! "wall minus small opening" case cheap.

use super::{cut, tol};
use crate::math::V3;
use crate::mesh::Mesh;

/// Mesh boolean operation, see [`boolean`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BooleanOp {
    /// Everything inside either operand.
    Union,
    /// The first operand minus the second.
    Difference,
    /// Only what is inside both operands.
    Intersection,
}

/// A convex polygon on the plane `n·x = w`.
#[derive(Clone)]
pub(super) struct Poly {
    pub v: Vec<V3>,
    pub n: V3,
    pub w: f64,
}

const NONE: u32 = u32::MAX;

struct Node {
    n: V3,
    w: f64,
    front: u32,
    back: u32,
    /// Faces in this plane look both ways: the inside is behind some of them
    /// and in front of the others.
    two_way: bool,
}

struct Bsp {
    nodes: Vec<Node>,
}

const COPLANAR: u8 = 0;
const FRONT: u8 = 1;
const BACK: u8 = 2;
const SPANNING: u8 = 3;

/// Polygons sorted against one plane by [`Split::add`].
#[derive(Default)]
pub(super) struct Split {
    pub front: Vec<Poly>,
    pub back: Vec<Poly>,
    /// Coplanar, facing the same way as the plane.
    same: Vec<Poly>,
    /// Coplanar, facing the opposite way.
    opposite: Vec<Poly>,
}

impl Split {
    /// Sort `polys` against the plane `n·x = w`.
    fn new(polys: impl IntoIterator<Item = Poly>, n: V3, w: f64, eps: f64) -> Split {
        let mut s = Split::default();
        for p in polys {
            s.add(p, n, w, eps);
        }
        s
    }

    /// Sort `p` against the plane `n·x = w`, cutting it in two if it spans the plane.
    pub fn add(&mut self, p: Poly, n: V3, w: f64, eps: f64) {
        let Split { front: f, back: b, same: cs, opposite: co } = self;
        let mut kind = 0u8;
        let mut types = [0u8; 16];
        let mut tv: Vec<u8> = Vec::new();
        let big = p.v.len() > 16;
        for (i, v) in p.v.iter().enumerate() {
            let t = n.dot(*v) - w;
            let k = if t < -eps { BACK } else if t > eps { FRONT } else { COPLANAR };
            kind |= k;
            if big {
                tv.push(k);
            } else {
                types[i] = k;
            }
        }
        let ty = |i: usize| if big { tv[i] } else { types[i] };
        match kind {
            COPLANAR => {
                if n.dot(p.n) > 0.0 {
                    cs.push(p)
                } else {
                    co.push(p)
                }
            }
            FRONT => f.push(p),
            BACK => b.push(p),
            _ => {
                let (mut fv, mut bv) = (Vec::with_capacity(p.v.len() + 1), Vec::with_capacity(p.v.len() + 1));
                let m = p.v.len();
                for i in 0..m {
                    let j = (i + 1) % m;
                    let (ti, tj) = (ty(i), ty(j));
                    let (vi, vj) = (p.v[i], p.v[j]);
                    if ti != BACK {
                        fv.push(vi);
                    }
                    if ti != FRONT {
                        bv.push(vi);
                    }
                    if (ti | tj) == SPANNING {
                        let t = (w - n.dot(vi)) / n.dot(vj - vi);
                        let x = vi.lerp(vj, t);
                        fv.push(x);
                        bv.push(x);
                    }
                }
                if fv.len() >= 3 {
                    f.push(Poly { v: fv, n: p.n, w: p.w });
                }
                if bv.len() >= 3 {
                    b.push(Poly { v: bv, n: p.n, w: p.w });
                }
            }
        }
    }
}

/// What [`Bsp::clip`] keeps: the parts on one side of the solid's surface, and
/// of those that lie in it the ones that face the way of the solid's face, or
/// the opposite way.
#[derive(Clone, Copy)]
struct ClipMode {
    keep_inside: bool,
    keep_same: bool,
    keep_opposite: bool,
}

impl ClipMode {
    /// A in A − B; trimming.
    fn outside_keep_opposite() -> ClipMode {
        ClipMode { keep_inside: false, keep_same: false, keep_opposite: true }
    }
    /// A in A ∪ B.
    fn outside_keep_same() -> ClipMode {
        ClipMode { keep_inside: false, keep_same: true, keep_opposite: false }
    }
    /// B in A ∪ B.
    fn outside_strict() -> ClipMode {
        ClipMode { keep_inside: false, keep_same: false, keep_opposite: false }
    }
    /// A in A ∩ B.
    fn inside_keep_same() -> ClipMode {
        ClipMode { keep_inside: true, keep_same: true, keep_opposite: false }
    }
    /// B in A − B and A ∩ B.
    fn inside_strict() -> ClipMode {
        ClipMode { keep_inside: true, keep_same: false, keep_opposite: false }
    }
}

impl Bsp {
    fn build(polys: Vec<Poly>, eps: f64) -> Bsp {
        let mut t = Bsp { nodes: Vec::new() };
        if polys.is_empty() {
            return t;
        }
        let mut stack: Vec<(u32, Vec<Poly>)> = vec![(t.push(&polys[0]), polys)];
        while let Some((id, list)) = stack.pop() {
            let (n, w) = (t.nodes[id as usize].n, t.nodes[id as usize].w);
            // the first polygon gave the plane: it is done, even where rounding
            // puts it beside its own plane (far from the origin)
            let Split { front: f, back: b, opposite, .. } = Split::new(list.into_iter().skip(1), n, w, eps);
            t.nodes[id as usize].two_way = !opposite.is_empty();
            if !f.is_empty() {
                let c = t.push(&f[0]);
                t.nodes[id as usize].front = c;
                stack.push((c, f));
            }
            if !b.is_empty() {
                let c = t.push(&b[0]);
                t.nodes[id as usize].back = c;
                stack.push((c, b));
            }
        }
        t
    }
    fn push(&mut self, p: &Poly) -> u32 {
        self.nodes.push(Node { n: p.n, w: p.w, front: NONE, back: NONE, two_way: false });
        self.nodes.len() as u32 - 1
    }
    /// Keep the parts of `polys` that are inside (or outside) this solid,
    /// as `mode` says.
    fn clip(&self, polys: Vec<Poly>, mode: ClipMode, eps: f64, out: &mut Vec<Poly>) {
        let keep_inside = mode.keep_inside;
        if self.nodes.is_empty() {
            if !keep_inside {
                out.extend(polys);
            }
            return;
        }
        let mut stack = vec![(0u32, polys)];
        while let Some((id, list)) = stack.pop() {
            let node = &self.nodes[id as usize];
            let Split { front: mut f, back: mut b, same: mut cs, opposite: mut co } = Split::new(list, node.n, node.w, eps);
            if node.two_way {
                self.clip_in_plane(node, cs, mode.keep_same, mode.keep_opposite, keep_inside, eps, out);
                self.clip_in_plane(node, co, mode.keep_opposite, mode.keep_same, keep_inside, eps, out);
            } else {
                // The solid's faces here all have their inside at the back: what
                // lies on one goes to the side that is kept, or to the other.
                // Beside them both sides are the same.
                if mode.keep_same == keep_inside { b.append(&mut cs) } else { f.append(&mut cs) }
                if mode.keep_opposite == keep_inside { b.append(&mut co) } else { f.append(&mut co) }
            }
            if !f.is_empty() {
                if node.front != NONE {
                    stack.push((node.front, f));
                } else if !keep_inside {
                    out.extend(f);
                }
            }
            if !b.is_empty() {
                if node.back != NONE {
                    stack.push((node.back, b));
                } else if keep_inside {
                    out.extend(b);
                }
            }
        }
    }

    /// [`Bsp::clip`] of polygons in the plane of a `two_way` node, where the
    /// inside of the solid is behind some faces and in front of others: look
    /// at both sides. `forward` and `backward`: whether to keep what lies on a
    /// face of the node's direction, and on one of the opposite direction.
    #[allow(clippy::too_many_arguments)]
    fn clip_in_plane(&self, node: &Node, polys: Vec<Poly>, forward: bool, backward: bool, keep_inside: bool, eps: f64, out: &mut Vec<Poly>) {
        if polys.is_empty() {
            return;
        }
        let (front_in, front_out) = self.divide(node.front, false, polys, node.n, eps);
        let (both_in, backward_face) = self.divide(node.back, true, front_in, node.n * -1.0, eps);
        let (forward_face, both_out) = self.divide(node.back, true, front_out, node.n * -1.0, eps);
        for (keep, part) in [(keep_inside, both_in), (!keep_inside, both_out), (forward, forward_face), (backward, backward_face)] {
            if keep {
                out.extend(part);
            }
        }
    }

    /// The parts of `polys` that are inside and outside the solid, just beside
    /// them in the direction `dir`, below the node `at`. `inside`: what holds
    /// if there is no such node.
    fn divide(&self, at: u32, inside: bool, polys: Vec<Poly>, dir: V3, eps: f64) -> (Vec<Poly>, Vec<Poly>) {
        let (mut within, mut without) = (Vec::new(), Vec::new());
        let mut stack = vec![(at, inside, polys)];
        while let Some((at, inside, list)) = stack.pop() {
            if list.is_empty() {
                continue;
            }
            if at == NONE {
                if inside { within.extend(list) } else { without.extend(list) }
                continue;
            }
            let node = &self.nodes[at as usize];
            let Split { front: mut f, back: mut b, same, opposite } = Split::new(list, node.n, node.w, eps);
            let side = if node.n.dot(dir) > 0.0 { &mut f } else { &mut b };
            side.extend(same);
            side.extend(opposite);
            stack.push((node.front, false, f));
            stack.push((node.back, true, b));
        }
        (within, without)
    }
}

fn polys(m: &Mesh) -> Vec<Poly> {
    m.tri
        .iter()
        .filter_map(|t| {
            let v = vec![m.pos[t[0] as usize], m.pos[t[1] as usize], m.pos[t[2] as usize]];
            let n = (v[1] - v[0]).cross(v[2] - v[0]).normalized()?;
            Some(Poly { w: n.dot(v[0]), n, v })
        })
        .collect()
}

pub(super) fn to_mesh(ps: Vec<Poly>, flip: bool, out: &mut Mesh) {
    for p in ps {
        let b = out.pos.len() as u32;
        out.pos.extend_from_slice(&p.v);
        let tris: Vec<[u32; 3]> = if p.v.len() == 3 {
            vec![[0, 1, 2]]
        } else {
            // fragments often carry collinear split points: a plain fan would
            // create zero-area triangles that welding later removes (cracks)
            let u = p.n.any_perp();
            let w = p.n.cross(u);
            let pts: Vec<[f64; 2]> = p.v.iter().map(|q| [q.dot(u), q.dot(w)]).collect();
            crate::tess::triangulate(&pts, &[])
        };
        for t in tris {
            out.tri.push(if flip { [b + t[0], b + t[2], b + t[1]] } else { [b + t[0], b + t[1], b + t[2]] });
        }
    }
}

pub(super) fn overlaps(a: (V3, V3), b: (V3, V3), eps: f64) -> bool {
    a.0.x <= b.1.x + eps && b.0.x <= a.1.x + eps && a.0.y <= b.1.y + eps && b.0.y <= a.1.y + eps && a.0.z <= b.1.z + eps && b.0.z <= a.1.z + eps
}

/// Result of a boolean whose operands do not overlap (or one is empty).
fn disjoint(a: &Mesh, b: &Mesh, op: BooleanOp) -> Mesh {
    match op {
        BooleanOp::Union => {
            let mut m = a.clone();
            m.append(b);
            m
        }
        BooleanOp::Difference => a.clone(),
        BooleanOp::Intersection => Mesh::default(),
    }
}

/// Operands of this many triangles together are cut only where they meet
/// ([`cut::boolean`]). A BSP divides all the faces of a round solid by the
/// planes of each other, far from where the operands touch; for a few flat
/// faces it is the quicker way.
const CUT_FROM: usize = 200;

/// Boolean of two closed, outward-oriented meshes.
pub fn boolean(a: &Mesh, b: &Mesh, op: BooleanOp) -> Mesh {
    let (Some(ba), Some(bb)) = (a.bbox(), b.bbox()) else { return disjoint(a, b, op) };
    let diag = (ba.1 - ba.0).len().max((bb.1 - bb.0).len());
    let eps = tol::bsp_eps(diag);
    if !overlaps(ba, bb, eps) {
        return disjoint(a, b, op);
    }
    let by_cut = || {
        let mut res = cut::boolean(a, b, op, eps);
        res.weld(tol::bsp_weld_eps(eps));
        res
    };
    if a.tri.len() + b.tri.len() >= CUT_FROM {
        return by_cut();
    }
    let res = by_bsp(a, b, bb, op, eps);
    // An operand whose faces cross each other has no inside that a tree could
    // tell: parts of the result can be missing, or reach far beyond both.
    let gap = open_gap(&res);
    if gap > GAP_MAX {
        let other = by_cut();
        // operands that are open leave a gap either way
        if open_gap(&other) < 0.5 * gap {
            return other;
        }
    }
    res
}

/// Largest [`open_gap`] of a result that misses no face: what rounding and
/// welding leave is far below it.
const GAP_MAX: f64 = 1e-5;

/// How far the faces of `m` are from enclosing a volume, as a share of its
/// size: 0 for a closed surface, also for one with T-junctions, whose edges do
/// not pair up. The area vectors of a closed surface add up to nothing, and
/// weighted with the places of the faces to its volume along each axis and to
/// nothing across the axes.
fn open_gap(m: &Mesh) -> f64 {
    let Some((lo, hi)) = m.bbox() else { return 0.0 };
    let (mid, size) = ((lo + hi) * 0.5, (hi - lo).len());
    let (mut sum, mut area) = (V3::ZERO, 0.0);
    let mut by_axis = [V3::ZERO; 3];
    for t in &m.tri {
        let [p, q, r] = t.map(|i| m.pos[i as usize] - mid);
        let n = (q - p).cross(r - p) * 0.5;
        let c = (p + q + r) * (1.0 / 3.0);
        sum += n;
        area += n.len();
        for (row, at) in by_axis.iter_mut().zip([c.x, c.y, c.z]) {
            *row += n * at;
        }
    }
    if area * size <= 0.0 {
        return 0.0;
    }
    let [x, y, z] = by_axis;
    let across = [x.y, x.z, y.x, y.z, z.x, z.y, x.x - y.y, y.y - z.z];
    across.iter().fold(sum.len() * size, |g, v| g.max(v.abs())) / (area * size)
}

/// Boolean by dividing the faces of each operand with a tree of the planes of
/// the other one. `bb`: the box of `b`.
fn by_bsp(a: &Mesh, b: &Mesh, bb: (V3, V3), op: BooleanOp, eps: f64) -> Mesh {
    // Polygons of A away from B's box are unaffected by B.
    let (mut near, mut far) = (Vec::new(), Vec::new());
    for p in polys(a) {
        let (lo, hi) = p.v.iter().fold((p.v[0], p.v[0]), |(l, h), v| (l.min(*v), h.max(*v)));
        if overlaps((lo, hi), bb, eps) { near.push(p) } else { far.push(p) }
    }
    let pa = {
        let mut all = near.clone();
        all.extend(far.iter().cloned());
        all
    };
    let pb = polys(b);
    let ta = Bsp::build(pa, eps);
    let tb = Bsp::build(pb.clone(), eps);
    let (mode_a, mode_b, keep_far, flip_b) = match op {
        BooleanOp::Difference => (ClipMode::outside_keep_opposite(), ClipMode::inside_strict(), true, true),
        BooleanOp::Union => (ClipMode::outside_keep_same(), ClipMode::outside_strict(), true, false),
        BooleanOp::Intersection => (ClipMode::inside_keep_same(), ClipMode::inside_strict(), false, false),
    };
    let mut out_a = Vec::new();
    let mut out_b = Vec::new();
    tb.clip(near, mode_a, eps, &mut out_a);
    ta.clip(pb, mode_b, eps, &mut out_b);
    if keep_far {
        out_a.extend(far);
    }
    let mut res = Mesh::default();
    to_mesh(out_a, false, &mut res);
    to_mesh(out_b, flip_b, &mut res);
    // Only merge rounding-level duplicates: a coarser weld would collapse
    // sliver fragments. T-junctions are left for [`repair`], which should run
    // once after a chain of booleans (repairing in between multiplies slivers
    // that make the next BSP explode).
    res.weld(tol::bsp_weld_eps(eps));
    res
}

/// Move the faces and corners of `b` that lie less than `eps` beside a face of
/// `a` into its plane, see [`Planes::snap`].
pub(super) fn snap_to_faces(b: &mut Mesh, a: &Mesh, eps: f64) {
    if let Some(planes) = Planes::of(a, eps) {
        planes.snap(b);
    }
}

/// The planes a body's faces lie in, for cutters to be moved into.
pub(super) struct Planes {
    all: Vec<Plane>,
    eps: f64,
}

struct Plane {
    n: V3,
    w: f64,
    /// The box around the faces in it.
    lo: V3,
    hi: V3,
}

impl Planes {
    /// The planes of `a`, for corners less than `eps` beside them. `None` for a
    /// round body, which is left alone: it has many, and none of them large.
    pub(super) fn of(a: &Mesh, eps: f64) -> Option<Planes> {
        const PLANES_MAX: usize = 256;
        let mut all: Vec<Plane> = Vec::new();
        for p in polys(a) {
            let (lo, hi) = p.v.iter().fold((p.v[0], p.v[0]), |(l, h), v| (l.min(*v), h.max(*v)));
            let known = |q: &Plane| q.n.dot(p.n).abs() > 1.0 - 1e-12 && p.v.iter().all(|v| (q.n.dot(*v) - q.w).abs() < 1e-3 * eps);
            if let Some(q) = all.iter_mut().find(|q| known(q)) {
                (q.lo, q.hi) = (q.lo.min(lo), q.hi.max(hi));
            } else if all.len() == PLANES_MAX {
                return None;
            } else {
                all.push(Plane { n: p.n, w: p.w, lo, hi });
            }
        }
        Some(Planes { all, eps })
    }

    /// Move the faces and corners of `b` beside a plane into it. A boolean of
    /// the two would otherwise leave a sheet as thin as their distance, or cut
    /// a sliver off a face `b` only touches.
    pub(super) fn snap(&self, b: &mut Mesh) {
        let (planes, eps) = (&self.all, self.eps);
        let mut from = b.pos.clone();
        let off = |q: &Plane, p: V3| (q.n.dot(p) - q.w).abs();
        // which planes each corner moves to: those of the faces it touches ...
        let mut moves: Vec<Vec<usize>> = from.iter().map(|&p| (0..planes.len()).filter(|&k| off(&planes[k], p) < eps && overlaps((p, p), (planes[k].lo, planes[k].hi), eps)).collect()).collect();
        // ... and the nearest that holds all of a face of `b`
        for t in &b.tri {
            let far = |q: &Plane| t.iter().map(|&i| off(q, from[i as usize])).fold(0.0, f64::max);
            let Some((k, d)) = planes.iter().map(far).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)) else { return };
            if d < eps {
                for &i in t {
                    if !moves[i as usize].contains(&k) {
                        moves[i as usize].push(k);
                    }
                }
            }
        }
        for (p, ks) in b.pos.iter_mut().zip(moves) {
            // at most the three planes of a corner
            for q in ks.into_iter().take(3).map(|k| &planes[k]) {
                *p = *p - q.n * (q.n.dot(*p) - q.w);
            }
        }
        // a body hardly thicker than `eps` would be pressed flat
        let snapped = b.volume();
        std::mem::swap(&mut b.pos, &mut from);
        if (snapped - b.volume()).abs() <= 0.01 * b.volume().abs() {
            b.pos = from;
            // A face narrower than `eps` is a line now. Its triangles have to go:
            // rounding gives them any direction, and a boolean divides by their planes.
            b.weld(1e-3 * eps);
        }
    }
}

/// Remove the part of `a` inside the closed mesh `b`, adding none of `b`'s
/// faces: subtraction from an open surface (terrain, a single sheet), whose
/// inside cannot be classified.
pub fn trim(a: &Mesh, b: &Mesh) -> Mesh {
    let (Some(ba), Some(bb)) = (a.bbox(), b.bbox()) else { return a.clone() };
    let diag = (ba.1 - ba.0).len().max((bb.1 - bb.0).len());
    let eps = tol::bsp_eps(diag);
    if !overlaps(ba, bb, eps) {
        return a.clone();
    }
    let tb = Bsp::build(polys(b), eps);
    let mut out = Vec::new();
    tb.clip(polys(a), ClipMode::outside_keep_opposite(), eps, &mut out);
    let mut res = Mesh::default();
    to_mesh(out, false, &mut res);
    res.weld(tol::bsp_weld_eps(eps));
    res
}

/// Make a boolean result watertight: merge rounding-level duplicates, split
/// edges at T-junctions and drop the needles that hang on nothing and the
/// flaps without a thickness.
pub fn repair(m: &mut Mesh) {
    let Some((lo, hi)) = m.bbox() else { return };
    let diag = (hi - lo).len();
    let tiny = tol::repair_eps(diag);
    m.weld(tiny);
    m.fix_t_junctions(tiny);
    m.drop_loose_needles(tol::needle(diag));
    m.drop_flaps();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::v3;

    fn cube(a: f64, b: f64) -> Mesh {
        Mesh::cuboid(v3(a, a, a), v3(b, b, b))
    }

    #[test]
    fn difference_through_hole() {
        let wall = Mesh::cuboid(V3::ZERO, v3(4., 0.2, 3.));
        let hole = Mesh::cuboid(v3(1., -1., 1.), v3(2., 1., 2.));
        let r = boolean(&wall, &hole, BooleanOp::Difference);
        assert!((r.volume() - (2.4 - 0.2)).abs() < 1e-9, "{}", r.volume());
    }

    #[test]
    fn difference_flush_faces() {
        // opening exactly as thick as the wall (coplanar faces)
        let wall = Mesh::cuboid(V3::ZERO, v3(4., 0.2, 3.));
        let hole = Mesh::cuboid(v3(1., 0., 0.), v3(2., 0.2, 2.));
        let r = boolean(&wall, &hole, BooleanOp::Difference);
        assert!((r.volume() - (2.4 - 0.4)).abs() < 1e-9, "{}", r.volume());
    }

    /// A cutter with a face narrower than the distance it is moved by, beside
    /// an edge of the body: the face becomes a line, and what was left of its
    /// triangles divided the body in odd directions.
    #[test]
    fn snapping_a_narrow_face_leaves_no_triangles_of_it() {
        let outline = [[199.989, 49.995], [200., 50.], [194., 60.], [28., 60.], [128., 6.]];
        for step in 1..100 {
            // turned, or the triangles of the line have no direction at all
            let (sin, cos) = (step as f64 * 0.01).sin_cos();
            let turn = |p: V3| v3(p.x, cos * p.y - sin * p.z, sin * p.y + cos * p.z);
            let mut body = Mesh::cuboid(V3::ZERO, v3(100., 200., 50.));
            body.pos.iter_mut().for_each(|p| *p = turn(*p));
            let mut cutter = Mesh::default();
            cutter.pos.extend([-1e-4, 100.0001].iter().flat_map(|&x| outline.iter().map(move |p| turn(v3(x, p[0], p[1])))));
            cutter.tri.extend((0..5).flat_map(|i| [[i, (i + 1) % 5, (i + 1) % 5 + 5], [i, (i + 1) % 5 + 5, i + 5]]));
            cutter.tri.extend((1..4).flat_map(|i| [[0, i + 1, i], [5, 5 + i, 6 + i]]));
            let want = boolean(&body, &cutter, BooleanOp::Difference).volume();
            snap_to_faces(&mut cutter, &body, 0.05);
            assert!(cutter.is_closed() && cutter.volume() > 0.);
            let got = boolean(&body, &cutter, BooleanOp::Difference).volume();
            assert!((got - want).abs() < 1e-3 * want, "turned by {}: {got} for {want}", step as f64 * 0.01);
        }
    }

    #[test]
    fn union_and_intersection() {
        let a = cube(0., 2.);
        let b = cube(1., 3.);
        assert!((boolean(&a, &b, BooleanOp::Union).volume() - 15.0).abs() < 1e-9);
        assert!((boolean(&a, &b, BooleanOp::Intersection).volume() - 1.0).abs() < 1e-9);
        assert!((boolean(&a, &b, BooleanOp::Difference).volume() - 7.0).abs() < 1e-9);
        // touching faces union
        let c = Mesh::cuboid(v3(2., 0., 0.), v3(4., 2., 2.));
        assert!((boolean(&a, &c, BooleanOp::Union).volume() - 16.0).abs() < 1e-9);
    }

    #[test]
    fn disjoint_shortcuts() {
        let a = cube(0., 1.);
        let b = cube(5., 6.);
        assert_eq!(boolean(&a, &b, BooleanOp::Difference), a);
        assert!(boolean(&a, &b, BooleanOp::Intersection).is_empty());
        assert!((boolean(&a, &b, BooleanOp::Union).volume() - 2.0).abs() < 1e-12);
    }

    #[test]
    fn result_is_closed() {
        let a = cube(0., 2.);
        let b = cube(1., 3.);
        let mut r = boolean(&a, &b, BooleanOp::Difference);
        r.weld(1e-9);
        assert!(r.volume() > 0.0);
    }

    /// Boxes on whole numbers cut out of a block, compared with counting its
    /// cells. Where two cuts meet, faces in one plane look both ways: a third
    /// cut that ends in that plane lost or kept a part of the block.
    #[test]
    fn cuts_that_meet_leave_the_right_volume() {
        const SIZE: [usize; 3] = [4, 3, 4];
        let mut seed = 88172645463325252u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let at = |c: [usize; 3]| v3(c[0] as f64, c[1] as f64, c[2] as f64);
        for case in 0..3000 {
            let mut left = [[[true; SIZE[2]]; SIZE[1]]; SIZE[0]];
            let mut block = Mesh::cuboid(V3::ZERO, at(SIZE));
            let mut cuts = Vec::new();
            for _ in 0..3 {
                let ends = SIZE.map(|n| (below(n), below(n)));
                let (lo, hi) = (ends.map(|(a, b)| a.min(b)), ends.map(|(a, b)| a.max(b) + 1));
                left[lo[0]..hi[0]].iter_mut().for_each(|x| x[lo[1]..hi[1]].iter_mut().for_each(|y| y[lo[2]..hi[2]].fill(false)));
                block = boolean(&block, &Mesh::cuboid(at(lo), at(hi)), BooleanOp::Difference);
                cuts.push((lo, hi));
            }
            let want = left.iter().flatten().flatten().filter(|&&c| c).count() as f64;
            assert!((block.volume() - want).abs() < 1e-9, "case {case}: {} for {want}, cuts {cuts:?}", block.volume());
        }
    }
}
