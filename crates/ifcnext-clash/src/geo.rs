//! Triangle geometry for the narrow phase: where an edge crosses a triangle,
//! closest points, and the distance between two triangles.

use ifcnext::math::{v3, V3};

/// Axis-aligned box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub lo: V3,
    pub hi: V3,
}

impl Aabb {
    /// The empty box (adding a point makes it that point).
    pub const EMPTY: Aabb = Aabb { lo: V3 { x: f64::INFINITY, y: f64::INFINITY, z: f64::INFINITY }, hi: V3 { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY, z: f64::NEG_INFINITY } };

    pub fn of(points: &[V3]) -> Aabb {
        points.iter().fold(Aabb::EMPTY, |b, &p| b.with(p))
    }
    #[inline]
    pub fn with(self, p: V3) -> Aabb {
        Aabb { lo: self.lo.min(p), hi: self.hi.max(p) }
    }
    #[inline]
    pub fn union(self, o: Aabb) -> Aabb {
        Aabb { lo: self.lo.min(o.lo), hi: self.hi.max(o.hi) }
    }
    pub fn is_empty(&self) -> bool {
        self.lo.x > self.hi.x
    }
    /// Whether the boxes, each grown by `pad`, overlap (touching counts).
    #[inline]
    pub fn overlaps(&self, o: &Aabb, pad: f64) -> bool {
        self.lo.x <= o.hi.x + pad && o.lo.x <= self.hi.x + pad && self.lo.y <= o.hi.y + pad && o.lo.y <= self.hi.y + pad && self.lo.z <= o.hi.z + pad && o.lo.z <= self.hi.z + pad
    }
    /// The common part, grown by `pad` (may be empty).
    pub fn intersect(&self, o: &Aabb, pad: f64) -> Aabb {
        let p = v3(pad, pad, pad);
        Aabb { lo: self.lo.max(o.lo) - p, hi: self.hi.min(o.hi) + p }
    }
    #[inline]
    pub fn contains(&self, p: V3) -> bool {
        p.x >= self.lo.x && p.x <= self.hi.x && p.y >= self.lo.y && p.y <= self.hi.y && p.z >= self.lo.z && p.z <= self.hi.z
    }
    pub fn size(&self) -> V3 {
        self.hi - self.lo
    }
    pub fn center(&self) -> V3 {
        (self.lo + self.hi) * 0.5
    }
    /// Distance between two boxes (0 when they overlap).
    pub fn distance(&self, o: &Aabb) -> f64 {
        let d = |a0: f64, a1: f64, b0: f64, b1: f64| (b0 - a1).max(a0 - b1).max(0.0);
        let v = v3(d(self.lo.x, self.hi.x, o.lo.x, o.hi.x), d(self.lo.y, self.hi.y, o.lo.y, o.hi.y), d(self.lo.z, self.hi.z, o.lo.z, o.hi.z));
        v.len()
    }
}

/// Where the segment `p`–`q` crosses triangle `a b c`, edges and ends
/// included (with a small tolerance). A segment lying in the triangle's
/// plane does not count: coplanar faces only touch.
pub fn segment_triangle(p: V3, q: V3, a: V3, b: V3, c: V3) -> Option<V3> {
    const EPS: f64 = 1e-9;
    let d = q - p;
    let e1 = b - a;
    let e2 = c - a;
    let h = d.cross(e2);
    let det = e1.dot(h);
    // parallel to the plane (relative test: the scale of the model varies)
    if det.abs() <= 1e-12 * d.len() * e1.len() * e2.len() {
        return None;
    }
    let inv = 1.0 / det;
    let s = p - a;
    let u = inv * s.dot(h);
    if !(-EPS..=1.0 + EPS).contains(&u) {
        return None;
    }
    let qv = s.cross(e1);
    let v = inv * d.dot(qv);
    if v < -EPS || u + v > 1.0 + EPS {
        return None;
    }
    let t = inv * e2.dot(qv);
    if !(-EPS..=1.0 + EPS).contains(&t) {
        return None;
    }
    Some(p + d * t)
}

/// Push the points where the edges of each triangle cross the other one.
/// Returns whether there was any.
pub fn triangle_crossings(t: &[V3; 3], u: &[V3; 3], out: &mut Vec<V3>) -> bool {
    let n = out.len();
    for k in 0..3 {
        if let Some(x) = segment_triangle(t[k], t[(k + 1) % 3], u[0], u[1], u[2]) {
            out.push(x);
        }
        if let Some(x) = segment_triangle(u[k], u[(k + 1) % 3], t[0], t[1], t[2]) {
            out.push(x);
        }
    }
    out.len() > n
}

/// A point where an edge of one triangle crosses the other, if any.
pub fn first_crossing(t: &[V3; 3], u: &[V3; 3]) -> Option<V3> {
    (0..3).find_map(|k| segment_triangle(t[k], t[(k + 1) % 3], u[0], u[1], u[2]).or_else(|| segment_triangle(u[k], u[(k + 1) % 3], t[0], t[1], t[2])))
}

/// Closest point of the segment `a`–`b` to `p`.
pub fn closest_on_segment(p: V3, a: V3, b: V3) -> V3 {
    let d = b - a;
    let l = d.dot(d);
    if l > 0.0 { a + d * ((p - a).dot(d) / l).clamp(0.0, 1.0) } else { a }
}

/// Closest point of triangle `a b c` to `p` (Ericson, Real-Time Collision Detection 5.1.5).
pub fn closest_on_triangle(p: V3, a: V3, b: V3, c: V3) -> V3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

/// Closest points of segments `p1 q1` and `p2 q2` (Ericson 5.1.9).
pub fn closest_segments(p1: V3, q1: V3, p2: V3, q2: V3) -> (V3, V3) {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);
    const EPS: f64 = 1e-18;
    let (s, t);
    if a <= EPS && e <= EPS {
        return (p1, p2);
    }
    if a <= EPS {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = d1.dot(r);
        if e <= EPS {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let s0 = if denom > EPS { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            } else {
                t = t0;
                s = s0;
            }
        }
    }
    (p1 + d1 * s, p2 + d2 * t)
}

/// Distance between two triangles and a closest pair of points; 0 when they cross.
pub fn triangle_distance(t: &[V3; 3], u: &[V3; 3]) -> (f64, V3, V3) {
    if let Some(x) = first_crossing(t, u) {
        return (0.0, x, x);
    }
    let mut best = (f64::INFINITY, t[0], u[0]);
    let mut try_pair = |a: V3, b: V3| {
        let d = (a - b).len();
        if d < best.0 {
            best = (d, a, b);
        }
    };
    for k in 0..3 {
        try_pair(t[k], closest_on_triangle(t[k], u[0], u[1], u[2]));
        try_pair(closest_on_triangle(u[k], t[0], t[1], t[2]), u[k]);
        for j in 0..3 {
            let (a, b) = closest_segments(t[k], t[(k + 1) % 3], u[j], u[(j + 1) % 3]);
            try_pair(a, b);
        }
    }
    best
}

/// Whether the ray from `o` along `d` hits triangle `a b c` at a parameter > 0.
#[inline]
pub fn ray_hits(o: V3, d: V3, a: V3, b: V3, c: V3) -> bool {
    let e1 = b - a;
    let e2 = c - a;
    let h = d.cross(e2);
    let det = e1.dot(h);
    if det.abs() < 1e-14 {
        return false;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = inv * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let q = s.cross(e1);
    let v = inv * d.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    inv * e2.dot(q) > 1e-12
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> V3 {
        v3(x, y, z)
    }

    #[test]
    fn crossing_triangles_give_points_and_parallel_ones_do_not() {
        let t = [v(0., 0., 0.), v(2., 0., 0.), v(0., 2., 0.)];
        let crossing = [v(0.5, 0.5, -1.), v(0.5, 0.5, 1.), v(1.5, 0.5, 0.)];
        let mut pts = vec![];
        assert!(triangle_crossings(&t, &crossing, &mut pts));
        assert!(pts.iter().all(|p| p.z.abs() < 1e-9));
        let above = [v(0., 0., 1.), v(2., 0., 1.), v(0., 2., 1.)];
        assert!(!triangle_crossings(&t, &above, &mut pts.clone()));
        let coplanar = [v(0.2, 0.2, 0.), v(1., 0.2, 0.), v(0.2, 1., 0.)];
        assert!(!triangle_crossings(&t, &coplanar, &mut vec![]));
    }

    #[test]
    fn triangle_distance_is_the_gap() {
        let t = [v(0., 0., 0.), v(1., 0., 0.), v(0., 1., 0.)];
        let u = [v(0., 0., 0.3), v(1., 0., 0.3), v(0., 1., 0.3)];
        assert!((triangle_distance(&t, &u).0 - 0.3).abs() < 1e-12);
        // edge to edge, skew
        let w = [v(2., -1., 0.5), v(2., 1., 0.5), v(3., 0., 0.5)];
        let (d, _, _) = triangle_distance(&t, &w);
        assert!((d - (1.0f64 + 0.25).sqrt()).abs() < 1e-9, "{d}");
    }

    #[test]
    fn box_distance_and_overlap() {
        let a = Aabb { lo: v(0., 0., 0.), hi: v(1., 1., 1.) };
        let b = Aabb { lo: v(1.5, 0., 0.), hi: v(2., 1., 1.) };
        assert!((a.distance(&b) - 0.5).abs() < 1e-12);
        assert!(!a.overlaps(&b, 0.4));
        assert!(a.overlaps(&b, 0.5));
    }
}
