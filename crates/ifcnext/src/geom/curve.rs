//! Curve discretisation: polylines, indexed poly curves (with arcs),
//! composite / trimmed curves, conics, B-splines and offset curves.

use super::{index1, tol, v3_from, ArgsExt, Cx, Kernel};
use crate::math::{v3, Tf, V3};
use crate::tess::{offset_polyline, segments_for};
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
    pub fn arc(&self, t0: f64, mut t1: f64, ccw: bool, segs: usize) -> Vec<V3> {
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
        let n = segments_for(t1 - t0, segs);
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

/// Points of the circular arc through three points (straight if collinear).
pub fn arc3(p1: V3, p2: V3, p3: V3, segs: usize) -> Vec<V3> {
    let a = p1 - p3;
    let b = p2 - p3;
    let axb = a.cross(b);
    let d = 2.0 * axb.dot(axb);
    if d < 1e-18 * (a.dot(a) * b.dot(b)).max(1e-300) {
        return vec![p1, p3];
    }
    let c = p3 + (b * a.dot(a) - a * b.dot(b)).cross(axb) * (1.0 / d);
    let r = (p1 - c).len();
    let Some(n) = (p2 - p1).cross(p3 - p2).norm() else { return vec![p1, p2, p3] };
    let u = (p1 - c) * (1.0 / r);
    let w = n.cross(u);
    let ang = |q: V3| {
        let t = (q - c).dot(w).atan2((q - c).dot(u));
        if t < 0.0 {
            t + TAU
        } else {
            t
        }
    };
    let t3 = ang(p3);
    let k = segments_for(t3, segs);
    (0..=k)
        .map(|i| {
            let t = t3 * i as f64 / k as f64;
            c + (u * t.cos() + w * t.sin()) * r
        })
        .collect()
}

/// Uniformly sampled (rational) B-spline curve via de Boor's algorithm.
/// Optionally only over the parameter range `range` (clamped to the
/// curve's domain; it may run backwards).
pub fn bspline_range(deg: usize, ctrl: &[V3], weights: Option<&[f64]>, knots: &[f64], range: Option<(f64, f64)>, samples: usize) -> Vec<V3> {
    let n = ctrl.len();
    if n == 0 || deg == 0 || n.checked_add(deg).and_then(|x| x.checked_add(1)) != Some(knots.len()) {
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
                let r = a.f(1)?;
                Conic { tf, rx: r, ry: r }
            }
            "IFCELLIPSE" => Conic { tf, rx: a.f(1)?, ry: a.f(2)? },
            _ => bail!("{ty} is not a conic"),
        })
    }

    /// Discretise a curve to a polyline (2D curves get z = 0).
    pub(crate) fn curve(&self, id: u64, cx: &mut Cx) -> Result<Vec<V3>> {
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
    fn curve_d(&self, id: u64, depth: usize, cx: &mut Cx) -> Result<Vec<V3>> {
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

    fn curve_uncached(&self, id: u64, depth: usize, cx: &mut Cx) -> Result<Vec<V3>> {
        let segs = self.settings.segments;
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
                let (_, pl) = self.ent(a.r(0)?)?;
                let pts: Vec<V3> = pl.at(0).as_list().unwrap_or(&[]).iter().map(v3_from).collect();
                let get = |i: i64| -> Result<V3> {
                    match index1(i).and_then(|k| pts.get(k)) {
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
                    let mut p = self.curve_d(sa.r(2)?, depth + 1, cx)?;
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
                let mut basis = a.r(0)?;
                for _ in 0..8 {
                    if self.model.type_of(basis) != Some("IFCTRIMMEDCURVE") {
                        break;
                    }
                    basis = self.ent(basis)?.1.r(0)?;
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
                    "IFCCIRCLE" | "IFCELLIPSE" => self.trimmed_conic(basis, &s1, &s2, sense)?,
                    // B-spline trims are knot-space parameters, not vertex indices
                    "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" if matches!((&s1, &s2), (Trim::Param(_), Trim::Param(_))) => {
                        let (Trim::Param(t1), Trim::Param(t2)) = (s1, s2) else { unreachable!() };
                        self.bspline_curve(&ba, Some((t1, t2)))?
                    }
                    "IFCLINE" => {
                        let o = self.point(ba.at(0))?;
                        let (_, va) = self.ent(ba.r(1)?)?;
                        let d = self.direction(va.at(0)).unwrap_or(V3::X) * va.fo(1).unwrap_or(1.0);
                        let at = |s: &Trim| match s {
                            Trim::Param(t) => o + d * *t,
                            Trim::Point(p) => *p,
                        };
                        vec![at(&s1), at(&s2)]
                    }
                    _ => {
                        let pts = self.curve_d(basis, depth + 1, cx)?;
                        let at = |s: &Trim| -> V3 {
                            match s {
                                Trim::Point(p) => *p,
                                Trim::Param(t) => {
                                    // IFC4 polyline parametrisation: segment i spans [i-1, i]
                                    let i = (t.floor().max(0.0) as usize).min(pts.len().saturating_sub(2));
                                    pts[i].lerp(pts[(i + 1).min(pts.len() - 1)], t - i as f64)
                                }
                            }
                        };
                        if pts.len() < 2 {
                            bail!("degenerate basis curve");
                        }
                        let (q1, q2) = (at(&s1), at(&s2));
                        let near = |q: V3| (0..pts.len() - 1).min_by(|&i, &j| seg_dist(pts[i], pts[i + 1], q).total_cmp(&seg_dist(pts[j], pts[j + 1], q))).unwrap();
                        let (i1, i2) = (near(q1), near(q2));
                        let mut out = vec![q1];
                        if i1 <= i2 {
                            push_dedup(&mut out, pts[i1 + 1..=i2].iter().copied());
                        } else {
                            push_dedup(&mut out, pts[i2 + 1..=i1].iter().rev().copied());
                        }
                        push_dedup(&mut out, [q2]);
                        if !sense {
                            out.reverse();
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
            "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS" => self.bspline_curve(&a, None)?,
            "IFCOFFSETCURVE2D" => {
                let base = self.curve_d(a.r(0)?, depth + 1, cx)?;
                let d = a.f(1)?;
                let p2: Vec<[f64; 2]> = base.iter().map(|p| [p.x, p.y]).collect();
                offset_polyline(&p2, d).into_iter().map(|p| v3(p[0], p[1], 0.0)).collect()
            }
            "IFCLINE" => bail!("unbounded IfcLine"),
            _ => bail!("unsupported curve {ty}"),
        })
    }

    /// Arc of a circle or ellipse between two trims.
    fn trimmed_conic(&self, basis: u64, s1: &Trim, s2: &Trim, sense: bool) -> Result<Vec<V3>> {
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
        let mut pts = c.arc(par(s1), par(s2), sense, self.settings.segments);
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
    pub(crate) fn directrix(&self, id: u64, start: Option<f64>, end: Option<f64>, cx: &mut Cx) -> Result<Vec<V3>> {
        if !matches!(self.model.type_of(id), Some("IFCCIRCLE" | "IFCELLIPSE")) {
            return self.curve(id, cx);
        }
        if start.is_some() || end.is_some() {
            let s1 = Trim::Param(start.unwrap_or(0.0));
            let s2 = Trim::Param(end.unwrap_or(TAU / self.angle_unit));
            return self.trimmed_conic(id, &s1, &s2, true);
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
        let deg = a.at(0).as_int().unwrap_or(1).max(1) as usize;
        let ctrl: Vec<V3> = a.at(1).as_refs().into_iter().map(|r| self.point(&Value::Ref(r))).collect::<Result<_>>()?;
        let mults: Vec<i64> = a.at(5).as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_int()).collect();
        let kv = a.at(6).as_f64s().unwrap_or_default();
        // a valid knot vector has ctrl + deg + 1 entries: capping absurd
        // multiplicities keeps an invalid one invalid without allocating gigabytes
        let cap = ctrl.len().saturating_add(deg).saturating_add(2);
        let knots: Vec<f64> = kv
            .iter()
            .zip(&mults)
            .flat_map(|(k, &m)| std::iter::repeat_n(*k, usize::try_from(m).unwrap_or(0).min(cap)))
            .take(cap)
            .collect();
        let weights = a.at(8).as_f64s();
        let n = ((ctrl.len().saturating_sub(deg)) * self.settings.segments / 4).clamp(8, 1024);
        Ok(bspline_range(deg, &ctrl, weights.as_deref(), &knots, range, n))
    }

    /// Points along a brep edge from `p0` to `p1` on curve geometry `geom`.
    pub(crate) fn edge_points(&self, geom: Option<u64>, p0: V3, p1: V3, same_sense: bool, cx: &mut Cx) -> Result<Vec<V3>> {
        let Some(g) = geom else { return Ok(vec![p0, p1]) };
        let ty = self.model.type_of(g).unwrap_or("");
        match ty {
            "IFCLINE" => Ok(vec![p0, p1]),
            "IFCCIRCLE" | "IFCELLIPSE" => {
                let c = self.conic(g)?;
                let (t0, t1) = (c.param_of(p0), c.param_of(p1));
                let mut pts = c.arc(t0, t1, same_sense, self.settings.segments);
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

fn seg_dist(a: V3, b: V3, p: V3) -> f64 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.dot(ab).max(1e-300)).clamp(0.0, 1.0);
    (a + ab * t - p).len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn three_point_arc() {
        let p = arc3(v3(1., 0., 0.), v3(0., 1., 0.), v3(-1., 0., 0.), 64);
        assert!(p.iter().all(|q| (q.len() - 1.0).abs() < 1e-9));
        assert!(p.iter().all(|q| q.y >= -1e-12), "goes through the upper half");
        assert!((p.last().unwrap().x + 1.0).abs() < 1e-12);
        // clockwise arc through the lower half
        let q = arc3(v3(1., 0., 0.), v3(0., -1., 0.), v3(-1., 0., 0.), 64);
        assert!(q.iter().all(|x| x.y <= 1e-12));
        // collinear points degrade to a segment
        assert_eq!(arc3(V3::ZERO, v3(1., 0., 0.), v3(2., 0., 0.), 8).len(), 2);
    }

    #[test]
    fn conic_arcs() {
        let c = Conic { tf: Tf::IDENTITY, rx: 2.0, ry: 1.0 };
        let p = c.arc(0.0, PI, true, 16);
        assert!((p[0] - v3(2., 0., 0.)).len() < 1e-12);
        assert!((p.last().unwrap().x + 2.0).abs() < 1e-12);
        assert!(p.iter().all(|q| q.y >= -1e-12));
        let cw = c.arc(0.0, PI, false, 16);
        assert!(cw.iter().all(|q| q.y <= 1e-12));
        assert!((c.param_of(v3(0., 1., 0.)) - PI / 2.0).abs() < 1e-12);
        // wrong-direction sweeps wrap into (0, 2π] without looping
        let w = c.arc(0.0, -1e20, true, 16);
        assert!(!w.is_empty() && w.len() <= 17);
        let w = c.arc(0.0, 1e20, false, 16);
        assert!(!w.is_empty() && w.len() <= 17);
        let back = c.arc(PI, 0.5 * PI - 4.0 * TAU, true, 16);
        assert!((*back.last().unwrap() - v3(0., 1., 0.)).len() < 1e-9 && (13..=14).contains(&back.len()), "{back:?}");
        assert!(c.arc(0.0, f64::NAN, true, 16).is_empty());
        assert!(c.arc(f64::INFINITY, 1.0, false, 16).is_empty());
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
}
