//! Faces on curved surfaces: spheres, tori, surfaces of revolution and of
//! linear extrusion, and (rational) B-spline surfaces.
//!
//! A face is triangulated in the parameters of its surface. The loops that
//! bound it are unrolled there (through the seam of a closed surface and
//! through its poles), points are added between them where the surface bends,
//! and the triangles are lifted back. The loops' own points are kept as they
//! are, so that faces that share an edge stay sewn.
//!
//! Along each parameter the surface is divided by `lines`, close enough for
//! the chord tolerance; all plane geometry is done in *line numbers* (2.5 is
//! half way between lines 2 and 3), where the cells are unit squares however
//! the parameters are scaled.

use super::delaunay::Triangulation;
use crate::math::{v3, Transform, V3};
use crate::mesh::Mesh;
use crate::tess::{twice_signed_area, triangulate, Sampling, P2};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Most lines along one parameter of a surface.
const LINES_MAX: usize = 256;

/// Why a face could not be built on its surface.
pub(super) type Failure = &'static str;

/// One parameter of a surface.
#[derive(Clone, Debug)]
struct Axis {
    /// Increasing; the first and the last are the ends of the domain (of one period).
    lines: Vec<f64>,
    /// The surface closes on itself: the last line is the first again.
    periodic: bool,
    /// It goes on for ever: `lines` are set from what a face uses of it.
    endless: bool,
    /// The whole side of the surface at this end (first, last) is one point.
    pole: [bool; 2],
}

impl Axis {
    fn new(lines: Vec<f64>) -> Axis {
        Axis { lines, periodic: false, endless: false, pole: [false; 2] }
    }
    /// A turn in `n` equal steps.
    fn turn(n: usize) -> Axis {
        Axis { periodic: true, ..Axis::new((0..=n).map(|i| TAU * i as f64 / n as f64).collect()) }
    }
    fn endless() -> Axis {
        Axis { endless: true, ..Axis::new(vec![0.0, 1.0]) }
    }
    /// Cells over the domain.
    fn cells(&self) -> usize {
        self.lines.len() - 1
    }
    fn ends(&self) -> (f64, f64) {
        (self.lines[0], self.lines[self.cells()])
    }
    /// Line number of parameter `t`.
    fn number(&self, t: f64) -> f64 {
        let (lo, hi) = self.ends();
        let turns = if self.periodic { ((t - lo) / (hi - lo)).floor() } else { 0.0 };
        let t = t - turns * (hi - lo);
        let i = self.lines.partition_point(|l| *l <= t).clamp(1, self.cells());
        let (a, b) = (self.lines[i - 1], self.lines[i]);
        turns * self.cells() as f64 + (i - 1) as f64 + (t - a) / (b - a)
    }
    /// Parameter at line number `x`.
    fn value(&self, x: f64) -> f64 {
        let n = self.cells();
        let turns = if self.periodic { (x / n as f64).floor() } else { 0.0 };
        let x = x - turns * n as f64;
        let i = (x.floor().max(0.0) as usize).min(n - 1);
        let (a, b) = (self.lines[i], self.lines[i + 1]);
        a + (b - a) * (x - i as f64)
    }
    /// Line numbers over a period; 0 when there is none.
    fn period(&self) -> f64 {
        if self.periodic { self.cells() as f64 } else { 0.0 }
    }
    /// `x` moved by whole periods to the one nearest to `to`.
    fn near(&self, x: f64, to: f64) -> f64 {
        let n = self.period();
        if n == 0.0 { x } else { x + ((to - x) / n).round() * n }
    }
}

/// The curve a surface is swept from as a polyline, its parameter the length.
struct Line {
    pts: Vec<P2>,
    at: Vec<f64>,
}

impl Line {
    fn new(pts: Vec<P2>) -> Option<Line> {
        let mut at = vec![0.0];
        for w in pts.windows(2) {
            at.push(at[at.len() - 1] + (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]));
        }
        (pts.len() >= 2 && at.windows(2).all(|w| w[1] > w[0])).then_some(Line { pts, at })
    }
    /// The segment that parameter `t` lies on, and how far along it.
    fn place(&self, t: f64) -> (usize, f64) {
        let i = self.at.partition_point(|a| *a <= t).clamp(1, self.at.len() - 1) - 1;
        (i, (t - self.at[i]) / (self.at[i + 1] - self.at[i]))
    }
    /// Parameter nearest to `q`; of several as near the one nearest to `hint`.
    fn nearest(&self, q: P2, hint: Option<f64>) -> f64 {
        let mut best = (f64::INFINITY, f64::INFINITY, 0.0);
        let slack = 1e-9 * self.at[self.at.len() - 1];
        for (i, w) in self.pts.windows(2).enumerate() {
            let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
            let f = (((q[0] - w[0][0]) * d[0] + (q[1] - w[0][1]) * d[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0.0, 1.0);
            let gap = (w[0][0] + d[0] * f - q[0]).hypot(w[0][1] + d[1] * f - q[1]);
            let t = self.at[i] + (self.at[i + 1] - self.at[i]) * f;
            let away = hint.map_or(0.0, |h| (t - h).abs());
            if gap < best.0 - slack || (gap <= best.0 + slack && away < best.1) {
                best = (gap, away, t);
            }
        }
        best.2
    }
}

/// Control points, knots and degrees of a (rational) B-spline surface.
pub(super) struct Net {
    pub deg: [usize; 2],
    /// `ctrl[i][j]`: `i` along u, `j` along v, with their weights.
    pub ctrl: Vec<Vec<(V3, f64)>>,
    pub knots: [Vec<f64>; 2],
}

impl Net {
    fn valid(&self) -> bool {
        let n = [self.ctrl.len(), self.ctrl.first().map_or(0, Vec::len)];
        self.ctrl.iter().all(|r| r.len() == n[1])
            && (0..2).all(|k| {
                let (d, t) = (self.deg[k], &self.knots[k]);
                d >= 1 && d < n[k] && d <= 32 && t.len() == n[k] + d + 1 && t.is_sorted() && t.iter().all(|x| x.is_finite()) && t[n[k]] > t[d]
            })
    }

    fn domain(&self, k: usize) -> (f64, f64) {
        (self.knots[k][self.deg[k]], self.knots[k][self.knots[k].len() - 1 - self.deg[k]])
    }

    /// First control point that counts at `t` along parameter `k`, and the basis functions there.
    fn basis(&self, k: usize, t: f64) -> (usize, Vec<f64>) {
        let (d, u) = (self.deg[k], &self.knots[k]);
        let n = u.len() - d - 1;
        let (lo, hi) = self.domain(k);
        let t = t.clamp(lo, hi);
        // the last span that is not empty holds the end of the domain
        let mut s = u[..=n].partition_point(|x| *x <= t).clamp(d + 1, n) - 1;
        while s > d && u[s + 1] <= u[s] {
            s -= 1;
        }
        let mut b = vec![1.0];
        for r in 1..=d {
            let mut next = vec![0.0; r + 1];
            for (j, x) in b.iter().enumerate() {
                let (a, z) = (u[s + 1 + j - r], u[s + 1 + j]);
                let f = if z > a { (t - a) / (z - a) } else { 0.0 };
                next[j] += x * (1.0 - f);
                next[j + 1] += x * f;
            }
            b = next;
        }
        (s - d, b)
    }

    fn at(&self, u: f64, v: f64) -> V3 {
        let ((i, bu), (j, bv)) = (self.basis(0, u), self.basis(1, v));
        let (mut p, mut w) = (V3::ZERO, 0.0);
        for (r, x) in self.ctrl[i..].iter().zip(&bu) {
            for ((c, cw), y) in r[j..].iter().zip(&bv) {
                let f = x * y * cw;
                p += *c * f;
                w += f;
            }
        }
        if w.abs() > 1e-300 { p * (1.0 / w) } else { p }
    }

    /// Lines along parameter `k`: the knots, and as many between each two as
    /// keep the surface within half of `sampling`'s chord of its chords.
    fn lines(&self, k: usize, sampling: Sampling, eps: f64) -> Vec<f64> {
        /// Steps between two knots to measure the bend.
        const PARTS: usize = 4;
        let (lo, hi) = self.domain(k);
        let mut stops: Vec<f64> = self.knots[k].iter().copied().filter(|t| *t >= lo && *t <= hi).collect();
        stops.dedup();
        let (olo, ohi) = self.domain(1 - k);
        let at = |t: f64, o: f64| if k == 0 { self.at(t, o) } else { self.at(o, t) };
        let across = 4 * self.ctrl.len().max(self.ctrl[0].len()).min(16);
        let most = (LINES_MAX / (stops.len() - 1)).max(1);
        let mut out = vec![lo];
        for w in stops.windows(2) {
            let mut gap = 0.0f64;
            for o in 0..=across {
                let o = olo + (ohi - olo) * o as f64 / across as f64;
                let p: Vec<V3> = (0..=2 * PARTS).map(|i| at(w[0] + (w[1] - w[0]) * i as f64 / (2 * PARTS) as f64, o)).collect();
                for q in p.windows(3).step_by(2) {
                    gap = gap.max(stray(q[0], q[2], q[1]));
                }
            }
            let n = if gap <= eps {
                1
            } else if sampling.chord > 0.0 {
                (PARTS as f64 * (2.0 * gap / sampling.chord).sqrt()).ceil() as usize
            } else {
                sampling.min / 4
            };
            let n = n.clamp(1, most);
            out.extend((1..=n).map(|i| if i == n { w[1] } else { w[0] + (w[1] - w[0]) * i as f64 / n as f64 }));
        }
        out
    }
}

/// Distance of `p` from the segment from `a` to `b`.
fn stray(a: V3, b: V3, p: V3) -> f64 {
    let (d, q) = (b - a, p - a);
    (q - d * (q.dot(d) / d.dot(d).max(1e-300)).clamp(0.0, 1.0)).len()
}

enum Kind {
    Plane,
    Cylinder(f64),
    Sphere(f64),
    /// Major and minor radius.
    Torus(f64, f64),
    /// The turned line as (distance from the axis, height); the surface's
    /// frame has the axis as z and the line in its x–z plane.
    Revolution(Line),
    /// The swept curve, seen along the frame's z axis, and its own heights.
    Extrusion(Line, Vec<f64>),
    Net(Net),
}

/// A surface with its parameters u, v; its normal is du × dv.
pub(super) struct Surface {
    tf: Transform,
    inv: Transform,
    kind: Kind,
    axes: [Axis; 2],
    /// Distance up to which points are the same.
    eps: f64,
    sampling: Sampling,
}

/// A point of a loop: its line numbers and its place in space.
type Corner = (P2, V3);

/// A loop of a face, unrolled.
enum Ring {
    /// Comes back to where it started.
    Flat(Vec<Corner>),
    /// Goes once round the surface.
    Round(Round),
}

struct Round {
    /// The parameter it goes round.
    axis: usize,
    /// It runs the way the parameter grows.
    forward: bool,
    ring: Vec<Corner>,
}

/// Points of a loop between two poles, and the pole that ends them: the
/// parameter that has it, its line number and its place.
struct Run {
    pts: Vec<Corner>,
    pole: Option<(usize, f64, V3)>,
}

fn area(r: &[Corner]) -> f64 {
    twice_signed_area(&r.iter().map(|c| c.0).collect::<Vec<_>>())
}

/// Even-odd point in polygon test.
fn inside(p: P2, ring: &[P2]) -> bool {
    let mut c = false;
    for (i, a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            c = !c;
        }
    }
    c
}

/// Smallest and largest line number of `r` along parameter `k`.
fn reach(r: &[Corner], k: usize) -> (f64, f64) {
    r.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), c| (a.min(c.0[k]), b.max(c.0[k])))
}

fn moved(r: Vec<Corner>, k: usize, by: f64) -> Vec<Corner> {
    let mut r = r;
    r.iter_mut().for_each(|c| c.0[k] += by);
    r
}

impl Surface {
    fn new(tf: Transform, kind: Kind, axes: [Axis; 2], eps: f64, sampling: Sampling) -> Option<Surface> {
        Some(Surface { inv: tf.inverse()?, tf, kind, axes, eps, sampling })
    }

    pub fn plane(tf: Transform, eps: f64, s: Sampling) -> Option<Surface> {
        Surface::new(tf, Kind::Plane, [Axis::endless(), Axis::endless()], eps, s)
    }

    pub fn cylinder(tf: Transform, r: f64, eps: f64, s: Sampling) -> Option<Surface> {
        if r <= eps {
            return None;
        }
        Surface::new(tf, Kind::Cylinder(r), [Axis::turn(s.at(r).max(3)), Axis::endless()], eps, s)
    }

    /// Lines round a circle of a surface that is curved both ways: its
    /// triangles grow with the square of them.
    fn round(r: f64, s: Sampling) -> usize {
        s.at(r).min(s.min.max(LINES_MAX)).max(6).next_multiple_of(2)
    }

    pub fn sphere(tf: Transform, r: f64, eps: f64, s: Sampling) -> Option<Surface> {
        if r <= eps {
            return None;
        }
        let n = Surface::round(r, s);
        let v = (0..=n / 2).map(|i| -FRAC_PI_2 + PI * i as f64 / (n / 2) as f64).collect();
        Surface::new(tf, Kind::Sphere(r), [Axis::turn(n), Axis { pole: [true; 2], ..Axis::new(v) }], eps, s)
    }

    pub fn torus(tf: Transform, major: f64, minor: f64, eps: f64, s: Sampling) -> Option<Surface> {
        if minor <= eps || major <= minor {
            return None;
        }
        Surface::new(tf, Kind::Torus(major, minor), [major + minor, minor].map(|r| Axis::turn(Surface::round(r, s))), eps, s)
    }

    /// `line` turned about the axis through `o` along `d`.
    pub fn revolution(line: &[V3], o: V3, d: V3, eps: f64, s: Sampling) -> Option<Surface> {
        let z = d.normalized()?;
        let off = |p: V3| (p - o) - z * (p - o).dot(z);
        // the side of the axis the line is on
        let far = line.iter().map(|p| off(*p)).max_by(|a, b| a.len().total_cmp(&b.len()))?;
        let x = far.normalized()?;
        let y = z.cross(x);
        // in one plane with the axis, and on one side of it
        if line.iter().any(|p| off(*p).dot(x) < -eps || off(*p).dot(y).abs() > eps) {
            return None;
        }
        let dist = |p: V3| Some(off(p).dot(x)).filter(|r| *r > eps).unwrap_or(0.0);
        let line = Line::new(line.iter().map(|p| [dist(*p), (*p - o).dot(z)]).collect())?;
        let (f, l) = (line.pts[0], line.pts[line.pts.len() - 1]);
        let pole = [f[0] == 0.0, l[0] == 0.0];
        let periodic = line.pts.len() > 3 && !pole[0] && (f[0] - l[0]).hypot(f[1] - l[1]) <= eps;
        let v = Axis { pole, periodic, ..Axis::new(line.at.clone()) };
        let n = if line.pts.len() > 2 { Surface::round(far.len(), s) } else { s.at(far.len()).max(3) };
        Surface::new(Transform { x, y, z, t: o }, Kind::Revolution(line), [Axis::turn(n), v], eps, s)
    }

    /// `line` moved along `d`, for ever or by its length.
    pub fn extrusion(line: &[V3], d: V3, ends: bool, eps: f64, s: Sampling) -> Option<Surface> {
        let z = d.normalized()?;
        let x = z.any_perp();
        let tf = Transform { x, y: z.cross(x), z, t: *line.first()? };
        let inv = tf.inverse()?;
        let local: Vec<V3> = line.iter().map(|p| inv.point(*p)).collect();
        let heights = local.iter().map(|p| p.z).collect();
        let line = Line::new(local.iter().map(|p| [p.x, p.y]).collect())?;
        let periodic = local.len() > 3 && (local[0] - local[local.len() - 1]).len() <= eps;
        let u = Axis { periodic, ..Axis::new(line.at.clone()) };
        let v = if ends { Axis::new(vec![0.0, d.len()]) } else { Axis::endless() };
        Surface::new(tf, Kind::Extrusion(line, heights), [u, v], eps, s)
    }

    pub fn net(net: Net, eps: f64, s: Sampling) -> Option<Surface> {
        if !net.valid() {
            return None;
        }
        let axes = [0, 1].map(|k| {
            let ((lo, hi), (olo, ohi)) = (net.domain(k), net.domain(1 - k));
            let at = |t: f64, o: f64| if k == 0 { net.at(t, o) } else { net.at(o, t) };
            let others: Vec<f64> = (0..=8).map(|i| olo + (ohi - olo) * i as f64 / 8.0).collect();
            let pole = [lo, hi].map(|t| others.iter().all(|o| (at(t, *o) - at(t, olo)).len() <= eps));
            let periodic = pole == [false; 2] && others.iter().all(|o| (at(lo, *o) - at(hi, *o)).len() <= eps);
            let mut lines = net.lines(k, s, eps);
            if periodic && lines.len() < 5 {
                lines = (0..=4).map(|i| lo + (hi - lo) * i as f64 / 4.0).collect();
            }
            Axis { pole, periodic, ..Axis::new(lines) }
        });
        Surface::new(Transform::IDENTITY, Kind::Net(net), axes, eps, s)
    }

    /// The parameter along the curve the surface is swept from of the curve's
    /// point `p`; `None` for a surface that is not swept.
    pub fn along(&self, p: V3) -> Option<f64> {
        let x = self.params(p, None);
        match self.kind {
            Kind::Revolution(_) => Some(x[1]),
            Kind::Extrusion(..) => Some(x[0]),
            _ => None,
        }
    }

    /// Keep the part between `a` and `b` of parameter `k`, whose lines need not
    /// be evenly spaced: those between stay where they are.
    pub fn clip_lines(&mut self, k: usize, a: f64, b: f64) {
        let axis = &mut self.axes[k];
        let (a, b) = (a.min(b), a.max(b));
        let (lo, hi) = axis.ends();
        let near = 1e-9 * (hi - lo);
        if a <= lo + near && b >= hi - near {
            return; // all of it
        }
        let (a, b) = (a.max(lo), b.min(hi));
        if b - a <= near {
            return;
        }
        let pole = [axis.pole[0] && a - lo <= near, axis.pole[1] && hi - b <= near];
        let between = axis.lines.iter().copied().filter(|t| *t > a + near && *t < b - near);
        let lines = std::iter::once(a).chain(between).chain([b]).collect();
        *axis = Axis { pole, ..Axis::new(lines) };
    }

    /// Keep the heights from `a` to `b` of an extruded surface.
    pub fn set_heights(&mut self, a: f64, b: f64) {
        self.axes[1] = Axis::new(vec![a.min(b), a.max(b)]);
    }

    /// Keep the part between `a` and `b` of parameter `k` of a surface with
    /// evenly spaced lines (none of the swept ones).
    pub fn clip(&mut self, k: usize, a: f64, b: f64) {
        let axis = &mut self.axes[k];
        let (a, b) = (a.min(b), a.max(b));
        if axis.endless {
            *axis = Axis::new(vec![a, b]);
            return;
        }
        let (lo, hi) = axis.ends();
        if b - a >= hi - lo - 1e-9 {
            return; // all of it
        }
        let step = (hi - lo) / axis.cells() as f64;
        let n = ((b - a) / step - 1e-6).ceil().max(1.0) as usize;
        let pole = [axis.pole[0] && a - lo < 1e-9, axis.pole[1] && hi - b < 1e-9];
        *axis = Axis { pole, ..Axis::new((0..=n).map(|i| a + (b - a) * i as f64 / n as f64).collect()) };
    }

    pub(super) fn at(&self, u: f64, v: f64) -> V3 {
        let p = match &self.kind {
            Kind::Plane => v3(u, v, 0.0),
            Kind::Cylinder(r) => v3(r * u.cos(), r * u.sin(), v),
            Kind::Sphere(r) => v3(r * v.cos() * u.cos(), r * v.cos() * u.sin(), r * v.sin()),
            Kind::Torus(a, b) => v3((a + b * v.cos()) * u.cos(), (a + b * v.cos()) * u.sin(), b * v.sin()),
            Kind::Revolution(l) => {
                let (i, f) = l.place(v);
                let (a, b) = (l.pts[i], l.pts[i + 1]);
                let r = a[0] + (b[0] - a[0]) * f;
                v3(r * u.cos(), r * u.sin(), a[1] + (b[1] - a[1]) * f)
            }
            Kind::Extrusion(l, h) => {
                let (i, f) = l.place(u);
                let (a, b) = (l.pts[i], l.pts[i + 1]);
                v3(a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, h[i] + (h[i + 1] - h[i]) * f + v)
            }
            Kind::Net(n) => return n.at(u, v),
        };
        self.tf.point(p)
    }

    /// The normal du × dv at the point of the surface nearest to `p`; `None`
    /// where it has none (a pole).
    pub fn normal(&self, p: V3) -> Option<V3> {
        let x = self.params(p, None);
        let along = |k: usize| {
            let axis = &self.axes[k];
            let (from, to) = if axis.endless {
                (x[k] - 1.0, x[k] + 1.0)
            } else {
                let (lo, hi) = axis.ends();
                let h = 1e-4 * (hi - lo);
                // not over an end: a curve has no direction past it
                (if axis.periodic { x[k] - h } else { (x[k] - h).clamp(lo, hi - h) }, if axis.periodic { x[k] + h } else { (x[k] + h).clamp(lo + h, hi) })
            };
            let at = |t: f64| if k == 0 { self.at(t, x[1]) } else { self.at(x[0], t) };
            (at(to) - at(from)).normalized()
        };
        along(0)?.cross(along(1)?).normalized()
    }

    /// The point at line numbers `x`.
    fn lift(&self, x: P2) -> V3 {
        self.at(self.axes[0].value(x[0]), self.axes[1].value(x[1]))
    }

    /// Parameters of the point of the surface nearest to `p` (`hint`: those
    /// of a point close by).
    fn params(&self, p: V3, hint: Option<P2>) -> P2 {
        let l = self.inv.point(p);
        let turn = l.y.atan2(l.x);
        match &self.kind {
            Kind::Plane => [l.x, l.y],
            Kind::Cylinder(_) => [turn, l.z],
            Kind::Sphere(_) => [turn, l.z.atan2(l.x.hypot(l.y))],
            Kind::Torus(a, _) => [turn, l.z.atan2(l.x.hypot(l.y) - a)],
            Kind::Revolution(line) => [turn, line.nearest([l.x.hypot(l.y), l.z], hint.map(|h| h[1]))],
            Kind::Extrusion(line, h) => {
                let u = line.nearest([l.x, l.y], hint.map(|h| h[0]));
                let (i, f) = line.place(u);
                [u, l.z - h[i] - (h[i + 1] - h[i]) * f]
            }
            Kind::Net(n) => self.net_params(n, p, hint),
        }
    }

    /// Gauss–Newton from `hint`, and from the nearest point of a grid when
    /// that does not arrive.
    fn net_params(&self, n: &Net, p: V3, hint: Option<P2>) -> P2 {
        let dom = [n.domain(0), n.domain(1)];
        let wrap = |k: usize, t: f64| {
            let (lo, hi) = dom[k];
            if self.axes[k].periodic { lo + (t - lo).rem_euclid(hi - lo) } else { t.clamp(lo, hi) }
        };
        let descend = |mut x: P2| {
            let mut gap = (n.at(x[0], x[1]) - p).len();
            for _ in 0..40 {
                if gap <= self.eps * 1e-3 {
                    break;
                }
                let d = [0, 1].map(|k| {
                    let h = (dom[k].1 - dom[k].0) * 1e-6;
                    let (a, b) = ((x[k] - h).max(dom[k].0), (x[k] + h).min(dom[k].1));
                    let at = |t: f64| if k == 0 { n.at(t, x[1]) } else { n.at(x[0], t) };
                    (at(b) - at(a)) * (1.0 / (b - a))
                });
                let r = p - n.at(x[0], x[1]);
                let (a, b, c) = (d[0].dot(d[0]), d[0].dot(d[1]), d[1].dot(d[1]));
                let (e, f) = (d[0].dot(r), d[1].dot(r));
                let det = a * c - b * b;
                let step = if det > 1e-12 * a * c { [(e * c - f * b) / det, (f * a - e * b) / det] } else { [e / a.max(1e-300), f / c.max(1e-300)] };
                // a shorter step while the full one leads away
                let better = (0..10).map(|i| 0.5f64.powi(i)).find_map(|t| {
                    let y = [wrap(0, x[0] + step[0] * t), wrap(1, x[1] + step[1] * t)];
                    let g = (n.at(y[0], y[1]) - p).len();
                    (g < gap).then_some((y, g))
                });
                let Some(b) = better else { break };
                (x, gap) = b;
            }
            (x, gap)
        };
        let first = hint.map(|h| descend([wrap(0, h[0]), wrap(1, h[1])]));
        if let Some((x, _)) = first.filter(|f| f.1 <= self.eps) {
            return x;
        }
        let count = [0, 1].map(|k| (2 * self.axes[k].cells()).clamp(8, 40));
        let at = |g: [usize; 2]| [0, 1].map(|k| dom[k].0 + (dom[k].1 - dom[k].0) * g[k] as f64 / count[k] as f64);
        let grid = (0..=count[0]).flat_map(|i| (0..=count[1]).map(move |j| [i, j])).map(at);
        let near = grid.map(|x| (x, (n.at(x[0], x[1]) - p).len())).min_by(|a, b| a.1.total_cmp(&b.1)).expect("a grid has points").0;
        let second = descend(near);
        first.filter(|f| f.1 <= second.1).unwrap_or(second).0
    }

    /// The pole `p` is at: the parameter that has it, and its line number there.
    fn pole(&self, p: V3) -> Option<(usize, f64)> {
        (0..2).flat_map(|k| [(k, 0), (k, 1)]).find_map(|(k, end)| {
            let axis = &self.axes[k];
            let x = if end == 0 { 0.0 } else { axis.cells() as f64 };
            (axis.pole[end] && (self.lift(if k == 0 { [x, 0.0] } else { [0.0, x] }) - p).len() <= self.eps).then_some((k, x))
        })
    }

    /// Unroll a loop; `None` when nothing is left of it (a point, an edge
    /// there and back). `sense`: 1 when a loop keeps its inside to the left
    /// in the parameters, -1 when to the right.
    fn unroll(&self, pts: &[V3], sense: f64) -> Result<Option<Ring>, Failure> {
        const TINY: f64 = 1e-6;
        let poles: Vec<Option<(usize, f64)>> = pts.iter().map(|p| self.pole(*p)).collect();
        // start behind a pole, if there is one
        let first = poles.iter().position(|p| p.is_some()).map(|i| i + 1);
        let mut runs: Vec<Run> = vec![Run { pts: vec![], pole: None }];
        let mut hint = None;
        for i in (0..pts.len()).map(|i| (first.unwrap_or(0) + i) % pts.len()) {
            let run = runs.last_mut().expect("never empty");
            if let Some((k, x)) = poles[i] {
                if run.pts.is_empty() {
                    continue; // the same pole again
                }
                run.pole = Some((k, x, pts[i]));
                runs.push(Run { pts: vec![], pole: None });
                hint = None;
                continue;
            }
            let uv = self.params(pts[i], hint);
            hint = Some(uv);
            let mut x = [self.axes[0].number(uv[0]), self.axes[1].number(uv[1])];
            if let Some((last, _)) = run.pts.last() {
                x = [self.axes[0].near(x[0], last[0]), self.axes[1].near(x[1], last[1])];
            }
            run.pts.push((x, pts[i]));
        }
        if first.is_none() {
            let Some(Run { pts: ring, .. }) = runs.pop() else { return Ok(None) };
            let (Some((f, _)), Some((l, _))) = (ring.first(), ring.last()) else { return Ok(None) };
            let turns = [0, 1].map(|k| ((self.axes[k].near(f[k], l[k]) - f[k]) / self.axes[k].cells() as f64).round());
            return match turns {
                [0.0, 0.0] => Ok((ring.len() >= 3 && area(&ring).abs() > TINY).then_some(Ring::Flat(ring))),
                [t, 0.0] if t.abs() == 1.0 => Ok(Some(Ring::Round(Round { axis: 0, forward: t > 0.0, ring }))),
                [0.0, t] if t.abs() == 1.0 => Ok(Some(Ring::Round(Round { axis: 1, forward: t > 0.0, ring }))),
                _ => Err("a loop goes round it several times"),
            };
        }
        runs.retain(|r| !r.pts.is_empty());
        match &runs[..] {
            [] => Ok(None),
            [_] => {
                let ring = self.through_poles(&runs, 0.0);
                Ok((area(&ring).abs() > TINY).then_some(Ring::Flat(ring)))
            }
            [Run { pole: Some((k, ..)), .. }, _] => {
                // which way round between the two poles: the one that has its inside on
                // the right side (an edge there and back has the whole surface)
                let n = self.axes[1 - k].period();
                let ways = [0.0, n, -n].map(|s| self.through_poles(&runs, s));
                Ok(ways.into_iter().filter(|r| area(r) * sense > TINY).min_by(|a, b| area(a).abs().total_cmp(&area(b).abs())).map(Ring::Flat))
            }
            _ => Err("a loop passes several poles"),
        }
    }

    /// The loop made of `runs`, the second moved by `shift` along the side of
    /// the poles. Between two runs it follows the whole side of the
    /// parameters that is the pole.
    fn through_poles(&self, runs: &[Run], shift: f64) -> Vec<Corner> {
        let mut out: Vec<Corner> = vec![];
        for (i, run) in runs.iter().enumerate() {
            // the loop starts behind a pole, so every run ends at one
            let Some((k, x, p)) = run.pole else { continue };
            let by = |run: usize| if run == 1 { shift } else { 0.0 };
            out.extend(moved(run.pts.clone(), 1 - k, by(i)));
            let next = (i + 1) % runs.len();
            let from = run.pts[run.pts.len() - 1].0[1 - k] + by(i);
            let to = runs[next].pts[0].0[1 - k] + by(next);
            let n = ((to - from).abs().round() as usize).clamp(1, 2 * LINES_MAX);
            out.extend((0..=n).map(|j| from + (to - from) * j as f64 / n as f64).map(|t| (if k == 0 { [x, t] } else { [t, x] }, p)));
        }
        out
    }

    /// Triangles of the face bounded by `loops` into `out`; no loops: the
    /// whole surface. Its normal is the surface's when `same_sense`, against
    /// it if not. Seen against the normal the face is to the left of its loops.
    pub fn face(&mut self, loops: &[Vec<V3>], same_sense: bool, out: &mut Mesh) -> Result<(), Failure> {
        for k in 0..2 {
            if self.axes[k].endless && loops.iter().any(|l| !l.is_empty()) {
                let used = loops.iter().flatten().map(|p| self.params(*p, None)[k]);
                let (lo, hi) = used.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| (a.min(t), b.max(t)));
                self.axes[k].lines = vec![lo, if hi > lo { hi } else { lo + 1.0 }];
            }
        }
        let sense = if same_sense { 1.0 } else { -1.0 };
        let (mut flat, mut round) = (vec![], vec![]);
        for l in loops.iter().filter(|l| !l.is_empty()) {
            match self.unroll(l, sense)? {
                Some(Ring::Flat(r)) => flat.push(r),
                Some(Ring::Round(r)) => round.push(r),
                None => {}
            }
        }
        if !round.is_empty() {
            let (outer, holes) = self.band(round, flat, sense)?;
            return self.fill(&outer, &holes, !same_sense, out);
        }
        flat.sort_by(|a, b| area(b).abs().total_cmp(&area(a).abs()));
        let closed = (0..2).all(|k| !self.axes[k].endless && (self.axes[k].periodic || self.axes[k].pole == [true; 2]));
        match flat.first() {
            // the whole surface, or all of it but what the loops run round
            first if first.map_or(self.axes.iter().all(|a| !a.endless), |r| closed && area(r) * sense < 0.0) => {
                let Some(start) = self.free_lines(&flat) else { return Err("no way round its loops") };
                let holes: Vec<_> = flat.into_iter().map(|h| self.after(h, start)).collect();
                self.fill(&self.whole(start), &holes, !same_sense, out)
            }
            None => Err("nothing bounds it"),
            Some(_) => {
                let outer = flat.remove(0);
                let ring: Vec<P2> = outer.iter().map(|c| c.0).collect();
                let holes: Option<Vec<_>> = flat.into_iter().map(|h| self.within(h, &ring)).collect();
                let Some(holes) = holes else { return Err("a hole is outside it") };
                let flip = twice_signed_area(&ring) < 0.0;
                self.fill(&outer, &holes, flip, out)
            }
        }
    }

    /// For each parameter a line that none of `rings` crosses (the first
    /// one where the surface does not close).
    fn free_lines(&self, rings: &[Vec<Corner>]) -> Option<P2> {
        let free = |k: usize| {
            let n = self.axes[k].period();
            if n == 0.0 {
                return Some(0.0);
            }
            (0..n as usize).map(|i| i as f64).find(|x| {
                rings.iter().map(|r| reach(r, k)).all(|(lo, hi)| {
                    let x = x + ((lo - x) / n).ceil() * n; // the first time past `lo`
                    x >= hi
                })
            })
        };
        Some([free(0)?, free(1)?])
    }

    /// `ring` moved by whole periods to the first place past the lines `start`.
    fn after(&self, ring: Vec<Corner>, start: P2) -> Vec<Corner> {
        (0..2).filter(|&k| self.axes[k].periodic).fold(ring, |r, k| {
            let n = self.axes[k].period();
            let by = ((start[k] - reach(&r, k).0) / n - 1e-9).ceil() * n;
            moved(r, k, by)
        })
    }

    /// `hole` moved by whole periods into `outer`.
    fn within(&self, hole: Vec<Corner>, outer: &[P2]) -> Option<Vec<Corner>> {
        let by = |k: usize| [0.0, 1.0, -1.0].map(|t| t * self.axes[k].period());
        let (us, vs) = (by(0), by(1));
        let shift = us.iter().flat_map(|u| vs.iter().map(move |v| [*u, *v])).find(|d| {
            let n = hole.iter().filter(|c| inside([c.0[0] + d[0], c.0[1] + d[1]], outer)).count();
            2 * n > hole.len()
        })?;
        Some(moved(moved(hole, 0, shift[0]), 1, shift[1]))
    }

    /// The edge of the whole surface, opened along the lines numbered `start`.
    fn whole(&self, start: P2) -> Vec<Corner> {
        let n = [0, 1].map(|k| self.axes[k].cells() as f64);
        let end = [start[0] + n[0], start[1] + n[1]];
        // a side that closes with another has its points
        let lift = |x: P2| self.lift([0, 1].map(|k| if self.axes[k].periodic && x[k] == end[k] { start[k] } else { x[k] }));
        let side = |k: usize, forward: bool, other: f64| {
            (0..n[k] as usize).map(move |i| {
                let t = if forward { start[k] + i as f64 } else { end[k] - i as f64 };
                if k == 0 { [t, other] } else { [other, t] }
            })
        };
        let around = side(0, true, start[1]).chain(side(1, true, end[0])).chain(side(0, false, end[1])).chain(side(1, false, start[0]));
        around.map(|x| (x, lift(x))).collect()
    }

    /// The edge of a face between loops that go round the surface (`round`;
    /// a single one: between it and the surface's own end), opened along a
    /// line between them, and its holes.
    fn band(&self, mut round: Vec<Round>, holes: Vec<Vec<Corner>>, sense: f64) -> Result<(Vec<Corner>, Vec<Vec<Corner>>), Failure> {
        let a = round[0].axis;
        let b = 1 - a;
        if round.len() > 2 || round.iter().any(|r| r.axis != a) {
            return Err("too many loops go round it");
        }
        let n = self.axes[a].period();
        let mean = |r: &[Corner]| r.iter().map(|c| c.0[b]).sum::<f64>() / r.len() as f64;
        // the face is above a loop that runs forwards round the first parameter
        let above = |r: &Round| r.forward == ((sense > 0.0) == (a == 0));
        let place = |x: f64, y: f64| if a == 0 { [x, y] } else { [y, x] };
        let (mut low, mut high) = match round.len() {
            2 => {
                let (r, s) = (round.remove(0), round.remove(0));
                let turned = if self.axes[b].periodic && above(&r) != above(&s) { !above(&r) } else { mean(&r.ring) > mean(&s.ring) };
                let (r, s) = if turned { (s, r) } else { (r, s) };
                let m = self.axes[b].period();
                let by = if m > 0.0 && mean(&s.ring) < mean(&r.ring) { m } else { 0.0 };
                (Some(r), Some(Round { ring: moved(s.ring, b, by), ..s }))
            }
            _ => {
                let r = round.remove(0);
                if self.axes[b].endless || self.axes[b].periodic {
                    return Err("only one loop bounds it");
                }
                if above(&r) { (Some(r), None) } else { (None, Some(r)) }
            }
        };
        // both the way the parameter grows
        for r in [&mut low, &mut high].into_iter().flatten().filter(|r| !r.forward) {
            r.ring.reverse();
        }
        // `ring` from its point `i` on, once round
        let from = |ring: &[Corner], i: usize| -> Vec<Corner> {
            let mut out: Vec<Corner> = ring[i..].iter().chain(&ring[..i]).copied().collect();
            for j in 1..out.len() {
                out[j].0[a] = self.axes[a].near(out[j].0[a], out[j - 1].0[a]);
            }
            out
        };
        // `r` from its point nearest to `x` on, or the surface's end at line `end`
        let side = |r: &Option<Round>, x: f64, end: f64| -> Vec<Corner> {
            let Some(r) = r else {
                return (0..n as usize).map(|i| place(x + i as f64, end)).map(|x| (x, self.lift(x))).collect();
            };
            let gap = |i: &usize| (self.axes[a].near(r.ring[*i].0[a], x) - x).abs();
            let i = (0..r.ring.len()).min_by(|i, j| gap(i).total_cmp(&gap(j))).expect("a loop has points");
            let out = from(&r.ring, i);
            let by = self.axes[a].near(out[0].0[a], x) - out[0].0[a];
            moved(out, a, by)
        };
        let starts: Vec<f64> = low.as_ref().or(high.as_ref()).map(|r| r.ring.iter().map(|c| c.0[a]).collect()).unwrap_or_default();
        let top = self.axes[b].cells() as f64;
        for x in starts.iter().step_by((starts.len() / 64).max(1)) {
            let (lo, hi) = (side(&low, *x, 0.0), side(&high, *x, top));
            let (p, q) = (lo[0].0, hi[0].0);
            // the line the band is opened along must miss the holes
            let (left, right) = (p[a].min(q[a]), p[a].max(q[a]));
            let moved_holes: Vec<_> = holes.iter().map(|h| self.after(h.clone(), if a == 0 { [right, h[0].0[1]] } else { [h[0].0[0], right] })).collect();
            let moved_holes: Vec<_> = moved_holes.into_iter().zip(&holes).map(|(h, was)| {
                let by = was[0].0[b] - h[0].0[b];
                moved(h, b, by)
            }).collect();
            if moved_holes.iter().any(|h| reach(h, a).1 > left + n) {
                continue;
            }
            let (from_line, to_line) = (p[b].min(q[b]).floor() as i64 + 1, p[b].max(q[b]).ceil() as i64);
            let mut seam: Vec<Corner> = (from_line..to_line)
                .map(|j| j as f64)
                .map(|y| place(p[a] + (q[a] - p[a]) * (y - p[b]) / (q[b] - p[b]), y))
                .map(|x| (x, self.lift(x)))
                .collect();
            if q[b] < p[b] {
                seam.reverse();
            }
            let over = |c: &Corner| moved(vec![*c], a, n)[0];
            let mut outer = lo.clone();
            outer.push(over(&lo[0]));
            outer.extend(seam.iter().map(over));
            outer.push(over(&hi[0]));
            outer.extend(hi.iter().rev());
            outer.extend(seam.iter().rev());
            return Ok((outer, moved_holes));
        }
        Err("no way between its holes")
    }

    /// `ring` with points on the sides that run over several lines of a free-form
    /// surface: it bends beside them, however straight they are. The points are on
    /// the straight side, where the face across it can be split alike.
    fn divided(&self, ring: &[Corner]) -> Vec<Corner> {
        if !self.is_net() {
            return ring.to_vec();
        }
        let mut out = Vec::with_capacity(ring.len());
        for (i, &(x, p)) in ring.iter().enumerate() {
            let (y, q) = ring[(i + 1) % ring.len()];
            out.push((x, p));
            let side = q - p;
            if side.len() <= self.eps {
                continue;
            }
            let n = (y[0] - x[0]).abs().max((y[1] - x[1]).abs()).round() as usize;
            let mut last = 0.0;
            for j in 1..n.min(2 * LINES_MAX) {
                let f = j as f64 / n as f64;
                let z = [x[0] + (y[0] - x[0]) * f, x[1] + (y[1] - x[1]) * f];
                let t = (self.lift(z) - p).dot(side) / side.dot(side);
                if t > last && t < 1.0 {
                    out.push((z, p + side * t));
                    last = t;
                }
            }
        }
        out
    }

    /// Whether it is a free-form (B-spline) surface.
    pub fn is_net(&self) -> bool {
        matches!(self.kind, Kind::Net(_))
    }

    /// Triangulate the region between `outer` and `holes`, with points inside
    /// it where the surface bends, into `out`.
    fn fill(&self, outer: &[Corner], holes: &[Vec<Corner>], flip: bool, out: &mut Mesh) -> Result<(), Failure> {
        let outer = &self.divided(outer);
        let holes = &holes.iter().map(|h| self.divided(h)).collect::<Vec<_>>();
        let flat = |r: &[Corner]| r.iter().map(|c| c.0).collect::<Vec<P2>>();
        let ring = flat(outer);
        let inner: Vec<Vec<P2>> = holes.iter().map(|h| flat(h)).collect();
        let tris = triangulate(&ring, &inner);
        let mut pts = ring.clone();
        inner.iter().for_each(|h| pts.extend_from_slice(h));
        // overlapping or crossing loops do not add up
        let twice = |t: &[u32; 3]| twice_signed_area(&t.map(|i| pts[i as usize]));
        let (got, want) = (tris.iter().map(twice).sum::<f64>(), twice_signed_area(&ring).abs() - inner.iter().map(|h| twice_signed_area(h).abs()).sum::<f64>());
        if tris.is_empty() || (got - want).abs() > 1e-6 * twice_signed_area(&ring).abs() {
            return Err("its loops cross");
        }
        let mut at: Vec<V3> = outer.iter().chain(holes.iter().flatten()).map(|c| c.1).collect();
        let mut t = Triangulation::new(pts, tris);
        if !matches!(self.kind, Kind::Plane) {
            let sides: Vec<(P2, P2)> = std::iter::once(&ring).chain(&inner).flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()]))).collect();
            for p in crossings(&sides) {
                t.insert(p);
            }
            at.extend(t.pts[at.len()..].iter().map(|p| self.lift(*p)));
            self.refine(&mut t, &mut at);
        }
        let b = out.pos.len() as u32;
        out.pos.extend(at);
        out.tri.extend(t.tris.iter().map(|t| if flip { [t[0] + b, t[2] + b, t[1] + b] } else { t.map(|i| i + b) }));
        Ok(())
    }

    /// Split the sides that the surface strays from: near the loops, where no
    /// line crossing is, and across cells that are straight along both lines.
    fn refine(&self, t: &mut Triangulation, at: &mut Vec<V3>) {
        if self.sampling.chord <= 0.0 {
            return;
        }
        // a cell bends along both its sides; the lines of a free-form surface are
        // close enough for both together
        let limit = if self.is_net() { self.sampling.chord } else { 2.5 * self.sampling.chord };
        for _ in 0..6 {
            let far: Vec<P2> = t
                .inner_sides()
                .into_iter()
                .filter_map(|(i, j)| {
                    let (a, b) = (t.pts[i as usize], t.pts[j as usize]);
                    let m = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                    let (p, q) = (at[i as usize], at[j as usize]);
                    ((q - p).len() > limit && stray(p, q, self.lift(m)) > limit).then_some(m)
                })
                .collect();
            let before = t.pts.len();
            if far.is_empty() || before > 1 << 18 {
                return;
            }
            for m in far {
                t.insert(m);
            }
            at.extend(t.pts[before..].iter().map(|p| self.lift(*p)));
            if t.pts.len() == before {
                return;
            }
        }
    }
}

/// The crossings of lines inside the region bounded by `sides`, but those so
/// near its edge that they would only make slivers.
fn crossings(sides: &[(P2, P2)]) -> Vec<P2> {
    const CLEAR: f64 = 0.3;
    let (lo, hi) = sides.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), s| (l.min(s.0[1]), h.max(s.0[1])));
    let mut out = vec![];
    for j in lo.floor() as i64 + 1..hi.ceil() as i64 {
        let y = j as f64;
        let near: Vec<&(P2, P2)> = sides.iter().filter(|(a, b)| a[1].min(b[1]) < y + CLEAR && a[1].max(b[1]) > y - CLEAR).collect();
        let mut cuts: Vec<f64> = near.iter().filter(|(a, b)| (a[1] > y) != (b[1] > y)).map(|(a, b)| a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0])).collect();
        cuts.sort_by(f64::total_cmp);
        for c in cuts.chunks_exact(2) {
            for x in (c[0].floor() as i64 + 1..c[1].ceil() as i64).map(|i| i as f64) {
                let clear = near.iter().all(|(a, b)| {
                    let (d, q) = ([b[0] - a[0], b[1] - a[1]], [x - a[0], y - a[1]]);
                    let f = ((q[0] * d[0] + q[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-300)).clamp(0.0, 1.0);
                    (q[0] - d[0] * f).hypot(q[1] - d[1] * f) >= CLEAR
                });
                if clear {
                    out.push([x, y]);
                }
            }
        }
    }
    out
}
