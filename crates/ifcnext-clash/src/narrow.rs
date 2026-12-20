//! The check of one pair of elements on their triangles.

use crate::cache::ElementGeometry;
use crate::geo::{triangle_crossings, Aabb};
use ifcnext::math::V3;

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
pub(crate) fn overlap(a: &ElementGeometry, b: &ElementGeometry) -> Option<(f64, Aabb)> {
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
                if let Some(n) = (tri[1] - tri[0]).cross(tri[2] - tri[0]).norm() {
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
    let depth = normals
        .iter()
        .map(|n| {
            let (lo, hi) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                let d = p.dot(*n);
                (lo.min(d), hi.max(d))
            });
            hi - lo
        })
        .fold(f64::INFINITY, f64::min);
    Some((depth, Aabb::of(pts)))
}

pub(crate) fn is_duplicate(a: &ElementGeometry, b: &ElementGeometry, tol: f64) -> bool {
    let close = |p: V3, q: V3| (p.x - q.x).abs() <= tol && (p.y - q.y).abs() <= tol && (p.z - q.z).abs() <= tol;
    if !close(a.bounds.lo, b.bounds.lo) || !close(a.bounds.hi, b.bounds.hi) {
        return false;
    }
    let (va, vb) = (a.volume, b.volume);
    (va - vb).abs() <= 0.01 * va.max(vb) + 1e-9
}
