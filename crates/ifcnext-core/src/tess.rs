//! 2D polygon utilities: cleaning, ear-clipping triangulation with holes,
//! filleted outlines and planar-face triangulation in 3D.

use crate::math::{v3, V3};
use crate::mesh::Mesh;

/// 2D point `[x, y]`.
pub type P2 = [f64; 2];

/// Twice the signed area (positive = counter-clockwise).
pub fn twice_signed_area(p: &[P2]) -> f64 {
    let n = p.len();
    (0..n).map(|i| {
        let (a, b) = (p[i], p[(i + 1) % n]);
        a[0] * b[1] - b[0] * a[1]
    })
    .sum()
}

#[inline]
fn cross(o: P2, a: P2, b: P2) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}
#[inline]
fn dist2(a: P2, b: P2) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

/// Remove repeated points, the explicit closing point and collinear points.
pub fn clean_ring(pts: &[P2], eps: f64) -> Vec<P2> {
    let e2 = eps * eps;
    let mut v: Vec<P2> = Vec::with_capacity(pts.len());
    for &p in pts {
        if !(p[0].is_finite() && p[1].is_finite()) {
            continue;
        }
        if v.last().is_none_or(|&l| dist2(l, p) > e2) {
            v.push(p);
        }
    }
    while v.len() > 1 && dist2(v[0], *v.last().unwrap()) <= e2 {
        v.pop();
    }
    // drop collinear / spike vertices until stable
    let mut changed = true;
    while changed && v.len() >= 3 {
        changed = false;
        let mut i = 0;
        while i < v.len() && v.len() >= 3 {
            let n = v.len();
            let (a, b, c) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
            // b lies (within eps) on the line a-c: collinear vertex or spike tip
            if dist2(a, b) <= e2 || cross(a, b, c).abs() <= eps * dist2(a, c).sqrt().max(eps) {
                v.remove(i);
                changed = true;
            } else {
                i += 1;
            }
        }
    }
    if v.len() < 3 {
        v.clear();
    }
    v
}

/// Inclusive test with a small area slack, so that points on an edge are
/// caught despite rounding.
fn point_in_tri(p: P2, a: P2, b: P2, c: P2, tol: f64) -> bool {
    cross(a, b, p) >= -tol && cross(b, c, p) >= -tol && cross(c, a, p) >= -tol
}

fn seg_intersect(p1: P2, p2: P2, q1: P2, q2: P2) -> bool {
    let d1 = cross(q1, q2, p1);
    let d2 = cross(q1, q2, p2);
    let d3 = cross(p1, p2, q1);
    let d4 = cross(p1, p2, q2);
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// `x` lies on segment `a`-`b` strictly between its end points.
fn on_seg_interior(x: P2, a: P2, b: P2) -> bool {
    let l2 = dist2(a, b);
    if l2 <= 0.0 {
        return false;
    }
    let t = ((x[0] - a[0]) * (b[0] - a[0]) + (x[1] - a[1]) * (b[1] - a[1])) / l2;
    t > 1e-9 && t < 1.0 - 1e-9 && cross(a, b, x).abs() <= 1e-9 * l2
}

/// Segments `a`-`b` and `p`-`q` cross or touch anywhere other than at a
/// shared end point: a proper crossing, an end point of one lying inside
/// the other (passing through a vertex, collinear overlap) or both equal.
fn seg_touch(a: P2, b: P2, p: P2, q: P2) -> bool {
    seg_intersect(a, b, p, q)
        || on_seg_interior(p, a, b)
        || on_seg_interior(q, a, b)
        || on_seg_interior(a, p, q)
        || on_seg_interior(b, p, q)
        || (a == p && b == q)
        || (a == q && b == p)
}

/// Whether the ring of `n` points `p(0..n)` turns left at every corner.
#[inline]
fn is_convex(n: usize, p: impl Fn(usize) -> P2) -> bool {
    (0..n).all(|i| cross(p(i), p((i + 1) % n), p((i + 2) % n)) > 0.0)
}

/// Whether `ring` turns to the same side at every corner, and round only once.
pub(crate) fn is_convex_ring(ring: &[P2]) -> bool {
    let n = ring.len();
    let side = twice_signed_area(ring);
    let turns = |i: usize| cross(ring[i], ring[(i + 1) % n], ring[(i + 2) % n]) * side > 0.0;
    // a ring that goes round once goes up once
    let up = |i: usize| ring[(i + 1) % n][1] > ring[i][1];
    (0..n).all(turns) && (0..n).filter(|&i| up(i) && !up((i + 1) % n)).count() <= 1
}

/// Triangulate a polygon with holes. Points are indexed as `outer ++ holes`
/// (concatenated in order). Orientation of the input rings is normalised
/// internally; output triangles are counter-clockwise.
pub fn triangulate(outer: &[P2], holes: &[Vec<P2>]) -> Vec<[u32; 3]> {
    let n = outer.len();
    if n < 3 {
        return vec![];
    }
    let mut pts: Vec<P2> = outer.to_vec();
    let mut ring: Vec<u32> = (0..n as u32).collect();
    if twice_signed_area(outer) < 0.0 {
        ring.reverse();
    }
    // fast path: convex outline without holes -> fan
    if holes.is_empty() {
        if n == 3 {
            return vec![[ring[0], ring[1], ring[2]]];
        }
        if is_convex(n, |i| pts[ring[i] as usize]) {
            return (1..n - 1).map(|i| [ring[0], ring[i], ring[i + 1]]).collect();
        }
    }
    // bridge holes into the outer ring, right-most hole first
    let mut hl: Vec<(usize, Vec<u32>)> = Vec::new();
    for h in holes.iter().filter(|h| h.len() >= 3) {
        let base = pts.len() as u32;
        pts.extend_from_slice(h);
        let mut idx: Vec<u32> = (0..h.len() as u32).map(|i| base + i).collect();
        if twice_signed_area(h) > 0.0 {
            idx.reverse();
        }
        let right = (0..idx.len()).max_by(|&a, &b| pts[idx[a] as usize][0].total_cmp(&pts[idx[b] as usize][0])).unwrap();
        idx.rotate_left(right);
        hl.push((0, idx));
    }
    hl.sort_by(|a, b| pts[b.1[0] as usize][0].total_cmp(&pts[a.1[0] as usize][0]));
    for k in 0..hl.len() {
        let hole = hl[k].1.clone();
        let m = pts[hole[0] as usize];
        // candidate vertices sorted by distance; pick the first visible one
        let mut cand: Vec<usize> = (0..ring.len()).collect();
        cand.sort_by(|&a, &b| {
            let pa = pts[ring[a] as usize];
            let pb = pts[ring[b] as usize];
            // prefer vertices to the right of m, then by distance (total
            // order: NaN coordinates must not panic)
            (pa[0] < m[0]).cmp(&(pb[0] < m[0])).then(dist2(pa, m).total_cmp(&dist2(pb, m)))
        });
        // a bridge must not even touch another edge: one running along an
        // edge or through a vertex makes the ring self-overlapping
        fn blocked(a: P2, b: P2, mut edges: impl Iterator<Item = (P2, P2)>) -> bool {
            edges.any(|(p, q)| seg_touch(a, b, p, q))
        }
        let mut chosen = cand[0];
        for &c in &cand {
            let p = pts[ring[c] as usize];
            let ring_edges = (0..ring.len()).map(|i| (pts[ring[i] as usize], pts[ring[(i + 1) % ring.len()] as usize]));
            if blocked(m, p, ring_edges) {
                continue;
            }
            let other = hl[k..].iter().flat_map(|(_, h)| (0..h.len()).map(move |i| (h[i], h[(i + 1) % h.len()]))).map(|(a, b)| (pts[a as usize], pts[b as usize]));
            if blocked(m, p, other) {
                continue;
            }
            // bridge must leave p into the polygon interior
            let ln = ring.len();
            let (prev, next) = (pts[ring[(c + ln - 1) % ln] as usize], pts[ring[(c + 1) % ln] as usize]);
            let inside = if cross(prev, p, next) >= 0.0 {
                cross(p, next, m) >= 0.0 && cross(prev, p, m) >= 0.0
            } else {
                !(cross(p, prev, m) > 0.0 && cross(next, p, m) > 0.0)
            };
            if inside {
                chosen = c;
                break;
            }
        }
        let mut new_ring = Vec::with_capacity(ring.len() + hole.len() + 2);
        new_ring.extend_from_slice(&ring[..=chosen]);
        new_ring.extend_from_slice(&hole);
        new_ring.push(hole[0]);
        new_ring.extend_from_slice(&ring[chosen..]);
        ring = new_ring;
    }
    ear_clip(&pts, ring)
}

fn ear_clip(pts: &[P2], ring: Vec<u32>) -> Vec<[u32; 3]> {
    let n = ring.len();
    let mut out = Vec::with_capacity(n.saturating_sub(2));
    let mut prev: Vec<usize> = (0..n).map(|i| (i + n - 1) % n).collect();
    let mut next: Vec<usize> = (0..n).map(|i| (i + 1) % n).collect();
    let p = |i: usize| pts[ring[i] as usize];
    // Area tolerance relative to the polygon size: vertices whose corner is
    // flatter than this (collinear runs and zero-width spikes, which hole
    // bridges along shared lines produce) are dropped without emitting a
    // triangle; clipping them as "ears" would cut through the bridges.
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for &r in &ring {
        let q = pts[r as usize];
        lo = [lo[0].min(q[0]), lo[1].min(q[1])];
        hi = [hi[0].max(q[0]), hi[1].max(q[1])];
    }
    let tol = 1e-12 * dist2(lo, hi);
    let mut remaining = n;
    let mut i = 0;
    let mut stall = 0;
    while remaining > 3 {
        let (a, b) = (prev[i], next[i]);
        let (pa, pi, pb) = (p(a), p(i), p(b));
        let c = cross(pa, pi, pb);
        // a straight vertex (lying between its neighbours) is kept: dropping
        // it would leave a T-junction against the side faces of a solid. It
        // is clipped later as the corner of a neighbouring ear.
        let straight = c.abs() <= tol && pa != pi && pi != pb && (pa[0] - pi[0]) * (pb[0] - pi[0]) + (pa[1] - pi[1]) * (pb[1] - pi[1]) < 0.0;
        if straight && stall <= remaining {
            stall += 1;
            i = next[i];
            continue;
        }
        if c.abs() <= tol {
            next[a] = b;
            prev[b] = a;
            remaining -= 1;
            stall = 0;
            i = a;
            continue;
        }
        let convex = c > 0.0;
        let mut ear = convex;
        if ear {
            // reflex vertices are the only ones that can lie inside an ear
            let mut j = next[b];
            while j != a {
                let pj = p(j);
                let same = ring[j] == ring[a] || ring[j] == ring[i] || ring[j] == ring[b] || pj == pa || pj == pi || pj == pb;
                if !same && cross(p(prev[j]), pj, p(next[j])) <= tol && point_in_tri(pj, pa, pi, pb, tol) {
                    ear = false;
                    break;
                }
                j = next[j];
            }
        }
        if ear || stall > remaining {
            // a stall means a degenerate polygon: emit anyway to guarantee progress
            if convex {
                out.push([ring[a], ring[i], ring[b]]);
            }
            next[a] = b;
            prev[b] = a;
            remaining -= 1;
            stall = 0;
            i = a;
        } else {
            stall += 1;
            i = next[i];
        }
    }
    let (a, b) = (prev[i], next[i]);
    if cross(p(a), p(i), p(b)) > 0.0 {
        out.push([ring[a], ring[i], ring[b]]);
    }
    out
}

/// Points of a circular arc from angle `a0` to `a1` (inclusive), `segs`
/// segments for a full circle.
pub fn arc(c: P2, r: f64, a0: f64, a1: f64, segs: usize) -> Vec<P2> {
    let n = segments_for(a1 - a0, segs);
    (0..=n)
        .map(|k| {
            let a = a0 + (a1 - a0) * k as f64 / n as f64;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

/// Number of segments for an arc sweeping `angle` radians.
pub fn segments_for(angle: f64, segs: usize) -> usize {
    // an exact quarter must not get one more for a rounding error in its angle
    ((angle.abs() / std::f64::consts::TAU * segs as f64 - 1e-6).ceil() as usize).clamp(1, 4096)
}

/// How finely circles are divided: at least `min` segments for a full one,
/// more where the radius is so large that a chord would be further than
/// `chord` from its arc.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sampling {
    /// Fewest segments of a full circle.
    pub min: usize,
    /// Largest distance between a chord and its arc, in the unit of the radii. 0: no limit.
    pub chord: f64,
}

impl Sampling {
    /// Most segments of a full circle the chord limit asks for (`min` may be
    /// higher): a radius in the wrong unit cannot multiply the mesh without
    /// bound. At 1 mm it is reached at a radius of 212 m.
    pub const MAX: usize = 1024;

    /// The same number of segments whatever the radius.
    pub fn fixed(min: usize) -> Sampling {
        Sampling { min, chord: 0.0 }
    }

    /// Segments of a full circle of radius `r`.
    pub fn at(&self, r: f64) -> usize {
        // a radius below the limit itself needs no more than `min` (NaN neither)
        if !(self.chord > 0.0 && r > self.chord) {
            return self.min;
        }
        // the chord of an angle 2a is r (1 - cos a) = 2 r sin²(a/2) from its arc
        let half = 2.0 * (self.chord / (2.0 * r)).sqrt().asin();
        let n = ((std::f64::consts::PI / half).ceil() as usize).min(Sampling::MAX);
        // a multiple of 4 has points on both axes: the circle keeps its bounding box
        self.min.max(n.next_multiple_of(4))
    }
}

/// Polygon outline with rounded corners: each corner `(point, radius)`.
/// Works for convex and concave corners; radius 0 keeps a sharp corner.
pub fn fillet(corners: &[(P2, f64)], segs: Sampling) -> Vec<P2> {
    let n = corners.len();
    let mut out = Vec::with_capacity(n * 4);
    // how much of both its edges the arc of corner `i` takes, if there is room
    let wanted = |i: usize| {
        let (p, r) = corners[i];
        let (a, b) = (corners[(i + n - 1) % n].0, corners[(i + 1) % n].0);
        let (u, w) = ([a[0] - p[0], a[1] - p[1]], [b[0] - p[0], b[1] - p[1]]);
        let l = u[0].hypot(u[1]) * w[0].hypot(w[1]);
        if r <= 0.0 || l < 1e-24 {
            return 0.0;
        }
        r / (((u[0] * w[0] + u[1] * w[1]) / l).clamp(-1.0, 1.0).acos() / 2.0).tan().max(1e-12)
    };
    for i in 0..n {
        let (p, r) = corners[i];
        let a = corners[(i + n - 1) % n].0;
        let b = corners[(i + 1) % n].0;
        let (u, w) = ([a[0] - p[0], a[1] - p[1]], [b[0] - p[0], b[1] - p[1]]);
        let (lu, lw) = (u[0].hypot(u[1]), w[0].hypot(w[1]));
        if r <= 0.0 || lu < 1e-12 || lw < 1e-12 {
            out.push(p);
            continue;
        }
        let (u, w) = ([u[0] / lu, u[1] / lu], [w[0] / lw, w[1] / lw]);
        let theta = (u[0] * w[0] + u[1] * w[1]).clamp(-1.0, 1.0).acos();
        if theta < 1e-6 || (std::f64::consts::PI - theta) < 1e-6 {
            out.push(p);
            continue;
        }
        // half of an edge is always this corner's, and what the other corner leaves of it
        let room = |l: f64, other: usize| (l * 0.5).max(l - wanted(other));
        let t = (r / (theta / 2.0).tan()).min(room(lu, (i + n - 1) % n)).min(room(lw, (i + 1) % n));
        let r = t * (theta / 2.0).tan();
        let bis = [u[0] + w[0], u[1] + w[1]];
        let bl = bis[0].hypot(bis[1]);
        let d = r / (theta / 2.0).sin();
        let c = [p[0] + bis[0] / bl * d, p[1] + bis[1] / bl * d];
        let s = [p[0] + u[0] * t, p[1] + u[1] * t];
        let e = [p[0] + w[0] * t, p[1] + w[1] * t];
        let a0 = (s[1] - c[1]).atan2(s[0] - c[0]);
        // take the short way round
        let a1 = crate::math::unwrap_angle((e[1] - c[1]).atan2(e[0] - c[0]), a0);
        out.extend(arc(c, r, a0, a1, segs.at(r)));
    }
    out
}

/// Turn a CCW triangulation into the (constrained) Delaunay one by flipping
/// interior edges. Boundary edges are never touched.
pub fn delaunay_flip(pts: &[P2], tris: &mut [[u32; 3]]) {
    let incircle = |a: P2, b: P2, c: P2, d: P2| {
        let (adx, ady) = (a[0] - d[0], a[1] - d[1]);
        let (bdx, bdy) = (b[0] - d[0], b[1] - d[1]);
        let (cdx, cdy) = (c[0] - d[0], c[1] - d[1]);
        (adx * adx + ady * ady) * (bdx * cdy - cdx * bdy) - (bdx * bdx + bdy * bdy) * (adx * cdy - cdx * ady)
            + (cdx * cdx + cdy * cdy) * (adx * bdy - bdx * ady)
    };
    let p = |i: u32| pts[i as usize];
    let edges_of = |t: [u32; 3]| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
    // the third corner of `t`, if it has the edge from `a` to `b`
    let apex = |t: [u32; 3], a: u32, b: u32| (0..3).find(|&k| t[k] == a && t[(k + 1) % 3] == b).map(|k| t[(k + 2) % 3]);
    // the triangle to the left of each directed edge
    let mut left: crate::FxMap<(u32, u32), usize> = crate::FxMap::default();
    left.reserve(3 * tris.len());
    for (ti, t) in tris.iter().enumerate() {
        left.extend(edges_of(*t).map(|e| (e, ti)));
    }
    // the edges to look at: all, and after a flip the four around it
    let mut todo: Vec<(u32, u32)> = tris.iter().rev().flat_map(|t| edges_of(*t)).filter(|(a, b)| a < b).collect();
    // every flip gets closer to the one Delaunay triangulation, in n^2 flips at
    // worst; rounding must not turn that into an endless loop
    let mut flips = tris.len().saturating_mul(tris.len()).max(64);
    while let Some((a, b)) = todo.pop() {
        let (Some(&ti), Some(&tj)) = (left.get(&(a, b)), left.get(&(b, a))) else { continue };
        // an edge that was flipped away is still in `left`
        let (Some(c), Some(d)) = (apex(tris[ti], a, b), apex(tris[tj], b, a)) else { continue };
        if ti == tj || c == d {
            continue;
        }
        let scale = (p(a)[0] - p(b)[0]).abs() + (p(a)[1] - p(b)[1]).abs();
        if incircle(p(a), p(b), p(c), p(d)) > 1e-12 * scale.powi(4).max(1e-300)
            && cross(p(a), p(d), p(c)) > 0.0
            && cross(p(d), p(b), p(c)) > 0.0
        {
            if flips == 0 {
                break;
            }
            flips -= 1;
            tris[ti] = [a, d, c];
            tris[tj] = [d, b, c];
            left.extend([((a, d), ti), ((d, c), ti), ((c, a), ti), ((d, b), tj), ((b, c), tj), ((c, d), tj)]);
            todo.extend([(a, d), (d, b), (b, c), (c, a)]);
        }
    }
}

/// Offset an open polyline to its left by `d` (mitred joints).
pub fn offset_polyline(p: &[P2], d: f64) -> Vec<P2> {
    let n = p.len();
    if n < 2 {
        return p.to_vec();
    }
    let normal = |a: P2, b: P2| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = dx.hypot(dy).max(1e-300);
        [-dy / l, dx / l]
    };
    // a closed line is mitred where it starts, too
    let closed = n > 3 && dist2(p[0], p[n - 1]) <= 1e-18;
    (0..n)
        .map(|i| {
            let n0 = if i > 0 { Some(normal(p[i - 1], p[i])) } else { closed.then(|| normal(p[n - 2], p[n - 1])) };
            let n1 = if i + 1 < n { Some(normal(p[i], p[i + 1])) } else { closed.then(|| normal(p[0], p[1])) };
            let m = match (n0, n1) {
                (Some(a), Some(b)) => {
                    let c = 1.0 + a[0] * b[0] + a[1] * b[1];
                    if c < 1e-6 {
                        a
                    } else {
                        [(a[0] + b[0]) / c, (a[1] + b[1]) / c]
                    }
                }
                (Some(a), None) | (None, Some(a)) => a,
                _ => [0.0, 0.0],
            };
            [p[i][0] + m[0] * d, p[i][1] + m[1] * d]
        })
        .collect()
}

/// Newell normal (not normalised) of a 3D polygon.
pub fn polygon_normal(p: &[V3]) -> V3 {
    let n = p.len();
    let mut r = V3::ZERO;
    for i in 0..n {
        let (a, b) = (p[i], p[(i + 1) % n]);
        r += v3((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    r
}

/// Triangulate a planar 3D face (outer loop + holes) into `out`. The face
/// orientation follows the outer loop's winding.
pub fn triangulate_face(outer: &[V3], holes: &[Vec<V3>], out: &mut Mesh) {
    if outer.len() < 3 {
        return;
    }
    if outer.len() == 3 && holes.is_empty() {
        let b = out.pos.len() as u32;
        out.pos.extend_from_slice(outer);
        out.tri.push([b, b + 1, b + 2]);
        return;
    }
    let Some(n) = polygon_normal(outer).normalized() else { return };
    let u = n.any_perp();
    let v = n.cross(u);
    let proj = |p: &V3| [p.dot(u), p.dot(v)];
    let o2: Vec<P2> = outer.iter().map(proj).collect();
    let h2: Vec<Vec<P2>> = holes.iter().map(|h| h.iter().map(proj).collect()).collect();
    let tris = triangulate(&o2, &h2);
    let b = out.pos.len() as u32;
    out.pos.extend_from_slice(outer);
    holes.iter().filter(|h| h.len() >= 3).for_each(|h| out.pos.extend_from_slice(h));
    out.tri.extend(tris.into_iter().map(|t| [t[0] + b, t[1] + b, t[2] + b]));
}

/// [`triangulate_face`] without holes over points that are already in a mesh: `ring`
/// indexes `pos`, and the triangles (indices into `pos`) go to `tris`. No
/// vertex is added, so faces that share points share vertices.
pub fn triangulate_indexed_face(pos: &[V3], ring: &[u32], tris: &mut Vec<[u32; 3]>) {
    if ring.len() < 3 {
        return;
    }
    if ring.len() == 3 {
        tris.push([ring[0], ring[1], ring[2]]);
        return;
    }
    // nearly every face has few corners: no allocation for those
    const FEW: usize = 16;
    let len = ring.len();
    let (mut few3, mut few2, mut many3, mut many2) = ([V3::ZERO; FEW], [[0.0; 2]; FEW], Vec::new(), Vec::new());
    let (outer, o2): (&mut [V3], &mut [P2]) = if len <= FEW {
        (&mut few3[..len], &mut few2[..len])
    } else {
        many3.resize(len, V3::ZERO);
        many2.resize(len, [0.0; 2]);
        (&mut many3, &mut many2)
    };
    ring.iter().zip(outer.iter_mut()).for_each(|(&i, p)| *p = pos[i as usize]);
    let Some(n) = polygon_normal(outer).normalized() else { return };
    let u = n.any_perp();
    let v = n.cross(u);
    outer.iter().zip(o2.iter_mut()).for_each(|(p, q)| *q = [p.dot(u), p.dot(v)]);
    // what `triangulate` does with a convex outline
    let reversed = twice_signed_area(o2) < 0.0;
    let at = |i: usize| if reversed { len - 1 - i } else { i };
    if is_convex(len, |i| o2[at(i)]) {
        tris.extend((1..len - 1).map(|i| [ring[at(0)], ring[at(i)], ring[at(i + 1)]]));
        return;
    }
    tris.extend(triangulate(o2, &[]).into_iter().map(|t| [ring[t[0] as usize], ring[t[1] as usize], ring[t[2] as usize]]));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri_area(pts: &[P2], t: &[[u32; 3]]) -> f64 {
        t.iter().map(|t| cross(pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]) * 0.5).sum()
    }

    #[test]
    fn convex_and_concave() {
        let sq = [[0., 0.], [2., 0.], [2., 2.], [0., 2.]];
        assert!((tri_area(&sq, &triangulate(&sq, &[])) - 4.0).abs() < 1e-12);
        let cw: Vec<P2> = sq.iter().rev().cloned().collect();
        assert!((tri_area(&cw, &triangulate(&cw, &[])) - 4.0).abs() < 1e-12);
        let l = [[0., 0.], [3., 0.], [3., 1.], [1., 1.], [1., 3.], [0., 3.]];
        let t = triangulate(&l, &[]);
        assert_eq!(t.len(), 4);
        assert!((tri_area(&l, &t) - 5.0).abs() < 1e-12);
    }

    #[test]
    fn holes() {
        let outer = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
        let h1 = vec![[2., 2.], [4., 2.], [4., 4.], [2., 4.]];
        let h2 = vec![[6., 6.], [8., 6.], [8., 8.], [6., 8.]];
        let mut all = outer.to_vec();
        all.extend(&h1);
        all.extend(&h2);
        let t = triangulate(&outer, &[h1, h2]);
        assert!((tri_area(&all, &t) - 92.0).abs() < 1e-9, "{}", tri_area(&all, &t));
        assert!(t.iter().all(|t| cross(all[t[0] as usize], all[t[1] as usize], all[t[2] as usize]) > 0.0));
    }

    #[test]
    fn circle_with_hole() {
        let outer = arc([0., 0.], 2.0, 0.0, std::f64::consts::TAU, 64);
        let outer = clean_ring(&outer, 1e-9);
        let hole = clean_ring(&arc([0., 0.], 1.0, 0.0, std::f64::consts::TAU, 64), 1e-9);
        let mut all = outer.clone();
        all.extend(&hole);
        let t = triangulate(&outer, std::slice::from_ref(&hole));
        let expect = (twice_signed_area(&outer) - twice_signed_area(&hole)) / 2.0;
        assert!((tri_area(&all, &t) - expect).abs() < 1e-9);
    }

    #[test]
    fn cleaning() {
        let r = clean_ring(&[[0., 0.], [1., 0.], [1., 0.], [2., 0.], [2., 2.], [0., 2.], [0., 0.]], 1e-9);
        assert_eq!(r, vec![[0., 0.], [2., 0.], [2., 2.], [0., 2.]]);
        assert!(clean_ring(&[[0., 0.], [1., 0.], [2., 0.]], 1e-9).is_empty());
        // spike removal
        let s = clean_ring(&[[0., 0.], [2., 0.], [2., 2.], [2., 3.], [2., 2.], [0., 2.]], 1e-9);
        assert_eq!(s.len(), 4);
    }

    #[test]
    fn chord_limit() {
        let s = Sampling { min: 24, chord: 0.001 };
        // small circles keep the minimum, large ones stay within the limit, just
        assert_eq!(s.at(0.1), 24);
        for r in [0.2, 1.0, 5.0, 50.0, 200.0] {
            let gap = |n: usize| r * (1.0 - (std::f64::consts::PI / n as f64).cos());
            let n = s.at(r);
            assert!(n > 24 && n.is_multiple_of(4) && gap(n) <= 0.001 + 1e-12 && gap(n - 4) > 0.001, "r {r}: {n}");
        }
        // bounded, and `min` is never reduced
        assert_eq!(s.at(1e12), Sampling::MAX);
        assert_eq!(Sampling { min: 2000, ..s }.at(1e12), 2000);
        for r in [0.0, -1.0, 1e-9, f64::NAN] {
            assert_eq!(s.at(r), 24, "{r}");
        }
        assert_eq!(Sampling::fixed(12).at(1e6), 12);
    }

    #[test]
    fn fillets() {
        // rounded square r=1 of side 4: area = 16 - (4 - pi)
        let sq = [([0., 0.], 1.0), ([4., 0.], 1.0), ([4., 4.], 1.0), ([0., 4.], 1.0)];
        let f = fillet(&sq, Sampling::fixed(256));
        let a = twice_signed_area(&f) / 2.0;
        assert!((a - (16.0 - (4.0 - std::f64::consts::PI))).abs() < 1e-3, "{a}");
        // concave corner (L shape inner corner) is rounded the other way
        let l = [([0., 0.], 0.), ([3., 0.], 0.), ([3., 1.], 0.), ([1., 1.], 0.5), ([1., 3.], 0.), ([0., 3.], 0.)];
        let fl = fillet(&l, Sampling::fixed(256));
        let al = twice_signed_area(&fl) / 2.0;
        assert!((al - (5.0 + 0.25 - std::f64::consts::PI * 0.0625)).abs() < 1e-3, "{al}");
    }

    #[test]
    fn delaunay_makes_strips() {
        // long thin rectangle with many points on top and bottom edges
        let mut pts: Vec<P2> = (0..=10).map(|i| [i as f64, 0.0]).collect();
        pts.extend((0..=10).rev().map(|i| [i as f64, 1.0]));
        let mut t = triangulate(&pts, &[]);
        let area0 = tri_area(&pts, &t);
        delaunay_flip(&pts, &mut t);
        assert!((tri_area(&pts, &t) - area0).abs() < 1e-12);
        assert!(t.iter().all(|t| cross(pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]) > 0.0));
        // every triangle spans at most one unit horizontally
        for tr in &t {
            let xs: Vec<f64> = tr.iter().map(|&i| pts[i as usize][0]).collect();
            let span = xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min);
            assert!(span <= 1.0 + 1e-12, "{span}");
        }
    }

    #[test]
    fn face_3d() {
        let mut m = Mesh::default();
        let q = [v3(0., 0., 1.), v3(0., 2., 1.), v3(0., 2., 3.), v3(0., 0., 3.)];
        triangulate_face(&q, &[], &mut m);
        assert_eq!(m.tri.len(), 2);
        assert!((m.area() - 4.0).abs() < 1e-12);
        let n = m.tri_normal(&m.tri[0]);
        assert!(n.x > 0.0, "orientation follows the loop");
    }

    /// Area of a triangulation with holes must equal outer minus holes.
    fn check_area(o: &[P2], h: &[Vec<P2>]) {
        let mut pts = o.to_vec();
        h.iter().for_each(|r| pts.extend_from_slice(r));
        let want = twice_signed_area(o).abs() / 2.0 - h.iter().map(|r| twice_signed_area(r).abs() / 2.0).sum::<f64>();
        let got = tri_area(&pts, &triangulate(o, h));
        assert!((got - want).abs() <= 1e-9 * want, "got {got} want {want}");
    }

    #[test]
    fn holes_bridged_along_shared_lines() {
        // Revit slab: three openings whose edges lie on common lines, one of
        // them flush with a reflex corner of the outline
        let o = [[-24493.4, -34423.4], [29236.6, -34423.4], [29236.6, 31411.6], [20894.1, 31411.6], [18436.6, 31411.6], [18436.6, -17564.4], [-13663.4, -17564.4], [-13663.4, 2435.1], [-15463.4, 2435.1], [-24463.4, 2435.1], [-24493.4, 2435.1]];
        let r = |x0: f64, x1: f64| vec![[x0, -20716.4], [x1, -20716.4], [x1, -23516.4], [x0, -23516.4]];
        check_area(&o, &[r(-11645.4, -3645.4), r(-613.3, 7404.6), r(10418.6, 18436.6)]);
    }

    #[test]
    fn stair_profile_with_vertices_on_the_nosing_line() {
        // sawtooth stringer: every inner step corner lies on one straight line
        let mut o = vec![[-296.468, -3922.482], [-296.468, -4195.577], [0.0, -4195.577], [0.0, -4012.777], [-1617.481, -1509.624], [-1884.680, -1509.624]];
        for k in 0..9 {
            let (x, y) = (-1884.680 + 176.468 * k as f64, -1737.720 - 273.095 * k as f64);
            o.push([x, y]);
            if k < 8 {
                o.push([x + 176.468, y]);
            }
        }
        check_area(&o, &[]);
    }
}
