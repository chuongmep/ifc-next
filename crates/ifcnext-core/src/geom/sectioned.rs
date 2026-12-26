//! Solids and surfaces through cross sections along a curve:
//! IfcSectionedSolidHorizontal, IfcSectionedSurface, IfcSectionedSpine, and
//! sweeps whose directrix is measured by the distance along it.

use super::route::{is_length, mitre, sections, Frames, Route};
use super::solid::{check_sweep_size, loft_between, same_rings};
use super::{ArgsExt, ItemContext, Kernel, Profile};
use crate::math::{v3, Transform, V3};
use crate::mesh::Mesh;
use crate::tess::{Sampling, P2};
use crate::{bail, Result, Value};
use std::sync::Arc;

/// How a cross section sits on the curve.
#[derive(Clone, Copy, Debug)]
enum Seat {
    /// Square to it, moved to the left and up.
    Offset(f64, f64),
    /// In the XY plane of this placement.
    Placed(Transform),
}

/// A cross section at distance `d` along the curve.
struct Section<'a> {
    d: f64,
    seat: Seat,
    profile: &'a Profile,
}

impl Section<'_> {
    /// Its points in the coordinates of `frame`, the curve's frame there.
    fn local(&self, frame: &Transform) -> Vec<V3> {
        let points = self.profile.rings().flatten();
        match self.seat {
            Seat::Offset(left, up) => points.map(|q| v3(0.0, q[0] + left, q[1] + up)).collect(),
            Seat::Placed(tf) => {
                let to = frame.inverse().unwrap_or(Transform::IDENTITY).mul(&tf);
                points.map(|q| to.point(v3(q[0], q[1], 0.0))).collect()
            }
        }
    }

    /// Its points, in the plane half way between the directions of the curve
    /// before and after it if it is square to the curve.
    fn placed(&self, frames: &Frames, after: bool) -> Vec<V3> {
        let (f, other) = (frames(self.d, after), frames(self.d, !after));
        let mut p: Vec<V3> = self.local(&f).into_iter().map(|q| f.point(q)).collect();
        if matches!(self.seat, Seat::Offset(..)) {
            mitre(&mut p, &f, &other);
        }
        p
    }
}

/// The skin through `all`, sections with matching rings in order along a
/// curve, and the caps of a solid. `frames(i)`: the frames of the curve
/// between section `i` and the next one.
fn skin<'a>(frames: &dyn Fn(usize) -> Box<Frames<'a>>, joints: &[f64], all: &[Section], s: Sampling, eps: f64) -> Result<Mesh> {
    let (Some(first), Some(last)) = (all.first(), all.last()) else { return Ok(Mesh::default()) };
    let mut out = vec![first.placed(&*frames(0), true)];
    for (i, w) in all.windows(2).enumerate() {
        let f = frames(i);
        if w[1].d - w[0].d > eps {
            let (l0, l1) = (w[0].local(&f(w[0].d, true)), w[1].local(&f(w[1].d, false)));
            out.extend(sections(&*f, (w[0].d, &l0), (w[1].d, &l1), joints, s, true));
            out.pop();
        }
        out.push(w[1].placed(&*f, false));
        check_sweep_size(std::slice::from_ref(first.profile), out.len())?;
    }
    Ok(loft_between(first.profile, last.profile, &out, false, true))
}

/// The outlines `a` and `b` with a point in each for every point of the
/// other: points with the same tag belong together, the others divide the
/// line between them in the same proportion.
fn matched(a: &[P2], b: &[P2], tags: Option<(&[String], &[String])>) -> (Vec<P2>, Vec<P2>) {
    let mut pairs = vec![];
    match tags {
        Some((ta, tb)) => {
            let mut next = 0;
            for (i, t) in ta.iter().enumerate().take(a.len()) {
                if let Some(j) = tb.iter().take(b.len()).skip(next).position(|u| u == t).map(|j| j + next) {
                    pairs.push((i, j));
                    next = j + 1;
                }
            }
        }
        None if a.len() == b.len() => return (a.to_vec(), b.to_vec()),
        None => {}
    }
    let (la, lb) = (a.len() - 1, b.len() - 1);
    if pairs.first().is_none_or(|p| *p != (0, 0)) {
        pairs.insert(0, (0, 0));
    }
    if pairs.last() != Some(&(la, lb)) {
        pairs.push((la, lb));
    }
    // how far along `p` from `i` to `j` each of its points is, as a part of the whole
    let shares = |p: &[P2], i: usize, j: usize| -> Vec<f64> {
        let mut at = vec![0.0];
        for w in p[i..=j].windows(2) {
            at.push(at[at.len() - 1] + (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]));
        }
        let whole = at[at.len() - 1].max(1e-300);
        at.iter().map(|x| x / whole).collect()
    };
    let point = |p: &[P2], at: &[f64], i: usize, f: f64| -> P2 {
        let k = at.partition_point(|x| *x <= f).clamp(1, at.len().max(2) - 1) - 1;
        let (Some(&q), Some(&r)) = (p.get(i + k), p.get(i + (k + 1).min(at.len() - 1))) else { return p[i] };
        let (f0, f1) = (at[k], at[(k + 1).min(at.len() - 1)]);
        let t = if f1 > f0 { (f - f0) / (f1 - f0) } else { 0.0 };
        [q[0] + (r[0] - q[0]) * t, q[1] + (r[1] - q[1]) * t]
    };
    let (mut pa, mut pb) = (vec![a[0]], vec![b[0]]);
    for w in pairs.windows(2) {
        let ((i0, j0), (i1, j1)) = (w[0], w[1]);
        let (sa, sb) = (shares(a, i0, i1), shares(b, j0, j1));
        let inner = |s: &[f64]| s[1.min(s.len())..s.len().max(2) - 1].to_vec();
        let mut at = inner(&sa);
        at.extend(inner(&sb));
        at.sort_by(f64::total_cmp);
        for f in at {
            pa.push(point(a, &sa, i0, f));
            pb.push(point(b, &sb, j0, f));
        }
        pa.push(a[i1]);
        pb.push(b[j1]);
    }
    (pa, pb)
}

impl Kernel<'_> {
    /// Directrix `id` by the distance along it, from `start` to `end`, if it
    /// is a curve or they are measures of that kind, or if they are parameters
    /// that leave out a part of a composite curve.
    pub(crate) fn measured_directrix(&self, id: u64, start: &Value, end: &Value) -> Result<Option<(Arc<Route>, f64, f64)>> {
        if !(self.is_alignment(id) || is_length(start) || is_length(end)) {
            let stretch = self.composite_stretch(id, start.as_f64(), end.as_f64())?;
            return stretch.map(|(a, b)| Ok((self.route(id)?, a, b))).transpose();
        }
        let r = self.route(id)?;
        let (lo, hi) = r.ends();
        let at = |v: &Value, or: f64| v.as_f64().filter(|x| x.is_finite()).map_or(or, |x| x.clamp(lo, hi));
        let (a, b) = (at(start, lo), at(end, hi));
        if b - a <= self.eps {
            bail!("nothing is left of the directrix between {a} and {b}");
        }
        Ok(Some((r, a, b)))
    }

    /// `profiles` swept from distance `a` to `b` of a curve, their x axes
    /// turned to `reference`; `canted`: that turns with the cant of the curve.
    pub(crate) fn sweep_measured(&self, profiles: &[Profile], route: (&Route, f64, f64), reference: V3, canted: bool, s: Sampling) -> Result<Mesh> {
        let (r, a, b) = route;
        let frames = |d: f64, after: bool| {
            let f = r.at(d, after);
            let x = if canted && r.is_canted() { Transform::rotate(V3::ZERO, f.x, r.tilt(d)).direction(reference) } else { reference };
            let y = (x - f.x * x.dot(f.x)).normalized().unwrap_or(f.y);
            Transform { x: f.x, y, z: f.x.cross(y), t: f.t }
        };
        let joints = r.joints();
        let mut m = Mesh::default();
        for profile in profiles {
            // open to nothing at its ends: square to the curve there
            let ends = [a, b].map(|d| {
                let f = frames(d, d == a);
                Section { d, profile, seat: Seat::Placed(Transform { x: f.y, y: f.z, z: f.x, t: f.t }) }
            });
            m.append(&skin(&|_| Box::new(frames), &joints, &ends, s, self.eps)?);
        }
        Ok(m)
    }

    /// Where a cross section position puts its section along directrix `curve` (`r`).
    fn seat(&self, id: u64, curve: u64, r: &Route, from: f64) -> Result<(f64, Seat)> {
        let (ty, a) = self.type_and_args(id)?;
        let offset = |p: &[Value]| -> Result<(f64, Seat)> { Ok((p.number(0)?, Seat::Offset(p.opt_number(1).unwrap_or(0.0), p.opt_number(2).unwrap_or(0.0)))) };
        match ty {
            "IFCAXIS2PLACEMENTLINEAR" => {
                let (lty, p) = self.type_and_args(a.reference(0)?)?;
                let on_directrix = lty == "IFCPOINTBYDISTANCEEXPRESSION" && p.opt_reference(4) == Some(curve);
                let plain = a.opt_reference(1).is_none() && a.opt_reference(2).is_none() && p.opt_number(3).unwrap_or(0.0) == 0.0;
                if on_directrix && plain {
                    return offset(&p);
                }
                let f = self.placement_on_curve(&a)?;
                let d = if on_directrix { p.number(0)? } else { r.nearest(f.t, from) };
                // its direction is that of the curve, or the x axis of the section itself
                let tf = if f.x.dot(r.at(d, false).x).abs() > 0.7 { Transform { x: f.y, y: f.z, z: f.x, t: f.t } } else { Transform { x: f.x, y: f.z, z: f.x.cross(f.z), t: f.t } };
                Ok((d, Seat::Placed(tf)))
            }
            // IFC4X1
            "IFCDISTANCEEXPRESSION" => offset(&a),
            _ => {
                let tf = self.placement(&Value::Ref(id))?;
                Ok((r.nearest(tf.t, from), Seat::Placed(tf)))
            }
        }
    }

    /// The places of the cross sections along directrix `curve`, in order.
    fn seats(&self, positions: &[u64], curve: u64, r: &Route, cx: &mut ItemContext) -> Result<Vec<(f64, Seat)>> {
        let (lo, hi) = r.ends();
        let mut out: Vec<(f64, Seat)> = vec![];
        for id in positions {
            let (d, seat) = self.seat(*id, curve, r, out.last().map_or(lo, |s| s.0))?;
            // (distances are often rounded)
            if d < lo - 1e-6 * (1.0 + lo.abs()) || d > hi + 1e-6 * (1.0 + hi.abs()) {
                cx.warnings.push(format!("#{id}: {d} is beyond the directrix (from {lo} to {hi}), its end is used"));
            }
            out.push((d.clamp(lo, hi), seat));
        }
        if out.windows(2).any(|w| w[1].0 < w[0].0) {
            bail!("the cross section positions are not in order along the directrix");
        }
        Ok(out)
    }

    /// The profiles `ids`, all with the same rings.
    fn matching_profiles(&self, ids: &[u64], cx: &mut ItemContext) -> Result<Vec<Vec<Profile>>> {
        let read = |cx: &mut ItemContext| ids.iter().map(|p| self.profile(*p, cx)).collect::<Result<Vec<_>>>();
        let odd = |all: &[Vec<Profile>]| all.windows(2).position(|w| !same_rings(&w[0], &w[1]));
        let mut all = read(cx)?;
        if odd(&all).is_some() {
            // arcs of different radii are divided differently: again, all circles alike
            let finest = all.iter().flatten().flat_map(|p| p.rings()).map(|r| r.len()).max().unwrap_or(0);
            let same = Sampling::fixed(finest.clamp(cx.sampling.min, Sampling::MAX.max(cx.sampling.min)));
            all = self.with_sampling(same, cx, read)?;
        }
        if let Some(i) = odd(&all) {
            bail!("cross sections #{} and #{} do not have the same points", ids[i], ids[i + 1]);
        }
        Ok(all)
    }

    /// IfcSectionedSolidHorizontal.
    pub(crate) fn sectioned_solid(&self, a: &[Value], cx: &mut ItemContext) -> Result<Mesh> {
        let curve = a.reference(0)?;
        let r = self.route(curve)?;
        let (ids, positions) = (a.at(1).as_refs(), a.at(2).as_refs());
        if ids.len() < 2 || ids.len() != positions.len() {
            bail!("{} cross sections at {} positions", ids.len(), positions.len());
        }
        let all = self.matching_profiles(&ids, cx)?;
        let seats = self.seats(&positions, curve, &r, cx)?;
        // before IFC4X3_ADD1 the sections could be upright whatever the slope
        let vertical = a.at(3).as_bool() == Some(true);
        let frames = |d: f64, after: bool| {
            let f = r.at(d, after);
            match v3(f.x.x, f.x.y, 0.0).normalized() {
                Some(x) if vertical && !r.is_canted() => Transform { x, y: V3::Z.cross(x), z: V3::Z, t: f.t },
                _ => f,
            }
        };
        let joints = r.joints();
        let mut m = Mesh::default();
        for i in 0..all[0].len() {
            let s: Vec<Section> = seats.iter().zip(&all).map(|((d, seat), p)| Section { d: *d, seat: *seat, profile: &p[i] }).collect();
            m.append(&skin(&|_| Box::new(frames), &joints, &s, cx.sampling, self.eps)?);
        }
        Ok(m)
    }

    /// The points of a cross section of a surface, and their tags.
    fn cross_line(&self, id: u64, cx: &mut ItemContext) -> Result<(Vec<P2>, Option<Vec<String>>)> {
        let (ty, a) = self.type_and_args(id)?;
        if ty == "IFCOPENCROSSPROFILEDEF" {
            let p = self.cross_profile(&a)?;
            let tags: Vec<String> = a.at(5).as_list().unwrap_or(&[]).iter().map(|t| t.as_str().map(|s| s.to_string()).unwrap_or_default()).collect();
            let tags = Some(tags).filter(|t| t.len() == p.len());
            return Ok((p, tags));
        }
        match self.profile(id, cx)?.as_slice() {
            [p] if p.open => Ok((p.outer.clone(), None)),
            _ => bail!("cross section #{id} of a surface is not one open line"),
        }
    }

    /// IfcSectionedSurface.
    pub(crate) fn sectioned_surface(&self, a: &[Value], cx: &mut ItemContext) -> Result<Mesh> {
        let curve = a.reference(0)?;
        let r = self.route(curve)?;
        // the two lists changed places between versions of IFC4X3
        let (mut positions, mut ids) = (a.at(1).as_refs(), a.at(2).as_refs());
        if positions.first().and_then(|p| self.model.type_of(*p)).is_some_and(|t| t.contains("PROFILE")) {
            std::mem::swap(&mut positions, &mut ids);
        }
        if ids.len() < 2 || ids.len() != positions.len() {
            bail!("{} cross sections at {} positions", ids.len(), positions.len());
        }
        let lines = ids.iter().map(|p| self.cross_line(*p, cx)).collect::<Result<Vec<_>>>()?;
        let seats = self.seats(&positions, curve, &r, cx)?;
        let frames = |d: f64, after: bool| r.at(d, after);
        let joints = r.joints();
        let mut m = Mesh::default();
        for (w, at) in lines.windows(2).zip(seats.windows(2)) {
            let ((p, tp), (q, tq)) = (&w[0], &w[1]);
            let (p, q) = matched(p, q, tp.as_deref().zip(tq.as_deref()));
            let line = |outer: Vec<P2>| Profile { outer, holes: vec![], open: true };
            let (p, q) = (line(p), line(q));
            let s = [Section { d: at[0].0, seat: at[0].1, profile: &p }, Section { d: at[1].0, seat: at[1].1, profile: &q }];
            m.append(&skin(&|_| Box::new(frames), &joints, &s, cx.sampling, self.eps)?);
        }
        Ok(m)
    }

    /// IfcSectionedSpine: the sections stand where they are placed, and what
    /// is between them follows the spine.
    pub(crate) fn sectioned_spine(&self, a: &[Value], cx: &mut ItemContext) -> Result<Mesh> {
        let curve = a.reference(0)?;
        let r = self.route(curve)?;
        let (ids, positions) = (a.at(1).as_refs(), a.at(2).as_refs());
        if ids.len() < 2 || ids.len() != positions.len() {
            bail!("{} cross sections at {} positions", ids.len(), positions.len());
        }
        let all = self.matching_profiles(&ids, cx)?;
        let seats = self.seats(&positions, curve, &r, cx)?;
        // between two sections: an "up" the spine never runs along
        let ups: Vec<V3> = seats
            .windows(2)
            .map(|w| {
                let dirs: Vec<V3> = (0..=16).map(|i| r.at(w[0].0 + (w[1].0 - w[0].0) * i as f64 / 16.0, i < 16).x).collect();
                let along = |up: &V3| dirs.iter().map(|d| d.dot(*up).abs()).fold(0.0, f64::max);
                [V3::Z, V3::Y, V3::X].into_iter().min_by(|a, b| along(a).total_cmp(&along(b))).unwrap_or(V3::Z)
            })
            .collect();
        let route = &*r;
        let frames = |i: usize| -> Box<Frames> {
            let up = ups[i];
            Box::new(move |d, after| {
                let f = route.at(d, after);
                let y = up.cross(f.x).normalized().unwrap_or(f.y);
                Transform { x: f.x, y, z: f.x.cross(y), t: f.t }
            })
        };
        let joints = r.joints();
        let mut m = Mesh::default();
        for i in 0..all[0].len() {
            let s: Vec<Section> = seats.iter().zip(&all).map(|((d, seat), p)| Section { d: *d, seat: *seat, profile: &p[i] }).collect();
            m.append(&skin(&frames, &joints, &s, cx.sampling, self.eps)?);
        }
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(s: &str) -> Vec<String> {
        s.chars().map(|c| c.to_string()).collect()
    }

    #[test]
    fn lines_are_matched_by_their_tags() {
        // a road of two lanes that gets a third: `c` begins on the edge `d`
        let (a, b) = ([[0.0, 0.0], [-1.0, 0.0], [-3.0, 0.0]], [[0.0, 0.0], [-1.0, 0.0], [-3.0, 0.0], [-5.0, 1.0]]);
        let (p, q) = matched(&a, &b, Some((&tags("abd"), &tags("abcd"))));
        assert_eq!(q, b);
        assert_eq!((p.len(), p[0], p[1], p[3]), (4, a[0], a[1], a[2]));
        assert!(p[2][0] < -1.0 && p[2][0] > -3.0, "{p:?}");
        // a line that ends: its outer points run together in the last one of the other
        let (p, q) = matched(&b, &a, Some((&tags("abcd"), &tags("abc"))));
        assert_eq!((p, q), (b.to_vec(), vec![a[0], a[1], a[2], a[2]]));
        // without tags: point by point, or in proportion
        assert_eq!(matched(&a, &a, None), (a.to_vec(), a.to_vec()));
        let (p, q) = matched(&[[0.0, 0.0], [4.0, 0.0]], &[[0.0, 1.0], [1.0, 1.0], [4.0, 1.0]], None);
        assert_eq!((p, q.len()), (vec![[0.0, 0.0], [1.0, 0.0], [4.0, 0.0]], 3));
    }
}
