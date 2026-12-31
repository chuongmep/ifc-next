//! The check of one pair of elements on their triangles.

use crate::bvh::CONTACT;
use crate::cache::ElementGeometry;
use crate::geo::{closest_on_segment, segment_triangle, triangle_crossings, Aabb};
use crate::rules::Kind;
use ifcnext::math::V3;

/// Where two elements clash: the distance, point and region of a [`crate::Clash`].
pub(crate) struct Contact {
    pub(crate) distance: f64,
    pub(crate) point: V3,
    pub(crate) region: Aabb,
}

impl Contact {
    /// An overlap `depth` deep.
    fn overlapping(depth: f64, region: Aabb) -> Contact {
        Contact { distance: -depth, point: region.center(), region }
    }
}

/// The clash of two elements as a test of this kind sees it, if any.
pub(crate) fn find_contact(a: &ElementGeometry, b: &ElementGeometry, kind: Kind, tolerance: f64) -> Option<Contact> {
    match kind {
        Kind::Duplicate => is_duplicate(a, b, tolerance).then(|| Contact { distance: 0.0, point: a.bounds.center(), region: a.bounds }),
        Kind::Hard => overlap_deeper_than(a, b, tolerance),
        Kind::Clearance => find_too_close(a, b, tolerance),
    }
}

fn overlap_deeper_than(a: &ElementGeometry, b: &ElementGeometry, tolerance: f64) -> Option<Contact> {
    overlap(a, b).filter(|(depth, _)| *depth > tolerance && is_real(a, b, tolerance)).map(|(depth, region)| Contact::overlapping(depth, region))
}

/// Elements that overlap, touch or leave a gap smaller than `tolerance`.
fn find_too_close(a: &ElementGeometry, b: &ElementGeometry, tolerance: f64) -> Option<Contact> {
    // an element inside another is closer than any gap, though its faces are not
    let nearest = if has_vertex_inside(a, b) || has_vertex_inside(b, a) {
        None
    } else {
        let nearest = a.bvh.distance(&b.bvh, tolerance);
        // nothing nearer than the tolerance: apart. Not so with a tolerance of
        // about 0: `distance` finds nothing below 0, so look for an overlap
        if nearest.is_none() && tolerance > CONTACT {
            return None;
        }
        nearest
    };
    if let Some((distance, p, q)) = nearest.filter(|(distance, _, _)| *distance > CONTACT) {
        return Some(Contact { distance, point: (p + q) * 0.5, region: Aabb::of(&[p, q]) });
    }
    // touching or overlapping: report the overlap, if any, like a hard clash
    overlap_deeper_than(a, b, 1e-6).or_else(|| nearest.map(|(_, p, _)| Contact { distance: 0.0, point: p, region: Aabb::of(&[p]) }))
}

/// Whether the first vertex of `inner` is inside `outer` (only a closed mesh has an inside).
fn has_vertex_inside(inner: &ElementGeometry, outer: &ElementGeometry) -> bool {
    let vertex = inner.vertices[0];
    outer.closed && outer.bounds.contains(vertex) && outer.bvh.inside(vertex)
}

/// How deep two elements overlap, and the region where they do; `None`
/// when they do not (touching faces give a depth of about 0).
///
/// The overlap is sampled by the points where the triangles of one cross
/// the other and by the vertices of each that lie inside the other (closed
/// meshes only). The depth is the overlap's thinnest extent over the normals
/// of the crossing faces and the three axes: the distance one element would
/// have to move to clear the other. A pipe through a wall gives the wall's
/// thickness, a beam pushed into a column how far it goes in, a roof cutting
/// a wall on a slope the roof's thickness, not the length of the cut.
fn overlap(a: &ElementGeometry, b: &ElementGeometry) -> Option<(f64, Aabb)> {
    if !a.bounds.overlaps(&b.bounds, 0.0) {
        return None;
    }
    // each thread keeps its sample buffer: in the browser every large allocation
    // takes the allocator's one lock, which threads checking pairs would queue on
    thread_local!(static PTS: std::cell::RefCell<Vec<V3>> = const { std::cell::RefCell::new(Vec::new()) });
    PTS.with(|pts| {
        let mut pts = pts.borrow_mut();
        pts.clear();
        let r = sample_overlap(a, b, &mut pts);
        if pts.capacity() > 1 << 16 {
            *pts = Vec::new();
        }
        r
    })
}

fn sample_overlap(a: &ElementGeometry, b: &ElementGeometry, pts: &mut Vec<V3>) -> Option<(f64, Aabb)> {
    let mut normals: Vec<V3> = vec![V3::X, V3::Y, V3::Z];
    a.bvh.pairs(&b.bvh, 0.0, |i, j| {
        let (t, u) = (&a.bvh.tris[i], &b.bvh.tris[j]);
        if triangle_crossings(t, u, pts) && normals.len() < 64 {
            for tri in [t, u] {
                if let Some(n) = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalized() {
                    if !normals.iter().any(|m| m.dot(n).abs() > 0.9995) {
                        normals.push(n);
                    }
                }
            }
        }
        pts.len() < 50_000
    });
    let common = a.bounds.intersect(&b.bounds, 0.0);
    let crossed = !pts.is_empty();
    for (from, into) in [(a, b), (b, a)] {
        if !into.closed {
            continue;
        }
        if !crossed {
            // no faces cross: the elements are apart, or one lies wholly inside
            // the other, which one of its vertices tells
            let Some(&v) = from.vertices.iter().find(|&&v| common.contains(v)) else { continue };
            if !into.bvh.inside(v) {
                continue;
            }
            let step = (from.vertices.len() / 256).max(1);
            pts.extend(from.vertices.iter().step_by(step).copied());
            continue;
        }
        // the vertices of each inside the other give the depth where faces cross:
        // a budget of inside tests per element, spread over its vertices in the overlap
        let inner = || from.vertices.iter().copied().filter(|&v| common.contains(v));
        let step = (inner().count() / 256).max(1);
        pts.extend(inner().step_by(step).filter(|&v| into.bvh.inside(v)));
    }
    if pts.is_empty() {
        return None;
    }
    let depth = normals.iter().map(|n| extent_along(pts, *n)).fold(f64::INFINITY, f64::min);
    Some((depth, Aabb::of(pts)))
}

/// Whether two elements that [`overlap`] share some space. What fits exactly into the notch
/// or hole of another touches its faces from all sides: the points where they touch reach as
/// far as those of an overlap, but nothing is inside both.
///
/// An edge that goes through a face, well away from the border of it, tells at once. Else the
/// space around the points where they meet is probed. A mesh with gaps has no inside, so
/// nothing can be said against its overlaps.
fn is_real(a: &ElementGeometry, b: &ElementGeometry, tolerance: f64) -> bool {
    /// Where to look from a point, in margins, in every order and with every sign: along no
    /// axis or diagonal, as faces often are.
    const TOWARDS: [[f64; 3]; 4] = [[1.05, 1.2, 1.35], [3.1, 3.7, 4.3], [0.4, 1.7, 2.3], [1.1, 4.3, 6.1]];
    const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    const PROBED: usize = 64;
    if !a.closed || !b.closed {
        return true;
    }
    let margin = (tolerance * 0.5).max(1e-5);
    let mut through = false;
    let mut met: Vec<V3> = Vec::new();
    a.bvh.pairs(&b.bvh, 0.0, |i, j| {
        let (t, u) = (&a.bvh.tris[i], &b.bvh.tris[j]);
        through = goes_through(t, u, margin) || goes_through(u, t, margin);
        if !through && met.len() < 50_000 {
            triangle_crossings(t, u, &mut met);
        }
        !through
    });
    if through {
        return true;
    }
    // a corner of one deep in the other, however thin that one is
    for (from, into) in [(a, b), (b, a)] {
        let inner = || from.vertices.iter().copied().filter(|&v| into.bounds.contains(v));
        let step = (inner().count() / PROBED).max(1);
        if inner().step_by(step).any(|v| into.bvh.inside(v) && !into.bvh.is_near(v, margin)) {
            return true;
        }
    }
    // half the tolerance from every face: a space thinner than the tolerance has no such point
    let common = a.bounds.intersect(&b.bounds, -margin);
    let in_both = |p: V3| common.contains(p) && [a, b].iter().all(|e| e.bvh.inside(p) && !e.bvh.is_near(p, margin));
    let near = a.bounds.intersect(&b.bounds, margin);
    met.extend(a.vertices.iter().chain(&b.vertices).filter(|&&v| near.contains(v)));
    met.sort_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)).then(p.z.total_cmp(&q.z)));
    met.dedup_by(|p, q| (*p - *q).len() < margin * 0.1);
    let step = (met.len() / PROBED).max(1);
    met.iter().step_by(step).any(|&p| {
        TOWARDS.iter().any(|towards| {
            ORDERS.iter().any(|order| {
                (0..8).any(|signs| {
                    let along = |axis: usize| towards[order[axis]] * margin * if signs >> axis & 1 == 0 { 1.0 } else { -1.0 };
                    in_both(p + V3 { x: along(0), y: along(1), z: along(2) })
                })
            })
        })
    })
}

/// Whether an edge of `t` goes through the triangle `u`: both of its ends are further than
/// `margin` from the plane, and it passes the edges of `u` at that distance.
fn goes_through(t: &[V3; 3], u: &[V3; 3], margin: f64) -> bool {
    let Some(n) = (u[1] - u[0]).cross(u[2] - u[0]).normalized() else { return false };
    let side = t.map(|p| (p - u[0]).dot(n));
    (0..3).any(|k| {
        let l = (k + 1) % 3;
        side[k].abs() > margin
            && side[l].abs() > margin
            && (side[k] > 0.0) != (side[l] > 0.0)
            && segment_triangle(t[k], t[l], u[0], u[1], u[2]).is_some_and(|x| (0..3).all(|e| (closest_on_segment(x, u[e], u[(e + 1) % 3]) - x).len() > margin))
    })
}

/// How far the points reach along `direction`.
fn extent_along(points: &[V3], direction: V3) -> f64 {
    let (lo, hi) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
        let d = p.dot(direction);
        (lo.min(d), hi.max(d))
    });
    hi - lo
}

/// The same shape in the same place: the same box and volume, and the surface
/// of each follows the other's (two ramps that rise in opposite directions
/// also have the same box and volume).
fn is_duplicate(a: &ElementGeometry, b: &ElementGeometry, tol: f64) -> bool {
    let close = |p: V3, q: V3| (p.x - q.x).abs() <= tol && (p.y - q.y).abs() <= tol && (p.z - q.z).abs() <= tol;
    if !close(a.bounds.lo, b.bounds.lo) || !close(a.bounds.hi, b.bounds.hi) {
        return false;
    }
    let (va, vb) = (a.volume, b.volume);
    if (va - vb).abs() > 0.01 * va.max(vb) + 1e-9 {
        return false;
    }
    // two copies may have a different number of segments along their curves: allow
    // what that changes, 1 % of the middle side (the thickness of a slab says
    // nothing of the curves in it, nor does the length of a pipe)
    let size = a.bounds.size();
    let mut sides = [size.x, size.y, size.z];
    sides.sort_by(f64::total_cmp);
    let limit = tol + 0.01 * sides[1];
    let follows = |from: &ElementGeometry, to: &ElementGeometry| {
        let step = (from.vertices.len() / 256).max(1);
        from.vertices.iter().step_by(step).all(|&v| to.bvh.is_near(v, limit))
    };
    follows(a, b) && follows(b, a)
}
