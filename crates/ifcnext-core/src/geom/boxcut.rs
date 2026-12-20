//! Exact fast path for the most common opening case: an axis-aligned box
//! host (a straight wall or slab in its object coordinates) cut by
//! axis-aligned box openings that all go through it along the same axis.
//!
//! The result is a 2D rectilinear difference on the plane across the
//! through-axis, traced into rings and extruded: caps triangulated with
//! [`triangulate`], one quad per ring edge on the sides. Caps and sides
//! share exactly the ring vertices, so the mesh is watertight without
//! T-junctions and has far fewer triangles than a BSP boolean.
//!
//! Anything else (non-box host or cutter, niches, mixed through-axes,
//! pinched outlines) returns [`Cut::Fallback`] and is left to the BSP.

use crate::math::V3;
use crate::mesh::Mesh;
use crate::tess::{twice_signed_area, triangulate, P2};

/// Outcome of [`subtract`].
#[derive(Debug)]
pub(crate) enum Cut {
    /// No cutter reaches the host: it is unchanged.
    Unchanged,
    /// The host minus the cutters (empty when they cover it entirely).
    Mesh(Mesh),
    /// Not a case this module handles exactly: use the BSP boolean.
    Fallback,
}

/// An opening's body part in host coordinates (welded, closed, outward).
#[derive(Clone)]
pub(crate) struct Cutter {
    pub mesh: Mesh,
    /// Its bounding box, or `None` for an empty mesh.
    pub(crate) bbox: Option<(V3, V3)>,
    /// Whether it is exactly its bounding box.
    pub(crate) is_box: bool,
}

impl Cutter {
    /// Classify `mesh` once, with coordinate tolerance `t`.
    pub fn new(mesh: Mesh, t: f64) -> Cutter {
        let bbox = mesh.bbox();
        let is_box = bbox.is_some_and(|b| is_aabb(&mesh, b, t));
        Cutter { mesh, bbox, is_box }
    }
}

fn arr(p: V3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// Whether the closed mesh `m` with bounding box `b` is that box: every
/// vertex is a box corner (within `t`) and it encloses the box's volume.
fn is_aabb(m: &Mesh, (lo, hi): (V3, V3), t: f64) -> bool {
    let (lo, hi) = (arr(lo), arr(hi));
    if (0..3).any(|a| hi[a] - lo[a] <= t) {
        return false;
    }
    let corner = |p: V3| arr(p).iter().enumerate().all(|(a, &c)| (c - lo[a]).abs() <= t || (c - hi[a]).abs() <= t);
    if !m.tri.iter().flatten().all(|&i| corner(m.pos[i as usize])) {
        return false;
    }
    let vol = (hi[0] - lo[0]) * (hi[1] - lo[1]) * (hi[2] - lo[2]);
    (m.volume() - vol).abs() <= 1e-9 * vol
}

/// More cutters than this on one part go to the BSP (bounds the grid).
const MAX_CUTTERS: usize = 512;

/// Subtract `cutters` from the closed, welded `host`, exactly, if the host
/// is an axis-aligned box and every cutter reaching into it is an
/// axis-aligned box through it along one common axis. `t` is the
/// coordinate tolerance (the part weld tolerance).
pub(crate) fn subtract(host: &Mesh, cutters: &[Cutter], t: f64) -> Cut {
    let Some(hb) = host.bbox() else { return Cut::Fallback };
    if !is_aabb(host, hb, t) || host.volume() <= 0.0 {
        return Cut::Fallback;
    }
    let (hlo, hhi) = (arr(hb.0), arr(hb.1));
    let mut rects: Vec<([f64; 3], [f64; 3])> = Vec::new();
    let mut axes = 0b111u8;
    for c in cutters {
        let Some((clo, chi)) = c.bbox else { continue };
        let (clo, chi) = (arr(clo), arr(chi));
        // only a positive-volume overlap counts as reaching the host
        if (0..3).any(|a| chi[a].min(hhi[a]) - clo[a].max(hlo[a]) <= t) {
            continue;
        }
        if !c.is_box {
            return Cut::Fallback;
        }
        let through = (0..3).filter(|&a| clo[a] <= hlo[a] + t && chi[a] >= hhi[a] - t).fold(0u8, |m, a| m | 1 << a);
        axes &= through;
        if axes == 0 {
            return Cut::Fallback;
        }
        rects.push((clo, chi));
    }
    if rects.is_empty() {
        return Cut::Unchanged;
    }
    if rects.len() > MAX_CUTTERS {
        return Cut::Fallback;
    }
    // through the thinnest host extent among the common axes
    let a = (0..3).filter(|&a| axes & 1 << a != 0).min_by(|&i, &j| (hhi[i] - hlo[i]).total_cmp(&(hhi[j] - hlo[j]))).unwrap();
    let (u, v) = ((a + 1) % 3, (a + 2) % 3);
    match difference([hlo[u], hlo[v]], [hhi[u], hhi[v]], rects.iter().map(|(lo, hi)| ([lo[u], lo[v]], [hi[u], hi[v]])), t) {
        Some(pieces) => extrude(&pieces, a, hlo[a], hhi[a]).map_or(Cut::Fallback, Cut::Mesh),
        None => Cut::Fallback,
    }
}

/// Sorted distinct coordinates: values within `t` of a kept one snap to it.
/// The host bounds come first so that they are always the kept values.
struct Axis(Vec<f64>);

impl Axis {
    fn new(lo: f64, hi: f64, mut vals: Vec<f64>, t: f64) -> Axis {
        vals.retain(|&x| x > lo + t && x < hi - t);
        vals.sort_by(f64::total_cmp);
        let mut out = vec![lo];
        for x in vals {
            if x - out[out.len() - 1] > t {
                out.push(x);
            }
        }
        out.push(hi);
        Axis(out)
    }
    /// Index of the grid line `x` (one of the values given to [`Axis::new`],
    /// or beyond the host range) snapped to.
    fn index(&self, x: f64, t: f64) -> usize {
        let last = self.0.len() - 1;
        if x >= self.0[last] - t {
            return last;
        }
        // the kept value starting x's cluster: the last one not above it
        self.0.partition_point(|&g| g <= x).saturating_sub(1)
    }
}

/// The cells between the grid lines of two axes: which are filled (part of
/// the cap). Cell `(i, j)` lies right of vertical line `i`, above horizontal line `j`.
struct Grid {
    xs: Axis,
    ys: Axis,
    /// Cells along x, and along y.
    nx: usize,
    ny: usize,
    filled: Vec<bool>,
}

impl Grid {
    /// The rectangle `[lo, hi]` minus `rects`.
    fn new(lo: P2, hi: P2, rects: impl Iterator<Item = (P2, P2)> + Clone, t: f64) -> Grid {
        let xs = Axis::new(lo[0], hi[0], rects.clone().flat_map(|(a, b)| [a[0], b[0]]).collect(), t);
        let ys = Axis::new(lo[1], hi[1], rects.clone().flat_map(|(a, b)| [a[1], b[1]]).collect(), t);
        let (nx, ny) = (xs.0.len() - 1, ys.0.len() - 1);
        let mut filled = vec![true; nx * ny];
        for (a, b) in rects {
            let (i0, i1, j0, j1) = (xs.index(a[0], t), xs.index(b[0], t), ys.index(a[1], t), ys.index(b[1], t));
            for j in j0..j1 {
                filled[j * nx + i0..j * nx + i1].fill(false);
            }
        }
        Grid { xs, ys, nx, ny, filled }
    }

    /// Whether the cell `(i, j)` is in the grid and filled.
    fn is_filled(&self, i: isize, j: isize) -> bool {
        i >= 0 && j >= 0 && (i as usize) < self.nx && (j as usize) < self.ny && self.filled[j as usize * self.nx + i as usize]
    }

    /// Number of the 4-connected component of each filled cell (`u32::MAX`
    /// for the others), and how many components there are.
    fn label_components(&self) -> (Vec<u32>, usize) {
        let mut comp = vec![u32::MAX; self.filled.len()];
        let mut ncomp = 0u32;
        for s in 0..comp.len() {
            if !self.filled[s] || comp[s] != u32::MAX {
                continue;
            }
            comp[s] = ncomp;
            let mut stack = vec![s];
            while let Some(c) = stack.pop() {
                let (i, j) = ((c % self.nx) as isize, (c / self.nx) as isize);
                for (di, dj) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (ni, nj) = (i + di, j + dj);
                    if !self.is_filled(ni, nj) {
                        continue;
                    }
                    let n = nj as usize * self.nx + ni as usize;
                    if comp[n] == u32::MAX {
                        comp[n] = ncomp;
                        stack.push(n);
                    }
                }
            }
            ncomp += 1;
        }
        (comp, ncomp as usize)
    }

    /// The outline of the filled cells, whose components are `comp`, or `None`
    /// when it pinches: a vertex with two outgoing edges.
    fn outline(&self, comp: &[u32]) -> Option<Outline> {
        let vx = self.nx + 1;
        let vid = |i: usize, j: usize| j * vx + i;
        let mut next = vec![u32::MAX; vx * (self.ny + 1)];
        let mut start_comp = vec![u32::MAX; next.len()];
        for j in 0..self.ny {
            for i in 0..self.nx {
                let cell = j * self.nx + i;
                if !self.filled[cell] {
                    continue;
                }
                let (ii, jj) = (i as isize, j as isize);
                let sides = [
                    (!self.is_filled(ii, jj - 1), vid(i, j), vid(i + 1, j)),
                    (!self.is_filled(ii + 1, jj), vid(i + 1, j), vid(i + 1, j + 1)),
                    (!self.is_filled(ii, jj + 1), vid(i + 1, j + 1), vid(i, j + 1)),
                    (!self.is_filled(ii - 1, jj), vid(i, j + 1), vid(i, j)),
                ];
                for (_, s, e) in sides.into_iter().filter(|&(open, ..)| open) {
                    if next[s] != u32::MAX {
                        return None;
                    }
                    next[s] = e as u32;
                    start_comp[s] = comp[cell];
                }
            }
        }
        Some(Outline { next, start_comp })
    }

    /// The corners of `ring`, a closed run of grid vertices: those where it
    /// changes direction.
    fn corners(&self, ring: &[usize]) -> Vec<P2> {
        let vx = self.nx + 1;
        let dir = |a: usize, b: usize| ((b % vx) as isize - (a % vx) as isize).signum() + 3 * ((b / vx) as isize - (a / vx) as isize).signum();
        let n = ring.len();
        (0..n)
            .filter(|&i| dir(ring[(i + n - 1) % n], ring[i]) != dir(ring[i], ring[(i + 1) % n]))
            .map(|i| [self.xs.0[ring[i] % vx], self.ys.0[ring[i] / vx]])
            .collect()
    }
}

/// The edges between grid vertices round the filled cells, which lie on their
/// left. One entry per vertex, `u32::MAX` where no edge starts.
struct Outline {
    /// The vertex the edge leads to.
    next: Vec<u32>,
    /// The component of the cell on its left.
    start_comp: Vec<u32>,
}

impl Outline {
    /// The vertices of the ring through `start`, marked in `seen`.
    fn ring(&self, start: usize, seen: &mut [bool]) -> Vec<usize> {
        let mut ring = vec![];
        let mut k = start;
        loop {
            seen[k] = true;
            ring.push(k);
            k = self.next[k] as usize;
            if k == start {
                return ring;
            }
        }
    }
}

/// A connected piece of the cap: outer ring (counter-clockwise) and holes
/// (clockwise), in 2D.
type Piece = (Vec<P2>, Vec<Vec<P2>>);

/// The rectangle `[lo, hi]` minus `rects` as pieces, or `None` when the
/// outline pinches (two pieces or holes touching at a corner).
fn difference(lo: P2, hi: P2, rects: impl Iterator<Item = (P2, P2)> + Clone, t: f64) -> Option<Vec<Piece>> {
    let grid = Grid::new(lo, hi, rects, t);
    let (comp, ncomp) = grid.label_components();
    if ncomp == 0 {
        return Some(vec![]);
    }
    let outline = grid.outline(&comp)?;
    let mut outer: Vec<Option<Vec<P2>>> = vec![None; ncomp];
    let mut holes: Vec<Vec<Vec<P2>>> = vec![vec![]; ncomp];
    let mut seen = vec![false; outline.next.len()];
    for s in 0..outline.next.len() {
        if outline.next[s] == u32::MAX || seen[s] {
            continue;
        }
        let pts = grid.corners(&outline.ring(s, &mut seen));
        let c = outline.start_comp[s] as usize;
        if twice_signed_area(&pts) > 0.0 {
            if outer[c].replace(pts).is_some() {
                return None;
            }
        } else {
            holes[c].push(pts);
        }
    }
    outer.into_iter().zip(holes).map(|(o, h)| o.map(|o| (o, h))).collect()
}

/// Extrude `pieces` (in the plane of the axes after `a`) from `lo` to `hi`
/// along axis `a`. `None` if a cap does not triangulate cleanly.
fn extrude(pieces: &[Piece], a: usize, lo: f64, hi: f64) -> Option<Mesh> {
    let (u, v) = ((a + 1) % 3, (a + 2) % 3);
    let at = |p: P2, h: f64| {
        let mut c = [0.0; 3];
        c[a] = h;
        c[u] = p[0];
        c[v] = p[1];
        V3 { x: c[0], y: c[1], z: c[2] }
    };
    let mut m = Mesh::default();
    for (outer, holes) in pieces {
        // vertex k of the concatenated rings is k*2 (bottom) and k*2+1 (top)
        let base = m.pos.len() as u32;
        let rings = std::iter::once(outer).chain(holes);
        for r in rings.clone() {
            for &p in r {
                m.add_vertex(at(p, lo));
                m.add_vertex(at(p, hi));
            }
        }
        let tris = triangulate(outer, holes);
        // the cap must cover exactly the piece's area, with no flipped triangle
        let all: Vec<P2> = rings.clone().flatten().copied().collect();
        let mut sum = 0.0;
        for t in &tris {
            let ar = twice_signed_area(&[all[t[0] as usize], all[t[1] as usize], all[t[2] as usize]]);
            if ar <= 0.0 {
                return None;
            }
            sum += ar;
        }
        let want = twice_signed_area(outer) - holes.iter().map(|h| twice_signed_area(h).abs()).sum::<f64>();
        if (sum - want).abs() > 1e-9 * want.abs() {
            return None;
        }
        for t in &tris {
            let [p, q, r] = t.map(|k| base + 2 * k);
            m.tri.push([p + 1, q + 1, r + 1]);
            m.tri.push([p, r, q]);
        }
        // side quads: each ring runs with the solid on its left
        let mut off = base;
        for r in rings {
            let n = r.len() as u32;
            for i in 0..n {
                let (p, q) = (off + 2 * i, off + 2 * ((i + 1) % n));
                m.tri.push([p, q, q + 1]);
                m.tri.push([p, q + 1, p + 1]);
            }
            off += 2 * n;
        }
    }
    (m.is_empty() || m.is_closed()).then_some(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{boolean, repair, BooleanOp};
    use crate::math::v3;

    const T: f64 = 1e-5;

    fn cutters(boxes: &[(V3, V3)]) -> Vec<Cutter> {
        boxes.iter().map(|&(a, b)| Cutter::new(Mesh::cuboid(a, b), T)).collect()
    }

    fn bsp(host: &Mesh, boxes: &[(V3, V3)]) -> Mesh {
        let mut m = host.clone();
        for &(a, b) in boxes {
            m = boolean(&m, &Mesh::cuboid(a, b), BooleanOp::Difference);
        }
        repair(&mut m);
        m
    }

    /// Fast path result, checked closed, against the expected volume and the BSP.
    fn check(host: &Mesh, boxes: &[(V3, V3)], vol: f64) -> Mesh {
        let Cut::Mesh(m) = subtract(host, &cutters(boxes), T) else { panic!("expected the fast path") };
        if vol == 0.0 {
            assert!(m.is_empty());
            return m;
        }
        assert!(m.is_closed());
        assert!((m.volume() - vol).abs() <= 1e-9 * vol, "{} vs {vol}", m.volume());
        let b = bsp(host, boxes).volume();
        assert!((b - vol).abs() <= 1e-6 * vol, "bsp {b} vs {vol}");
        m
    }

    fn wall() -> Mesh {
        Mesh::cuboid(V3::ZERO, v3(5., 0.2, 3.))
    }

    #[test]
    fn window_hole() {
        let m = check(&wall(), &[(v3(1., -1., 1.), v3(2., 1., 2.))], 3.0 - 0.2);
        // 2 caps with a hole (8 tris each) + 4 outer and 4 inner sides
        assert_eq!(m.tri.len(), 32);
        assert_eq!(m.pos.len(), 16);
    }

    #[test]
    fn door_notch_and_corner() {
        let m = check(&wall(), &[(v3(1., -1., -1.), v3(2., 1., 2.))], 3.0 - 0.4);
        assert_eq!(m.tri.len(), 2 * 6 + 2 * 8);
        check(&wall(), &[(v3(4., 0., -1.), v3(6., 0.2, 1.))], 3.0 - 0.2);
    }

    #[test]
    fn door_and_window() {
        let m = check(&wall(), &[(v3(1., -1., 0.), v3(2., 1., 2.1)), (v3(3., -1., 1.), v3(4.2, 1., 2.2))], 3.0 - 0.2 * 2.1 - 0.2 * 1.44);
        assert!(m.tri.len() <= 48, "{}", m.tri.len());
    }

    #[test]
    fn overlapping_and_splitting() {
        // two overlapping windows: union is an L shape
        check(&wall(), &[(v3(1., -1., 1.), v3(2., 1., 2.)), (v3(1.5, -1., 1.5), v3(2.5, 1., 2.5))], 3.0 - 0.2 * 1.75);
        // a full-height opening splits the wall in two pieces
        check(&wall(), &[(v3(2., -1., -1.), v3(3., 1., 4.))], 3.0 - 0.6);
        // identical openings
        check(&wall(), &[(v3(1., -1., 1.), v3(2., 1., 2.)), (v3(1., -1., 1.), v3(2., 1., 2.))], 3.0 - 0.2);
    }

    #[test]
    fn covering_and_disjoint() {
        check(&wall(), &[(v3(-1., -1., -1.), v3(6., 1., 4.))], 0.0);
        assert!(matches!(subtract(&wall(), &cutters(&[(v3(10., -1., 0.), v3(11., 1., 1.))]), T), Cut::Unchanged));
        // touching a face only
        assert!(matches!(subtract(&wall(), &cutters(&[(v3(5., -1., 0.), v3(6., 1., 1.))]), T), Cut::Unchanged));
    }

    #[test]
    fn slab_shaft() {
        let slab = Mesh::cuboid(V3::ZERO, v3(5., 5., 0.25));
        check(&slab, &[(v3(1., 1., -1.), v3(2., 3., 1.))], 6.25 - 0.5);
    }

    #[test]
    fn pinch_niche_and_mixed_fall_back() {
        // two holes touching at a corner
        let r = subtract(&wall(), &cutters(&[(v3(1., -1., 1.), v3(2., 1., 2.)), (v3(2., -1., 2.), v3(3., 1., 2.5))]), T);
        assert!(matches!(r, Cut::Fallback));
        // niche: not through
        assert!(matches!(subtract(&wall(), &cutters(&[(v3(1., 0.1, 1.), v3(2., 1., 2.))]), T), Cut::Fallback));
        // a window through Y and a cut through Z only
        let r = subtract(&wall(), &cutters(&[(v3(1., -1., 1.), v3(2., 1., 2.)), (v3(3., 0.05, -1.), v3(4., 0.15, 4.))]), T);
        assert!(matches!(r, Cut::Fallback));
        // rotated cutter
        let mut c = Mesh::cuboid(v3(-0.5, -1., -0.5), v3(0.5, 1., 0.5));
        c.transform(&crate::math::Transform::rotate(V3::ZERO, V3::Y, 0.3));
        c.transform(&crate::math::Transform::translate(v3(2., 0., 1.5)));
        assert!(matches!(subtract(&wall(), &[Cutter::new(c, T)], T), Cut::Fallback));
        // non-box host
        let mut l = bsp(&wall(), &[(v3(1., -1., 1.), v3(2., 1., 2.))]);
        l.weld(T);
        assert!(matches!(subtract(&l, &cutters(&[(v3(3., -1., 1.), v3(4., 1., 2.))]), T), Cut::Fallback));
    }

    #[test]
    fn island_in_a_ring_of_openings() {
        // four openings around a solid island: two pieces, one with a hole
        let o = [
            (v3(1., -1., 0.5), v3(4., 1., 1.)),
            (v3(1., -1., 2.), v3(4., 1., 2.5)),
            (v3(1., -1., 1.), v3(1.5, 1., 2.)),
            (v3(3.5, -1., 1.), v3(4., 1., 2.)),
        ];
        check(&wall(), &o, 3.0 - 0.2 * (1.5 + 1.5 + 0.5 + 0.5));
    }

    #[test]
    fn near_coincident_bounds_snap() {
        // opening bounds a hair off the wall faces and each other
        let o = [(v3(1., -1., -1e-7), v3(2., 1., 2.)), (v3(2. + 1e-7, -1., 1.), v3(3., 1., 2.))];
        let Cut::Mesh(m) = subtract(&wall(), &cutters(&o), T) else { panic!() };
        assert!(m.is_closed());
        assert!((m.volume() - (3.0 - 0.4 - 0.2)).abs() < 1e-6);
    }
}
