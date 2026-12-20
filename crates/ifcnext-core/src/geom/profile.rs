//! IfcProfileDef → 2D outlines (all parameterised shapes, arbitrary,
//! derived, mirrored, composite and centre-line profiles).

use super::{ArgsExt, ItemContext, Kernel};
use crate::math::{v3, Transform};
use crate::tess::{arc, twice_signed_area, clean_ring, fillet, offset_polyline, Sampling, P2};
use crate::{bail, Result};
use std::f64::consts::TAU;

/// A planar profile: outer boundary (CCW) with holes (CW), or an open curve.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    /// Outer boundary (counter-clockwise), or the curve points of an open profile.
    pub outer: Vec<P2>,
    /// Inner boundaries (clockwise).
    pub holes: Vec<Vec<P2>>,
    /// Open profile (a curve, extruded to a surface).
    pub open: bool,
}

impl Profile {
    /// A closed profile with this outer boundary and no holes.
    pub fn new(outer: Vec<P2>) -> Profile {
        Profile { outer, holes: vec![], open: false }
    }
    /// Net enclosed area.
    pub fn area(&self) -> f64 {
        if self.open {
            return 0.0;
        }
        (twice_signed_area(&self.outer).abs() - self.holes.iter().map(|h| twice_signed_area(h).abs()).sum::<f64>()) / 2.0
    }
    /// Apply `tf` to every point (as points in the XY plane; Z is dropped).
    pub fn transform(&mut self, tf: &Transform) {
        let f = |p: &mut P2| {
            let q = tf.point(v3(p[0], p[1], 0.0));
            *p = [q.x, q.y];
        };
        self.outer.iter_mut().for_each(f);
        self.holes.iter_mut().flatten().for_each(f);
    }
    /// Clean rings and enforce CCW outer / CW holes. Returns false if empty.
    pub fn normalize(&mut self, eps: f64) -> bool {
        if self.open {
            self.outer.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) <= eps);
            return self.outer.len() >= 2;
        }
        self.outer = clean_ring(&self.outer, eps);
        if twice_signed_area(&self.outer) < 0.0 {
            self.outer.reverse();
        }
        for h in self.holes.iter_mut() {
            *h = clean_ring(h, eps);
            if twice_signed_area(h) > 0.0 {
                h.reverse();
            }
        }
        self.holes.retain(|h| h.len() >= 3);
        self.outer.len() >= 3
    }
    /// The outer ring followed by the holes: the order in which their points
    /// are numbered by [`crate::tess::triangulate`] and lofted sections.
    pub fn rings(&self) -> impl Iterator<Item = &Vec<P2>> {
        std::iter::once(&self.outer).chain(self.holes.iter())
    }
}

fn rect(x: f64, y: f64) -> Vec<P2> {
    let (a, b) = (x / 2.0, y / 2.0);
    vec![[-a, -b], [a, -b], [a, b], [-a, b]]
}

fn rounded_rect(x: f64, y: f64, r: f64, segs: Sampling) -> Vec<P2> {
    if r <= 0.0 {
        return rect(x, y);
    }
    fillet(&rect(x, y).into_iter().map(|p| (p, r)).collect::<Vec<_>>(), segs)
}

fn ellipse(rx: f64, ry: f64, segs: Sampling) -> Vec<P2> {
    let mut p: Vec<P2> = arc([0.0, 0.0], 1.0, 0.0, TAU, segs.at(rx.max(ry)).max(3)).into_iter().map(|q| [q[0] * rx, q[1] * ry]).collect();
    p.pop();
    p
}

/// Split a ring that passes through the same point more than once (shapes
/// joined by zero-width bridges, keyhole holes, back-and-forth spikes) into
/// simple rings.
fn split_ring(ring: &[P2], eps: f64) -> Vec<Vec<P2>> {
    let mut r: Vec<P2> = Vec::with_capacity(ring.len());
    for &p in ring {
        if r.last().is_none_or(|l: &P2| (l[0] - p[0]).hypot(l[1] - p[1]) > eps) {
            r.push(p);
        }
    }
    while r.len() > 1 && (r[0][0] - r[r.len() - 1][0]).hypot(r[0][1] - r[r.len() - 1][1]) <= eps {
        r.pop();
    }
    let key = |p: P2| ((p[0] / eps).round() as i64, (p[1] / eps).round() as i64);
    let mut out = vec![];
    let mut todo = vec![r];
    while let Some(r) = todo.pop() {
        let mut seen: crate::FxMap<(i64, i64), usize> = crate::FxMap::default();
        let mut cut = None;
        for (j, p) in r.iter().enumerate() {
            if let Some(&i) = seen.get(&key(*p)) {
                cut = Some((i, j));
                break;
            }
            seen.insert(key(*p), j);
        }
        match cut {
            Some((i, j)) => {
                todo.push(r[i..j].to_vec());
                todo.push(r[j..].iter().chain(&r[..i]).copied().collect());
            }
            None => out.push(r),
        }
    }
    out.retain(|r| r.len() >= 3);
    out
}

/// Even-odd point in polygon test.
fn inside(p: P2, ring: &[P2]) -> bool {
    let mut c = false;
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            c = !c;
        }
    }
    c
}

/// Index of the ring in `outers` that contains a vertex of `ring` strictly
/// (vertices shared with the outer ring do not count).
fn container(ring: &[P2], outers: &[Vec<P2>], eps: f64) -> Option<usize> {
    let on = |p: P2, o: &[P2]| o.iter().any(|q| (q[0] - p[0]).hypot(q[1] - p[1]) <= eps);
    outers.iter().position(|o| ring.iter().any(|&p| !on(p, o) && inside(p, o)))
}

impl Profile {
    /// Split self-touching rings; may turn one profile into several.
    fn split(self, eps: f64) -> Vec<Profile> {
        if self.open {
            return vec![self];
        }
        let mut pieces = split_ring(&self.outer, eps);
        if pieces.len() <= 1 && self.holes.is_empty() {
            return vec![self];
        }
        pieces.sort_by(|a, b| twice_signed_area(b).abs().total_cmp(&twice_signed_area(a).abs()));
        let Some(sign) = pieces.first().map(|p| twice_signed_area(p).signum()) else { return vec![] };
        // pieces wound against the main piece and lying inside an outer piece are keyhole holes
        let (mut outers, mut inner): (Vec<Vec<P2>>, Vec<Vec<P2>>) = (vec![], vec![]);
        for p in pieces {
            if twice_signed_area(&p).signum() != sign && container(&p, &outers, eps).is_some() {
                inner.push(p);
            } else {
                outers.push(p);
            }
        }
        inner.extend(self.holes.iter().flat_map(|h| split_ring(h, eps)));
        let mut out: Vec<Profile> = outers.into_iter().map(Profile::new).collect();
        for h in inner {
            let i = container(&h, &out.iter().map(|p| p.outer.clone()).collect::<Vec<_>>(), eps).unwrap_or(0);
            out[i].holes.push(h);
        }
        out
    }
}

impl Kernel<'_> {
    pub(crate) fn profile(&self, id: u64, cx: &mut ItemContext) -> Result<Vec<Profile>> {
        let mut v: Vec<Profile> = self.profile_nested(id, 0, cx)?.into_iter().flat_map(|p| p.split(self.eps)).collect();
        v.retain_mut(|p| p.normalize(self.eps));
        if v.is_empty() {
            bail!("profile #{id} is empty or degenerate");
        }
        Ok(v)
    }

    fn curve2d(&self, id: u64, cx: &mut ItemContext) -> Result<Vec<P2>> {
        Ok(self.curve(id, cx)?.into_iter().map(|p| [p.x, p.y]).collect())
    }

    /// Profiles of `id`, their points counted in `cx` (each use of a nested
    /// profile again): composite profiles that use the level below several
    /// times cannot grow past [`super::POINTS_MAX`]. Nested profiles are memoised.
    fn profile_nested(&self, id: u64, depth: usize, cx: &mut ItemContext) -> Result<Vec<Profile>> {
        if depth > 16 {
            bail!("profile nesting too deep");
        }
        if let Some(v) = cx.profiles.get(&id) {
            let v = v.clone();
            cx.add_points(points(&v))?;
            return Ok(v);
        }
        let v = self.profile_uncached(id, depth, cx)?;
        cx.add_points(points(&v))?;
        if depth > 0 {
            cx.profiles.insert(id, v.clone());
        }
        Ok(v)
    }

    #[expect(clippy::too_many_lines, reason = "one arm per profile type")]
    fn profile_uncached(&self, id: u64, depth: usize, cx: &mut ItemContext) -> Result<Vec<Profile>> {
        let (ty, a) = self.type_and_args(id)?;
        let segs = cx.sampling;
        let opt = |i: usize| a.opt_number(i).unwrap_or(0.0).max(0.0);
        let outline = |corners: Vec<(P2, f64)>| fillet(&corners, segs);
        let mut prof = match ty {
            "IFCARBITRARYCLOSEDPROFILEDEF" | "IFCARBITRARYPROFILEDEFWITHVOIDS" => {
                let mut p = Profile::new(self.curve2d(a.reference(2)?, cx)?);
                for h in a.at(3).as_refs() {
                    p.holes.push(self.curve2d(h, cx)?);
                }
                return Ok(vec![p]);
            }
            "IFCARBITRARYOPENPROFILEDEF" => return Ok(vec![Profile { outer: self.curve2d(a.reference(2)?, cx)?, holes: vec![], open: true }]),
            "IFCCENTERLINEPROFILEDEF" => {
                let c = self.curve2d(a.reference(2)?, cx)?;
                let t = a.number(3)? / 2.0;
                let mut o = offset_polyline(&c, t);
                o.extend(offset_polyline(&c, -t).into_iter().rev());
                return Ok(vec![Profile::new(o)]);
            }
            "IFCCOMPOSITEPROFILEDEF" => {
                let mut v = vec![];
                for p in a.at(2).as_refs() {
                    v.extend(self.profile_nested(p, depth + 1, cx)?);
                }
                return Ok(v);
            }
            "IFCDERIVEDPROFILEDEF" | "IFCMIRROREDPROFILEDEF" => {
                let mut v = self.profile_nested(a.reference(2)?, depth + 1, cx)?;
                let mut tf = self.transform_op(a.at(3)).unwrap_or(Transform::IDENTITY);
                if ty == "IFCMIRROREDPROFILEDEF" {
                    tf = Transform { x: -tf.x, ..tf };
                }
                for p in v.iter_mut() {
                    p.transform(&tf);
                    if tf.det() < 0.0 {
                        p.outer.reverse();
                        p.holes.iter_mut().for_each(|h| h.reverse());
                    }
                }
                return Ok(v);
            }
            "IFCRECTANGLEPROFILEDEF" => Profile::new(rect(a.number(3)?, a.number(4)?)),
            "IFCROUNDEDRECTANGLEPROFILEDEF" => Profile::new(rounded_rect(a.number(3)?, a.number(4)?, opt(5), segs)),
            "IFCRECTANGLEHOLLOWPROFILEDEF" => {
                let (x, y, t) = (a.number(3)?, a.number(4)?, a.number(5)?);
                let mut p = Profile::new(rounded_rect(x, y, opt(7), segs));
                if 2.0 * t < x && 2.0 * t < y {
                    p.holes.push(rounded_rect(x - 2.0 * t, y - 2.0 * t, opt(6), segs));
                }
                p
            }
            "IFCCIRCLEPROFILEDEF" => Profile::new(ellipse(a.number(3)?, a.number(3)?, segs)),
            "IFCCIRCLEHOLLOWPROFILEDEF" => {
                let (r, t) = (a.number(3)?, a.number(4)?);
                let mut p = Profile::new(ellipse(r, r, segs));
                if t < r {
                    p.holes.push(ellipse(r - t, r - t, segs));
                }
                p
            }
            "IFCELLIPSEPROFILEDEF" => Profile::new(ellipse(a.number(3)?, a.number(4)?, segs)),
            "IFCISHAPEPROFILEDEF" | "IFCASYMMETRICISHAPEPROFILEDEF" => {
                let bw = a.number(3)?;
                let h = a.number(4)?;
                let tw = a.number(5)?;
                let tfb = a.number(6)?;
                let rb = opt(7);
                let asym = ty == "IFCASYMMETRICISHAPEPROFILEDEF";
                let (bt, tft, rt, re) = if asym {
                    (a.opt_number(8).unwrap_or(bw), a.opt_number(9).unwrap_or(tfb), a.opt_number(10).unwrap_or(rb), 0.0)
                } else {
                    (bw, tfb, rb, opt(8))
                };
                let (b2, t2, w2, y) = (bw / 2.0, bt / 2.0, tw / 2.0, h / 2.0);
                Profile::new(outline(vec![
                    ([-b2, -y], 0.0),
                    ([b2, -y], 0.0),
                    ([b2, -y + tfb], re),
                    ([w2, -y + tfb], rb),
                    ([w2, y - tft], rt),
                    ([t2, y - tft], re),
                    ([t2, y], 0.0),
                    ([-t2, y], 0.0),
                    ([-t2, y - tft], re),
                    ([-w2, y - tft], rt),
                    ([-w2, -y + tfb], rb),
                    ([-b2, -y + tfb], re),
                ]))
            }
            "IFCLSHAPEPROFILEDEF" => {
                let d = a.number(3)?;
                let w = a.opt_number(4).unwrap_or(d);
                let t = a.number(5)?;
                let (x, y) = (w / 2.0, d / 2.0);
                Profile::new(outline(vec![
                    ([-x, -y], 0.0),
                    ([x, -y], 0.0),
                    ([x, -y + t], opt(7)),
                    ([-x + t, -y + t], opt(6)),
                    ([-x + t, y], opt(7)),
                    ([-x, y], 0.0),
                ]))
            }
            "IFCTSHAPEPROFILEDEF" => {
                let (d, b, tw, tf) = (a.number(3)?, a.number(4)?, a.number(5)?, a.number(6)?);
                let (x, w, y) = (b / 2.0, tw / 2.0, d / 2.0);
                Profile::new(outline(vec![
                    ([-w, -y], opt(9)),
                    ([w, -y], opt(9)),
                    ([w, y - tf], opt(7)),
                    ([x, y - tf], opt(8)),
                    ([x, y], 0.0),
                    ([-x, y], 0.0),
                    ([-x, y - tf], opt(8)),
                    ([-w, y - tf], opt(7)),
                ]))
            }
            "IFCUSHAPEPROFILEDEF" => {
                let (d, b, tw, tf) = (a.number(3)?, a.number(4)?, a.number(5)?, a.number(6)?);
                let (x, y) = (b / 2.0, d / 2.0);
                Profile::new(outline(vec![
                    ([-x, -y], 0.0),
                    ([x, -y], 0.0),
                    ([x, -y + tf], opt(8)),
                    ([-x + tw, -y + tf], opt(7)),
                    ([-x + tw, y - tf], opt(7)),
                    ([x, y - tf], opt(8)),
                    ([x, y], 0.0),
                    ([-x, y], 0.0),
                ]))
            }
            "IFCCSHAPEPROFILEDEF" => {
                let (d, w, t, g) = (a.number(3)?, a.number(4)?, a.number(5)?, a.number(6)?);
                let r = opt(7);
                let ro = if r > 0.0 { r + t } else { 0.0 };
                let (x, y) = (w / 2.0, d / 2.0);
                Profile::new(outline(vec![
                    ([-x, -y], ro),
                    ([x, -y], ro),
                    ([x, -y + g], 0.0),
                    ([x - t, -y + g], 0.0),
                    ([x - t, -y + t], r),
                    ([-x + t, -y + t], r),
                    ([-x + t, y - t], r),
                    ([x - t, y - t], r),
                    ([x - t, y - g], 0.0),
                    ([x, y - g], 0.0),
                    ([x, y], ro),
                    ([-x, y], ro),
                ]))
            }
            "IFCZSHAPEPROFILEDEF" => {
                let (d, b, tw, tf) = (a.number(3)?, a.number(4)?, a.number(5)?, a.number(6)?);
                let (w, y) = (tw / 2.0, d / 2.0);
                Profile::new(outline(vec![
                    ([-w, -y], 0.0),
                    ([b - w, -y], 0.0),
                    ([b - w, -y + tf], opt(8)),
                    ([w, -y + tf], opt(7)),
                    ([w, y], 0.0),
                    ([-b + w, y], 0.0),
                    ([-b + w, y - tf], opt(8)),
                    ([-w, y - tf], opt(7)),
                ]))
            }
            "IFCTRAPEZIUMPROFILEDEF" => {
                let (bx, tx, y, off) = (a.number(3)?, a.number(4)?, a.number(5)?, a.opt_number(6).unwrap_or(0.0));
                let (b2, y2) = (bx / 2.0, y / 2.0);
                Profile::new(vec![[-b2, -y2], [b2, -y2], [-b2 + off + tx, y2], [-b2 + off, y2]])
            }
            _ => bail!("unsupported profile {ty}"),
        };
        // parameterised profiles: optional Position (IfcAxis2Placement2D)
        let pos = self.placement(a.at(2))?;
        prof.transform(&pos);
        Ok(vec![prof])
    }
}

/// Points over all rings of `v`.
fn points(v: &[Profile]) -> usize {
    v.iter().flat_map(Profile::rings).map(Vec::len).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalisation() {
        let mut p = Profile { outer: vec![[0., 0.], [0., 1.], [1., 1.], [1., 0.], [0., 0.]], holes: vec![vec![[0.2, 0.2], [0.4, 0.2], [0.4, 0.4]]], open: false };
        assert!(p.normalize(1e-9));
        assert!(twice_signed_area(&p.outer) > 0.0 && twice_signed_area(&p.holes[0]) < 0.0);
        assert_eq!(p.outer.len(), 4);
        assert!((p.area() - (1.0 - 0.02)).abs() < 1e-12);
    }

    #[test]
    fn rounded_shapes() {
        let r = rounded_rect(2.0, 1.0, 0.0, Sampling::fixed(16));
        assert_eq!(r.len(), 4);
        let e = ellipse(2.0, 1.0, Sampling::fixed(256));
        assert!((twice_signed_area(&e) / 2.0 - std::f64::consts::PI * 2.0).abs() < 1e-3);
    }
}
