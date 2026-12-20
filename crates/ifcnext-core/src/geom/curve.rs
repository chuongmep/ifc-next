//! Curve discretisation: polylines, indexed poly curves (with arcs),
//! composite / trimmed curves, conics, B-splines and offset curves.

use super::route::{mitre, sections};
use super::{tol, v3_from, zero_based, ArgsExt, ItemContext, Kernel};
use crate::math::{v3, Tf, V3};
use crate::tess::{offset_polyline, segments_for, Sampling};
use crate::{bail, Result, Value};
use std::f64::consts::TAU;

/// Circle or ellipse in its placement frame.
pub(crate) struct Conic {
    pub tf: Tf,
    pub rx: f64,
    pub ry: f64,
}

impl Conic {
    pub fn at(&self, t: f64) -> V3 {
        self.tf.point(v3(self.rx * t.cos(), self.ry * t.sin(), 0.0))
    }
    pub fn param_of(&self, p: V3) -> f64 {
        let l = p - self.tf.t;
        (l.dot(self.tf.y) / self.ry).atan2(l.dot(self.tf.x) / self.rx)
    }
    /// Points from parameter `t0` to `t1` going counter-clockwise when `ccw`.
    /// Empty if a parameter is not finite.
    pub fn arc(&self, t0: f64, mut t1: f64, ccw: bool, segs: Sampling) -> Vec<V3> {
        if !(t0.is_finite() && t1.is_finite()) {
            return vec![];
        }
        // bring a sweep in the wrong direction into (0, 2π] without looping:
        // stepping by 2π would never finish for huge parameters
        let fold = |d: f64| {
            let d = d.rem_euclid(TAU);
            if d <= 1e-12 || d >= TAU - 1e-12 {
                TAU
            } else {
                d
            }
        };
        if ccw && t1 <= t0 + 1e-12 {
            t1 = t0 + fold(t1 - t0);
        } else if !ccw && t1 >= t0 - 1e-12 {
            t1 = t0 - fold(t0 - t1);
        }
        let n = segments_for(t1 - t0, segs.at(self.rx.max(self.ry)));
        (0..=n).map(|k| self.at(t0 + (t1 - t0) * k as f64 / n as f64)).collect()
    }
}

fn push_dedup(out: &mut Vec<V3>, pts: impl IntoIterator<Item = V3>) {
    for p in pts {
        if out.last().is_none_or(|l| (*l - p).len() > tol::COINCIDENT) {
            out.push(p);
        }
    }
}

/// Circular arc from `c + u r` turning towards `w` by `sweep` radians.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Arc {
    c: V3,
    u: V3,
    w: V3,
    r: f64,
    sweep: f64,
}

impl Arc {
    /// The arc through three points, or the points to use instead when
    /// they do not define one (collinear).
    fn through(p1: V3, p2: V3, p3: V3) -> std::result::Result<Arc, Vec<V3>> {
        let a = p1 - p3;
        let b = p2 - p3;
        let axb = a.cross(b);
        let d = 2.0 * axb.dot(axb);
        if d < 1e-18 * (a.dot(a) * b.dot(b)).max(1e-300) {
            return Err(vec![p1, p3]);
        }
        let c = p3 + (b * a.dot(a) - a * b.dot(b)).cross(axb) * (1.0 / d);
        let r = (p1 - c).len();
        let Some(n) = (p2 - p1).cross(p3 - p2).norm() else { return Err(vec![p1, p2, p3]) };
        let u = (p1 - c) * (1.0 / r);
        let w = n.cross(u);
        let arc = Arc { c, u, w, r, sweep: 0.0 };
        Ok(Arc { sweep: arc.angle_of(p3), ..arc })
    }

    /// Angle of `q` round the centre in `[0, 2π)`, from the start.
    fn angle_of(&self, q: V3) -> f64 {
        let t = (q - self.c).dot(self.w).atan2((q - self.c).dot(self.u));
        if t < 0.0 {
            t + TAU
        } else {
            t
        }
    }

    /// Point at fraction `f` of the sweep.
    fn at(&self, f: f64) -> V3 {
        self.at_angle(self.sweep * f)
    }

    fn at_angle(&self, t: f64) -> V3 {
        self.c + (self.u * t.cos() + self.w * t.sin()) * self.r
    }

    /// Points from fraction `f0` to `f1` of the sweep.
    fn points(&self, f0: f64, f1: f64, segs: Sampling) -> Vec<V3> {
        let (t0, dt) = (self.sweep * f0, self.sweep * (f1 - f0));
        let k = segments_for(dt, segs.at(self.r));
        (0..=k).map(|i| self.at_angle(t0 + dt * i as f64 / k as f64)).collect()
    }
}

/// Points of the circular arc through three points (straight if collinear).
pub fn arc3(p1: V3, p2: V3, p3: V3, segs: Sampling) -> Vec<V3> {
    match Arc::through(p1, p2, p3) {
        Ok(arc) => arc.points(0.0, 1.0, segs),
        Err(pts) => pts,
    }
}

/// One unit of parameter of a polyline or an indexed poly curve.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Piece {
    Line(V3, V3),
    Arc(Arc),
}

impl Piece {
    /// The arc segment through three points (a line if they are collinear).
    pub(super) fn arc(p1: V3, p2: V3, p3: V3) -> Piece {
        match Arc::through(p1, p2, p3) {
            Ok(arc) => Piece::Arc(arc),
            Err(_) => Piece::Line(p1, p3),
        }
    }

    fn at(&self, f: f64) -> V3 {
        match self {
            Piece::Line(a, b) => a.lerp(*b, f),
            Piece::Arc(arc) => arc.at(f),
        }
    }

    pub(super) fn len(&self) -> f64 {
        match self {
            Piece::Line(a, b) => (*b - *a).len(),
            Piece::Arc(arc) => arc.r * arc.sweep,
        }
    }

    /// The point at distance `d` from the start, and the direction there.
    pub(super) fn along(&self, d: f64) -> (V3, V3) {
        match self {
            Piece::Line(a, b) => {
                let t = (*b - *a).norm().unwrap_or(V3::X);
                (*a + t * d, t)
            }
            Piece::Arc(arc) => {
                let t = d / arc.r;
                (arc.at_angle(t), arc.w * t.cos() - arc.u * t.sin())
            }
        }
    }

    pub(super) fn reversed(&self) -> Piece {
        match *self {
            Piece::Line(a, b) => Piece::Line(b, a),
            Piece::Arc(arc) => {
                let (s, c) = arc.sweep.sin_cos();
                Piece::Arc(Arc { u: arc.u * c + arc.w * s, w: arc.u * s - arc.w * c, ..arc })
            }
        }
    }

    /// Fraction of the piece nearest to `q`, and how far `q` is from it.
    pub(super) fn project(&self, q: V3) -> (f64, f64) {
        let f = match self {
            Piece::Line(a, b) => {
                let ab = *b - *a;
                ((q - *a).dot(ab) / ab.dot(ab).max(1e-300)).clamp(0.0, 1.0)
            }
            Piece::Arc(arc) => {
                let t = arc.angle_of(q);
                if t <= arc.sweep {
                    t / arc.sweep.max(1e-300)
                } else if (arc.at(0.0) - q).len() < (arc.at(1.0) - q).len() {
                    // past the end: whichever end is nearer
                    0.0
                } else {
                    1.0
                }
            }
        };
        (f, (self.at(f) - q).len())
    }
}

/// Parameter of the point of `pieces` nearest to `q` (the first, if several are).
fn param_of(pieces: &[Piece], q: V3) -> f64 {
    let mut best = (f64::INFINITY, 0.0);
    for (k, p) in pieces.iter().enumerate() {
        let (f, d) = p.project(q);
        if d < best.0 {
            best = (d, k as f64 + f);
        }
    }
    best.1
}

/// Points of `pieces` between parameters `t0` and `t1` (clamped to the
/// curve), in that order.
fn trace(pieces: &[Piece], t0: f64, t1: f64, segs: Sampling) -> Vec<V3> {
    let n = pieces.len();
    let (t0, t1) = (t0.clamp(0.0, n as f64), t1.clamp(0.0, n as f64));
    if t0 > t1 {
        let mut p = trace(pieces, t1, t0, segs);
        p.reverse();
        return p;
    }
    // the piece a parameter lies in: an integer one ends the piece before
    let first = (t0.floor() as usize).min(n - 1);
    let last = (t1.ceil() as usize).clamp(1, n) - 1;
    let mut out = vec![pieces[first].at(t0 - first as f64)];
    for (k, p) in pieces.iter().enumerate().take(last + 1).skip(first) {
        let f0 = if k == first { t0 - k as f64 } else { 0.0 };
        let f1 = if k == last { t1 - k as f64 } else { 1.0 };
        match p {
            Piece::Line(..) => push_dedup(&mut out, [p.at(f1)]),
            Piece::Arc(arc) => push_dedup(&mut out, arc.points(f0, f1, segs)),
        }
    }
    out
}

/// IfcTrimmedCurve on a polyline or an indexed poly curve: from parameter
/// `t1` to `t2`, along the curve's direction when `sense`, against it
/// otherwise. A closed curve is followed through its start point when the
/// trims run the other way; an open one simply from `t1` to `t2`.
fn trim_pieces(pieces: &[Piece], t1: f64, t2: f64, sense: bool, segs: Sampling) -> Vec<V3> {
    let n = pieces.len() as f64;
    let (t1, t2) = (t1.clamp(0.0, n), t2.clamp(0.0, n));
    let closed = (pieces[0].at(0.0) - pieces[pieces.len() - 1].at(1.0)).len() <= tol::PATH_POINT_EPS;
    let (end, start) = if sense { (n, 0.0) } else { (0.0, n) };
    if closed && (t2 - t1) * (end - start) < 0.0 {
        let mut out = trace(pieces, t1, end, segs);
        push_dedup(&mut out, trace(pieces, start, t2, segs));
        return out;
    }
    trace(pieces, t1, t2, segs)
}

/// A (rational) B-spline curve, evaluated with de Boor's algorithm.
pub(crate) struct Spline {
    deg: usize,
    ctrl: Vec<V3>,
    /// One per control point; empty: all 1.
    weights: Vec<f64>,
    knots: Vec<f64>,
}

/// Most samples of one curve.
const SAMPLES_MAX: usize = 4096;

/// Points of the curve `at` between 0 and 1 in equal steps: at least `min` of
/// them, and as many more as keep it within `chord` (0: any distance) of the polyline.
fn even(at: impl Fn(f64) -> V3, min: usize, chord: f64) -> Vec<V3> {
    let mut n = min.max(1);
    loop {
        let pts: Vec<V3> = (0..=n).map(|i| at(i as f64 / n as f64)).collect();
        if chord <= 0.0 || n >= SAMPLES_MAX {
            return pts;
        }
        // the curve strays from a chord by at most about what it does at its quarters
        let gap = (0..n)
            .flat_map(|i| [0.25, 0.5, 0.75].map(|f| (i, f)))
            .map(|(i, f)| {
                let (p, d) = (at((i as f64 + f) / n as f64), pts[i + 1] - pts[i]);
                let s = ((p - pts[i]).dot(d) / d.dot(d).max(1e-300)).clamp(0.0, 1.0);
                (p - pts[i] - d * s).len()
            })
            .fold(0.0, f64::max);
        if gap <= chord {
            return pts;
        }
        // the gap shrinks with the square of the step
        n = ((n as f64 * (gap / chord).sqrt() * 1.05).ceil() as usize).clamp(n + 1, SAMPLES_MAX);
    }
}

impl Spline {
    /// `None` when the degree, the control points and the knots do not fit together.
    pub fn new(deg: usize, ctrl: Vec<V3>, weights: Option<Vec<f64>>, knots: Vec<f64>) -> Option<Spline> {
        let n = ctrl.len();
        if deg == 0 || deg >= n || n + deg + 1 != knots.len() || !knots.is_sorted() || !knots.iter().all(|k| k.is_finite()) || knots[n] <= knots[deg] {
            return None;
        }
        let mut weights = weights.unwrap_or_default();
        if !weights.is_empty() {
            weights.resize(n, 1.0);
        }
        Some(Spline { deg, ctrl, weights, knots })
    }

    /// First and last parameter.
    pub fn domain(&self) -> (f64, f64) {
        (self.knots[self.deg], self.knots[self.ctrl.len()])
    }

    /// Point at parameter `t`, with the weight it was divided by.
    pub fn at(&self, t: f64) -> V3 {
        let (deg, n, knots) = (self.deg, self.ctrl.len(), &self.knots);
        let mut k = deg;
        while k + 1 < n && knots[k + 1] <= t {
            k += 1;
        }
        let w = |i: usize| self.weights.get(i).copied().unwrap_or(1.0);
        let mut d: Vec<(V3, f64)> = (k - deg..=k).map(|i| (self.ctrl[i] * w(i), w(i))).collect();
        for r in 1..=deg {
            for j in (r..=deg).rev() {
                let i = k - deg + j;
                let den = knots[i + deg + 1 - r] - knots[i];
                let a = if den.abs() < 1e-300 { 0.0 } else { (t - knots[i]) / den };
                d[j] = (d[j - 1].0 * (1.0 - a) + d[j].0 * a, d[j - 1].1 * (1.0 - a) + d[j].1 * a);
            }
        }
        let (p, wt) = d[deg];
        p * (1.0 / if wt.abs() < 1e-300 { 1.0 } else { wt })
    }

    /// Points from `t0` to `t1` (which may run backwards) in equal steps:
    /// at least `min` of them, and as many more as keep the curve within
    /// `chord` (0: any distance) of the polyline.
    fn even(&self, t0: f64, t1: f64, min: usize, chord: f64) -> Vec<V3> {
        even(|f| self.at(t0 + (t1 - t0) * f), min, if self.deg < 2 { 0.0 } else { chord })
    }

    /// The parameters inside the domain where the curve may turn sharply
    /// (knots repeated as often as the degree).
    fn corners(&self) -> Vec<f64> {
        let (lo, hi) = self.domain();
        let mut out: Vec<f64> = self.knots.windows(self.deg).filter(|w| w[0] == w[self.deg - 1] && w[0] > lo && w[0] < hi).map(|w| w[0]).collect();
        out.dedup();
        out
    }

    /// The curve, or the part between the parameters `range` (clamped to the
    /// domain; it may run backwards), within `chord` of its points. `samples`:
    /// the fewest steps over the whole range.
    pub fn points(&self, range: Option<(f64, f64)>, samples: usize, chord: f64) -> Vec<V3> {
        let (lo, hi) = self.domain();
        let (t0, t1) = range.map_or((lo, hi), |(a, b)| (a.clamp(lo, hi), b.clamp(lo, hi)));
        let (a, b) = (t0.min(t1), t0.max(t1));
        let mut stops = vec![a];
        stops.extend(self.corners().into_iter().filter(|t| *t > a && *t < b));
        stops.push(b);
        let mut out = vec![self.at(a)];
        for w in stops.windows(2) {
            let share = if b > a { samples as f64 * (w[1] - w[0]) / (b - a) } else { 1.0 };
            let least = if self.deg == 1 { 1 } else { (share - 1e-9).ceil().max(2.0) as usize };
            out.extend(self.even(w[0], w[1], least, chord).into_iter().skip(1));
        }
        if t0 > t1 {
            out.reverse();
        }
        out
    }

    /// Direction of the curve at parameter `t`, seen from inside the domain.
    fn tangent(&self, t: f64) -> Option<V3> {
        let (lo, hi) = self.domain();
        let h = (hi - lo) * 1e-6;
        (self.at((t + h).min(hi)) - self.at((t - h).max(lo))).norm()
    }
}

/// Degree of an IfcBSplineCurveWithKnots (its attributes `a`).
fn bspline_degree(a: &[Value]) -> usize {
    a.at(0).as_int().unwrap_or(1).max(1) as usize
}

/// Knots of an IfcBSplineCurveWithKnots with `n` control points, each repeated
/// as its multiplicity says. Empty when the degree needs more control points.
fn bspline_knots(a: &[Value], deg: usize, n: usize) -> Vec<f64> {
    knot_vector(a.at(5), a.at(6), n, deg)
}

/// Knots `values` for `n` control points, each repeated as `multiplicities`
/// say. Empty when the degree needs more control points.
pub(super) fn knot_vector(multiplicities: &Value, values: &Value, n: usize, deg: usize) -> Vec<f64> {
    if deg >= n {
        return vec![];
    }
    let mults: Vec<i64> = multiplicities.as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_int()).collect();
    let kv = values.as_f64s().unwrap_or_default();
    // a valid knot vector has n + deg + 1 entries: capping absurd
    // multiplicities keeps an invalid one invalid without allocating gigabytes
    let cap = n + deg + 2;
    kv.iter().zip(&mults).flat_map(|(k, &m)| std::iter::repeat_n(*k, usize::try_from(m).unwrap_or(0).min(cap))).take(cap).collect()
}

enum Trim {
    Point(V3),
    Param(f64),
}

impl Kernel<'_> {
    pub(crate) fn conic(&self, id: u64) -> Result<Conic> {
        let (ty, a) = self.ent(id)?;
        let tf = self.placement(a.at(0))?;
        Ok(match ty {
            "IFCCIRCLE" => {
                let r = a.number(1)?;
                Conic { tf, rx: r, ry: r }
            }
            "IFCELLIPSE" => Conic { tf, rx: a.number(1)?, ry: a.number(2)? },
            _ => bail!("{ty} is not a conic"),
        })
    }

    /// Discretise a curve to a polyline (2D curves get z = 0).
    pub(crate) fn curve(&self, id: u64, cx: &mut ItemContext) -> Result<Vec<V3>> {
        self.curve_d(id, 0, cx)
    }

    fn trim(&self, v: &Value) -> (Option<V3>, Option<f64>) {
        let mut p = None;
        let mut t = None;
        for x in v.as_list().unwrap_or(&[]) {
            if let Some(r) = x.as_ref() {
                p = self.point(&Value::Ref(r)).ok();
            } else if let Some(f) = x.as_f64() {
                t = Some(f);
            }
        }
        (p, t)
    }

    /// Points of curve `id`, counted in `cx` (each use of a nested curve
    /// again): a few composite curves that use the level below several
    /// times cannot grow past [`super::POINTS_MAX`]. Nested curves are memoised.
    fn curve_d(&self, id: u64, depth: usize, cx: &mut ItemContext) -> Result<Vec<V3>> {
        if depth > 32 {
            bail!("curve nesting too deep");
        }
        if let Some(p) = cx.curves.get(&id) {
            let p = p.clone();
            cx.add_points(p.len())?;
            return Ok(p);
        }
        let p = self.curve_uncached(id, depth, cx)?;
        cx.add_points(p.len())?;
        if depth > 0 {
            cx.curves.insert(id, p.clone());
        }
        Ok(p)
    }

    fn curve_uncached(&self, id: u64, depth: usize, cx: &mut ItemContext) -> Result<Vec<V3>> {
        let segs = cx.sampling;
        if self.is_alignment(id) {
            let r = self.route(id)?;
            let (a, b) = r.ends();
            return Ok(r.points(a, b, segs));
        }
        let (ty, a) = self.ent(id)?;
        Ok(match ty {
            "IFCPOLYLINE" => {
                let mut out = vec![];
                for r in a.at(0).as_refs() {
                    push_dedup(&mut out, [self.point(&Value::Ref(r))?]);
                }
                out
            }
            "IFCINDEXEDPOLYCURVE" => {
                let (_, pl) = self.ent(a.reference(0)?)?;
                let pts: Vec<V3> = pl.at(0).as_list().unwrap_or(&[]).iter().map(v3_from).collect();
                let get = |i: i64| -> Result<V3> {
                    match zero_based(i).and_then(|k| pts.get(k)) {
                        Some(p) => Ok(*p),
                        None => bail!("index {i} out of range in IfcIndexedPolyCurve"),
                    }
                };
                let mut out = vec![];
                match a.at(1).as_list() {
                    Some(segments) if !segments.is_empty() => {
                        for s in segments {
                            let idx: Vec<i64> = s.as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_int()).collect();
                            if let (Some("IFCARCINDEX"), &[i, j, k]) = (s.type_name(), &idx[..]) {
                                push_dedup(&mut out, arc3(get(i)?, get(j)?, get(k)?, segs));
                            } else {
                                for i in idx {
                                    push_dedup(&mut out, [get(i)?]);
                                }
                            }
                        }
                    }
                    _ => push_dedup(&mut out, pts.iter().copied()),
                }
                out
            }
            "IFCCOMPOSITECURVE" | "IFCCOMPOSITECURVEONSURFACE" | "IFCBOUNDARYCURVE" | "IFCOUTERBOUNDARYCURVE" => {
                let mut out: Vec<V3> = vec![];
                for s in a.at(0).as_refs() {
                    let (sty, sa) = self.ent(s)?;
                    if !sty.ends_with("COMPOSITECURVESEGMENT") {
                        bail!("unsupported composite segment {sty}");
                    }
                    let mut p = self.curve_d(sa.reference(2)?, depth + 1, cx)?;
                    if sa.at(1).as_bool() == Some(false) {
                        p.reverse();
                    }
                    // repair segments stored in the wrong direction
                    if let (Some(l), Some(f), Some(e)) = (out.last().copied(), p.first().copied(), p.last().copied()) {
                        if (l - e).len() + 1e-9 < (l - f).len() && out.len() > 1 {
                            p.reverse();
                        }
                    }
                    push_dedup(&mut out, p);
                }
                out
            }
            "IFCTRIMMEDCURVE" => {
                // a trimmed curve of a trimmed curve (Revit) is parametrised
                // like the innermost basis curve
                let mut basis = a.reference(0)?;
                for _ in 0..8 {
                    if self.model.type_of(basis) != Some("IFCTRIMMEDCURVE") {
                        break;
                    }
                    basis = self.ent(basis)?.1.reference(0)?;
                }
                let (p1, t1) = self.trim(a.at(1));
                let (p2, t2) = self.trim(a.at(2));
                let sense = a.at(3).as_bool().unwrap_or(true);
                let prefer_param = a.at(4).as_enum() == Some("PARAMETER");
                let pick = |p: Option<V3>, t: Option<f64>| -> Option<Trim> {
                    match (p, t) {
                        (Some(p), Some(t)) => Some(if prefer_param { Trim::Param(t) } else { Trim::Point(p) }),
                        (Some(p), None) => Some(Trim::Point(p)),
                        (None, Some(t)) => Some(Trim::Param(t)),
                        _ => None,
                    }
                };
                let (Some(s1), Some(s2)) = (pick(p1, t1), pick(p2, t2)) else { bail!("trimmed curve without trims") };
                let (bty, ba) = self.ent(basis)?;
                match bty {
                    "IFCCIRCLE" | "IFCELLIPSE" => self.trimmed_conic(basis, &s1, &s2, sense, segs)?,
                    // B-spline trims are knot-space parameters, not vertex indices
                    "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" if matches!((&s1, &s2), (Trim::Param(_), Trim::Param(_))) => {
                        let (Trim::Param(t1), Trim::Param(t2)) = (s1, s2) else { unreachable!() };
                        self.bspline_curve(bty, &ba, Some((t1, t2)), segs)?
                    }
                    "IFCLINE" => {
                        let o = self.point(ba.at(0))?;
                        let (_, va) = self.ent(ba.reference(1)?)?;
                        let d = self.direction(va.at(0)).unwrap_or(V3::X) * va.opt_number(1).unwrap_or(1.0);
                        let at = |s: &Trim| match s {
                            Trim::Param(t) => o + d * *t,
                            Trim::Point(p) => *p,
                        };
                        vec![at(&s1), at(&s2)]
                    }
                    _ => {
                        let pieces = self.pieces(basis, depth, cx)?;
                        if pieces.is_empty() {
                            bail!("degenerate basis curve");
                        }
                        let spline = if bty.contains("BSPLINECURVE") { self.spline(bty, &ba)?.map(|s| s.domain()) } else { None };
                        let param = |s: &Trim| match s {
                            Trim::Param(t) => match spline {
                                // a spline's pieces are equal steps over its domain
                                Some((first, last)) => (t - first) / (last - first) * pieces.len() as f64,
                                None => *t,
                            },
                            Trim::Point(p) => param_of(&pieces, *p),
                        };
                        let (t1, t2) = (param(&s1), param(&s2));
                        if !(t1.is_finite() && t2.is_finite()) {
                            bail!("non-finite trim parameter");
                        }
                        let mut out = trim_pieces(&pieces, t1, t2, sense, segs);
                        // trimming points are kept exactly
                        if let (Trim::Point(p), Some(f)) = (&s1, out.first_mut()) {
                            *f = *p;
                        }
                        if let (Trim::Point(p), Some(l)) = (&s2, out.last_mut()) {
                            *l = *p;
                        }
                        out
                    }
                }
            }
            "IFCCIRCLE" | "IFCELLIPSE" => {
                let c = self.conic(id)?;
                let mut p = c.arc(0.0, TAU, true, segs);
                p.pop();
                p
            }
            "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" | "IFCBEZIERCURVE" | "IFCRATIONALBEZIERCURVE" => self.bspline_curve(ty, &a, None, segs)?,
            // the curve in space; its images in the surfaces' parameters say the same
            "IFCSURFACECURVE" | "IFCINTERSECTIONCURVE" | "IFCSEAMCURVE" => self.curve_d(a.reference(0)?, depth + 1, cx)?,
            "IFCOFFSETCURVE2D" => {
                let base = self.curve_d(a.reference(0)?, depth + 1, cx)?;
                let d = a.number(1)?;
                let p2: Vec<[f64; 2]> = base.iter().map(|p| [p.x, p.y]).collect();
                offset_polyline(&p2, d).into_iter().map(|p| v3(p[0], p[1], 0.0)).collect()
            }
            "IFCOFFSETCURVE3D" => self.offset_curve(&a, segs)?,
            "IFCPCURVE" => self.pcurve(&a, depth, cx)?,
            "IFCLINE" => bail!("unbounded IfcLine"),
            _ => bail!("unsupported curve {ty}"),
        })
    }

    /// IfcOffsetCurve3D (its attributes `a`): the basis curve moved sideways,
    /// square to itself and to the reference direction; its corners are mitred.
    fn offset_curve(&self, a: &[Value], segs: Sampling) -> Result<Vec<V3>> {
        let r = self.route(a.reference(0)?)?;
        let by = a.number(1)?;
        let Some(v) = self.direction(a.at(3)) else { bail!("offset curve without a reference direction") };
        // x along the curve, y the side it is moved to
        let frames = |d: f64, after: bool| {
            let f = r.at(d, after);
            let y = v.cross(f.x).norm().unwrap_or(V3::ZERO);
            Tf { x: f.x, y, z: f.x.cross(y), t: f.t }
        };
        let (from, to) = r.ends();
        let place = [v3(0.0, by, 0.0)];
        let (first, last) = (frames(from, true), frames(to, false));
        let mut out = vec![first.point(place[0])];
        out.extend(sections(&frames, (from, &place), (to, &place), &r.joints(), segs, false).into_iter().map(|p| p[0]));
        // a closed curve has a corner where it starts as well
        if (first.t - last.t).len() <= self.eps {
            let mut p = [last.point(place[0])];
            mitre(&mut p, &last, &first);
            let n = out.len();
            (out[0], out[n - 1]) = (p[0], p[0]);
        }
        Ok(out)
    }

    /// IfcPcurve (its attributes `a`): a curve drawn in the parameters of a surface.
    fn pcurve(&self, a: &[Value], depth: usize, cx: &mut ItemContext) -> Result<Vec<V3>> {
        let basis = a.reference(0)?;
        let ty = self.model.type_of(basis).unwrap_or("?");
        // which of the two parameters are angles
        let angles = match ty {
            "IFCPLANE" | "IFCBSPLINESURFACEWITHKNOTS" | "IFCRATIONALBSPLINESURFACEWITHKNOTS" => [false, false],
            "IFCCYLINDRICALSURFACE" => [true, false],
            "IFCSPHERICALSURFACE" | "IFCTOROIDALSURFACE" => [true, true],
            _ => bail!("a curve in the parameters of {ty} is not supported"),
        };
        let Some(surface) = self.surface(basis, false, cx)? else { bail!("degenerate {ty}") };
        let unit = angles.map(|a| if a { self.angle_unit } else { 1.0 });
        let at = |p: V3| surface.at(p.x * unit[0], p.y * unit[1]);
        let mut out = vec![];
        for p in self.pieces(a.reference(1)?, depth + 1, cx)? {
            let bent = ty != "IFCPLANE" || matches!(p, Piece::Arc(_));
            push_dedup(&mut out, even(|f| at(p.at(f)), if bent { 4 } else { 1 }, cx.sampling.chord));
        }
        Ok(out)
    }

    /// The pieces that parametrise curve `id` for trimming: piece `k` spans
    /// parameters `[k, k + 1]`. An IfcPolyline has one per pair of its
    /// points as written (a repeated point gives an empty piece that still
    /// takes its unit of parameter), an IfcIndexedPolyCurve one per line
    /// and per arc segment. Other curves fall back to their discretised
    /// points.
    pub(super) fn pieces(&self, id: u64, depth: usize, cx: &mut ItemContext) -> Result<Vec<Piece>> {
        let (ty, a) = self.ent(id)?;
        let lines = |pts: &[V3]| pts.windows(2).map(|w| Piece::Line(w[0], w[1])).collect::<Vec<_>>();
        Ok(match ty {
            "IFCPOLYLINE" => {
                let pts: Vec<V3> = a.at(0).as_refs().into_iter().map(|r| self.point(&Value::Ref(r))).collect::<Result<_>>()?;
                cx.add_points(pts.len())?;
                lines(&pts)
            }
            "IFCINDEXEDPOLYCURVE" => {
                let (_, pl) = self.ent(a.reference(0)?)?;
                let pts: Vec<V3> = pl.at(0).as_list().unwrap_or(&[]).iter().map(v3_from).collect();
                cx.add_points(pts.len())?;
                let get = |i: i64| -> Result<V3> {
                    match zero_based(i).and_then(|k| pts.get(k)) {
                        Some(p) => Ok(*p),
                        None => bail!("index {i} out of range in IfcIndexedPolyCurve"),
                    }
                };
                match a.at(1).as_list() {
                    Some(segments) if !segments.is_empty() => {
                        let mut out = vec![];
                        for s in segments {
                            let idx: Vec<i64> = s.as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_int()).collect();
                            if let (Some("IFCARCINDEX"), &[i, j, k]) = (s.type_name(), &idx[..]) {
                                out.push(Piece::arc(get(i)?, get(j)?, get(k)?));
                            } else {
                                out.extend(lines(&idx.into_iter().map(get).collect::<Result<Vec<_>>>()?));
                            }
                        }
                        out
                    }
                    _ => lines(&pts),
                }
            }
            // equal steps over the domain, however the curve bends
            "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" => match self.spline(ty, &a)? {
                Some(s) => {
                    let (lo, hi) = s.domain();
                    let pts = s.even(lo, hi, self.spline_samples(s.ctrl.len(), s.deg), cx.sampling.chord);
                    cx.add_points(pts.len())?;
                    lines(&pts)
                }
                None => lines(&self.curve_d(id, depth + 1, cx)?),
            },
            _ => lines(&self.curve_d(id, depth + 1, cx)?),
        })
    }

    /// Arc of a circle or ellipse between two trims.
    fn trimmed_conic(&self, basis: u64, s1: &Trim, s2: &Trim, sense: bool, segs: Sampling) -> Result<Vec<V3>> {
        let c = self.conic(basis)?;
        let params: Vec<f64> = [s1, s2].iter().filter_map(|s| if let Trim::Param(t) = s { Some(*t) } else { None }).collect();
        if params.iter().any(|t| !t.is_finite()) {
            bail!("non-finite trim parameter");
        }
        let f = self.angle_factor(params.iter().copied());
        let par = |s: &Trim| match s {
            Trim::Param(t) => t * f,
            Trim::Point(p) => c.param_of(*p),
        };
        let mut pts = c.arc(par(s1), par(s2), sense, segs);
        if pts.len() < 2 {
            bail!("degenerate conic trim");
        }
        if let (Trim::Point(p), Some(f)) = (s1, pts.first_mut()) {
            *f = *p;
        }
        if let (Trim::Point(p), Some(l)) = (s2, pts.last_mut()) {
            *l = *p;
        }
        Ok(pts)
    }

    /// Discretised directrix of a sweep (IfcSweptDiskSolid,
    /// IfcFixedReferenceSweptAreaSolid, ...) limited to its optional
    /// `StartParam` / `EndParam`. The parameters are applied to circles and
    /// ellipses, where they are angles exactly as in IfcTrimmedCurve; other
    /// curve types are swept whole. A full conic comes back closed (first
    /// point repeated at the end).
    pub(crate) fn directrix(&self, id: u64, start: Option<f64>, end: Option<f64>, cx: &mut ItemContext) -> Result<Vec<V3>> {
        if !matches!(self.model.type_of(id), Some("IFCCIRCLE" | "IFCELLIPSE")) {
            return self.curve(id, cx);
        }
        if start.is_some() || end.is_some() {
            let s1 = Trim::Param(start.unwrap_or(0.0));
            let s2 = Trim::Param(end.unwrap_or(TAU / self.angle_unit));
            return self.trimmed_conic(id, &s1, &s2, true, cx.sampling);
        }
        let mut p = self.curve(id, cx)?;
        if let Some(&f) = p.first() {
            p.push(f);
        }
        Ok(p)
    }

    /// The B-spline or Bézier curve of type `ty` with attributes `a`; `None` when its knots are invalid.
    fn spline(&self, ty: &str, a: &[Value]) -> Result<Option<Spline>> {
        let deg = bspline_degree(a);
        let ctrl: Vec<V3> = a.at(1).as_refs().into_iter().map(|r| self.point(&Value::Ref(r))).collect::<Result<_>>()?;
        let n = ctrl.len();
        let (knots, weights) = if ty.contains("BEZIER") {
            // one arc per `deg` control points, each joined to the last
            (if n > deg { (0..n + deg + 1).map(|i| (i.saturating_sub(1) / deg).min((n - 1) / deg) as f64).collect() } else { vec![] }, a.at(5).as_f64s())
        } else {
            (bspline_knots(a, deg, n), a.at(8).as_f64s())
        };
        Ok(Spline::new(deg, ctrl, weights, knots))
    }

    /// Fewest steps of a B-spline curve of degree `deg` with `n` control points.
    fn spline_samples(&self, n: usize, deg: usize) -> usize {
        ((n.saturating_sub(deg)) * self.settings.segments / 4).clamp(8, 1024)
    }

    /// Sampled B-spline or Bézier curve, optionally over a parameter range.
    /// One whose knots are invalid is drawn through its control points.
    fn bspline_curve(&self, ty: &str, a: &[Value], range: Option<(f64, f64)>, segs: Sampling) -> Result<Vec<V3>> {
        match self.spline(ty, a)? {
            Some(s) => Ok(s.points(range, self.spline_samples(s.ctrl.len(), s.deg), segs.chord)),
            None => a.at(1).as_refs().into_iter().map(|r| self.point(&Value::Ref(r))).collect(),
        }
    }

    /// Directions of curve `id` at its first and last point, where its points
    /// alone do not tell them (they are on an arc or a spline); `start` and
    /// `end` as in [`Kernel::directrix`], whose points `path` are.
    pub(crate) fn end_directions(&self, id: u64, start: Option<f64>, end: Option<f64>, path: &[V3]) -> [Option<V3>; 2] {
        let [.., y, z] = path else { return [None; 2] };
        let first = (path[1] - path[0], path[0]);
        let last = (*z - *y, *z);
        if self.model.type_of(id) == Some("IFCOFFSETCURVE3D") {
            // it runs along its basis curve
            let Some(r) = self.ent(id).ok().and_then(|(_, a)| self.route(a.opt_reference(0)?).ok()) else { return [None; 2] };
            let (a, b) = r.ends();
            return [Some(r.at(a, true).x), Some(r.at(b, false).x)];
        }
        let conic = matches!(self.model.type_of(id), Some("IFCCIRCLE" | "IFCELLIPSE"));
        if conic && start.is_none() && end.is_none() {
            return [None; 2]; // closed
        }
        [first, last].map(|(chord, at)| {
            let t = self.direction_at(id, at, 0)?;
            let t = if t.dot(chord) < 0.0 { -t } else { t };
            // a chord leaves its arc by half the angle of one step: anything else is a mistake
            (t.dot(chord.norm()?) > 0.8).then_some(t)
        })
    }

    /// Direction (either way) of curve `id` at its end point `p`, if it is bent there.
    fn direction_at(&self, id: u64, p: V3, depth: usize) -> Option<V3> {
        if depth > 8 {
            return None;
        }
        let (ty, a) = self.ent(id).ok()?;
        let near = |q: V3| (q - p).len() <= self.eps * 100.0;
        match ty {
            "IFCCIRCLE" | "IFCELLIPSE" => {
                let c = self.conic(id).ok()?;
                let (s, k) = c.param_of(p).sin_cos();
                (c.tf.y * (c.ry * k) - c.tf.x * (c.rx * s)).norm()
            }
            "IFCTRIMMEDCURVE" => {
                let basis = a.opt_reference(0)?;
                let (bty, ba) = self.ent(basis).ok()?;
                if !bty.contains("BSPLINECURVE") {
                    return self.direction_at(basis, p, depth + 1);
                }
                let s = self.spline(bty, &ba).ok()??;
                let ends = [a.at(1), a.at(2)].map(|v| self.trim(v).1);
                ends.into_iter().flatten().map(|t| t.clamp(s.domain().0, s.domain().1)).find(|t| near(s.at(*t))).and_then(|t| s.tangent(t))
            }
            "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" | "IFCBEZIERCURVE" | "IFCRATIONALBEZIERCURVE" => {
                let s = self.spline(ty, &a).ok()??;
                let (lo, hi) = s.domain();
                [lo, hi].into_iter().find(|t| near(s.at(*t))).and_then(|t| s.tangent(t))
            }
            "IFCSURFACECURVE" | "IFCINTERSECTIONCURVE" | "IFCSEAMCURVE" => self.direction_at(a.opt_reference(0)?, p, depth + 1),
            "IFCCOMPOSITECURVE" => {
                let segments = a.at(0).as_refs();
                let (first, last) = (*segments.first()?, *segments.last()?);
                let parent = |s: u64| self.ent(s).ok()?.1.opt_reference(2);
                let ends = |c: u64| self.curve(c, &mut ItemContext::new(Sampling::fixed(4))).ok().map(|v| [v.first().copied(), v.last().copied()]);
                [first, last].into_iter().filter_map(parent).find(|c| ends(*c).is_some_and(|e| e.into_iter().flatten().any(near))).and_then(|c| self.direction_at(c, p, depth + 1))
            }
            "IFCINDEXEDPOLYCURVE" => {
                let pieces = self.pieces(id, 0, &mut ItemContext::new(Sampling::fixed(4))).ok()?;
                let Piece::Arc(arc) = [pieces.first()?, pieces.last()?].into_iter().find(|q| near(q.at(0.0)) || near(q.at(1.0)))? else { return None };
                let t = if near(arc.at(0.0)) { 0.0 } else { arc.sweep };
                (arc.w * t.cos() - arc.u * t.sin()).norm()
            }
            _ => None,
        }
    }

    /// Points along a brep edge from `p0` to `p1` on curve geometry `geom`.
    pub(crate) fn edge_points(&self, geom: Option<u64>, p0: V3, p1: V3, same_sense: bool, cx: &mut ItemContext) -> Result<Vec<V3>> {
        let Some(g) = geom else { return Ok(vec![p0, p1]) };
        let ty = self.model.type_of(g).unwrap_or("");
        match ty {
            "IFCLINE" => Ok(vec![p0, p1]),
            "IFCCIRCLE" | "IFCELLIPSE" => {
                let c = self.conic(g)?;
                let (t0, t1) = (c.param_of(p0), c.param_of(p1));
                let mut pts = c.arc(t0, t1, same_sense, cx.sampling);
                if pts.len() < 2 {
                    return Ok(vec![p0, p1]);
                }
                *pts.first_mut().unwrap() = p0;
                *pts.last_mut().unwrap() = p1;
                Ok(pts)
            }
            _ => {
                let mut pts = self.curve(g, cx)?;
                if pts.len() < 2 {
                    return Ok(vec![p0, p1]);
                }
                let (f, l) = (pts[0], *pts.last().unwrap());
                if (f - p1).len() + (l - p0).len() < (f - p0).len() + (l - p1).len() {
                    pts.reverse();
                }
                *pts.first_mut().unwrap() = p0;
                *pts.last_mut().unwrap() = p1;
                Ok(pts)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn three_point_arc() {
        let p = arc3(v3(1., 0., 0.), v3(0., 1., 0.), v3(-1., 0., 0.), Sampling::fixed(64));
        assert!(p.iter().all(|q| (q.len() - 1.0).abs() < 1e-9));
        assert!(p.iter().all(|q| q.y >= -1e-12), "goes through the upper half");
        assert!((p.last().unwrap().x + 1.0).abs() < 1e-12);
        // clockwise arc through the lower half
        let q = arc3(v3(1., 0., 0.), v3(0., -1., 0.), v3(-1., 0., 0.), Sampling::fixed(64));
        assert!(q.iter().all(|x| x.y <= 1e-12));
        // collinear points degrade to a segment
        assert_eq!(arc3(V3::ZERO, v3(1., 0., 0.), v3(2., 0., 0.), Sampling::fixed(8)).len(), 2);
    }

    #[test]
    fn conic_arcs() {
        let c = Conic { tf: Tf::IDENTITY, rx: 2.0, ry: 1.0 };
        let p = c.arc(0.0, PI, true, Sampling::fixed(16));
        assert!((p[0] - v3(2., 0., 0.)).len() < 1e-12);
        assert!((p.last().unwrap().x + 2.0).abs() < 1e-12);
        assert!(p.iter().all(|q| q.y >= -1e-12));
        let cw = c.arc(0.0, PI, false, Sampling::fixed(16));
        assert!(cw.iter().all(|q| q.y <= 1e-12));
        assert!((c.param_of(v3(0., 1., 0.)) - PI / 2.0).abs() < 1e-12);
        // wrong-direction sweeps wrap into (0, 2π] without looping
        let w = c.arc(0.0, -1e20, true, Sampling::fixed(16));
        assert!(!w.is_empty() && w.len() <= 17);
        let w = c.arc(0.0, 1e20, false, Sampling::fixed(16));
        assert!(!w.is_empty() && w.len() <= 17);
        let back = c.arc(PI, 0.5 * PI - 4.0 * TAU, true, Sampling::fixed(16));
        assert!((*back.last().unwrap() - v3(0., 1., 0.)).len() < 1e-9 && (13..=14).contains(&back.len()), "{back:?}");
        assert!(c.arc(0.0, f64::NAN, true, Sampling::fixed(16)).is_empty());
        assert!(c.arc(f64::INFINITY, 1.0, false, Sampling::fixed(16)).is_empty());
    }

    #[test]
    fn bspline_is_exact_for_lines_and_interpolates_ends() {
        let ctrl = [V3::ZERO, v3(1., 1., 0.), v3(2., 0., 0.)];
        let knots = [0., 0., 0., 1., 1., 1.];
        let p = Spline::new(2, ctrl.to_vec(), None, knots.to_vec()).unwrap().points(None, 10, 0.0);
        assert!((p[0] - ctrl[0]).len() < 1e-12 && (p[10] - ctrl[2]).len() < 1e-12);
        assert!((p[5] - v3(1., 0.5, 0.)).len() < 1e-12);
        // rational quarter circle
        let w = vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0];
        let arc = Spline::new(2, vec![v3(1., 0., 0.), v3(1., 1., 0.), v3(0., 1., 0.)], Some(w), knots.to_vec()).unwrap();
        let q = arc.points(None, 16, 0.0);
        assert!(q.iter().all(|x| (x.len() - 1.0).abs() < 1e-9));
        // as many points as the chord asks for: a quarter circle within 0.1 mm
        let gap = |q: &[V3]| q.windows(2).map(|w| 1.0 - ((w[0] + w[1]) * 0.5).len()).fold(0.0, f64::max);
        assert!(gap(&arc.points(None, 2, 0.0)) > 0.05);
        let fine = arc.points(None, 2, 1e-4);
        assert!(gap(&fine) <= 1.05e-4 && fine.len() < 100, "{} points, {}", fine.len(), gap(&fine));
        assert!((arc.tangent(0.0).unwrap() - V3::Y).len() < 1e-5);
    }

    #[test]
    fn bspline_keeps_its_corners() {
        // degree 1: the control polygon; degree 2 with a double knot: a corner half way
        let ctrl = vec![V3::ZERO, v3(1., 0., 0.), v3(1., 3., 0.), v3(5., 3., 0.)];
        let p = Spline::new(1, ctrl.clone(), None, vec![0., 0., 1., 2., 3., 3.]).unwrap().points(None, 8, 1e-3);
        assert_eq!(p, ctrl);
        let s = Spline::new(2, vec![V3::ZERO, v3(1., 0., 0.), v3(2., 0., 0.), v3(2., 1., 0.), v3(2., 2., 0.)], None, vec![0., 0., 0., 1., 1., 3., 3., 3.]).unwrap();
        let p = s.points(None, 8, 1e-3);
        assert!(p.contains(&v3(2., 0., 0.)), "{p:?}");
        let back = s.points(Some((3.0, 0.0)), 8, 1e-3);
        assert!(back[0] == v3(2., 2., 0.) && back.len() == p.len());
        // knots that do not fit the control points
        assert!(Spline::new(2, vec![V3::ZERO, V3::X, V3::Y], None, vec![0., 1., 2.]).is_none());
        assert!(Spline::new(2, vec![V3::ZERO, V3::X, V3::Y], None, vec![0.; 6]).is_none());
    }
}
