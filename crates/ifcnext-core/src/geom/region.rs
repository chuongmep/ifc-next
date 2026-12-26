//! Profiles whose rings cross themselves, or whose holes touch or cross each
//! other or the outline: the region they leave, as simple outlines that can be
//! triangulated.

use super::profile::Profile;
use crate::math::V3;
use crate::mesh::Mesh;
use crate::tess::{self, twice_signed_area, P2};
use crate::FxMap;

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn dist(a: P2, b: P2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Lowest and highest corner of `pts`.
fn bounds(pts: &[P2]) -> (P2, P2) {
    pts.iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]))
}

fn apart(a: (P2, P2), b: (P2, P2), eps: f64) -> bool {
    (0..2).any(|k| a.0[k] > b.1[k] + eps || b.0[k] > a.1[k] + eps)
}

fn edges(ring: &[P2]) -> impl Iterator<Item = (P2, P2)> + Clone + '_ {
    ring.iter().copied().zip(ring.iter().copied().cycle().skip(1))
}

/// How far along `a`-`b` (0 to 1) the point `p` is, when it is within `eps` of it.
fn along(p: P2, a: P2, b: P2, eps: f64) -> Option<f64> {
    let d = sub(b, a);
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-300)).clamp(0.0, 1.0);
    (dist(p, [a[0] + d[0] * t, a[1] + d[1] * t]) <= eps).then_some(t)
}

/// Where `a`-`b` crosses `p`-`q`, as a fraction of each.
fn crossing(a: P2, b: P2, p: P2, q: P2) -> Option<(f64, f64)> {
    let (d, e) = (sub(b, a), sub(q, p));
    let den = cross(d, e);
    if den == 0.0 {
        return None;
    }
    let (s, t) = (cross(sub(p, a), e) / den, cross(sub(p, a), d) / den);
    ((0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t)).then_some((s, t))
}

fn meet(a: P2, b: P2, p: P2, q: P2, eps: f64) -> bool {
    crossing(a, b, p, q).is_some() || along(p, a, b, eps).is_some() || along(q, a, b, eps).is_some() || along(a, p, q, eps).is_some() || along(b, p, q, eps).is_some()
}

/// Even-odd point in polygon test.
pub(super) fn inside(p: P2, ring: &[P2]) -> bool {
    edges(ring).filter(|(a, b)| (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])).count() % 2 == 1
}

/// Whether `p` is inside a ring that may cross itself: also where the ring runs
/// round it twice, which an even-odd test takes for a hole.
fn enclosed(p: P2, ring: &[P2]) -> bool {
    let turns: i64 = edges(ring)
        .filter(|(a, b)| (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]))
        .map(|(a, b)| if b[1] > a[1] { 1 } else { -1 })
        .sum();
    turns != 0
}

/// Whether two edges of `ring` that do not follow each other touch or cross.
fn meets_itself(ring: &[P2], eps: f64) -> bool {
    if ring.len() < 4 {
        return false;
    }
    let (lo, hi) = bounds(ring);
    // along the longer side, where fewer edges are beside each other
    let k = usize::from(hi[1] - lo[1] > hi[0] - lo[0]);
    let mut sorted: Vec<(usize, P2, P2)> = edges(ring).enumerate().map(|(i, (a, b))| (i, a, b)).collect();
    sorted.sort_by(|x, y| x.1[k].min(x.2[k]).total_cmp(&y.1[k].min(y.2[k])));
    sorted.iter().enumerate().any(|(n, &(i, a, b))| {
        let end = a[k].max(b[k]) + eps;
        let next = |i: usize, j: usize| (i + 1) % ring.len() == j;
        sorted[n + 1..].iter().take_while(|(_, c, d)| c[k].min(d[k]) <= end).any(|&(j, c, d)| !next(i, j) && !next(j, i) && !apart(bounds(&[a, b]), bounds(&[c, d]), eps) && meet(a, b, c, d, eps))
    })
}

/// Whether rings `a` and `b` (with their bounds) touch or cross.
fn rings_meet(a: &[P2], b: &[P2], box_a: (P2, P2), box_b: (P2, P2), eps: f64) -> bool {
    if apart(box_a, box_b, eps) {
        return false;
    }
    let near: Vec<(P2, P2)> = edges(a).filter(|(p, q)| !apart(bounds(&[*p, *q]), box_b, eps)).collect();
    !near.is_empty() && edges(b).any(|(p, q)| {
        let e = bounds(&[p, q]);
        near.iter().any(|(a, b)| !apart(bounds(&[*a, *b]), e, eps) && meet(*a, *b, p, q, eps))
    })
}

/// Whether no ring of `p` meets itself, and every hole lies free inside the
/// outline, clear of the others.
fn is_simple(p: &Profile, eps: f64) -> bool {
    if p.rings().any(|r| meets_itself(r, eps)) {
        return false;
    }
    let outer = bounds(&p.outer);
    let boxes: Vec<_> = p.holes.iter().map(|h| bounds(h)).collect();
    p.holes.iter().enumerate().all(|(i, h)| {
        !rings_meet(&p.outer, h, outer, boxes[i], eps)
            && inside(h[0], &p.outer)
            && (0..i).all(|j| apart(boxes[i], boxes[j], eps) || !(rings_meet(&p.holes[j], h, boxes[j], boxes[i], eps) || inside(h[0], &p.holes[j]) || inside(p.holes[j][0], h)))
    })
}

/// Points, those within `eps` of each other taken as one.
struct Points {
    eps: f64,
    at: Vec<P2>,
    cells: FxMap<(i64, i64), Vec<usize>>,
}

impl Points {
    fn id(&mut self, p: P2) -> usize {
        let cell = [p[0], p[1]].map(|x| (x / self.eps).floor() as i64);
        for dx in -1..=1 {
            for dy in -1..=1 {
                let near = self.cells.get(&(cell[0].saturating_add(dx), cell[1].saturating_add(dy)));
                if let Some(i) = near.into_iter().flatten().find(|i| dist(self.at[**i], p) <= self.eps) {
                    return *i;
                }
            }
        }
        self.at.push(p);
        self.cells.entry((cell[0], cell[1])).or_default().push(self.at.len() - 1);
        self.at.len() - 1
    }
}

/// The rings of `p` as numbers of points, with a point wherever two edges meet.
fn noded(p: &Profile, eps: f64) -> (Vec<P2>, Vec<Vec<usize>>) {
    let mut points = Points { eps, at: vec![], cells: FxMap::default() };
    let all: Vec<(P2, P2)> = p.rings().flat_map(|r| edges(r)).collect();
    // the points on each edge, by how far along it they are
    let mut on: Vec<Vec<(f64, usize)>> = all.iter().map(|(a, b)| vec![(0.0, points.id(*a)), (1.0, points.id(*b))]).collect();
    let boxes: Vec<_> = all.iter().map(|(a, b)| bounds(&[*a, *b])).collect();
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by(|i, j| boxes[*i].0[0].total_cmp(&boxes[*j].0[0]));
    for (n, &i) in order.iter().enumerate() {
        for &j in order[n + 1..].iter().take_while(|j| boxes[**j].0[0] <= boxes[i].1[0] + eps) {
            if apart(boxes[i], boxes[j], eps) {
                continue;
            }
            let ((a, b), (c, d)) = (all[i], all[j]);
            let mut touches = false;
            for (edge, ends, (x, y)) in [(i, [c, d], (a, b)), (j, [a, b], (c, d))] {
                for end in ends {
                    if let Some(t) = along(end, x, y, eps) {
                        on[edge].push((t, points.id(end)));
                        touches = true;
                    }
                }
            }
            if let Some((s, t)) = crossing(a, b, c, d).filter(|_| !touches) {
                let id = points.id([a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s]);
                on[i].push((s, id));
                on[j].push((t, id));
            }
        }
    }
    let mut on = on.into_iter();
    let rings = p
        .rings()
        .map(|r| {
            let mut ring: Vec<usize> = vec![];
            for mut stops in on.by_ref().take(r.len()) {
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (_, id) in stops {
                    if ring.last() != Some(&id) {
                        ring.push(id);
                    }
                }
            }
            while ring.len() > 1 && ring.first() == ring.last() {
                ring.pop();
            }
            ring
        })
        .collect();
    (points.at, rings)
}

/// The boundary of the region inside the first of `rings` and outside the
/// others: loops with the region on their left. Two parts of the region that
/// only share a point get a loop each, two holes that do are one loop.
fn boundary(at: &[P2], rings: &[Vec<usize>]) -> Option<Vec<Vec<P2>>> {
    let shapes: Vec<Vec<P2>> = rings.iter().map(|r| r.iter().map(|i| at[*i]).collect()).collect();
    let solid = |p: P2| enclosed(p, &shapes[0]) && !shapes[1..].iter().any(|h| enclosed(p, h));
    let mut seen = crate::FxMap::default();
    let mut from: FxMap<usize, Vec<usize>> = FxMap::default();
    let mut count = 0;
    for r in rings {
        for (k, &i) in r.iter().enumerate() {
            let j = r[(k + 1) % r.len()];
            if i == j || seen.insert((i.min(j), i.max(j)), ()).is_some() {
                continue;
            }
            let (a, b) = (at[i], at[j]);
            let (mid, d) = ([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], sub(b, a));
            let side = |s: f64| solid([mid[0] - d[1] * s, mid[1] + d[0] * s]);
            match (side(1e-6), side(-1e-6)) {
                (true, false) => from.entry(i).or_default().push(j),
                (false, true) => from.entry(j).or_default().push(i),
                _ => continue,
            }
            count += 1;
        }
    }
    let mut starts: Vec<usize> = from.keys().copied().collect();
    starts.sort_unstable();
    let mut out = vec![];
    for start in starts {
        while let Some(first) = from.get_mut(&start).and_then(Vec::pop) {
            count -= 1;
            let (mut ring, mut last, mut now) = (vec![at[start]], start, first);
            while now != start || !closes(at, &from, last, start, first) {
                ring.push(at[now]);
                let back = sub(at[last], at[now]);
                let next = from.get_mut(&now).filter(|n| !n.is_empty())?;
                let best = (0..next.len()).min_by(|x, y| clockwise(back, sub(at[next[*x]], at[now])).total_cmp(&clockwise(back, sub(at[next[*y]], at[now]))))?;
                (last, now) = (now, next.swap_remove(best));
                count -= 1;
            }
            out.push(ring);
        }
    }
    (count == 0).then_some(out)
}

/// The angle clockwise from `a` to `b`, above 0 up to a full turn.
fn clockwise(a: P2, b: P2) -> f64 {
    let t = -cross(a, b).atan2(a[0] * b[0] + a[1] * b[1]);
    if t <= 0.0 { t + std::f64::consts::TAU } else { t }
}

/// Whether a loop back at its `start` from `last` goes on with its first edge
/// rather than with another one that leaves there.
fn closes(at: &[P2], from: &FxMap<usize, Vec<usize>>, last: usize, start: usize, first: usize) -> bool {
    let turn = |to: usize| clockwise(sub(at[last], at[start]), sub(at[to], at[start]));
    from.get(&start).is_none_or(|n| n.iter().all(|to| turn(first) <= turn(*to)))
}

/// `p` without what its holes take away, when a ring crosses itself or the holes
/// touch or cross each other or the outline; otherwise `p` itself. `p` is normalised.
pub(super) fn resolve(p: Profile, eps: f64) -> Vec<Profile> {
    if p.open || is_simple(&p, eps) {
        return vec![p];
    }
    left(&p, eps).unwrap_or_else(|| vec![p])
}

/// The region that `p` leaves, as outlines that do not cross; `None` when its
/// boundary cannot be followed.
fn left(p: &Profile, eps: f64) -> Option<Vec<Profile>> {
    let (at, rings) = noded(p, eps);
    let loops = boundary(&at, &rings)?;
    let length = |r: &[P2]| edges(r).map(|(a, b)| dist(a, b)).sum::<f64>();
    // what is thinner than the tolerance is nothing
    let loops = loops.into_iter().filter(|r| r.len() >= 3 && twice_signed_area(r).abs() > eps * length(r));
    let (mut outers, holes): (Vec<_>, Vec<_>) = loops.partition(|r| twice_signed_area(r) > 0.0);
    outers.sort_by(|a, b| twice_signed_area(a).total_cmp(&twice_signed_area(b)));
    let mut out: Vec<Profile> = outers.into_iter().map(Profile::new).collect();
    for h in holes {
        // the smallest outline round it
        if let Some(o) = out.iter_mut().find(|o| h.iter().any(|q| !o.outer.contains(q) && inside(*q, &o.outer))) {
            o.holes.push(h);
        }
    }
    Some(out)
}

/// Whether the 3D outline of `n` corners `at(0..n)` is seen at once not to cross itself: it
/// has up to four corners and turns to the same side at each.
fn is_plain(n: usize, at: impl Fn(usize) -> V3) -> bool {
    if n > 4 {
        return false;
    }
    let turn = |i: usize| (at((i + 1) % n) - at(i)).cross(at((i + 2) % n) - at((i + 1) % n));
    let first = turn(0);
    n <= 3 || (1..n).all(|i| turn(i).dot(first) > 0.0)
}

/// The face's normal; that of its widest corner when the parts of a bow tie cancel out.
fn normal(outer: &[V3]) -> Option<V3> {
    let corner = |w: &[V3]| (w[0] - outer[0]).cross(w[1] - outer[0]);
    let widest = || outer.windows(2).map(corner).max_by(|a, b| a.len().total_cmp(&b.len())).and_then(V3::normalized);
    tess::polygon_normal(outer).normalized().or_else(widest)
}

/// Triangulate a planar 3D face as [`tess::triangulate_face`] does, also when its
/// outline crosses itself or its holes cross each other or the outline: what lies in a
/// hole is left out, and nothing is covered twice.
pub(super) fn face(outer: &[V3], holes: &[Vec<V3>], eps: f64, out: &mut Mesh) {
    let (points, first) = (out.pos.len(), out.tri.len());
    tess::triangulate_face(outer, holes, out);
    let holes: Vec<&[V3]> = holes.iter().map(Vec::as_slice).filter(|h| h.len() >= 3).collect();
    if holes.is_empty() && is_plain(outer.len(), |i| outer[i]) {
        return;
    }
    let Some(n) = normal(outer) else { return };
    let area = |[a, b, c]: [V3; 3]| (b - a).cross(c - a).dot(n).abs() / 2.0;
    let got: f64 = out.tri[first..].iter().map(|t| area(t.map(|i| out.pos[i as usize]))).sum();
    let length: f64 = std::iter::once(&outer).chain(&holes).flat_map(|r| r.iter().zip(r.iter().cycle().skip(1))).map(|(a, b)| (*b - *a).len()).sum();
    // the triangles fill the outline less the holes: no two holes lie over each other
    let ring = |r: &[V3]| tess::polygon_normal(r).dot(n).abs() / 2.0;
    let fits = |want: f64| (want - got).abs() <= eps * length;
    if !holes.is_empty() && fits(ring(outer) - holes.iter().map(|h| ring(h)).sum::<f64>()) {
        return;
    }
    let u = n.any_perp();
    let v = n.cross(u);
    let flat = |r: &[V3]| -> Vec<P2> { r.iter().map(|p| [p.dot(u), p.dot(v)]).collect() };
    let p = Profile { holes: holes.iter().map(|h| flat(h)).collect(), ..Profile::new(flat(outer)) };
    if holes.is_empty() && tess::is_convex_ring(&p.outer) || is_simple(&p, eps) {
        return;
    }
    // rings that only touch are triangulated well as they are, without new corners
    let parts = left(&p, eps).unwrap_or_default();
    if parts.is_empty() || fits(parts.iter().map(Profile::area).sum()) {
        return;
    }
    out.pos.truncate(points);
    out.tri.truncate(first);
    // the corners of the parts are those of the rings, or lie on their edges
    let rings: Vec<(&[V3], &Vec<P2>)> = std::iter::once(outer).chain(holes).zip(p.rings()).collect();
    let corners: FxMap<[u64; 2], V3> = rings.iter().flat_map(|(r, f)| f.iter().map(|q| q.map(f64::to_bits)).zip(r.iter().copied())).collect();
    let on_edge = |q: P2| {
        rings.iter().find_map(|(r, f)| edges(f).enumerate().find_map(|(i, (a, b))| along(q, a, b, eps).map(|t| r[i].lerp(r[(i + 1) % r.len()], t))))
    };
    let lift = |q: P2| corners.get(&q.map(f64::to_bits)).copied().or_else(|| on_edge(q)).unwrap_or_else(|| u * q[0] + v * q[1] + n * outer[0].dot(n));
    for part in parts {
        let b = out.pos.len() as u32;
        out.tri.extend(tess::triangulate(&part.outer, &part.holes).into_iter().map(|t| t.map(|i| i + b)));
        out.pos.extend(part.rings().flatten().map(|q| lift(*q)));
    }
}

/// [`face`] for a face without holes over points of `m`, when its outline meets itself;
/// `false` (and nothing done) for all others, which can share those points.
pub(super) fn indexed_face(ring: &[u32], eps: f64, m: &mut Mesh) -> bool {
    let at = |i: usize| m.pos[ring[i] as usize];
    if is_plain(ring.len(), at) {
        return false;
    }
    let outer: Vec<V3> = (0..ring.len()).map(at).collect();
    let Some(n) = normal(&outer) else { return false };
    let u = n.any_perp();
    let v = n.cross(u);
    let flat: Vec<P2> = outer.iter().map(|p| [p.dot(u), p.dot(v)]).collect();
    if tess::is_convex_ring(&flat) || !meets_itself(&flat, eps) {
        return false;
    }
    face(&outer, &[], eps, m);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, s: f64) -> Vec<P2> {
        vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]]
    }

    /// The parts left of a 1 by 1 square, checked against their triangles.
    fn square_without(holes: Vec<Vec<P2>>) -> Vec<Profile> {
        let mut p = Profile { holes, ..Profile::new(square(0.0, 0.0, 1.0)) };
        assert!(p.normalize(1e-6));
        let out = resolve(p, 1e-6);
        for p in &out {
            let pts: Vec<P2> = p.rings().flatten().copied().collect();
            let t = crate::tess::triangulate(&p.outer, &p.holes);
            let area: f64 = t.iter().map(|t| twice_signed_area(&t.map(|i| pts[i as usize])) / 2.0).sum();
            assert!((area - p.area()).abs() < 1e-9, "{area} of {}", p.area());
        }
        out
    }

    fn area(p: &[Profile]) -> f64 {
        p.iter().map(Profile::area).sum()
    }

    #[test]
    fn free_holes_stay_as_they_are() {
        let p = square_without(vec![square(0.1, 0.1, 0.2), square(0.5, 0.5, 0.2)]);
        assert_eq!((p.len(), p[0].holes.len(), p[0].outer.len()), (1, 2, 4));
    }

    #[test]
    fn holes_that_meet() {
        // overlapping, sharing a corner, sharing part of a side, the same twice, one in the other
        for (b, s, want) in [(0.4, 0.4, 0.28), (0.6, 0.2, 0.2), (0.2, 0.4, 0.16), (0.3, 0.1, 0.16)] {
            let p = square_without(vec![square(0.2, 0.2, 0.4), square(b, b, s)]);
            assert_eq!((p.len(), p[0].holes.len()), (1, 1), "{b}");
            assert!((area(&p) - (1.0 - want)).abs() < 1e-9, "{b}: {}", area(&p));
        }
        let p = square_without(vec![square(0.2, 0.2, 0.3), square(0.5, 0.3, 0.3)]);
        assert!((area(&p) - 0.82).abs() < 1e-9 && p[0].holes.len() == 1);
    }

    #[test]
    fn holes_that_meet_the_outline() {
        // over a side, over a corner, along a side, touching a side with a corner
        for (h, want) in [(square(0.8, 0.4, 0.4), 0.92), (square(0.9, 0.9, 0.4), 0.99), (square(0.0, 0.3, 0.2), 0.96), (vec![[0.0, 0.5], [0.2, 0.4], [0.2, 0.6]], 0.98)] {
            let p = square_without(vec![h]);
            assert!(p.len() == 1 && p[0].holes.is_empty());
            assert!((area(&p) - want).abs() < 1e-9, "{}", area(&p));
        }
        // right across: two parts; all of it: nothing
        let p = square_without(vec![vec![[-1.0, 0.4], [2.0, 0.4], [2.0, 0.6], [-1.0, 0.6]]]);
        assert!(p.len() == 2 && (area(&p) - 0.8).abs() < 1e-9);
        assert!(square_without(vec![square(-1.0, -1.0, 3.0)]).is_empty());
        // outside: nothing to take away
        assert!((area(&square_without(vec![square(2.0, 0.0, 1.0)])) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn outlines_that_cross_themselves() {
        let parts = |outer: Vec<P2>| {
            let mut p = Profile::new(outer);
            assert!(p.normalize(1e-6));
            let out = resolve(p, 1e-6);
            (out.len(), out.iter().map(|p| p.holes.len()).sum::<usize>(), (area(&out) * 1e9).round() / 1e9)
        };
        // a bow tie is two triangles, also with a corner where it crosses
        assert_eq!(parts(vec![[0.0, 0.0], [2.0, 2.0], [2.0, 0.0], [0.0, 2.0]]), (2, 0, 2.0));
        assert_eq!(parts(vec![[0.0, 0.0], [1.0, 1.0], [2.0, 2.0], [2.0, 0.0], [0.0, 2.0]]), (2, 0, 2.0));
        // a strip whose ends overlap, all round a square: the overlap is no hole, the square is
        let strip = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0], [0.0, -1.0], [1.0, -1.0], [1.0, 3.0], [3.0, 3.0], [3.0, 1.0], [0.0, 1.0]];
        assert_eq!(parts(strip), (1, 1, 13.0));
        // no crossing: as it is
        assert_eq!(parts(vec![[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [1.0, 1.0], [1.0, 4.0], [0.0, 4.0]]), (1, 0, 7.0));
    }

    #[test]
    fn a_ring_of_holes_leaves_an_island() {
        let bar = |x: f64, y: f64, a: f64, b: f64| vec![[x, y], [x + a, y], [x + a, y + b], [x, y + b]];
        let p = square_without(vec![bar(0.2, 0.2, 0.6, 0.1), bar(0.2, 0.7, 0.6, 0.1), bar(0.2, 0.2, 0.1, 0.6), bar(0.7, 0.2, 0.1, 0.6)]);
        assert_eq!(p.len(), 2);
        assert!((area(&p) - (1.0 - 0.36 + 0.16)).abs() < 1e-9);
    }
}
