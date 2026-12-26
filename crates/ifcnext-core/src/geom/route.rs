//! Curves followed by the distance along them: what the IFC4.3 alignment
//! curves (IfcCurveSegment, IfcGradientCurve, IfcSegmentedReferenceCurve,
//! IfcOffsetCurveByDistances), linear placements and sectioned solids are made of.

use super::curve::Piece;
use super::{ArgsExt, ItemContext, Kernel};
use crate::math::{frame, v3, Transform, V3};
use crate::tess::{Sampling, P2};
use crate::{bail, Result, Value};
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

/// Most steps between two breaks of a route.
const STEPS_MAX: usize = 4096;

/// Most steps a twisted strip is divided into because of its twist alone.
const TWIST_STEPS_MAX: usize = 512;

/// Nodes and weights of the Gauss–Legendre quadrature with 8 points on `[-1, 1]`.
const GAUSS: [(f64, f64); 4] = [
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_48),
    (0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
];

/// Integral of the two components of `f` from `a` to `b`.
fn integral(a: f64, b: f64, f: impl Fn(f64) -> P2) -> P2 {
    let (c, h) = ((a + b) / 2.0, (b - a) / 2.0);
    let mut s = [0.0; 2];
    for (x, w) in GAUSS {
        for p in [f(c - h * x), f(c + h * x)] {
            s = [s[0] + w * p[0], s[1] + w * p[1]];
        }
    }
    [s[0] * h, s[1] * h]
}

fn turned(p: P2, angle: f64) -> P2 {
    let (s, c) = angle.sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c]
}

/// The direction of a plane curve by the distance along it:
/// `Σ c[k] sᵏ + a sin(w s) + b (cos(w s) - 1)`. A line, a circle or a spiral.
#[derive(Clone, Debug, Default)]
pub(crate) struct Heading {
    c: [f64; 9],
    sin: [f64; 2],
    cos: [f64; 2],
}

impl Heading {
    fn at(&self, s: f64) -> f64 {
        poly(&self.c, s) + self.sin[0] * (self.sin[1] * s).sin() + self.cos[0] * ((self.cos[1] * s).cos() - 1.0)
    }

    fn curvature(&self, s: f64) -> f64 {
        poly_slope(&self.c, s) + self.sin[0] * self.sin[1] * (self.sin[1] * s).cos() - self.cos[0] * self.cos[1] * (self.cos[1] * s).sin()
    }

    fn circle(r: f64) -> Heading {
        let mut h = Heading::default();
        h.c[1] = 1.0 / r;
        h
    }

    /// A line or a circle.
    fn even(&self) -> bool {
        self.c[2..].iter().all(|c| *c == 0.0) && self.sin[0] == 0.0 && self.cos[0] == 0.0
    }
}

fn poly(c: &[f64], u: f64) -> f64 {
    c.iter().rev().fold(0.0, |t, c| t * u + c)
}

fn poly_slope(c: &[f64], u: f64) -> f64 {
    c.iter().enumerate().skip(1).rev().fold(0.0, |t, (k, c)| t * u + c * k as f64)
}

/// The shape of a curve segment: its parent curve from where it starts, moved
/// to the origin and turned to run along the x axis there.
#[derive(Clone, Debug)]
enum Form {
    /// From `s0` of the parent on, against it when `sign` is -1. `table`:
    /// the points at equal steps, where there is no formula for them.
    Heading { h: Heading, s0: f64, sign: f64, table: Vec<P2> },
    /// `(x(u), y(u))` from `u[0]` to `u[1]`. `table`: the length at equal steps.
    Polynomial { x: Vec<f64>, y: Vec<f64>, u: [f64; 2], table: Vec<f64> },
}

/// One IfcCurveSegment: `form` placed at `o`, turned by `turn`.
#[derive(Clone, Debug)]
pub(crate) struct Span {
    /// Distance along the route (or along the base curve) where it starts.
    from: f64,
    len: f64,
    o: P2,
    turn: f64,
    form: Form,
}

impl Form {
    fn heading(h: Heading, s0: f64, len: f64) -> Form {
        let sign = if len < 0.0 { -1.0 } else { 1.0 };
        let len = len.abs();
        let mut table = vec![];
        if !h.even() {
            // panels that turn little enough for the quadrature to be exact
            let most = (0..=64).map(|i| h.curvature(s0 + sign * len * i as f64 / 64.0).abs()).fold(0.0, f64::max);
            let n = ((most * len / 0.5).ceil() as usize).clamp(8, STEPS_MAX);
            let start = h.at(s0);
            let mut p = [0.0; 2];
            table.push(p);
            for i in 0..n {
                let d = integral(len * i as f64 / n as f64, len * (i + 1) as f64 / n as f64, |t| turned([1.0, 0.0], h.at(s0 + sign * t) - start));
                p = [p[0] + d[0], p[1] + d[1]];
                table.push(p);
            }
        }
        Form::Heading { h, s0, sign, table }
    }

    /// The polynomial curve from `start` on, for `size`, with its length.
    /// `None` when it stands still somewhere.
    fn polynomial(x: Vec<f64>, y: Vec<f64>, start: Measure, size: Measure) -> Option<(Form, f64)> {
        let speed = |u: f64| poly_slope(&x, u).hypot(poly_slope(&y, u));
        let moving = |u: f64| Some(speed(u)).filter(|s| *s > 1e-9);
        let part = |a: f64, b: f64, i: usize, n: usize| integral(a + (b - a) * i as f64 / n as f64, a + (b - a) * (i + 1) as f64 / n as f64, |u| [speed(u), 0.0])[0];
        // the parameter a length away from `a`
        let reach = |a: f64, by: f64| -> Option<f64> {
            let mut u = a + by / moving(a)?;
            for _ in 0..50 {
                let off = (0..32).map(|i| part(a, u, i, 32)).sum::<f64>() - by;
                if off.abs() <= 1e-12 * (1.0 + by.abs()) {
                    break;
                }
                u -= off / moving(u)?;
            }
            u.is_finite().then_some(u)
        };
        let u0 = match start {
            Measure::Length(l) => reach(0.0, l)?,
            Measure::Parameter(u) => u,
        };
        let u1 = match size {
            Measure::Length(l) => reach(u0, l)?,
            Measure::Parameter(u) => u0 + u,
        };
        let n = 64;
        let mut table = vec![0.0];
        for i in 0..n {
            moving(u0 + (u1 - u0) * i as f64 / n as f64)?;
            table.push(table[i] + part(u0, u1, i, n).abs());
        }
        let len = table[n];
        len.is_finite().then_some((Form::Polynomial { x, y, u: [u0, u1], table }, len))
    }

    /// The point at distance `t` from the start, and the direction there.
    fn at(&self, t: f64, len: f64) -> (P2, f64) {
        match self {
            Form::Heading { h, s0, sign, table } => {
                let start = h.at(*s0);
                let turn = h.at(s0 + sign * t) - start;
                if table.is_empty() {
                    // an arc of angle `turn`: its chord leaves at half of it
                    let half = turn / 2.0;
                    let chord = if half.abs() < 1e-8 { t } else { t * half.sin() / half };
                    return ([chord * half.cos(), chord * half.sin()], turn);
                }
                let step = len / (table.len() - 1) as f64;
                let i = ((t / step).floor().max(0.0) as usize).min(table.len() - 2);
                let d = integral(step * i as f64, t, |t| turned([1.0, 0.0], h.at(s0 + sign * t) - start));
                ([table[i][0] + d[0], table[i][1] + d[1]], turn)
            }
            Form::Polynomial { x, y, u, table } => {
                let n = table.len() - 1;
                let i = table.partition_point(|l| *l <= t).clamp(1, n) - 1;
                let step = (u[1] - u[0]) / n as f64;
                let sign = step.signum();
                let a = u[0] + step * i as f64;
                let speed = |u: f64| poly_slope(x, u).hypot(poly_slope(y, u));
                let mut w = a + step * (t - table[i]) / (table[i + 1] - table[i]).max(1e-300);
                for _ in 0..8 {
                    let off = integral(a, w, |u| [speed(u), 0.0])[0] * sign - (t - table[i]);
                    w -= sign * off / speed(w);
                    if off.abs() < 1e-12 * (1.0 + t.abs()) {
                        break;
                    }
                }
                let dir = |u: f64| (poly_slope(y, u) * sign).atan2(poly_slope(x, u) * sign);
                let start = dir(u[0]);
                let p = [poly(x, w) - poly(x, u[0]), poly(y, w) - poly(y, u[0])];
                (turned(p, -start), dir(w) - start)
            }
        }
    }

    fn curvature(&self, t: f64) -> f64 {
        match self {
            Form::Heading { h, s0, sign, .. } => sign * h.curvature(s0 + sign * t),
            Form::Polynomial { .. } => 0.0,
        }
    }
}

impl Span {
    /// The point at distance `t` from the start of the span, and the direction there.
    fn at(&self, t: f64) -> (P2, f64) {
        let (p, turn) = self.form.at(t, self.len);
        let p = turned(p, self.turn);
        ([self.o[0] + p[0], self.o[1] + p[1]], self.turn + turn)
    }

    /// The distance from the start at which its first coordinate is `x`.
    fn at_x(&self, x: f64) -> f64 {
        let (mut lo, mut hi) = (0.0, self.len);
        let mut t = ((x - self.o[0]) / self.turn.cos().max(1e-3)).clamp(lo, hi);
        for _ in 0..60 {
            let (p, dir) = self.at(t);
            let off = p[0] - x;
            if off.abs() <= 1e-12 * (1.0 + x.abs()) {
                break;
            }
            if off > 0.0 {
                hi = t;
            } else {
                lo = t;
            }
            let next = t - off / dir.cos();
            let next = if next > lo && next < hi { next } else { (lo + hi) / 2.0 };
            if next == t {
                break;
            }
            t = next;
        }
        t
    }
}

/// An IfcCurveSegment of an IfcSegmentedReferenceCurve.
#[derive(Clone, Debug)]
pub(crate) struct Cant {
    from: f64,
    len: f64,
    form: Form,
    /// How far above the base curve it is at its start and end.
    rise: [f64; 2],
    /// How far it is turned about the direction of the curve there.
    tilt: [f64; 2],
}

impl Cant {
    /// Rise and tilt at distance `d` along the base curve: they follow the curvature of the parent curve.
    fn at(&self, d: f64) -> (f64, f64) {
        let t = (d - self.from).clamp(0.0, self.len);
        let [k0, k1, k] = [0.0, self.len, t].map(|t| self.form.curvature(t));
        let f = if (k1 - k0).abs() > 1e-9 * (k0.abs() + k1.abs()) { (k - k0) / (k1 - k0) } else { t / self.len };
        let mix = |v: [f64; 2]| v[0] + (v[1] - v[0]) * f;
        (mix(self.rise), mix(self.tilt))
    }
}

/// A curve followed by the distance along it.
#[derive(Clone, Debug)]
pub(crate) enum Route {
    /// Lines and arcs in space, with the distance at which each starts; the length of all.
    Pieces(Vec<(f64, Piece)>, f64),
    /// Curve segments in the XY plane; the length of all.
    Spans(Vec<Span>, f64),
    /// Heights over a base curve, by the distance along that.
    Gradient { base: Arc<Route>, spans: Vec<Span>, ends: (f64, f64) },
    /// Rise and tilt of a base curve.
    Canted { base: Arc<Route>, spans: Vec<Cant>, ends: (f64, f64) },
    /// Distance, offset to the left and offset up from a base curve.
    Offset { base: Arc<Route>, at: Vec<[f64; 3]>, ends: (f64, f64) },
}

/// Which of `items`, starting at `from`, distance `d` is in: a start belongs
/// to the item it starts if `after`, else to the one before.
fn item_at<T>(items: &[T], from: impl Fn(&T) -> f64, d: f64, after: bool) -> usize {
    let eps = 1e-9 * (1.0 + d.abs());
    items.partition_point(|s| if after { from(s) <= d + eps } else { from(s) < d - eps }).max(1) - 1
}

/// The frame at `t` of a curve running along `x`: y to the left and level, z up.
fn upright(t: V3, x: V3) -> Transform {
    let x = x.normalized().unwrap_or(V3::X);
    let y = V3::Z.cross(x).normalized().unwrap_or(V3::Y);
    Transform { x, y, z: x.cross(y), t }
}

impl Route {
    /// The distances at which it starts and ends.
    pub fn ends(&self) -> (f64, f64) {
        match self {
            Route::Pieces(_, len) | Route::Spans(_, len) => (0.0, *len),
            Route::Gradient { ends, .. } | Route::Canted { ends, .. } | Route::Offset { ends, .. } => *ends,
        }
    }

    /// Place and direction at distance `d` (clamped to the route): x along the
    /// curve, y to the left, z up. At a break the direction after it is
    /// taken if `after`, else the one before it.
    pub fn at(&self, d: f64, after: bool) -> Transform {
        let (lo, hi) = self.ends();
        let d = d.clamp(lo, hi);
        match self {
            Route::Pieces(p, _) => {
                let (from, piece) = &p[item_at(p, |p| p.0, d, after)];
                let (at, dir) = piece.along(d - from);
                upright(at, dir)
            }
            Route::Spans(s, _) => {
                let s = &s[item_at(s, |s| s.from, d, after)];
                let (p, dir) = s.at((d - s.from).clamp(0.0, s.len));
                upright(v3(p[0], p[1], 0.0), v3(dir.cos(), dir.sin(), 0.0))
            }
            Route::Gradient { base, spans, .. } => {
                let b = base.at(d, after);
                let s = &spans[item_at(spans, |s| s.from, d, after)];
                let (p, slope) = s.at(s.at_x(d));
                let level = v3(b.x.x, b.x.y, 0.0).normalized().unwrap_or(b.x);
                upright(v3(b.t.x, b.t.y, p[1]), level + V3::Z * slope.tan())
            }
            Route::Canted { base, spans, .. } => {
                let b = base.at(d, after);
                let s = &spans[item_at(spans, |s| s.from, d, after)];
                let (rise, tilt) = s.at(d);
                let h = s.len * 1e-4;
                let (a, c) = ((d - h).max(s.from), (d + h).min(s.from + s.len));
                let slope = if c > a { (s.at(c).0 - s.at(a).0) / (c - a) } else { 0.0 };
                let level = b.x.x.hypot(b.x.y).max(1e-9);
                let f = upright(b.t + V3::Z * rise, b.x * (1.0 / level) + V3::Z * slope);
                let (sin, cos) = tilt.sin_cos();
                Transform { y: f.y * cos + f.z * sin, z: f.z * cos - f.y * sin, ..f }
            }
            Route::Offset { base, at, .. } => {
                let i = item_at(at, |a| a[0], d, after);
                let (p, q) = (at[i], at[(i + 1).min(at.len() - 1)]);
                let place = |d: f64| {
                    let b = base.at(d, after);
                    let f = if q[0] > p[0] { ((d - p[0]) / (q[0] - p[0])).clamp(0.0, 1.0) } else { 0.0 };
                    b.t + b.y * (p[1] + (q[1] - p[1]) * f) + b.z * (p[2] + (q[2] - p[2]) * f)
                };
                let h = (hi - lo) * 1e-6;
                // seen from its side of a break, unless there is nothing there
                let (a, b) = if (after && d + h <= hi) || d - h < lo { (d, d + h) } else { (d - h, d) };
                upright(place(d), place(b) - place(a))
            }
        }
    }

    /// The distances inside the route at which its parts join.
    pub fn joints(&self) -> Vec<f64> {
        let mut out: Vec<f64> = match self {
            Route::Pieces(p, _) => p.iter().map(|p| p.0).collect(),
            Route::Spans(s, _) => s.iter().map(|s| s.from).collect(),
            Route::Gradient { base, spans, .. } => base.joints().into_iter().chain(spans.iter().map(|s| s.from)).collect(),
            Route::Canted { base, spans, .. } => base.joints().into_iter().chain(spans.iter().map(|s| s.from)).collect(),
            Route::Offset { base, at, .. } => base.joints().into_iter().chain(at.iter().map(|a| a[0])).collect(),
        };
        let (lo, hi) = self.ends();
        let eps = 1e-9 * (1.0 + hi.abs());
        out.sort_by(f64::total_cmp);
        out.dedup_by(|a, b| *a - *b <= eps);
        out.retain(|d| *d > lo + eps && *d < hi - eps);
        out
    }

    /// Points from distance `a` to `b`, within the sampling's chord of the curve.
    pub fn points(&self, a: f64, b: f64, s: Sampling) -> Vec<V3> {
        let place = [V3::ZERO];
        let mut out = vec![self.at(a, true).t];
        out.extend(sections(&|d, after| self.at(d, after), (a, &place), (b, &place), &self.joints(), s, false).into_iter().map(|p| p[0]));
        out
    }

    /// Whether it has a cant: a tilt of its own.
    pub fn is_canted(&self) -> bool {
        matches!(self, Route::Canted { .. })
    }

    /// The tilt of a canted curve at distance `d`, from that at its start.
    pub fn tilt(&self, d: f64) -> f64 {
        let Route::Canted { spans, ends, .. } = self else { return 0.0 };
        let at = |d: f64| spans[item_at(spans, |s| s.from, d, false)].at(d).1;
        at(d) - at(ends.0)
    }

    /// The distance of the point nearest to `p`, no sooner than `from`.
    pub fn nearest(&self, p: V3, from: f64) -> f64 {
        let (lo, hi) = self.ends();
        let mut best = (f64::INFINITY, from);
        let mut offer = |d: f64, gap: f64| {
            if d >= from - 1e-9 && gap < best.0 - 1e-9 {
                best = (gap, d);
            }
        };
        match self {
            Route::Pieces(pieces, _) => {
                for (start, piece) in pieces {
                    let (f, gap) = piece.project(p);
                    offer(start + piece.len() * f, gap);
                }
            }
            _ => (0..=1024).map(|i| lo + (hi - lo) * i as f64 / 1024.0).for_each(|d| offer(d, (self.at(d, false).t - p).len())),
        }
        best.1.clamp(lo, hi)
    }
}

/// A frame by the distance along a curve, x along it; a break is seen from after it or from before.
pub(crate) type Frames<'a> = dyn Fn(f64, bool) -> Transform + 'a;

/// `pts` at a break where the route turns from `before` to `after`: moved
/// along the direction before into the plane half way between the two.
pub(crate) fn mitre(pts: &mut [V3], before: &Transform, after: &Transform) {
    if (before.x - after.x).len() < 1e-9 {
        return;
    }
    let Some(n) = (before.x + after.x).normalized() else { return };
    let d = before.x.dot(n);
    if d > 1e-6 {
        pts.iter_mut().for_each(|p| *p = *p - before.x * ((*p - before.t).dot(n) / d));
    }
}

/// A cross section that goes from the points `from.1` at distance `from.0` to
/// those of `to`, both in the coordinates of `frames` there and blended
/// evenly in between: its points at every distance needed to keep to the
/// curve, the last one included, the first one not. `twist`: between two
/// sections there will be triangles, so a twisted strip is divided as well.
pub(crate) fn sections(frames: &Frames, from: (f64, &[V3]), to: (f64, &[V3]), joints: &[f64], s: Sampling, twist: bool) -> Vec<Vec<V3>> {
    let ((a, l0), (b, l1)) = (from, to);
    let eps = 1e-9 * (1.0 + b.abs());
    let place = |d: f64, after: bool| -> Vec<V3> {
        let (f, tf) = ((d - a) / (b - a), frames(d, after));
        l0.iter().zip(l1).map(|(p, q)| tf.point(p.lerp(*q, f))).collect()
    };
    // the points furthest out tell how far the section strays
    let mut probes: Vec<usize> = vec![];
    for l in [l0, l1] {
        for i in 0..8 {
            let (sin, cos) = (TAU * i as f64 / 8.0).sin_cos();
            let dir = v3(0.0, cos, sin);
            probes.extend((0..l.len()).max_by(|i, j| l[*i].dot(dir).total_cmp(&l[*j].dot(dir))));
        }
    }
    let mut seen = crate::FxSet::default();
    probes.retain(|i| seen.insert(*i));
    let at = |d: f64, after: bool| -> Vec<V3> {
        let (f, tf) = ((d - a) / (b - a), frames(d, after));
        probes.iter().map(|i| tf.point(l0[*i].lerp(l1[*i], f))).collect()
    };

    let mut cuts = vec![a];
    cuts.extend(joints.iter().copied().filter(|d| *d > a + eps && *d < b - eps));
    cuts.push(b);
    let mut out = vec![];
    for w in cuts.windows(2) {
        let (lo, hi) = (w[0], w[1]);
        let d = |i: f64, n: usize| lo + (hi - lo) * i / n as f64;
        // the curve may turn by the angle of one segment of a circle at a time
        let dirs: Vec<V3> = (0..=8).map(|i| frames(d(i as f64, 8), i < 8).x).collect();
        let turn: f64 = dirs.windows(2).map(|w| w[0].cross(w[1]).len().atan2(w[0].dot(w[1]))).sum();
        let mut n = ((turn * s.min.max(1) as f64 / TAU - 1e-6).ceil().max(1.0) as usize).min(STEPS_MAX);
        while s.chord > 0.0 && n < STEPS_MAX {
            let (mut gap, mut warp) = (0.0f64, 0.0f64);
            let mut p = at(lo, true);
            for i in 0..n {
                let q = at(d((i + 1) as f64, n), i + 1 < n);
                for f in [0.25, 0.5, 0.75] {
                    for (k, m) in at(d(i as f64 + f, n), true).into_iter().enumerate() {
                        let c = q[k] - p[k];
                        let t = ((m - p[k]).dot(c) / c.dot(c).max(1e-300)).clamp(0.0, 1.0);
                        gap = gap.max((m - p[k] - c * t).len());
                    }
                }
                if twist {
                    for k in 1..p.len() {
                        // how far the two diagonals of the strip pass each other
                        let normal = (q[k] - p[k - 1]).cross(q[k - 1] - p[k]).normalized().unwrap_or(V3::ZERO);
                        warp = warp.max((p[k] + q[k - 1] - p[k - 1] - q[k]).dot(normal).abs() / 4.0);
                    }
                }
                p = q;
            }
            let for_gap = if gap > s.chord { (n as f64 * (gap / s.chord).sqrt() * 1.05).ceil() as usize } else { n };
            // (that shrinks with the step, not with its square)
            let for_warp = if warp > s.chord { ((n as f64 * warp / s.chord).ceil() as usize).next_multiple_of(2).min(TWIST_STEPS_MAX) } else { n };
            let more = for_gap.max(for_warp);
            if more <= n {
                break;
            }
            n = more.min(STEPS_MAX);
        }
        out.extend((1..n).map(|i| place(d(i as f64, n), true)));
        let mut last = place(hi, false);
        if hi < b - eps {
            mitre(&mut last, &frames(hi, false), &frames(hi, true));
        }
        out.push(last);
    }
    out
}

/// Where on a parent curve something is: a length along it or a parameter.
#[derive(Clone, Copy, Debug)]
enum Measure {
    Length(f64),
    Parameter(f64),
}

/// Whether `v` is written as a length along a curve.
pub(crate) fn is_length(v: &Value) -> bool {
    v.type_name().is_some_and(|t| t.ends_with("LENGTHMEASURE"))
}

impl Measure {
    fn read(a: &[Value], i: usize) -> Result<Measure> {
        let x = a.number(i)?;
        Ok(if a.at(i).type_name() == Some("IFCPARAMETERVALUE") { Measure::Parameter(x) } else { Measure::Length(x) })
    }

    /// As a length, where one unit of the parameter is `unit` long.
    fn length(self, unit: f64) -> f64 {
        match self {
            Measure::Length(x) => x,
            Measure::Parameter(x) => x * unit,
        }
    }
}

impl Kernel<'_> {
    /// Curve `id` by the distance along it (each is read once).
    pub(crate) fn route(&self, id: u64) -> Result<Arc<Route>> {
        self.route_d(id, 0)
    }

    fn route_d(&self, id: u64, depth: usize) -> Result<Arc<Route>> {
        if depth > 8 {
            bail!("curve nesting too deep");
        }
        if let Some(r) = self.routes.read().unwrap().get(&id) {
            return Ok(r.clone());
        }
        let r = Arc::new(self.read_route(id, depth)?);
        let (lo, hi) = r.ends();
        if !(hi - lo > self.eps && (hi - lo).is_finite()) {
            bail!("curve #{id} has no length");
        }
        self.routes.write().unwrap().insert(id, r.clone());
        Ok(r)
    }

    /// Whether curve `id` is measured by the distance along it.
    pub(crate) fn is_alignment(&self, id: u64) -> bool {
        match self.model.type_of(id) {
            Some("IFCCURVESEGMENT" | "IFCGRADIENTCURVE" | "IFCSEGMENTEDREFERENCECURVE" | "IFCOFFSETCURVEBYDISTANCES") => true,
            Some("IFCCOMPOSITECURVE") => self.type_and_args(id).is_ok_and(|(_, a)| a.at(0).as_refs().first().is_some_and(|s| self.model.type_of(*s) == Some("IFCCURVESEGMENT"))),
            _ => false,
        }
    }

    fn read_route(&self, id: u64, depth: usize) -> Result<Route> {
        let (ty, a) = self.type_and_args(id)?;
        let common = |base: &Route, from: f64, to: f64| {
            let (lo, hi) = base.ends();
            (lo.max(from), hi.min(to))
        };
        match ty {
            "IFCCURVESEGMENT" | "IFCCOMPOSITECURVE" if self.is_alignment(id) => {
                let spans = self.spans(&if ty == "IFCCURVESEGMENT" { vec![id] } else { a.at(0).as_refs() }, false)?;
                let len = spans.last().map_or(0.0, |s| s.from + s.len);
                Ok(Route::Spans(spans, len))
            }
            "IFCGRADIENTCURVE" => {
                let base = self.route_d(a.reference(2)?, depth + 1)?;
                let spans = self.spans(&a.at(0).as_refs(), true)?;
                let last = &spans[spans.len() - 1];
                let ends = common(&base, spans[0].from, last.at(last.len).0[0]);
                Ok(Route::Gradient { base, spans, ends })
            }
            "IFCSEGMENTEDREFERENCECURVE" => {
                let base = self.route_d(a.reference(2)?, depth + 1)?;
                let spans = self.cants(&a, base.ends().1)?;
                let last = &spans[spans.len() - 1];
                let ends = common(&base, spans[0].from, last.from + last.len);
                Ok(Route::Canted { base, spans, ends })
            }
            "IFCOFFSETCURVEBYDISTANCES" => {
                let base = self.route_d(a.reference(0)?, depth + 1)?;
                let mut at = vec![];
                for p in a.at(1).as_refs() {
                    let (_, p) = self.type_and_args(p)?;
                    at.push([p.number(0)?, p.opt_number(1).unwrap_or(0.0), p.opt_number(2).unwrap_or(0.0)]);
                }
                if at.is_empty() || at.windows(2).any(|w| w[1][0] < w[0][0]) {
                    bail!("the offsets of curve #{id} are not in order");
                }
                let ends = base.ends();
                Ok(Route::Offset { base, at, ends })
            }
            _ => {
                let mut pieces = vec![];
                self.route_pieces(id, depth, &mut pieces)?;
                let (mut len, mut out) = (0.0, vec![]);
                for p in pieces {
                    if p.len() > super::tol::COINCIDENT {
                        out.push((len, p));
                        len += p.len();
                    }
                }
                Ok(Route::Pieces(out, len))
            }
        }
    }

    /// The lines and arcs of curve `id`, circles kept exact.
    fn route_pieces(&self, id: u64, depth: usize, out: &mut Vec<Piece>) -> Result<()> {
        if depth > 8 {
            bail!("curve nesting too deep");
        }
        let (ty, a) = self.type_and_args(id)?;
        match ty {
            "IFCCOMPOSITECURVE" | "IFCCOMPOSITECURVEONSURFACE" | "IFCBOUNDARYCURVE" | "IFCOUTERBOUNDARYCURVE" => {
                for s in a.at(0).as_refs() {
                    let (sty, sa) = self.type_and_args(s)?;
                    if !sty.ends_with("COMPOSITECURVESEGMENT") {
                        bail!("unsupported composite segment {sty}");
                    }
                    let mut p = vec![];
                    self.route_pieces(sa.reference(2)?, depth + 1, &mut p)?;
                    if sa.at(1).as_bool() == Some(false) {
                        p = p.iter().rev().map(Piece::reversed).collect();
                    }
                    out.append(&mut p);
                }
            }
            "IFCSURFACECURVE" | "IFCINTERSECTIONCURVE" | "IFCSEAMCURVE" => self.route_pieces(a.reference(0)?, depth + 1, out)?,
            "IFCCIRCLE" => {
                let c = self.conic(id)?;
                out.extend([0.0, PI].map(|t| Piece::arc(c.at(t), c.at(t + PI / 2.0), c.at(t + PI))));
            }
            "IFCTRIMMEDCURVE" if self.model.type_of(a.reference(0)?) == Some("IFCCIRCLE") => {
                // many points, all of them on the circle: any three give it back
                let pts = self.curve(id, &mut ItemContext::new(Sampling::fixed(4096)))?;
                let n = pts.len().saturating_sub(1);
                let m = n / 2;
                if n < 4 {
                    out.extend(pts.windows(2).map(|w| Piece::Line(w[0], w[1])));
                } else {
                    out.push(Piece::arc(pts[0], pts[m / 2], pts[m]));
                    out.push(Piece::arc(pts[m], pts[m + (n - m) / 2], pts[n]));
                }
            }
            _ => out.extend(self.pieces(id, 0, &mut ItemContext::new(self.sampling()))?),
        }
        Ok(())
    }

    /// The stretch, by distance, of composite curve `id` from its parameter
    /// `start` to `end`, whose segments follow each other with the parameters
    /// of their own curves. `None`: the whole curve, or one of its segments has
    /// parameters that are not supported.
    pub(crate) fn composite_stretch(&self, id: u64, start: Option<f64>, end: Option<f64>) -> Result<Option<(f64, f64)>> {
        let (ty, a) = self.type_and_args(id)?;
        // 0 to 1 is how some exporters write a whole curve, whatever its parameters
        if ty != "IFCCOMPOSITECURVE" || (start.is_none() && end.is_none()) || (start.unwrap_or(0.0) == 0.0 && end == Some(1.0)) {
            return Ok(None);
        }
        // (parameter, distance) where a piece ends
        let mut knots = vec![(0.0, 0.0)];
        let (mut t, mut d) = (0.0, 0.0);
        let mut last: Option<V3> = None;
        for s in a.at(0).as_refs() {
            let (_, segment) = self.type_and_args(s)?;
            let Some(mut pieces) = self.parametrised(segment.reference(2)?)? else { return Ok(None) };
            if segment.at(1).as_bool() == Some(false) {
                pieces = pieces.iter().rev().map(|(width, p)| (*width, p.reversed())).collect();
            }
            for (width, p) in pieces {
                // segments that do not follow each other are put in order where the curve is drawn whole
                if last.is_some_and(|l| (p.along(0.0).0 - l).len() > self.eps * 100.0) {
                    return Ok(None);
                }
                last = Some(p.along(p.len()).0);
                (t, d) = (t + width, d + if p.len() > super::tol::COINCIDENT { p.len() } else { 0.0 });
                knots.push((t, d));
            }
        }
        let near = t * 1e-6;
        let (from, to) = (start.unwrap_or(0.0).max(0.0), end.unwrap_or(t).min(t));
        if (from <= near && to >= t - near) || to - from <= near || !(to - from).is_finite() {
            return Ok(None);
        }
        Ok(Some((super::curve::interpolate(&knots, from), super::curve::interpolate(&knots, to))))
    }

    /// The pieces of curve `id`, each with how much the parameter grows along
    /// it (evenly); `None` when that is not known.
    fn parametrised(&self, id: u64) -> Result<Option<Vec<(f64, Piece)>>> {
        let (ty, a) = self.type_and_args(id)?;
        let basis = if ty == "IFCTRIMMEDCURVE" { a.reference(0)? } else { id };
        let (basis_type, basis_args) = self.type_and_args(basis)?;
        // length of one unit of the parameter
        let unit = match (ty, basis_type) {
            ("IFCPOLYLINE" | "IFCINDEXEDPOLYCURVE", _) => None,
            (_, "IFCCIRCLE") => {
                let trims = [1, 2].into_iter().flat_map(|i| a.at(i).as_list().unwrap_or(&[]).iter().filter_map(Value::as_f64));
                Some(self.conic(basis)?.rx * if ty == "IFCTRIMMEDCURVE" { self.angle_factor(trims) } else { self.angle_unit })
            }
            ("IFCTRIMMEDCURVE", "IFCLINE") => {
                let (_, vector) = self.type_and_args(basis_args.reference(1)?)?;
                Some(vector.opt_number(1).unwrap_or(1.0).abs())
            }
            _ => return Ok(None),
        };
        if unit.is_some_and(|u| !(u > 0.0 && u.is_finite())) {
            return Ok(None);
        }
        let mut pieces = vec![];
        self.route_pieces(id, 0, &mut pieces)?;
        Ok(Some(pieces.into_iter().map(|p| (unit.map_or(1.0, |u| p.len() / u), p)).collect()))
    }

    /// IfcCurveSegments `ids` in their plane; `vertical`: that of distance and height.
    fn spans(&self, ids: &[u64], vertical: bool) -> Result<Vec<Span>> {
        let mut out: Vec<Span> = vec![];
        let place = |id: u64| -> Result<Transform> { self.placement(self.type_and_args(id)?.1.at(1)) };
        let mut from = 0.0;
        for (i, id) in ids.iter().enumerate() {
            let (ty, a) = self.type_and_args(*id)?;
            if ty != "IFCCURVESEGMENT" {
                bail!("unsupported curve segment {ty}");
            }
            let tf = place(*id)?;
            let next = ids.get(i + 1).and_then(|n| place(*n).ok()).map(|t| [t.t.x, t.t.y]);
            // the last one often has no length: it only says where the curve ends
            if a.opt_number(3) == Some(0.0) {
                continue;
            }
            let o = [tf.t.x, tf.t.y];
            let mut best: Option<(f64, Span)> = None;
            for (form, len) in self.forms(&a)? {
                let s = Span { from: if vertical { o[0] } else { from }, len, o, turn: tf.x.y.atan2(tf.x.x), form };
                let end = s.at(len).0;
                let miss = next.map_or(0.0, |n| (end[0] - n[0]).hypot(end[1] - n[1]));
                if best.as_ref().is_none_or(|b| miss < b.0) {
                    best = Some((miss, s));
                }
            }
            let Some((_, s)) = best else { bail!("curve segment #{id} has no length") };
            from += s.len;
            out.push(s);
        }
        if out.is_empty() {
            bail!("its curve segments have no length");
        }
        if vertical && out.windows(2).any(|w| w[1].from < w[0].from - self.eps) {
            bail!("the segments of the gradient curve are not in order");
        }
        Ok(out)
    }

    /// The segments of an IfcSegmentedReferenceCurve (its attributes `a`),
    /// whose base curve ends at distance `to`.
    fn cants(&self, a: &[Value], to: f64) -> Result<Vec<Cant>> {
        let mut at = vec![];
        for id in a.at(0).as_refs() {
            let (_, s) = self.type_and_args(id)?;
            at.push((self.placement(s.at(1))?, s));
        }
        let end = a.opt_reference(3).and_then(|_| self.placement(a.at(3)).ok());
        let say = |tf: &Transform| (tf.t.y, (-tf.z.y).atan2(tf.z.z));
        let mut out: Vec<Cant> = vec![];
        for (i, (tf, s)) in at.iter().enumerate() {
            if s.opt_number(3) == Some(0.0) {
                continue;
            }
            let next = at.get(i + 1).map(|n| &n.0).or(end.as_ref());
            // of the readings of its length, the one that reaches the next segment
            let gap = |len: f64| (tf.t.x + len - next.map_or(to, |n| n.t.x)).abs();
            let Some((form, len)) = self.forms(s)?.into_iter().min_by(|a, b| gap(a.1).total_cmp(&gap(b.1))) else { continue };
            let (start, stop) = (say(tf), say(next.unwrap_or(tf)));
            out.push(Cant { from: tf.t.x, len, form, rise: [start.0, stop.0], tilt: [start.1, stop.1] });
        }
        if out.is_empty() || out.windows(2).any(|w| w[1].from < w[0].from - self.eps) {
            bail!("the cant segments have no length or are not in order");
        }
        Ok(out)
    }

    /// The shape and the length of an IfcCurveSegment (its attributes `a`),
    /// the likeliest reading first.
    fn forms(&self, a: &[Value]) -> Result<Vec<(Form, f64)>> {
        let (start, size) = (Measure::read(a, 2)?, Measure::read(a, 3)?);
        let (ty, p) = self.type_and_args(a.reference(4)?)?;
        let simple = |h: Heading, unit: f64| {
            let (s0, len) = (start.length(unit), size.length(unit));
            (Form::heading(h, s0, len), len.abs())
        };
        // the terms of a spiral are lengths; one left out (or 0) does nothing
        let term = |i: usize| p.opt_number(i).filter(|t| *t != 0.0);
        let needed = |i: usize| match term(i) {
            Some(t) => Ok(t),
            None => bail!("{ty} without its first term"),
        };
        let mut h = Heading::default();
        Ok(match ty {
            "IFCLINE" => {
                let (_, v) = self.type_and_args(p.reference(1)?)?;
                vec![simple(h, v.opt_number(1).unwrap_or(1.0))]
            }
            "IFCCIRCLE" => {
                let r = needed(1)?.abs();
                vec![simple(Heading::circle(r), r * self.angle_unit)]
            }
            "IFCCLOTHOID" => {
                let c = needed(1)?;
                h.c[2] = c.signum() / (2.0 * c * c);
                let mut out = vec![simple(h.clone(), c.abs() * PI.sqrt())];
                // often a length although it is written as a parameter
                if matches!(start, Measure::Parameter(_)) || matches!(size, Measure::Parameter(_)) {
                    out.push(simple(h, 1.0));
                }
                out
            }
            "IFCSECONDORDERPOLYNOMIALSPIRAL" | "IFCTHIRDORDERPOLYNOMIALSPIRAL" | "IFCSEVENTHORDERPOLYNOMIALSPIRAL" => {
                let order = match ty {
                    "IFCSECONDORDERPOLYNOMIALSPIRAL" => 2,
                    "IFCTHIRDORDERPOLYNOMIALSPIRAL" => 3,
                    _ => 7,
                };
                // the highest term comes first; term k bends by s^k / A^(k + 1)
                for k in 0..=order {
                    if let Some(t) = term(1 + order - k) {
                        h.c[k + 1] = t.signum() / t.abs().powi(k as i32 + 1) / (k + 1) as f64;
                    }
                }
                vec![simple(h, 1.0)]
            }
            "IFCCOSINESPIRAL" => {
                let len = size.length(1.0).abs();
                h.c[1] = term(2).map_or(0.0, |t| 1.0 / t);
                h.sin = [len / (PI * needed(1)?), PI / len];
                vec![simple(h, 1.0)]
            }
            "IFCSINESPIRAL" => {
                let len = size.length(1.0).abs();
                h.c[1] = term(3).map_or(0.0, |t| 1.0 / t);
                h.c[2] = term(2).map_or(0.0, |t| t.signum() / (2.0 * t * t));
                h.cos = [-len / (TAU * needed(1)?), TAU / len];
                vec![simple(h, 1.0)]
            }
            "IFCPOLYNOMIALCURVE" => {
                let [x, y] = [1, 2].map(|i| p.at(i).as_f64s().unwrap_or_default());
                match Form::polynomial(x, y, start, size) {
                    Some(f) => vec![f],
                    None => bail!("degenerate polynomial curve"),
                }
            }
            _ => bail!("unsupported parent curve {ty} of a curve segment"),
        })
    }

    /// IfcPointByDistanceExpression: the place, with the directions of the curve there.
    pub(crate) fn point_on_curve(&self, id: u64) -> Result<Transform> {
        let (ty, a) = self.type_and_args(id)?;
        if ty != "IFCPOINTBYDISTANCEEXPRESSION" {
            bail!("expected a point on a curve, not {ty}");
        }
        let f = self.route(a.reference(4)?)?.at(a.number(0)?, false);
        let [along, left, up] = [3, 1, 2].map(|i| a.opt_number(i).unwrap_or(0.0));
        Ok(Transform { t: f.point(v3(along, left, up)), ..f })
    }

    /// IfcAxis2PlacementLinear (its attributes `a`): without an axis and a
    /// direction of its own, those of the curve.
    pub(crate) fn placement_on_curve(&self, a: &[Value]) -> Result<Transform> {
        let (axis, along) = (self.direction(a.at(1)), self.direction(a.at(2)));
        let location = a.reference(0)?;
        if self.model.type_of(location) == Some("IFCCARTESIANPOINT") {
            return Ok(frame(self.point(a.at(0))?, axis, along));
        }
        let f = self.point_on_curve(location)?;
        Ok(match (axis, along) {
            (None, None) => f,
            (Some(z), x) => frame(f.t, Some(z), Some(x.unwrap_or(f.x))),
            (None, Some(x)) => upright(f.t, x),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(h: Heading, s0: f64, len: f64) -> Span {
        Span { from: 0.0, len: len.abs(), o: [0.0; 2], turn: 0.0, form: Form::heading(h, s0, len) }
    }

    fn near(p: P2, q: P2) -> bool {
        (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-11
    }

    #[test]
    fn arcs_run_both_ways() {
        let quarter = PI / 2.0 * 10.0;
        for side in [1.0, -1.0] {
            let (p, d) = span(Heading::circle(10.0), 3.0, side * quarter).at(quarter);
            assert!(near(p, [10.0, side * 10.0]) && (d - side * PI / 2.0).abs() < 1e-12, "{p:?} {d}");
        }
    }

    #[test]
    fn clothoid_ends_where_its_series_says() {
        // x + iy = Σ iⁿ L τⁿ / (n! (2n + 1)), τ = L² / 2A²
        let (a, l) = (1.5f64, 3.0f64);
        let tau = l * l / (2.0 * a * a);
        let (mut end, mut term) = ([0.0, 0.0], l);
        for n in 0..40 {
            let part = term / (2 * n + 1) as f64;
            match n % 4 {
                0 => end[0] += part,
                1 => end[1] += part,
                2 => end[0] -= part,
                _ => end[1] -= part,
            }
            term *= tau / (n + 1) as f64;
        }
        let mut h = Heading::default();
        h.c[2] = 1.0 / (2.0 * a * a);
        let s = span(h.clone(), 0.0, l);
        let (p, d) = s.at(l);
        assert!(near(p, end) && (d - tau).abs() < 1e-12, "{p:?} {end:?}");
        // a point on the way, as the end of a shorter one; and back from the end
        assert!(near(s.at(1.234).0, span(h.clone(), 0.0, 1.234).at(1.234).0));
        let back = span(h, l, -l).at(l).0;
        assert!((back[0].hypot(back[1]) - end[0].hypot(end[1])).abs() < 1e-12);
    }

    #[test]
    fn polynomial_by_length_and_by_parameter() {
        // y = x²/2: its length to x = 1 is (√2 + asinh 1) / 2
        let l = (2f64.sqrt() + 1f64.asinh()) / 2.0;
        let parabola = |start, size| Form::polynomial(vec![0.0, 1.0], vec![0.0, 0.0, 0.5], start, size).unwrap();
        for size in [Measure::Length(l), Measure::Parameter(1.0)] {
            let (form, len) = parabola(Measure::Length(0.0), size);
            let (p, d) = form.at(len, len);
            assert!((len - l).abs() < 1e-11 && near(p, [1.0, 0.5]) && (d - PI / 4.0).abs() < 1e-11, "{p:?}");
        }
        // from x = 1 back to 0, seen from its start
        let (form, len) = parabola(Measure::Parameter(1.0), Measure::Parameter(-1.0));
        let (p, d) = form.at(len, len);
        assert!(near(p, [1.5 / 2f64.sqrt(), -0.5 / 2f64.sqrt()]) && (d + PI / 4.0).abs() < 1e-11, "{p:?} {d}");
    }
}
