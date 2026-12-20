//! Curve discretisation: polylines, indexed poly curves (with arcs),
//! composite / trimmed curves, conics, B-splines and offset curves.

use super::{tol, v3_from, zero_based, ArgsExt, ItemContext, Kernel};
use crate::math::{v3, Transform, V3};
use crate::tess::{offset_polyline, segments_for, Sampling};
use crate::{bail, Result, Value};
use std::f64::consts::TAU;

/// Circle or ellipse in its placement frame.
pub(crate) struct Conic {
    pub tf: Transform,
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
pub(crate) struct CircularArc {
    c: V3,
    u: V3,
    w: V3,
    r: f64,
    sweep: f64,
}

impl CircularArc {
    /// The arc through three points, or the points to use instead when
    /// they do not define one (collinear).
    fn through(p1: V3, p2: V3, p3: V3) -> std::result::Result<CircularArc, Vec<V3>> {
        let a = p1 - p3;
        let b = p2 - p3;
        let axb = a.cross(b);
        let d = 2.0 * axb.dot(axb);
        if d < 1e-18 * (a.dot(a) * b.dot(b)).max(1e-300) {
            return Err(vec![p1, p3]);
        }
        let c = p3 + (b * a.dot(a) - a * b.dot(b)).cross(axb) * (1.0 / d);
        let r = (p1 - c).len();
        let Some(n) = (p2 - p1).cross(p3 - p2).normalized() else { return Err(vec![p1, p2, p3]) };
        let u = (p1 - c) * (1.0 / r);
        let w = n.cross(u);
        let arc = CircularArc { c, u, w, r, sweep: 0.0 };
        Ok(CircularArc { sweep: arc.angle_of(p3), ..arc })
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
    match CircularArc::through(p1, p2, p3) {
        Ok(arc) => arc.points(0.0, 1.0, segs),
        Err(pts) => pts,
    }
}

/// One unit of parameter of a polyline or an indexed poly curve.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Piece {
    Line(V3, V3),
    Arc(CircularArc),
}

impl Piece {
    /// The arc segment through three points (a line if they are collinear).
    fn arc(p1: V3, p2: V3, p3: V3) -> Piece {
        match CircularArc::through(p1, p2, p3) {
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

    /// Fraction of the piece nearest to `q`, and how far `q` is from it.
    fn project(&self, q: V3) -> (f64, f64) {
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

/// The pieces of an IfcIndexedPolyCurve over `pts`: one per line and per arc
/// of `segments`, or the lines between all points when there are none.
fn indexed_pieces(pts: &[V3], segments: &[Value]) -> Result<Vec<Piece>> {
    if segments.is_empty() {
        return Ok(line_pieces(pts));
    }
    let mut out = vec![];
    for s in segments {
        let idx = segment_indices(s);
        if let (Some("IFCARCINDEX"), &[i, j, k]) = (s.type_name(), &idx[..]) {
            out.push(Piece::arc(indexed_point(pts, i)?, indexed_point(pts, j)?, indexed_point(pts, k)?));
        } else {
            let line: Vec<V3> = idx.into_iter().map(|i| indexed_point(pts, i)).collect::<Result<_>>()?;
            out.extend(line_pieces(&line));
        }
    }
    Ok(out)
}

/// Points of `pieces` within `range`. `spline` is the parameter domain of a
/// basis B-spline, whose pieces are equal steps over it.
fn trimmed_pieces(pieces: &[Piece], spline: Option<(f64, f64)>, range: &TrimRange, segs: Sampling) -> Result<Vec<V3>> {
    if pieces.is_empty() {
        bail!("degenerate basis curve");
    }
    let param = |trim: &Trim| match (trim, spline) {
        (Trim::Param(t), Some((first, last))) => (t - first) / (last - first) * pieces.len() as f64,
        (Trim::Param(t), None) => *t,
        (Trim::Point(p), _) => param_of(pieces, *p),
    };
    let (t1, t2) = (param(&range.start), param(&range.end));
    if !(t1.is_finite() && t2.is_finite()) {
        bail!("non-finite trim parameter");
    }
    let mut out = trim_pieces(pieces, t1, t2, range.sense, segs);
    range.keep_exact_ends(&mut out);
    Ok(out)
}

/// Uniformly sampled (rational) B-spline curve via de Boor's algorithm.
/// Optionally only over the parameter range `range` (clamped to the
/// curve's domain; it may run backwards).
pub fn bspline_range(deg: usize, ctrl: &[V3], weights: Option<&[f64]>, knots: &[f64], range: Option<(f64, f64)>, samples: usize) -> Vec<V3> {
    let n = ctrl.len();
    if deg == 0 || deg >= n || n + deg + 1 != knots.len() || !knots.is_sorted() {
        return ctrl.to_vec();
    }
    let w = |i: usize| weights.and_then(|w| w.get(i).copied()).unwrap_or(1.0);
    let (lo, hi) = (knots[deg], knots[n]);
    let (t0, t1) = match range {
        Some((a, b)) => (a.clamp(lo, hi), b.clamp(lo, hi)),
        None => (lo, hi),
    };
    let samples = samples.max(2);
    (0..=samples)
        .map(|s| {
            let t = t0 + (t1 - t0) * s as f64 / samples as f64;
            let mut k = deg;
            while k + 1 < n && knots[k + 1] <= t {
                k += 1;
            }
            let mut d: Vec<(V3, f64)> = (0..=deg).map(|j| {
                let i = k - deg + j;
                (ctrl[i] * w(i), w(i))
            }).collect();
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
        })
        .collect()
}

/// Degree of an IfcBSplineCurveWithKnots (its attributes `a`).
fn bspline_degree(a: &[Value]) -> usize {
    a.at(0).as_int().unwrap_or(1).max(1) as usize
}

/// Knots of an IfcBSplineCurveWithKnots with `n` control points, each repeated
/// as its multiplicity says. Empty when the degree needs more control points.
fn bspline_knots(a: &[Value], deg: usize, n: usize) -> Vec<f64> {
    if deg >= n {
        return vec![];
    }
    let mults: Vec<i64> = a.at(5).as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_int()).collect();
    let kv = a.at(6).as_f64s().unwrap_or_default();
    // a valid knot vector has n + deg + 1 entries: capping absurd
    // multiplicities keeps an invalid one invalid without allocating gigabytes
    let cap = n + deg + 2;
    kv.iter().zip(&mults).flat_map(|(k, &m)| std::iter::repeat_n(*k, usize::try_from(m).unwrap_or(0).min(cap))).take(cap).collect()
}

/// First and last parameter of an IfcBSplineCurveWithKnots; `None` when its knots are invalid.
fn bspline_domain(a: &[Value]) -> Option<(f64, f64)> {
    let (deg, n) = (bspline_degree(a), a.at(1).as_refs().len());
    let knots = bspline_knots(a, deg, n);
    if knots.len() != n + deg + 1 || !knots.is_sorted() {
        return None;
    }
    Some((knots[deg], knots[n]))
}

/// One end of an IfcTrimmedCurve.
enum Trim {
    Point(V3),
    Param(f64),
}

/// The stretch of a basis curve from `start` to `end`, along the curve's
/// direction when `sense`, against it otherwise.
struct TrimRange {
    start: Trim,
    end: Trim,
    sense: bool,
}

impl TrimRange {
    /// Put the trimming points themselves at the ends of the sampled `pts`.
    fn keep_exact_ends(&self, pts: &mut [V3]) {
        if let (Trim::Point(p), Some(first)) = (&self.start, pts.first_mut()) {
            *first = *p;
        }
        if let (Trim::Point(p), Some(last)) = (&self.end, pts.last_mut()) {
            *last = *p;
        }
    }
}

/// The point a one-based IfcIndexedPolyCurve index names.
fn indexed_point(pts: &[V3], i: i64) -> Result<V3> {
    match zero_based(i).and_then(|k| pts.get(k)) {
        Some(p) => Ok(*p),
        None => bail!("index {i} out of range in IfcIndexedPolyCurve"),
    }
}

/// The point indices of an IfcLineIndex or IfcArcIndex.
fn segment_indices(segment: &Value) -> Vec<i64> {
    segment.as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_int()).collect()
}

/// The line pieces between consecutive points.
fn line_pieces(pts: &[V3]) -> Vec<Piece> {
    pts.windows(2).map(|w| Piece::Line(w[0], w[1])).collect()
}

impl Kernel<'_> {
    pub(crate) fn conic(&self, id: u64) -> Result<Conic> {
        let (ty, a) = self.type_and_args(id)?;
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
        self.curve_nested(id, 0, cx)
    }

    /// Points of curve `id`, counted in `cx` (each use of a nested curve
    /// again): a few composite curves that use the level below several
    /// times cannot grow past [`super::POINTS_MAX`]. Nested curves are memoised.
    fn curve_nested(&self, id: u64, depth: usize, cx: &mut ItemContext) -> Result<Vec<V3>> {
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
        let (ty, a) = self.type_and_args(id)?;
        match ty {
            "IFCPOLYLINE" => self.polyline(&a),
            "IFCINDEXEDPOLYCURVE" => self.indexed_poly_curve(&a, cx.sampling),
            "IFCCOMPOSITECURVE" | "IFCCOMPOSITECURVEONSURFACE" | "IFCBOUNDARYCURVE" | "IFCOUTERBOUNDARYCURVE" => self.composite_curve(&a, depth, cx),
            "IFCTRIMMEDCURVE" => self.trimmed_curve(&a, depth, cx),
            "IFCCIRCLE" | "IFCELLIPSE" => self.full_conic(id, cx.sampling),
            "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" => self.bspline_curve(&a, None),
            "IFCOFFSETCURVE2D" => self.offset_curve_2d(&a, depth, cx),
            "IFCLINE" => bail!("unbounded IfcLine"),
            _ => bail!("unsupported curve {ty}"),
        }
    }

    fn polyline(&self, a: &[Value]) -> Result<Vec<V3>> {
        let mut out = vec![];
        for r in a.at(0).as_refs() {
            push_dedup(&mut out, [self.point(&Value::Ref(r))?]);
        }
        Ok(out)
    }

    /// Points of the IfcCartesianPointList of an IfcIndexedPolyCurve (its attributes `a`).
    fn indexed_points(&self, a: &[Value]) -> Result<Vec<V3>> {
        let (_, list) = self.type_and_args(a.reference(0)?)?;
        Ok(list.at(0).as_list().unwrap_or(&[]).iter().map(v3_from).collect())
    }

    fn indexed_poly_curve(&self, a: &[Value], segs: Sampling) -> Result<Vec<V3>> {
        let pts = self.indexed_points(a)?;
        let segments = a.at(1).as_list().unwrap_or(&[]);
        let mut out = vec![];
        if segments.is_empty() {
            push_dedup(&mut out, pts);
            return Ok(out);
        }
        for s in segments {
            let idx = segment_indices(s);
            if let (Some("IFCARCINDEX"), &[i, j, k]) = (s.type_name(), &idx[..]) {
                push_dedup(&mut out, arc3(indexed_point(&pts, i)?, indexed_point(&pts, j)?, indexed_point(&pts, k)?, segs));
            } else {
                for i in idx {
                    push_dedup(&mut out, [indexed_point(&pts, i)?]);
                }
            }
        }
        Ok(out)
    }

    fn composite_curve(&self, a: &[Value], depth: usize, cx: &mut ItemContext) -> Result<Vec<V3>> {
        let mut out: Vec<V3> = vec![];
        for s in a.at(0).as_refs() {
            let (sty, sa) = self.type_and_args(s)?;
            if !sty.ends_with("COMPOSITECURVESEGMENT") {
                bail!("unsupported composite segment {sty}");
            }
            let mut p = self.curve_nested(sa.reference(2)?, depth + 1, cx)?;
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
        Ok(out)
    }

    /// Points of a whole circle or ellipse, the first not repeated at the end.
    fn full_conic(&self, id: u64, segs: Sampling) -> Result<Vec<V3>> {
        let mut p = self.conic(id)?.arc(0.0, TAU, true, segs);
        p.pop();
        Ok(p)
    }

    fn offset_curve_2d(&self, a: &[Value], depth: usize, cx: &mut ItemContext) -> Result<Vec<V3>> {
        let base = self.curve_nested(a.reference(0)?, depth + 1, cx)?;
        let d = a.number(1)?;
        let p2: Vec<[f64; 2]> = base.iter().map(|p| [p.x, p.y]).collect();
        Ok(offset_polyline(&p2, d).into_iter().map(|p| v3(p[0], p[1], 0.0)).collect())
    }

    fn trimmed_curve(&self, a: &[Value], depth: usize, cx: &mut ItemContext) -> Result<Vec<V3>> {
        let basis = self.innermost_basis(a)?;
        let prefer_param = a.at(4).as_enum() == Some("PARAMETER");
        let (Some(start), Some(end)) = (self.read_trim(a.at(1), prefer_param), self.read_trim(a.at(2), prefer_param)) else {
            bail!("trimmed curve without trims")
        };
        let range = TrimRange { start, end, sense: a.at(3).as_bool().unwrap_or(true) };
        let (ty, basis_args) = self.type_and_args(basis)?;
        match (ty, &range.start, &range.end) {
            ("IFCCIRCLE" | "IFCELLIPSE", ..) => self.trimmed_conic(basis, &range, cx.sampling),
            // B-spline trims are knot-space parameters, not vertex indices
            ("IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS", &Trim::Param(t1), &Trim::Param(t2)) => self.bspline_curve(&basis_args, Some((t1, t2))),
            ("IFCLINE", ..) => self.trimmed_line(&basis_args, &range),
            _ => {
                let pieces = self.pieces(basis, depth, cx)?;
                let spline = if ty.contains("BSPLINECURVE") { bspline_domain(&basis_args) } else { None };
                trimmed_pieces(&pieces, spline, &range, cx.sampling)
            }
        }
    }

    /// The curve an IfcTrimmedCurve (its attributes `a`) cuts: a trimmed curve
    /// of a trimmed curve (Revit) is parametrised like the innermost basis curve.
    fn innermost_basis(&self, a: &[Value]) -> Result<u64> {
        let mut basis = a.reference(0)?;
        for _ in 0..8 {
            if self.model.type_of(basis) != Some("IFCTRIMMEDCURVE") {
                break;
            }
            basis = self.type_and_args(basis)?.1.reference(0)?;
        }
        Ok(basis)
    }

    /// The point or the parameter of a trim `v`; when it gives both, the
    /// parameter if `prefer_param`.
    fn read_trim(&self, v: &Value, prefer_param: bool) -> Option<Trim> {
        let mut point = None;
        let mut param = None;
        for x in v.as_list().unwrap_or(&[]) {
            if let Some(r) = x.as_ref() {
                point = self.point(&Value::Ref(r)).ok().map(Trim::Point);
            } else if let Some(t) = x.as_f64() {
                param = Some(Trim::Param(t));
            }
        }
        if prefer_param {
            param.or(point)
        } else {
            point.or(param)
        }
    }

    /// The two ends of a trimmed IfcLine (its attributes `line`).
    fn trimmed_line(&self, line: &[Value], range: &TrimRange) -> Result<Vec<V3>> {
        let o = self.point(line.at(0))?;
        let (_, vector) = self.type_and_args(line.reference(1)?)?;
        let d = self.direction(vector.at(0)).unwrap_or(V3::X) * vector.opt_number(1).unwrap_or(1.0);
        let at = |trim: &Trim| match trim {
            Trim::Param(t) => o + d * *t,
            Trim::Point(p) => *p,
        };
        Ok(vec![at(&range.start), at(&range.end)])
    }

    /// The pieces that parametrise curve `id` for trimming: piece `k` spans
    /// parameters `[k, k + 1]`. An IfcPolyline has one per pair of its
    /// points as written (a repeated point gives an empty piece that still
    /// takes its unit of parameter), an IfcIndexedPolyCurve one per line
    /// and per arc segment. Other curves fall back to their discretised
    /// points.
    fn pieces(&self, id: u64, depth: usize, cx: &mut ItemContext) -> Result<Vec<Piece>> {
        let (ty, a) = self.type_and_args(id)?;
        match ty {
            "IFCPOLYLINE" => {
                let pts: Vec<V3> = a.at(0).as_refs().into_iter().map(|r| self.point(&Value::Ref(r))).collect::<Result<_>>()?;
                cx.add_points(pts.len())?;
                Ok(line_pieces(&pts))
            }
            "IFCINDEXEDPOLYCURVE" => {
                let pts = self.indexed_points(&a)?;
                cx.add_points(pts.len())?;
                indexed_pieces(&pts, a.at(1).as_list().unwrap_or(&[]))
            }
            _ => Ok(line_pieces(&self.curve_nested(id, depth + 1, cx)?)),
        }
    }

    /// Arc of a circle or ellipse between two trims.
    fn trimmed_conic(&self, basis: u64, range: &TrimRange, segs: Sampling) -> Result<Vec<V3>> {
        let c = self.conic(basis)?;
        let params: Vec<f64> = [&range.start, &range.end].iter().filter_map(|s| if let Trim::Param(t) = s { Some(*t) } else { None }).collect();
        if params.iter().any(|t| !t.is_finite()) {
            bail!("non-finite trim parameter");
        }
        let f = self.angle_factor(params.iter().copied());
        let par = |s: &Trim| match s {
            Trim::Param(t) => t * f,
            Trim::Point(p) => c.param_of(*p),
        };
        let mut pts = c.arc(par(&range.start), par(&range.end), range.sense, segs);
        if pts.len() < 2 {
            bail!("degenerate conic trim");
        }
        range.keep_exact_ends(&mut pts);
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
            let range = TrimRange { start: Trim::Param(start.unwrap_or(0.0)), end: Trim::Param(end.unwrap_or(TAU / self.angle_unit)), sense: true };
            return self.trimmed_conic(id, &range, cx.sampling);
        }
        let mut p = self.curve(id, cx)?;
        if let Some(&f) = p.first() {
            p.push(f);
        }
        Ok(p)
    }

    /// Sampled IfcBSplineCurveWithKnots (rational or not), optionally over a
    /// parameter range.
    fn bspline_curve(&self, a: &[Value], range: Option<(f64, f64)>) -> Result<Vec<V3>> {
        let deg = bspline_degree(a);
        let ctrl: Vec<V3> = a.at(1).as_refs().into_iter().map(|r| self.point(&Value::Ref(r))).collect::<Result<_>>()?;
        let knots = bspline_knots(a, deg, ctrl.len());
        let weights = a.at(8).as_f64s();
        let n = ((ctrl.len().saturating_sub(deg)) * self.settings.segments / 4).clamp(8, 1024);
        Ok(bspline_range(deg, &ctrl, weights.as_deref(), &knots, range, n))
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
        let c = Conic { tf: Transform::IDENTITY, rx: 2.0, ry: 1.0 };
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
        let p = bspline_range(2, &ctrl, None, &knots, None, 10);
        assert!((p[0] - ctrl[0]).len() < 1e-12 && (p[10] - ctrl[2]).len() < 1e-12);
        assert!((p[5] - v3(1., 0.5, 0.)).len() < 1e-12);
        // rational quarter circle
        let w = [1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0];
        let q = bspline_range(2, &[v3(1., 0., 0.), v3(1., 1., 0.), v3(0., 1., 0.)], Some(&w), &knots, None, 16);
        assert!(q.iter().all(|x| (x.len() - 1.0).abs() < 1e-9));
    }

    fn curve_model(data: &str) -> crate::Model {
        crate::Model::from_bytes(format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap()
    }

    /// Points of curve `#id`, or the message of its error.
    fn curve_points(m: &crate::Model, id: u64) -> std::result::Result<Vec<V3>, String> {
        let k = Kernel::new(m, super::super::Settings::default());
        k.curve(id, &mut ItemContext::new(k.sampling())).map_err(|e| e.0)
    }

    const CONTROL_POINTS: &str = "#1=IFCCARTESIANPOINT((0.,0.));\n#2=IFCCARTESIANPOINT((10.,0.));\n#3=IFCCARTESIANPOINT((10.,10.));\n#4=IFCCARTESIANPOINT((2.,0.));\n";

    #[test]
    fn offset_curve_moves_to_the_left() {
        let m = curve_model(&format!("{CONTROL_POINTS}#10=IFCPOLYLINE((#1,#2));\n#11=IFCOFFSETCURVE2D(#10,1.5,.F.);\n"));
        assert_eq!(curve_points(&m, 11).unwrap(), [v3(0., 1.5, 0.), v3(10., 1.5, 0.)]);
    }

    #[test]
    fn trimmed_line_by_parameter_and_by_point() {
        let m = curve_model(&format!(
            "{CONTROL_POINTS}#5=IFCDIRECTION((1.,0.));\n#6=IFCVECTOR(#5,2.);\n#10=IFCLINE(#1,#6);\n\
            #11=IFCTRIMMEDCURVE(#10,(#4,IFCPARAMETERVALUE(3.)),(#2,IFCPARAMETERVALUE(4.)),.T.,.PARAMETER.);\n\
            #12=IFCTRIMMEDCURVE(#10,(#4,IFCPARAMETERVALUE(3.)),(#2,IFCPARAMETERVALUE(4.)),.T.,.CARTESIAN.);\n\
            #13=IFCTRIMMEDCURVE(#10,(#4),(),.T.,.CARTESIAN.);\n"
        ));
        assert_eq!(curve_points(&m, 11).unwrap(), [v3(6., 0., 0.), v3(8., 0., 0.)]);
        assert_eq!(curve_points(&m, 12).unwrap(), [v3(2., 0., 0.), v3(10., 0., 0.)]);
        assert_eq!(curve_points(&m, 13).unwrap_err(), "trimmed curve without trims");
        assert_eq!(curve_points(&m, 10).unwrap_err(), "unbounded IfcLine");
    }

    #[test]
    fn trimmed_spline_keeps_its_trim_points() {
        // degree 1: the curve is the polyline through its control points, over [0, 4]
        let m = curve_model(&format!(
            "{CONTROL_POINTS}#10=IFCBSPLINECURVEWITHKNOTS(1,(#1,#2,#3),.UNSPECIFIED.,.F.,.F.,(2,1,2),(0.,2.,4.),.UNSPECIFIED.);\n\
            #11=IFCTRIMMEDCURVE(#10,(IFCPARAMETERVALUE(1.)),(IFCPARAMETERVALUE(3.)),.T.,.PARAMETER.);\n\
            #12=IFCTRIMMEDCURVE(#10,(#4),(IFCPARAMETERVALUE(3.)),.T.,.PARAMETER.);\n"
        ));
        let p = curve_points(&m, 11).unwrap();
        let (first, last) = (p[0], p[p.len() - 1]);
        assert!((first - v3(5., 0., 0.)).len() < 1e-9 && (last - v3(10., 5., 0.)).len() < 1e-9, "{first:?} {last:?}");
        let p = curve_points(&m, 12).unwrap();
        assert_eq!(p[0], v3(2., 0., 0.));
        assert!((p[p.len() - 1] - v3(10., 5., 0.)).len() < 1e-9, "{p:?}");
    }

    #[test]
    fn curve_errors_name_the_cause() {
        let m = curve_model(
            "#1=IFCCARTESIANPOINTLIST2D(((0.,0.),(1.,0.)));\n#2=IFCINDEXEDPOLYCURVE(#1,(IFCLINEINDEX((1,3))),$);\n#3=IFCCOMPOSITECURVE((#1),.F.);\n\
            #4=IFCTRIMMEDCURVE(#2,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(1.)),.T.,.PARAMETER.);\n",
        );
        assert_eq!(curve_points(&m, 1).unwrap_err(), "unsupported curve IFCCARTESIANPOINTLIST2D");
        assert_eq!(curve_points(&m, 2).unwrap_err(), "index 3 out of range in IfcIndexedPolyCurve");
        assert_eq!(curve_points(&m, 4).unwrap_err(), "index 3 out of range in IfcIndexedPolyCurve");
        assert_eq!(curve_points(&m, 3).unwrap_err(), "unsupported composite segment IFCCARTESIANPOINTLIST2D");
    }
}
