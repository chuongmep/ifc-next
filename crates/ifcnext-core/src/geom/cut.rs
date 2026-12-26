//! Booleans of solids with many faces. Only the triangles where the two
//! surfaces meet are cut; every other one is inside or outside the other
//! solid as a whole, and so is all that is connected to it.

use super::csg::{overlaps, to_mesh, BooleanOp, Poly, Split};
use crate::math::{v3, V3};
use crate::mesh::Mesh;

/// Triangles per leaf of a [`Tree`].
const LEAF: usize = 4;

type Bounds = (V3, V3);

struct Node {
    bounds: Bounds,
    /// A leaf's triangles, or an inner node's first child (the other one follows it).
    first: u32,
    /// Triangles of a leaf; 0: an inner node.
    count: u32,
}

/// The triangles of a closed mesh in a tree of boxes.
struct Tree {
    /// The triangles, and which of the mesh's each one is.
    tris: Vec<Poly>,
    ids: Vec<u32>,
    nodes: Vec<Node>,
}

fn bounds(ps: &[V3]) -> Bounds {
    ps.iter().fold((ps[0], ps[0]), |(l, h), p| (l.min(*p), h.max(*p)))
}

impl Tree {
    fn new(m: &Mesh) -> Tree {
        let mut all: Vec<(V3, u32, Poly)> = m
            .tri
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let v = t.map(|i| m.pos[i as usize]);
                let n = (v[1] - v[0]).cross(v[2] - v[0]).normalized()?;
                Some(((v[0] + v[1] + v[2]) * (1.0 / 3.0), i as u32, Poly { w: n.dot(v[0]), n, v: v.to_vec() }))
            })
            .collect();
        let none = || Node { bounds: (V3::ZERO, V3::ZERO), first: 0, count: 0 };
        let mut nodes = vec![none()];
        let mut todo = vec![(0usize, 0usize, all.len())];
        while let Some((at, from, to)) = todo.pop() {
            let part = &mut all[from..to];
            if part.is_empty() {
                break;
            }
            let whole = part.iter().map(|t| bounds(&t.2.v)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).expect("not empty");
            nodes[at].bounds = whole;
            if part.len() <= LEAF {
                (nodes[at].first, nodes[at].count) = (from as u32, part.len() as u32);
                continue;
            }
            // halves along the axis the centres spread over most
            let (lo, hi) = part.iter().fold((part[0].0, part[0].0), |(l, h), t| (l.min(t.0), h.max(t.0)));
            let d = hi - lo;
            let key = |p: V3| if d.x >= d.y && d.x >= d.z { p.x } else if d.y >= d.z { p.y } else { p.z };
            let mid = part.len() / 2;
            part.select_nth_unstable_by(mid, |a, b| key(a.0).total_cmp(&key(b.0)));
            let child = nodes.len();
            nodes.extend([none(), none()]);
            nodes[at].first = child as u32;
            todo.extend([(child, from, from + mid), (child + 1, from + mid, to)]);
        }
        let (ids, tris) = all.into_iter().map(|(_, i, p)| (i, p)).unzip();
        Tree { tris, ids, nodes }
    }

    /// Call `f` with every triangle in a leaf that `enter`s.
    fn visit(&self, enter: impl Fn(Bounds) -> bool, mut f: impl FnMut(usize)) {
        if self.tris.is_empty() {
            return;
        }
        let mut todo = vec![0usize];
        while let Some(i) = todo.pop() {
            let n = &self.nodes[i];
            if !enter(n.bounds) {
                continue;
            }
            if n.count > 0 {
                (n.first..n.first + n.count).for_each(|t| f(t as usize));
            } else {
                todo.extend([n.first as usize, n.first as usize + 1]);
            }
        }
    }

    /// Whether `p` is inside the solid: how often its surface goes round `p`,
    /// counted along a ray. A ray that passes an edge too closely to tell the
    /// triangles beside it apart gives way to another one.
    fn holds(&self, p: V3) -> bool {
        const RAYS: [V3; 5] = [v3(0.5773, 0.6112, 0.5414), v3(-0.3121, 0.8017, 0.5098), v3(0.7043, -0.2113, -0.6748), v3(-0.6103, -0.5417, 0.5781), v3(0.1317, -0.6029, 0.7868)];
        let mut turns = 0i32;
        for d in RAYS {
            turns = 0;
            let mut unsure = false;
            let inv = v3(1.0 / d.x, 1.0 / d.y, 1.0 / d.z);
            let enter = |(lo, hi): Bounds| {
                let (a, b) = (lo - p, hi - p);
                let (a, b) = (v3(a.x * inv.x, a.y * inv.y, a.z * inv.z), v3(b.x * inv.x, b.y * inv.y, b.z * inv.z));
                let (near, far) = (a.min(b), a.max(b));
                let (t0, t1) = (near.x.max(near.y).max(near.z), far.x.min(far.y).min(far.z));
                let slack = 1e-9 * (t0.abs() + t1.abs());
                t1 + slack >= 0.0 && t0 <= t1 + slack
            };
            self.visit(enter, |i| {
                let t = &self.tris[i];
                let (a, e1, e2) = (t.v[0], t.v[1] - t.v[0], t.v[2] - t.v[0]);
                let h = d.cross(e2);
                let det = e1.dot(h);
                let s = p - a;
                let q = s.cross(e1);
                let scale = e1.len() * e2.len();
                if det.abs() <= 1e-12 * scale {
                    // along the triangle: it matters only if the ray is in its plane
                    unsure |= t.n.dot(s).abs() <= 1e-12 * (s.len() + e1.len());
                    return;
                }
                let (u, v, w) = (s.dot(h) / det, d.dot(q) / det, e2.dot(q) / det);
                const EDGE: f64 = 1e-9;
                if u < -EDGE || v < -EDGE || u + v > 1.0 + EDGE || w < 0.0 {
                    return;
                }
                if u < EDGE || v < EDGE || u + v > 1.0 - EDGE {
                    unsure = true;
                }
                turns += if det > 0.0 { -1 } else { 1 };
            });
            if !unsure {
                break;
            }
        }
        turns != 0
    }
}

/// Signed distances of `ps` from the plane of `t`: the smallest and the largest.
fn heights(ps: &[V3], t: &Poly) -> (f64, f64) {
    ps.iter().map(|p| t.n.dot(*p) - t.w).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), d| (l.min(d), h.max(d)))
}

/// Whether triangles `a` and `b` come within `eps` of each other (or nearly so).
fn touch(a: &Poly, b: &Poly, eps: f64) -> bool {
    let apart = |(lo, hi): (f64, f64)| lo > eps || hi < -eps;
    if apart(heights(&a.v, b)) || apart(heights(&b.v, a)) {
        return false;
    }
    // a direction in which they are apart: across both by an edge of each, or
    // (in one plane) square to an edge
    let side = |p: &Poly, i: usize| p.v[(i + 1) % 3] - p.v[i];
    let split = |d: V3| {
        let Some(d) = d.normalized() else { return false };
        let reach = |p: &Poly| p.v.iter().map(|q| q.dot(d)).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
        let ((al, ah), (bl, bh)) = (reach(a), reach(b));
        al > bh + eps || bl > ah + eps
    };
    !(0..3).any(|i| split(a.n.cross(side(a, i))) || split(b.n.cross(side(b, i))) || (0..3).any(|j| split(side(a, i).cross(side(b, j)))))
}

/// Whether triangle `t` runs through the polygon `p` (or along it) so that
/// its plane divides it there.
fn divides(t: &Poly, p: &Poly, eps: f64) -> bool {
    let (lo, hi) = heights(&p.v, t);
    if lo >= -eps || hi <= eps {
        return false;
    }
    let (lo, hi) = heights(&t.v, p);
    if lo > eps || hi < -eps {
        return false;
    }
    let Some(d) = t.n.cross(p.n).normalized() else { return false };
    // what each has of the line both planes share
    let span = |q: &Poly, plane: &Poly, slack: f64| {
        let n = q.v.len();
        let mut r = (f64::INFINITY, f64::NEG_INFINITY);
        let mut add = |x: V3| r = (r.0.min(x.dot(d)), r.1.max(x.dot(d)));
        for i in 0..n {
            let (a, b) = (q.v[i], q.v[(i + 1) % n]);
            let (ha, hb) = (plane.n.dot(a) - plane.w, plane.n.dot(b) - plane.w);
            if ha.abs() <= slack {
                add(a);
            }
            if (ha < 0.0) != (hb < 0.0) {
                add(a.lerp(b, ha / (ha - hb)));
            }
        }
        r
    };
    let (a, b) = (span(p, t, 0.0), span(t, p, eps));
    // where `p` is a needle, all it has of the line is shorter than `eps`: left
    // whole, its tip would stay behind on the other side
    let across = 0.5 * (a.0 + a.1);
    a.1.min(b.1) - a.0.max(b.0) > eps || (a.1 - a.0 <= eps && b.0 <= across && across <= b.1)
}

/// Where a piece of one surface is, seen from the other solid.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Outside,
    Inside,
    /// On its surface, facing the same way.
    Same,
    /// On its surface, facing the other way.
    Opposite,
}

/// The pieces of `m` that `keep` wants, by where they are to `other`.
/// `near[i]`: the triangles of `other` that triangle `i` of `mine` meets.
fn pieces(m: &Mesh, mine: &Tree, near: &[Vec<u32>], other: &Tree, eps: f64, keep: impl Fn(Place) -> bool) -> Vec<Poly> {
    // what is connected without meeting the other surface is on one side of it
    let mut up: Vec<u32> = (0..m.pos.len() as u32).collect();
    fn root(up: &mut [u32], mut i: u32) -> u32 {
        while up[i as usize] != i {
            up[i as usize] = up[up[i as usize] as usize];
            i = up[i as usize];
        }
        i
    }
    for (i, _) in near.iter().enumerate().filter(|(_, n)| n.is_empty()) {
        let [a, b, c] = m.tri[mine.ids[i] as usize].map(|v| root(&mut up, v));
        up[b as usize] = a;
        let c = root(&mut up, c);
        up[c as usize] = root(&mut up, a);
    }
    let mut known: Vec<Option<bool>> = vec![None; m.pos.len()];
    let side = |inside: bool| if inside { Place::Inside } else { Place::Outside };
    let centre = |p: &Poly| p.v.iter().fold(V3::ZERO, |s, v| s + *v) * (1.0 / p.v.len() as f64);
    let mut out = Vec::new();
    for (i, t) in mine.tris.iter().enumerate() {
        if near[i].is_empty() {
            let r = root(&mut up, m.tri[mine.ids[i] as usize][0]) as usize;
            let inside = *known[r].get_or_insert_with(|| other.holds(centre(t)));
            if keep(side(inside)) {
                out.push(t.clone());
            }
            continue;
        }
        let (from, mut all) = (out.len(), true);
        let mut todo = vec![(t.clone(), 0usize)];
        while let Some((p, done)) = todo.pop() {
            let next = (done..near[i].len()).find(|&k| divides(&other.tris[near[i][k] as usize], &p, eps));
            if let Some(k) = next {
                let cutter = &other.tris[near[i][k] as usize];
                let mut s = Split::default();
                s.add(p, cutter.n, cutter.w, eps);
                todo.extend(s.front.into_iter().chain(s.back).map(|p| (p, k + 1)));
                continue;
            }
            let c = centre(&p);
            // on a triangle of the other surface, if it lies in its plane and over it
            let on = near[i].iter().map(|&k| &other.tris[k as usize]).find(|q| {
                let (lo, hi) = heights(&p.v, q);
                lo >= -eps && hi <= eps && (0..3).all(|k| (q.v[(k + 1) % 3] - q.v[k]).cross(c - q.v[k]).dot(q.n) >= -eps * (q.v[(k + 1) % 3] - q.v[k]).len())
            });
            let place = match on {
                Some(q) if q.n.dot(p.n) > 0.0 => Place::Same,
                Some(_) => Place::Opposite,
                None => side(other.holds(c)),
            };
            if keep(place) {
                out.push(p);
            } else {
                all = false;
            }
        }
        if all && out.len() > from + 1 {
            // nothing is gone: the triangle as it was
            out.truncate(from);
            out.push(t.clone());
        }
    }
    out
}

/// Boolean of two closed, outward-oriented meshes whose boxes meet, planes
/// told apart by `eps`. Edges that were cut on one side only are left as
/// T-junctions, like those of the BSP.
pub(super) fn boolean(a: &Mesh, b: &Mesh, op: BooleanOp, eps: f64) -> Mesh {
    let (ta, tb) = (Tree::new(a), Tree::new(b));
    let mut near: [Vec<Vec<u32>>; 2] = [vec![vec![]; ta.tris.len()], vec![vec![]; tb.tris.len()]];
    for (i, t) in ta.tris.iter().enumerate() {
        let mine = bounds(&t.v);
        tb.visit(|b| overlaps(mine, b, eps), |j| {
            let o = &tb.tris[j];
            if overlaps(mine, bounds(&o.v), eps) && touch(t, o, eps) {
                near[0][i].push(j as u32);
                near[1][j].push(i as u32);
            }
        });
    }
    // faces both have: from `a`, where the result's surface runs along them
    let (pa, pb) = match op {
        BooleanOp::Difference => (pieces(a, &ta, &near[0], &tb, eps, |p| matches!(p, Place::Outside | Place::Opposite)), pieces(b, &tb, &near[1], &ta, eps, |p| p == Place::Inside)),
        BooleanOp::Union => (pieces(a, &ta, &near[0], &tb, eps, |p| matches!(p, Place::Outside | Place::Same)), pieces(b, &tb, &near[1], &ta, eps, |p| p == Place::Outside)),
        BooleanOp::Intersection => (pieces(a, &ta, &near[0], &tb, eps, |p| matches!(p, Place::Inside | Place::Same)), pieces(b, &tb, &near[1], &ta, eps, |p| p == Place::Inside)),
    };
    let mut res = Mesh::default();
    to_mesh(pa, false, &mut res);
    to_mesh(pb, op == BooleanOp::Difference, &mut res);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{csg, extrude, repair, tol, Profile};
    use crate::math::Transform;
    use std::f64::consts::TAU;

    fn prism(sides: usize, r: f64, h: f64) -> Mesh {
        let ring = (0..sides).map(|i| TAU * i as f64 / sides as f64).map(|a| [r * a.cos(), r * a.sin()]).collect();
        extrude(&[Profile::new(ring)], v3(0.0, 0.0, h)).transformed(&Transform::translate(v3(0.0, 0.0, -h / 2.0)))
    }

    /// A sphere of `n` by `n / 2` cells.
    fn ball(n: usize, r: f64) -> Mesh {
        let rings = n / 2;
        let mut m = Mesh::default();
        let at = |i: usize, j: usize| {
            let (p, t) = (TAU / 2.0 * i as f64 / rings as f64, TAU * (j % n) as f64 / n as f64);
            v3(r * p.sin() * t.cos(), r * p.sin() * t.sin(), r * p.cos())
        };
        for i in 0..rings {
            for j in 0..n {
                let b = m.pos.len() as u32;
                m.pos.extend([at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
                m.tri.extend([[b, b + 1, b + 2], [b, b + 2, b + 3]]);
            }
        }
        m.weld(1e-9);
        m
    }

    fn cut(a: &Mesh, b: &Mesh, op: BooleanOp) -> Mesh {
        let eps = tol::bsp_eps(4.0);
        let mut m = boolean(a, b, op, eps);
        m.weld(tol::bsp_weld_eps(eps));
        repair(&mut m);
        m
    }

    #[test]
    fn random_solids_add_up() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        let mut open = 0;
        for i in 0..240 {
            let mut solid = |k: usize| match k % 4 {
                0 => prism(24, 0.4 + 0.2 * rnd(), 2.0),
                1 => ball(16, 0.6 + 0.2 * rnd()),
                2 => prism(4, 0.8, 1.0),
                _ => csg::boolean(&prism(16, 0.8, 1.0), &prism(16, 0.4, 2.0), BooleanOp::Difference),
            };
            let (a, b) = (solid(i), solid(i / 4));
            // every third pair square to the axes, with faces in common planes
            let tf = if i % 3 == 0 {
                Transform::translate(v3((rnd() * 4.0).round() / 8.0, 0.0, (rnd() * 2.0).round() / 2.0))
            } else {
                Transform::translate(v3(rnd(), rnd(), rnd()) * 0.5).mul(&Transform::rotate(V3::ZERO, v3(rnd(), rnd(), 1.0).normalized().unwrap(), rnd() * 3.0))
            };
            let b = b.transformed(&tf);
            let [u, d, c, e] = [cut(&a, &b, BooleanOp::Union), cut(&a, &b, BooleanOp::Difference), cut(&a, &b, BooleanOp::Intersection), cut(&b, &a, BooleanOp::Difference)];
            let (va, vb) = (a.volume(), b.volume());
            let sums = [u.volume() + c.volume() - va - vb, d.volume() + c.volume() - va, e.volume() + c.volume() - vb];
            assert!(sums.iter().all(|s| s.abs() < 1e-5), "pair {i}: {sums:?}");
            open += [&u, &d, &c, &e].into_iter().filter(|m| !m.is_empty() && !m.is_closed()).count();
        }
        assert!(open <= 10, "{open} of 960 results are open");
    }

    #[test]
    fn solids_that_do_not_meet_stay_whole() {
        // a ball in a ball: a hollow one, no triangle cut
        let (a, b) = (ball(32, 1.0), ball(32, 0.8));
        let d = cut(&a, &b, BooleanOp::Difference);
        assert_eq!(d.tri.len(), a.tri.len() + b.tri.len());
        assert!(d.is_closed() && (d.volume() - a.volume() + b.volume()).abs() < 1e-12);
        assert_eq!(cut(&a, &b, BooleanOp::Union).tri.len(), a.tri.len());
        assert_eq!(cut(&a, &b, BooleanOp::Intersection).tri.len(), b.tri.len());
        assert!(cut(&b, &a, BooleanOp::Difference).is_empty());
        // with itself: nothing is left, or all of it
        assert!(cut(&a, &a, BooleanOp::Difference).is_empty());
        assert!((cut(&a, &a, BooleanOp::Union).volume() - a.volume()).abs() < 1e-12);
    }
}
