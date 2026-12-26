//! Solid construction: extrusions, revolutions, sweeps, CSG primitives,
//! boundary representations, tessellated face sets and booleans.

use super::surface::{Net, Surface};
use super::csg::snap_to_faces;
use super::{boolean, repair, tol, v3_from, zero_based, ArgsExt, ItemContext, Kernel, BooleanOp, Profile, Welded, TRIANGLES_MAX};
use crate::math::{frame, unwrap_angle, unwrap_angles, v3, wrap_pi, Transform, V3};
use crate::mesh::Mesh;
use crate::tess::{self, twice_signed_area, triangulate, Sampling, P2};
use crate::step::{Scan, Tok};
use crate::{bail, FxMap, Result, Value};
use std::f64::consts::{PI, TAU};

/// Connect corresponding rings of successive sections of one profile.
/// `sections[k]` holds the 3D points of all rings (outer first, then holes).
pub fn loft(profile: &Profile, sections: &[Vec<V3>], closed_path: bool) -> Mesh {
    loft_between(profile, profile, sections, closed_path, false)
}

/// [`loft`] from `profile` to `end`, which has the same rings: each caps its
/// own end. `twisted`: every second step is divided along the other diagonal,
/// as one kind of them makes a twisted solid too thin and the other too thick.
pub(super) fn loft_between(profile: &Profile, end: &Profile, sections: &[Vec<V3>], closed_path: bool, twisted: bool) -> Mesh {
    let lens: Vec<usize> = profile.rings().map(|r| r.len()).collect();
    let total: usize = lens.iter().sum();
    let ns = sections.len();
    let mut m = Mesh::default();
    if ns < 2 || total < 2 || sections.iter().any(|s| s.len() != total) {
        return m;
    }
    sections.iter().for_each(|s| m.pos.extend_from_slice(s));
    let spans = if closed_path { ns } else { ns - 1 };
    for s in 0..spans {
        let (o1, o2) = ((s * total) as u32, (((s + 1) % ns) * total) as u32);
        let mut off = 0u32;
        for &l in &lens {
            let edges = if profile.open { l.saturating_sub(1) } else { l };
            for i in 0..edges as u32 {
                let j = (i + 1) % l as u32;
                let (a0, b0, a1, b1) = (o1 + off + i, o1 + off + j, o2 + off + i, o2 + off + j);
                if twisted && s % 2 == 1 {
                    m.tri.push([a0, b0, a1]);
                    m.tri.push([b0, b1, a1]);
                } else {
                    m.tri.push([a0, b0, b1]);
                    m.tri.push([a0, b1, a1]);
                }
            }
            off += l as u32;
        }
    }
    if !closed_path && !profile.open {
        let caps = triangulate(&profile.outer, &profile.holes);
        let last = ((ns - 1) * total) as u32;
        let cap = |t: &[u32; 3]| t.map(|i| i + last);
        if std::ptr::eq(profile, end) {
            for t in &caps {
                m.tri.push([t[0], t[2], t[1]]);
                m.tri.push(cap(t));
            }
        } else {
            m.tri.extend(caps.iter().map(|t| [t[0], t[2], t[1]]));
            m.tri.extend(triangulate(&end.outer, &end.holes).iter().map(cap));
        }
        m.orient_outward();
    }
    m
}

fn lift(p: &Profile, f: impl Fn(P2) -> V3) -> Vec<V3> {
    p.rings().flatten().map(|q| f(*q)).collect()
}

/// Whether the profiles `a` and `b` have the same rings, point for point.
pub(super) fn same_rings(a: &[Profile], b: &[Profile]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.rings().map(|r| r.len()).eq(b.rings().map(|r| r.len())))
}

/// Fail if sweeping `profiles` over `spans` steps makes more than
/// [`TRIANGLES_MAX`] triangles: checked first, as the mesh would fill the memory.
pub(super) fn check_sweep_size(profiles: &[Profile], spans: usize) -> Result<()> {
    let points: usize = profiles.iter().flat_map(|p| p.rings()).map(|r| r.len()).sum();
    if points.saturating_mul(spans).saturating_mul(2) > TRIANGLES_MAX {
        bail!("a sweep of {points} profile points over {spans} steps exceeds the limit of {TRIANGLES_MAX} triangles");
    }
    Ok(())
}

/// Append `more` to `m`, or fail if that makes more than [`TRIANGLES_MAX`]
/// triangles: a list may name the same part any number of times.
fn append_limited(m: &mut Mesh, more: &Mesh) -> Result<()> {
    if m.tri.len() + more.tri.len() > TRIANGLES_MAX {
        bail!("the parts together exceed the limit of {TRIANGLES_MAX} triangles");
    }
    m.append(more);
    Ok(())
}

/// Linear extrusion of profiles (in the XY plane) along `dir`.
pub fn extrude(profiles: &[Profile], dir: V3) -> Mesh {
    let mut m = Mesh::default();
    for p in profiles {
        let s0 = lift(p, |q| v3(q[0], q[1], 0.0));
        let s1 = s0.iter().map(|q| *q + dir).collect();
        m.append(&loft(p, &[s0, s1], false));
    }
    m
}

/// Per-segment frames (x, y, tangent) along a polyline. Where `reference`, at
/// the middle of a segment, gives a direction the x axis follows it (projected),
/// otherwise frames are parallel-transported (rotation minimising).
fn frames(path: &[V3], reference: &dyn Fn(V3) -> Option<V3>) -> Vec<Transform> {
    let mut out: Vec<Transform> = Vec::with_capacity(path.len());
    for w in path.windows(2) {
        let t = (w[1] - w[0]).normalized().unwrap_or(V3::Z);
        let x = match (reference(w[0].lerp(w[1], 0.5)).and_then(|r| (r - t * r.dot(t)).normalized()), out.last()) {
            (Some(x), _) => x,
            (None, Some(prev)) => {
                let axis = prev.z.cross(t);
                match axis.normalized() {
                    Some(ax) => Transform::rotate(V3::ZERO, ax, prev.z.dot(t).clamp(-1.0, 1.0).acos()).direction(prev.x),
                    None => prev.x,
                }
            }
            (None, None) => frame(V3::ZERO, Some(t), None).x,
        };
        let x = (x - t * x.dot(t)).normalized().unwrap_or_else(|| t.any_perp());
        out.push(Transform { x, y: t.cross(x), z: t, t: V3::ZERO });
    }
    out
}

/// The least cosine of half the turn of a mitred joint: the tip of a sharper
/// one is more than four times as far out as the side of the profile.
const MITRE_COS_MIN: f64 = 0.25;

/// Sweep profiles along a 3D polyline with mitred joints. A path whose
/// last point repeats the first is closed: it is swept all the way round,
/// mitred at the seam too, without end caps.
pub fn sweep(profiles: &[Profile], path: &[V3], reference: Option<V3>) -> Mesh {
    sweep_between(profiles, path, &|_| reference, [None; 2], tol::PATH_POINT_EPS)
}

/// [`sweep`] with the directions `ends` of the path at its first and last
/// point: the end faces are square to them instead of to the first and last
/// segment, which differ from a curved path's direction by half a step.
/// Points closer than `eps` are one point: a tiny leg may point anywhere.
fn sweep_between(profiles: &[Profile], path: &[V3], reference: &dyn Fn(V3) -> Option<V3>, ends: [Option<V3>; 2], eps: f64) -> Mesh {
    let mut pts: Vec<V3> = Vec::with_capacity(path.len());
    for p in path {
        if pts.last().is_none_or(|l: &V3| (*l - *p).len() > eps) {
            pts.push(*p);
        }
    }
    let mut m = Mesh::default();
    if pts.len() < 2 {
        return m;
    }
    let closed = pts.len() >= 4 && (pts[0] - pts[pts.len() - 1]).len() <= eps;
    // a closed path has one frame per segment, the closing one included
    let fr = frames(&pts, reference);
    if closed {
        pts.pop();
    }
    let (n, nf) = (pts.len(), fr.len());
    for p in profiles {
        let square = |base: V3, x: V3, y: V3| lift(p, |q| base + x * q[0] + y * q[1]);
        let mut sections: Vec<Vec<V3>> = Vec::with_capacity(n);
        for (i, &base) in pts.iter().enumerate() {
            // frames of the incoming and outgoing segments at vertex i
            let (fin, fout) = if closed {
                (&fr[(i + nf - 1) % nf], Some(&fr[i]))
            } else if i == 0 {
                (&fr[0], None)
            } else {
                (&fr[i - 1], (i < n - 1).then(|| &fr[i]))
            };
            let Some(fout) = fout else {
                // an open end: the frame of the segment, turned to the direction of the path
                let turn = |v: V3| match ends[(i > 0) as usize].filter(|t| fin.z.dot(*t) > 0.0) {
                    Some(t) => v - (fin.z + t) * (t.dot(v) / (1.0 + fin.z.dot(t))),
                    None => v,
                };
                sections.push(square(base, turn(fin.x), turn(fin.y)));
                continue;
            };
            let bisector = (fin.z + fout.z).normalized().filter(|b| fin.z.dot(*b) > MITRE_COS_MIN);
            if let Some(b) = bisector {
                // a joint in its bisecting (mitre) plane
                let d = fin.z.dot(b);
                sections.push(lift(p, |q| {
                    let s = base + fin.x * q[0] + fin.y * q[1];
                    s - fin.z * ((s - base).dot(b) / d)
                }));
            } else {
                // a sharp turn: the profile turns on the spot
                let axis = fin.z.cross(fout.z).normalized().unwrap_or(fin.x);
                let steps = 8;
                let angle = fin.z.dot(fout.z).clamp(-1.0, 1.0).acos() / steps as f64;
                sections.extend((0..steps).map(|k| {
                    let r = Transform::rotate(V3::ZERO, axis, angle * k as f64);
                    square(base, r.direction(fin.x), r.direction(fin.y))
                }));
                sections.push(square(base, fout.x, fout.y));
            }
        }
        let mut s = loft(p, &sections, closed);
        if closed && !p.open {
            s.orient_outward();
        }
        m.append(&s);
    }
    m
}

/// Round the interior corners of a 3D polyline with arcs of radius `r`
/// (shrunk where a leg is too short to hold the full fillet).
fn fillet_path(path: &[V3], r: f64, segs: usize) -> Vec<V3> {
    let n = path.len();
    if n < 3 {
        return path.to_vec();
    }
    let mut out = vec![path[0]];
    for i in 1..n - 1 {
        let (a, p, b) = (path[i - 1], path[i], path[i + 1]);
        let (Some(u), Some(w)) = ((a - p).normalized(), (b - p).normalized()) else {
            out.push(p);
            continue;
        };
        let theta = u.dot(w).clamp(-1.0, 1.0).acos();
        if theta < 1e-6 || PI - theta < 1e-6 {
            out.push(p);
            continue;
        }
        // tangent length, at most half of each adjacent leg
        let t = (r / (theta / 2.0).tan()).min((a - p).len() * 0.5).min((b - p).len() * 0.5);
        let rr = t * (theta / 2.0).tan();
        let Some(bis) = (u + w).normalized() else {
            out.push(p);
            continue;
        };
        let c = p + bis * (rr / (theta / 2.0).sin());
        let (s0, s1) = (p + u * t - c, p + w * t - c);
        let sweep = PI - theta;
        let k = tess::segments_for(sweep, segs).max(2);
        let ax = s0.cross(s1).normalized().unwrap_or(V3::Z);
        for j in 0..=k {
            out.push(c + Transform::rotate(V3::ZERO, ax, sweep * j as f64 / k as f64).direction(s0));
        }
    }
    out.push(path[n - 1]);
    out
}

/// Revolve profiles (in the XY plane) about the axis through `o` along
/// `axis`. With `end`, each profile is blended linearly into the matching end
/// profile over the sweep (IfcRevolvedAreaSolidTapered).
fn revolve(profiles: &[Profile], end: Option<&[Profile]>, o: V3, axis: V3, angle: f64, segs: usize) -> Mesh {
    let full = angle.abs() >= TAU - 1e-9;
    let n = tess::segments_for(angle, segs).max(if full { 3 } else { 1 });
    let mut m = Mesh::default();
    // a tapered end profile needs matching rings; otherwise it is ignored
    let ends: Option<Vec<Vec<V3>>> = end
        .filter(|e| same_rings(e, profiles))
        .map(|e| e.iter().map(|p| lift(p, |q| v3(q[0], q[1], 0.0))).collect());
    for (pi, p) in profiles.iter().enumerate() {
        let target = ends.as_ref().map(|e| &e[pi]);
        // a profile crossing the axis is revolved one side at a time
        let halves = match target {
            None => split_at_axis(p, o, axis),
            Some(_) => vec![p.clone()],
        };
        let mut pm = Mesh::default();
        for (hi, h) in halves.iter().enumerate() {
            let base = lift(h, |q| v3(q[0], q[1], 0.0));
            let count = if full { n } else { n + 1 };
            let sections: Vec<Vec<V3>> = (0..count)
                .map(|k| {
                    let f = k as f64 / n as f64;
                    let r = Transform::rotate(o, axis, angle * f);
                    match target {
                        Some(t) => base.iter().zip(t).map(|(q, e)| r.point(q.lerp(*e, f))).collect(),
                        None => base.iter().map(|q| r.point(*q)).collect(),
                    }
                })
                .collect();
            let mut s = loft(h, &sections, full);
            if !h.open {
                s.orient_outward();
            }
            // the two sides overlap once the sweep passes half a turn
            if hi > 0 && angle.abs() > PI + 1e-9 && !h.open {
                pm = boolean(&pm, &s, BooleanOp::Union);
            } else {
                pm.append(&s);
            }
        }
        m.append(&pm);
    }
    m
}

/// The largest distance of a point of `profiles` (in the XY plane) from the
/// axis through `o` along `axis`: the radius of the widest circle it runs when revolved.
fn revolve_radius<'a>(profiles: impl IntoIterator<Item = &'a Profile>, o: V3, axis: V3) -> f64 {
    let d = axis.normalized().unwrap_or(V3::Z);
    let points = profiles.into_iter().flat_map(|p| &p.outer);
    points.map(|q| (v3(q[0], q[1], 0.0) - o).cross(d).len()).fold(0.0, f64::max)
}

/// Split a closed profile along the revolution axis (which lies in the
/// profile plane). Profiles on one side are returned unchanged.
fn split_at_axis(p: &Profile, o: V3, axis: V3) -> Vec<Profile> {
    let Some(nrm) = v3(-axis.y, axis.x, 0.0).normalized() else { return vec![p.clone()] };
    let side = |q: P2| (q[0] - o.x) * nrm.x + (q[1] - o.y) * nrm.y;
    let scale = p.outer.iter().map(|q| side(*q).abs()).fold(0.0, f64::max);
    let eps = 1e-9 * scale.max(1e-9);
    let (lo, hi) = p.outer.iter().fold((0.0f64, 0.0f64), |(l, h), q| (l.min(side(*q)), h.max(side(*q))));
    if p.open || lo > -eps || hi < eps {
        return vec![p.clone()];
    }
    // Sutherland–Hodgman against one half plane
    let clip = |ring: &[P2], sgn: f64| -> Vec<P2> {
        let mut out = vec![];
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let (da, db) = (side(a) * sgn, side(b) * sgn);
            if da >= 0.0 {
                out.push(a);
            }
            if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
                let t = da / (da - db);
                out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        out
    };
    let mut res = vec![];
    for sgn in [1.0, -1.0] {
        let mut h = Profile::new(clip(&p.outer, sgn));
        h.holes = p.holes.iter().map(|r| clip(r, sgn)).filter(|r| r.len() >= 3).collect();
        if h.normalize(eps) {
            res.push(h);
        }
    }
    res
}

fn sphere(r: f64, segs: usize) -> Mesh {
    let lon = segs.max(6);
    let lat = (segs / 2).max(3);
    let mut m = Mesh::default();
    let top = m.add_vertex(v3(0., 0., r));
    for i in 1..lat {
        let phi = PI * i as f64 / lat as f64;
        for j in 0..lon {
            let th = TAU * j as f64 / lon as f64;
            m.add_vertex(v3(r * phi.sin() * th.cos(), r * phi.sin() * th.sin(), r * phi.cos()));
        }
    }
    let bot = m.add_vertex(v3(0., 0., -r));
    let ring = |i: usize, j: usize| (1 + i * lon + j % lon) as u32;
    for j in 0..lon {
        m.tri.push([top, ring(0, j), ring(0, j + 1)]);
        m.tri.push([bot, ring(lat - 2, j + 1), ring(lat - 2, j)]);
        for i in 0..lat - 2 {
            m.tri.push([ring(i, j), ring(i + 1, j), ring(i + 1, j + 1)]);
            m.tri.push([ring(i, j), ring(i + 1, j + 1), ring(i, j + 1)]);
        }
    }
    m
}

fn circle(r: f64, segs: usize) -> Vec<P2> {
    let mut c = tess::arc([0., 0.], r, 0.0, TAU, segs.max(3));
    c.pop();
    c
}

/// `StartParam` / `EndParam` of a directrix sweep: a curve parameter (IFC4
/// IfcParameterValue). Lengths along the curve (IFC4.3) are read by
/// [`Kernel::measured_directrix`].
fn sweep_param(a: &[Value], i: usize) -> Option<f64> {
    a.opt_number(i)
}

fn coord_list(v: &[Value]) -> Vec<V3> {
    v.iter().map(v3_from).collect()
}

/// One point `x, y, z)` after its `(`: missing components are 0, as in
/// [`v3_from`]; `None` when anything but a number is in it.
fn point_scan(s: &mut Scan) -> Option<V3> {
    let (mut c, mut k) = ([0.0; 3], 0);
    loop {
        let x = match s.next()? {
            Tok::Int(i) => i as f64,
            Tok::Real(r) => r,
            Tok::Close => return Some(v3(c[0], c[1], c[2])),
            _ => return None,
        };
        if k < 3 {
            c[k] = x;
        }
        k += 1;
    }
}

/// The points of a list written `(((x, y, z), ..), ..)` (the first attribute
/// of an IfcCartesianPointList), read from the text. `None` when it is
/// written any other way: [`parse_args`](crate::parse_args) then decides.
fn coords_scan(raw: &[u8]) -> Option<Vec<V3>> {
    let mut s = Scan::new(raw);
    if s.next()? != Tok::Open || s.next()? != Tok::Open {
        return None;
    }
    let mut out = Vec::new();
    loop {
        match s.next()? {
            Tok::Open => out.push(point_scan(&mut s)?),
            Tok::Close => return Some(out),
            _ => return None,
        }
    }
}

/// The coordinates of an IfcCartesianPoint written `((x, y, z))`, read from
/// the text; `None` when it is written any other way.
fn point_coords_scan(raw: &[u8]) -> Option<V3> {
    let mut s = Scan::new(raw);
    if s.next()? != Tok::Open || s.next()? != Tok::Open {
        return None;
    }
    let p = point_scan(&mut s)?;
    (s.next()? == Tok::Close && s.at_end()).then_some(p)
}

/// Drop repeated points and an explicit closing point of a loop.
fn close_loop(mut out: Vec<V3>) -> Vec<V3> {
    out.dedup_by(|a, b| (*a - *b).len() <= tol::COINCIDENT);
    while out.len() > 1 && (out[0] - *out.last().unwrap()).len() <= tol::COINCIDENT {
        out.pop();
    }
    out
}

/// The outer one of a face's loops: the marked one, else the largest.
fn outer_loop(loops: &[(Vec<V3>, bool)]) -> usize {
    loops.iter().position(|l| l.1).unwrap_or_else(|| {
        (0..loops.len()).max_by(|&i, &j| tess::polygon_normal(&loops[i].0).len().total_cmp(&tess::polygon_normal(&loops[j].0).len())).unwrap_or(0)
    })
}

/// The parts of a face with several outer bounds, each with the holes in it: IFC
/// allows one outer bound, but some programs write separate pieces of a plane as one
/// face. An outer bound inside another one is a hole of it, as in the faces of
/// programs that mark every bound as an outer one.
fn face_parts(loops: Vec<(Vec<V3>, bool)>) -> Vec<(Vec<V3>, Vec<Vec<V3>>)> {
    let largest = |a: &&(Vec<V3>, bool), b: &&(Vec<V3>, bool)| tess::polygon_normal(&a.0).len().total_cmp(&tess::polygon_normal(&b.0).len());
    let Some(n) = loops.iter().filter(|l| l.1).max_by(largest).and_then(|l| tess::polygon_normal(&l.0).normalized()) else { return vec![] };
    let u = n.any_perp();
    let v = n.cross(u);
    // seen on the plane of the largest one: the ring, its area and a point inside it
    let flat: Vec<(Vec<P2>, f64, Option<P2>)> = loops
        .iter()
        .map(|(l, _)| {
            let ring: Vec<P2> = l.iter().map(|p| [p.dot(u), p.dot(v)]).collect();
            let of = |t: &[u32; 3]| t.map(|i| ring[i as usize]);
            let widest = triangulate(&ring, &[]).iter().map(of).max_by(|a, b| tess::twice_signed_area(a).abs().total_cmp(&tess::twice_signed_area(b).abs()));
            let within = widest.map(|t| [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0]);
            let area = tess::twice_signed_area(&ring).abs();
            (ring, area, within)
        })
        .collect();
    // (of two bounds that are the same the first holds the other)
    let holds = |i: usize, j: usize| i != j && (flat[i].1, j) > (flat[j].1, i) && flat[j].2.is_some_and(|p| super::region::inside(p, &flat[i].0));
    let is_part = |j: usize| loops[j].1 && (0..loops.len()).filter(|&i| loops[i].1 && holds(i, j)).count() % 2 == 0;
    let parts: Vec<usize> = (0..loops.len()).filter(|&j| is_part(j)).collect();
    let mut out: Vec<(Vec<V3>, Vec<Vec<V3>>)> = parts.iter().map(|&i| (loops[i].0.clone(), vec![])).collect();
    for (j, (hole, _)) in loops.into_iter().enumerate().filter(|(j, _)| !parts.contains(j)) {
        // the smallest part around it
        let around = (0..parts.len()).filter(|&k| holds(parts[k], j)).min_by(|&a, &b| flat[parts[a]].1.total_cmp(&flat[parts[b]].1));
        if let Some(part) = out.get_mut(around.unwrap_or(0)) {
            part.1.push(hole);
        }
    }
    out
}

pub(super) fn ints(v: &Value) -> Vec<i64> {
    v.as_list().unwrap_or(&[]).iter().filter_map(|x| x.as_int()).collect()
}

/// One bounding loop of a cylindrical band, going once round the axis
/// counter-clockwise (see [`Kernel::cylinder_band`]).
struct BandRing {
    pts: Vec<V3>,
    /// Unwrapped angle of each point about the cylinder axis.
    ang: Vec<f64>,
    /// Mean height along the axis.
    z: f64,
}

impl BandRing {
    /// `r` in the cylinder frame (`inv` maps world to it), reversed if it runs
    /// clockwise; `None` unless it goes exactly once round the axis.
    fn new(inv: &Transform, r: &[V3]) -> Option<BandRing> {
        let mut pts = r.to_vec();
        let angles = |pts: &[V3]| {
            unwrap_angles(pts.iter().map(|p| {
                let l = inv.point(*p);
                l.y.atan2(l.x)
            }))
        };
        let mut ang = angles(&pts);
        let (f, l) = (*ang.first()?, *ang.last()?);
        // closing segment from the last point back to the first
        let turn = l - f + unwrap_angle(f - l, 0.0);
        if (turn.abs() - TAU).abs() > 1e-3 {
            return None; // not a full turn round the axis
        }
        if turn < 0.0 {
            pts.reverse();
            ang = angles(&pts);
        }
        let z = pts.iter().map(|p| inv.point(*p).z).sum::<f64>() / pts.len() as f64;
        Some(BandRing { pts, ang, z })
    }
}

/// What a parameter of a surface measures.
#[derive(Clone, Copy)]
pub(super) enum SurfaceParameter {
    /// A length, or the surface's own number.
    Plain,
    /// A knot value of a B-spline surface.
    Net,
    /// An angle; `closed` when it runs once round.
    Angle { closed: bool },
    /// The parameter of the curve the surface is swept from.
    Curve(u64),
    /// Multiples of this depth of the extrusion.
    Depth(f64),
}

/// Clean-up a representation item's mesh still needs, decided by the family
/// of the item that built it. Which types get which (unchanged from the
/// single-match version, checked by `tests::post_processing_by_type`):
///
/// * [`PostProcess::Repair`]: IfcBooleanResult, IfcBooleanClippingResult,
///   IfcCsgSolid and (as a boolean operand) IfcPolygonalBoundedHalfSpace.
/// * [`PostProcess::Orient`]: IfcFacetedBrep, IfcAdvancedBrep,
///   IfcClosedShell, IfcTriangulatedFaceSet, IfcPolygonalFaceSet.
/// * [`PostProcess::None`]: everything else, including the `...WithVoids`
///   breps, open shells, connected face sets, surface models, single faces
///   and IfcTriangulatedIrregularNetwork.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PostProcess {
    /// Used as built.
    None,
    /// Boolean output: welded at rounding tolerance and T-junctions split
    /// ([`repair`]) once, at the top of a boolean chain or when used as the
    /// second operand of a boolean (repairing in between multiplies slivers).
    Repair,
    /// Faces as exporters write them: welded, wound consistently and, when
    /// closed, made outward-facing. Applied as soon as the item is built.
    Orient,
}

impl Kernel<'_> {
    /// Mesh of a solid / surface item; what had to be left out of it goes to
    /// `warnings`. With it whether it is closed, if it is welded with the
    /// part tolerance already, and whether it is the result of a boolean of solids.
    pub(crate) fn solid(&self, id: u64, warnings: &mut Vec<String>) -> Result<(Mesh, Option<bool>, bool)> {
        let mut cx = ItemContext::new(self.sampling());
        let (mut m, post) = self.solid_nested(id, 0, &mut cx)?;
        warnings.append(&mut cx.warnings);
        if post == PostProcess::Repair {
            repair(&mut m);
        }
        if cx.welded.is_some_and(|w| w.turned) {
            m.renumber();
        }
        Ok((m, cx.welded.map(|w| w.closed), post == PostProcess::Repair && !cx.open_operand))
    }

    /// Angle in radians, guarding against degree values in radian models.
    pub(crate) fn angle(&self, v: f64) -> f64 {
        v * self.angle_factor([v])
    }

    /// Mesh of a solid / surface item and the clean-up still owed to it
    /// ([`PostProcess::Orient`] is already applied). Operands are memoised in
    /// `cx`: a boolean whose operands are the same entity builds it once.
    fn solid_nested(&self, id: u64, depth: usize, cx: &mut ItemContext) -> Result<(Mesh, PostProcess)> {
        if depth > 128 {
            bail!("solid nesting too deep");
        }
        let key = (id, cx.subtracted);
        if let Some(r) = cx.solids.get(&key) {
            return Ok(r.clone());
        }
        let (ty, a) = self.type_and_args(id)?;
        let (mut m, post) = match ty {
            "IFCEXTRUDEDAREASOLID" | "IFCEXTRUDEDAREASOLIDTAPERED" => self.extruded(id, ty, &a, cx)?,
            "IFCREVOLVEDAREASOLID" | "IFCREVOLVEDAREASOLIDTAPERED" => self.revolved(id, ty, &a, cx)?,
            "IFCSWEPTDISKSOLID" | "IFCSWEPTDISKSOLIDPOLYGONAL" => self.swept_disk(ty, &a, cx)?,
            "IFCFIXEDREFERENCESWEPTAREASOLID" | "IFCDIRECTRIXDERIVEDREFERENCESWEPTAREASOLID" | "IFCSURFACECURVESWEPTAREASOLID" | "IFCDIRECTRIXCURVESWEPTAREASOLID" => {
                self.swept_area(ty, &a, cx)?
            }
            "IFCSECTIONEDSOLIDHORIZONTAL" => (self.sectioned_solid(&a, cx)?, PostProcess::None),
            "IFCSECTIONEDSURFACE" => (self.sectioned_surface(&a, cx)?, PostProcess::None),
            "IFCSECTIONEDSPINE" => (self.sectioned_spine(&a, cx)?, PostProcess::None),
            "IFCBLOCK" | "IFCRECTANGULARPYRAMID" | "IFCRIGHTCIRCULARCYLINDER" | "IFCRIGHTCIRCULARCONE" | "IFCSPHERE" => self.primitive(ty, &a)?,
            "IFCCSGSOLID" => (self.solid_nested(a.reference(0)?, depth + 1, cx)?.0, PostProcess::Repair),
            "IFCBOOLEANRESULT" | "IFCBOOLEANCLIPPINGRESULT" => self.boolean_result(id, &a, depth, cx)?,
            "IFCFACETEDBREP" | "IFCADVANCEDBREP" | "IFCFACETEDBREPWITHVOIDS" | "IFCADVANCEDBREPWITHVOIDS" => self.brep(ty, &a, cx)?,
            "IFCCLOSEDSHELL" | "IFCOPENSHELL" | "IFCCONNECTEDFACESET" | "IFCSHELLBASEDSURFACEMODEL" | "IFCFACEBASEDSURFACEMODEL" | "IFCFACE" | "IFCFACESURFACE" | "IFCADVANCEDFACE" => {
                self.face_model(id, ty, &a, cx)?
            }
            "IFCSURFACEOFLINEAREXTRUSION"
            | "IFCSURFACEOFREVOLUTION"
            | "IFCBSPLINESURFACEWITHKNOTS"
            | "IFCRATIONALBSPLINESURFACEWITHKNOTS"
            | "IFCSPHERICALSURFACE"
            | "IFCTOROIDALSURFACE"
            | "IFCRECTANGULARTRIMMEDSURFACE"
            | "IFCCURVEBOUNDEDPLANE"
            | "IFCCURVEBOUNDEDSURFACE" => (self.surface_item(id, ty, &a, cx)?, PostProcess::None),
            "IFCTRIANGULATEDFACESET" | "IFCTRIANGULATEDIRREGULARNETWORK" => self.triangulated_face_set(ty, &a, None)?,
            "IFCPOLYGONALFACESET" => self.polygonal_face_set(&a, None)?,
            "IFCHALFSPACESOLID" | "IFCPOLYGONALBOUNDEDHALFSPACE" | "IFCBOXEDHALFSPACE" => bail!("unbounded half space used outside a boolean"),
            _ => bail!("unsupported representation item {ty}"),
        };
        // faces are wound consistently (exporters often get single faces
        // wrong) and closed solids are made outward-facing
        if post == PostProcess::Orient && !m.is_empty() {
            // the item itself: with the tolerance of the product's parts (the
            // same but for rounding), which then need no second weld
            m.weld(if depth == 0 { tol::part_weld_eps(self.length_unit) } else { tol::item_weld_eps(self.eps) });
            // faces on free-form surfaces have more points on their edges than
            // the faces across them
            let sewn = m.is_closed() || (cx.divided && m.fix_t_junctions(tol::part_weld_eps(self.length_unit)) && m.is_closed());
            // closed as it is, or once its faces are wound consistently
            let mut turned = !sewn && m.orient_consistently();
            let mut closed = sewn || (turned && m.is_closed());
            if !closed {
                // a face listed twice keeps a solid from closing
                if let Some(mut once) = m.without_repeats() {
                    let again = once.orient_consistently();
                    if once.is_closed() {
                        (m, closed, turned) = (once, true, turned | again);
                    }
                }
            }
            if closed {
                turned |= m.orient_outward();
            }
            if depth == 0 {
                cx.welded = Some(Welded { closed, turned });
            }
        }
        if m.tri.len() > TRIANGLES_MAX {
            bail!("#{id} exceeds the limit of {TRIANGLES_MAX} triangles");
        }
        // the item itself is not memoised: only operands can be met again
        if depth > 0 {
            cx.solids.insert(key, (m.clone(), post));
        }
        Ok((m, post))
    }

    /// The start profiles of sweep `id` (type `ty`, arguments `a`) and, when it is
    /// tapered, its end profiles: left out, with a warning, when they fail or
    /// their rings do not match those of the start.
    fn start_and_end_profiles(&self, id: u64, ty: &str, a: &[Value], cx: &mut ItemContext) -> Result<(Vec<Profile>, Option<Vec<Profile>>)> {
        let start_id = a.reference(0)?;
        let start = self.profile(start_id, cx)?;
        if !ty.ends_with("TAPERED") {
            return Ok((start, None));
        }
        let end_id = a.reference(4);
        let both = |end_id: u64, cx: &mut ItemContext| -> Result<Option<(Vec<Profile>, Vec<Profile>)>> {
            let mut v = self.profiles_to_join(&[start_id, end_id], cx)?;
            let (end, start) = (v.pop().unwrap_or_default(), v.pop().unwrap_or_default());
            Ok(same_rings(&start, &end).then_some((start, end)))
        };
        let problem = match end_id.and_then(|e| Ok((e, self.profile(e, cx)?, both(e, cx)?))) {
            Ok((_, _, Some((s, e)))) => return Ok((s, Some(e))),
            Ok((end_id, end, None)) => {
                // arcs of different radii are divided differently: both again, all circles alike
                let finest = start.iter().chain(&end).flat_map(|p| p.rings()).map(|r| r.len()).max().unwrap_or(0);
                let same = Sampling::fixed(finest.clamp(cx.sampling.min, Sampling::MAX.max(cx.sampling.min)));
                match self.with_sampling(same, cx, |cx| both(end_id, cx)) {
                    Ok(Some((s, e))) => return Ok((s, Some(e))),
                    Ok(None) => "it does not match the start profile".to_string(),
                    Err(e) => e.to_string(),
                }
            }
            Err(e) => e.to_string(),
        };
        cx.warnings.push(format!("#{id}: end profile ignored, the solid is not tapered: {problem}"));
        Ok((start, None))
    }

    /// Run `f` with circles divided as `sampling` says (the curves and profiles
    /// built meanwhile are not kept: others use the item's own sampling).
    pub(super) fn with_sampling<T>(&self, sampling: Sampling, cx: &mut ItemContext, f: impl FnOnce(&mut ItemContext) -> Result<T>) -> Result<T> {
        let kept = (std::mem::replace(&mut cx.sampling, sampling), std::mem::take(&mut cx.curves), std::mem::take(&mut cx.profiles));
        let r = f(cx);
        (cx.sampling, cx.curves, cx.profiles) = kept;
        r
    }

    /// IfcExtrudedAreaSolid(Tapered).
    fn extruded(&self, id: u64, ty: &str, a: &[Value], cx: &mut ItemContext) -> Result<(Mesh, PostProcess)> {
        let (profiles, end) = self.start_and_end_profiles(id, ty, a, cx)?;
        let mut dir = self.direction(a.at(2)).unwrap_or(V3::Z);
        let mut d = a.number(3)?;
        if d < 0.0 {
            dir = -dir;
            d = -d;
        }
        if d < self.eps {
            bail!("zero extrusion depth");
        }
        let v = dir * d;
        let mut m = Mesh::default();
        match end {
            Some(end) => {
                for (p, e) in profiles.iter().zip(&end) {
                    m.append(&loft(p, &[lift(p, |q| v3(q[0], q[1], 0.0)), lift(e, |q| v3(q[0], q[1], 0.0) + v)], false));
                }
            }
            None => m = extrude(&profiles, v),
        }
        Ok((m.transformed(&self.placement(a.at(1))?), PostProcess::None))
    }

    /// IfcRevolvedAreaSolid(Tapered).
    fn revolved(&self, id: u64, ty: &str, a: &[Value], cx: &mut ItemContext) -> Result<(Mesh, PostProcess)> {
        let (profiles, end) = self.start_and_end_profiles(id, ty, a, cx)?;
        let (_, ax) = self.type_and_args(a.reference(2)?)?;
        let o = self.point(ax.at(0))?;
        let dir = self.direction(ax.at(1)).unwrap_or(V3::Z);
        let angle = self.angle(a.number(3)?).clamp(-TAU, TAU);
        let segs = cx.sampling.at(revolve_radius(profiles.iter().chain(end.iter().flatten()), o, dir));
        check_sweep_size(&profiles, tess::segments_for(angle, segs))?;
        let m = revolve(&profiles, end.as_deref(), o, dir, angle, segs).transformed(&self.placement(a.at(1))?);
        Ok((m, PostProcess::None))
    }

    /// IfcSweptDiskSolid(Polygonal).
    fn swept_disk(&self, ty: &str, a: &[Value], cx: &mut ItemContext) -> Result<(Mesh, PostProcess)> {
        let segs = cx.sampling;
        let measured = self.measured_directrix(a.reference(0)?, a.at(3), a.at(4))?;
        let mut path = match &measured {
            Some((r, from, to)) => r.points(*from, *to, segs),
            None => self.directrix(a.reference(0)?, sweep_param(a, 3), sweep_param(a, 4), cx)?,
        };
        if ty == "IFCSWEPTDISKSOLIDPOLYGONAL" {
            if let Some(fr) = a.opt_number(5).filter(|f| *f > 0.0) {
                path = fillet_path(&path, fr, segs.at(fr));
            }
        }
        let r = a.number(1)?;
        let mut p = Profile::new(circle(r, segs.at(r).max(8)));
        if let Some(ri) = a.opt_number(2).filter(|ri| *ri > 0.0 && *ri < r) {
            p.holes.push(circle(ri, segs.at(ri).max(8)).into_iter().rev().collect());
        }
        let profiles = [p];
        check_sweep_size(&profiles, path.len())?;
        // a path rounded here ends in straight legs
        let ends = if ty == "IFCSWEPTDISKSOLIDPOLYGONAL" {
            [None; 2]
        } else if let Some((r, from, to)) = measured {
            [Some(r.at(from, true).x), Some(r.at(to, false).x)]
        } else {
            self.end_directions(a.reference(0)?, sweep_param(a, 3), sweep_param(a, 4), &path)
        };
        Ok((sweep_between(&profiles, &path, &|_| None, ends, self.eps), PostProcess::None))
    }

    /// Profiles swept along a directrix: IfcFixedReferenceSweptAreaSolid,
    /// IfcDirectrixDerivedReferenceSweptAreaSolid (the same, but for the cant
    /// of the directrix), IfcSurfaceCurveSweptAreaSolid, IfcDirectrixCurveSweptAreaSolid.
    fn swept_area(&self, ty: &str, a: &[Value], cx: &mut ItemContext) -> Result<(Mesh, PostProcess)> {
        let profiles = self.profile(a.reference(0)?, cx)?;
        let reference = match ty {
            "IFCFIXEDREFERENCESWEPTAREASOLID" | "IFCDIRECTRIXDERIVEDREFERENCESWEPTAREASOLID" => self.direction(a.at(5)),
            "IFCSURFACECURVESWEPTAREASOLID" => a.opt_reference(5).and_then(|s| {
                let (sty, sa) = self.type_and_args(self.basis_surface(s)).ok()?;
                (sty == "IFCPLANE").then(|| self.placement(sa.at(0)).ok().map(|t| t.z)).flatten()
            }),
            _ => None,
        };
        // the x axis of the profile is the normal of the surface, which turns with a curved one
        let curved = match a.opt_reference(5) {
            Some(s) if ty == "IFCSURFACECURVESWEPTAREASOLID" && reference.is_none() => {
                let surface = self.surface(self.basis_surface(s), false, cx);
                if !matches!(surface, Ok(Some(_))) {
                    cx.warnings.push(format!("#{s}: {} is not followed by the profile swept along it", self.model.type_of(s).unwrap_or("the reference surface")));
                }
                surface.ok().flatten()
            }
            _ => None,
        };
        let normal = |p: V3| reference.or_else(|| curved.as_ref()?.normal(p));
        let position = self.placement(a.at(1))?;
        if let Some((r, from, to)) = self.measured_directrix(a.reference(2)?, a.at(3), a.at(4))? {
            let canted = ty == "IFCDIRECTRIXDERIVEDREFERENCESWEPTAREASOLID";
            let m = match reference {
                Some(reference) => self.sweep_measured(&profiles, (&r, from, to), reference, canted, cx.sampling)?,
                None => {
                    let path = r.points(from, to, cx.sampling);
                    check_sweep_size(&profiles, path.len())?;
                    sweep_between(&profiles, &path, &normal, [Some(r.at(from, true).x), Some(r.at(to, false).x)], self.eps)
                }
            };
            return Ok((m.transformed(&position), PostProcess::None));
        }
        let path = self.directrix(a.reference(2)?, sweep_param(a, 3), sweep_param(a, 4), cx)?;
        check_sweep_size(&profiles, path.len())?;
        let ends = self.end_directions(a.reference(2)?, sweep_param(a, 3), sweep_param(a, 4), &path);
        Ok((sweep_between(&profiles, &path, &normal, ends, self.eps).transformed(&position), PostProcess::None))
    }

    /// The surface that `id` is a part of, when it is a bounded one.
    fn basis_surface(&self, id: u64) -> u64 {
        match self.type_and_args(id) {
            Ok(("IFCRECTANGULARTRIMMEDSURFACE" | "IFCCURVEBOUNDEDPLANE" | "IFCCURVEBOUNDEDSURFACE", a)) => a.opt_reference(0).unwrap_or(id),
            _ => id,
        }
    }

    /// CSG primitives: IfcBlock, IfcRectangularPyramid,
    /// IfcRightCircularCylinder, IfcRightCircularCone, IfcSphere.
    fn primitive(&self, ty: &str, a: &[Value]) -> Result<(Mesh, PostProcess)> {
        let segs = self.sampling();
        let round = |r: f64| circle(r, segs.at(r));
        let m = match ty {
            "IFCBLOCK" => Mesh::cuboid(V3::ZERO, v3(a.number(1)?, a.number(2)?, a.number(3)?)),
            "IFCRECTANGULARPYRAMID" => {
                let (x, y, h) = (a.number(1)?, a.number(2)?, a.number(3)?);
                let p = Profile::new(vec![[0., 0.], [x, 0.], [x, y], [0., y]]);
                let apex = v3(x / 2.0, y / 2.0, h);
                loft(&p, &[lift(&p, |q| v3(q[0], q[1], 0.0)), vec![apex; 4]], false)
            }
            "IFCRIGHTCIRCULARCYLINDER" => extrude(&[Profile::new(round(a.number(2)?))], v3(0., 0., a.number(1)?)),
            "IFCRIGHTCIRCULARCONE" => {
                let p = Profile::new(round(a.number(2)?));
                let n = p.outer.len();
                loft(&p, &[lift(&p, |q| v3(q[0], q[1], 0.0)), vec![v3(0., 0., a.number(1)?); n]], false)
            }
            // curved both ways: the triangles grow with the square of the segments
            "IFCSPHERE" => {
                let r = a.number(1)?;
                sphere(r, segs.at(r).min(segs.min.max(256)))
            }
            _ => bail!("{ty} is not a CSG primitive"),
        };
        Ok((m.transformed(&self.placement(a.at(0))?), PostProcess::None))
    }

    /// IfcBooleanResult / IfcBooleanClippingResult.
    fn boolean_result(&self, id: u64, a: &[Value], depth: usize, cx: &mut ItemContext) -> Result<(Mesh, PostProcess)> {
        let op = match a.at(0).as_enum() {
            Some("UNION") => BooleanOp::Union,
            Some("INTERSECTION") => BooleanOp::Intersection,
            _ => BooleanOp::Difference,
        };
        // the first operand may be a chain of earlier booleans: it is
        // used as-is (T-junctions do not disturb the BSP) and the whole
        // chain is repaired once in `solid`
        let (first, post) = self.solid_nested(a.reference(1)?, depth + 1, cx)?;
        // faces as an exporter wrote them: everything else is a solid by its type
        cx.open_operand |= post == PostProcess::Orient && !first.is_solid(tol::crack(tol::item_weld_eps(self.eps)));
        let second_id = a.reference(2)?;
        // what is taken away from a solid that is itself taken away is put back
        let outer = cx.subtracted;
        cx.subtracted ^= op == BooleanOp::Difference;
        // whether the second operand has faces that are open, on its own
        let open = std::mem::take(&mut cx.open_operand);
        let second = self.second_operand(second_id, &first, depth, cx);
        cx.open_operand |= open;
        cx.subtracted = outer;
        let problem = match second {
            // an open cutter cannot be classified
            Ok((_, false)) if op == BooleanOp::Difference => format!("#{id}: operand #{second_id} is not a closed solid; not subtracted"),
            Ok((m, _)) => return Ok((boolean(&first, &m, op), PostProcess::Repair)),
            // what both operands share is not known without one of them
            Err(e) if op == BooleanOp::Intersection => return Err(e),
            Err(e) => format!("#{id}: operand #{second_id} left out: {e}"),
        };
        // one bad operand does not lose the product: the first is kept without
        // it, unless that would make a solid to subtract larger than it is
        if op == BooleanOp::Difference && cx.subtracted {
            bail!("{problem}");
        }
        cx.warnings.push(problem);
        Ok((first, PostProcess::Repair))
    }

    /// Second operand `id` of a boolean, ready to be combined with `first`,
    /// and whether it is a solid.
    fn second_operand(&self, id: u64, first: &Mesh, depth: usize, cx: &mut ItemContext) -> Result<(Mesh, bool)> {
        let (mut m, post) = if self.model.type_of(id).is_some_and(|t| t.contains("HALFSPACE")) {
            match first.bbox() {
                Some(bb) => self.half_space(id, bb, cx)?,
                None => (Mesh::default(), PostProcess::None),
            }
        } else {
            self.solid_nested(id, depth + 1, cx)?
        };
        if post == PostProcess::Repair {
            repair(&mut m);
        } else {
            m.weld(tol::item_weld_eps(self.eps));
        }
        snap_to_faces(&mut m, first, tol::snap(tol::item_weld_eps(self.eps)));
        // a boolean of solids is one too, also where rounding left a hole in its skin
        let solid = (post == PostProcess::Repair && !cx.open_operand) || m.is_solid(tol::crack(tol::item_weld_eps(self.eps)));
        Ok((m, solid))
    }

    /// IfcFacetedBrep / IfcAdvancedBrep, with or without voids.
    fn brep(&self, ty: &str, a: &[Value], cx: &mut ItemContext) -> Result<(Mesh, PostProcess)> {
        let mut cache = FxMap::default();
        let mut m = self.shell(a.reference(0)?, &mut cache, cx)?;
        for v in a.at(1).as_refs() {
            let mut void = self.shell(v, &mut cache, cx)?;
            void.orient_outward();
            void.flip();
            append_limited(&mut m, &void)?;
        }
        if m.is_empty() {
            bail!("none of its faces could be built");
        }
        let post = if ty.ends_with("WITHVOIDS") { PostProcess::None } else { PostProcess::Orient };
        Ok((m, post))
    }

    /// A surface as an item of its own: all of it, or what its bounds leave.
    fn surface_item(&self, id: u64, ty: &str, a: &[Value], cx: &mut ItemContext) -> Result<Mesh> {
        let mut m = Mesh::default();
        let (basis, loops) = match ty {
            "IFCCURVEBOUNDEDPLANE" => {
                let (_, plane) = self.type_and_args(a.reference(0)?)?;
                let tf = self.placement(plane.at(0))?;
                let mut p = Profile::new(self.curve(a.reference(1)?, cx)?.into_iter().map(|p| [p.x, p.y]).collect());
                for h in a.at(2).as_refs() {
                    p.holes.push(self.curve(h, cx)?.into_iter().map(|p| [p.x, p.y]).collect());
                }
                if !p.normalize(self.eps) {
                    bail!("its boundary is empty or degenerate");
                }
                for p in super::region::resolve(p, self.eps) {
                    let tri = triangulate(&p.outer, &p.holes);
                    m.append(&Mesh { pos: lift(&p, |q| tf.point(v3(q[0], q[1], 0.0))), tri });
                }
                return Ok(m);
            }
            "IFCCURVEBOUNDEDSURFACE" => {
                let loops = a.at(1).as_refs().into_iter().map(|c| Ok(close_loop(self.curve(c, cx)?))).collect::<Result<Vec<_>>>()?;
                (a.reference(0)?, loops)
            }
            "IFCRECTANGULARTRIMMEDSURFACE" => (a.reference(0)?, vec![]),
            _ => (id, vec![]),
        };
        let Some(mut s) = self.surface(basis, true, cx)? else { bail!("unsupported surface {}", self.model.type_of(basis).unwrap_or("?")) };
        if ty == "IFCRECTANGULARTRIMMEDSURFACE" {
            self.trim_surface(basis, a, &mut s, cx)?;
        }
        match s.face(&loops, true, &mut m) {
            Ok(()) => Ok(m),
            Err(e) => bail!("its surface could not be built: {e}"),
        }
    }

    /// Cut `s`, the surface `basis`, to the parameters of the
    /// IfcRectangularTrimmedSurface with attributes `a`.
    fn trim_surface(&self, basis: u64, a: &[Value], s: &mut Surface, cx: &mut ItemContext) -> Result<()> {
        let map = self.surface_parameters(basis)?;
        let nothing = || crate::Error("nothing is left between its parameters".into());
        for (k, kind) in map.0.iter().enumerate() {
            let (from, to) = (a.number(1 + k)?, a.number(3 + k)?);
            if !(from.is_finite() && to.is_finite()) {
                bail!("non-finite trim parameter");
            }
            match *kind {
                SurfaceParameter::Plain => {
                    if from == to {
                        return Err(nothing());
                    }
                    s.clip(k, from, to);
                }
                SurfaceParameter::Net => {
                    if from >= to {
                        bail!("a trim that runs over the seam of a B-spline surface is not supported");
                    }
                    s.clip_lines(k, from, to);
                }
                SurfaceParameter::Angle { closed } => {
                    let f = self.angle_factor([from, to]);
                    let (from, mut to) = (from * f, to * f);
                    // a closed parameter runs on through the seam
                    if closed && to <= from {
                        to += TAU;
                    }
                    s.clip(k, from, to);
                }
                SurfaceParameter::Depth(d) => {
                    if from == to {
                        return Err(nothing());
                    }
                    s.set_heights(from * d, to * d);
                }
                SurfaceParameter::Curve(c) => {
                    let place = |t: f64, cx: &mut ItemContext| -> Result<f64> {
                        let p = map.1.point(self.curve_at(c, t, 0, cx)?);
                        s.along(p).filter(|x| x.is_finite()).ok_or_else(nothing)
                    };
                    let (x, mut y) = (place(from, cx)?, place(to, cx)?);
                    // the end of a closed curve is its start
                    if from < to && y <= x && y.abs() <= self.eps * 10.0 {
                        y = f64::MAX;
                    }
                    if (y - x) * (to - from) <= 0.0 {
                        return Err(nothing());
                    }
                    s.clip_lines(k, x, y);
                }
            }
        }
        Ok(())
    }

    /// What the parameters u and v of surface `id` mean, and the placement of
    /// the curve it is swept from.
    pub(super) fn surface_parameters(&self, id: u64) -> Result<([SurfaceParameter; 2], Transform)> {
        use SurfaceParameter::{Angle, Curve, Depth, Net, Plain};
        let (ty, a) = self.type_and_args(id)?;
        let swept = || -> Result<(u64, Transform)> {
            let (pty, p) = self.type_and_args(a.reference(0)?)?;
            if !matches!(pty, "IFCARBITRARYOPENPROFILEDEF" | "IFCARBITRARYCLOSEDPROFILEDEF") {
                bail!("the parameters of a surface swept from {pty} are not supported");
            }
            Ok((p.reference(2)?, self.placement(a.at(1))?))
        };
        Ok(match ty {
            "IFCPLANE" => ([Plain, Plain], Transform::IDENTITY),
            "IFCBSPLINESURFACEWITHKNOTS" | "IFCRATIONALBSPLINESURFACEWITHKNOTS" => ([Net, Net], Transform::IDENTITY),
            "IFCCYLINDRICALSURFACE" => ([Angle { closed: true }, Plain], Transform::IDENTITY),
            "IFCSPHERICALSURFACE" => ([Angle { closed: true }, Angle { closed: false }], Transform::IDENTITY),
            "IFCTOROIDALSURFACE" => ([Angle { closed: true }; 2], Transform::IDENTITY),
            "IFCSURFACEOFREVOLUTION" => {
                let (c, tf) = swept()?;
                ([Angle { closed: true }, Curve(c)], tf)
            }
            // the second parameter counts in depths of the extrusion
            "IFCSURFACEOFLINEAREXTRUSION" => {
                let (c, tf) = swept()?;
                ([Curve(c), Depth(a.number(3)?)], tf)
            }
            _ => bail!("the parameters of {ty} are not supported"),
        })
    }

    /// Surface `id` to build faces on; `None` for a type that is not
    /// supported. `alone`: an item of its own, as far as it says it goes.
    pub(super) fn surface(&self, id: u64, alone: bool, cx: &mut ItemContext) -> Result<Option<Surface>> {
        let (ty, a) = self.type_and_args(id)?;
        let (eps, s) = (self.eps * 10.0, cx.sampling);
        // the swept curve, in space
        let swept = |cx: &mut ItemContext| -> Result<(Vec<V3>, Transform)> {
            let tf = self.placement(a.at(1))?;
            let (pty, profile) = self.type_and_args(a.reference(0)?)?;
            // a line in space, which some programs (Revit) also write as a closed profile when it is not closed
            if matches!(pty, "IFCARBITRARYOPENPROFILEDEF" | "IFCARBITRARYCLOSEDPROFILEDEF") && profile.at(0).as_enum() == Some("CURVE") {
                let mut line: Vec<V3> = self.whole_curve(profile.reference(2)?, 0, cx)?.into_iter().map(|p| tf.point(p)).collect();
                line.dedup_by(|a, b| (*a - *b).len() <= self.eps);
                return Ok((line, tf));
            }
            let p = self.profile(a.reference(0)?, cx)?.swap_remove(0);
            let mut line: Vec<V3> = p.outer.iter().map(|q| tf.point(v3(q[0], q[1], 0.0))).collect();
            if !p.open {
                line.extend(line.first().copied());
            }
            Ok((line, tf))
        };
        Ok(match ty {
            "IFCPLANE" => Surface::plane(self.placement(a.at(0))?, eps, s),
            "IFCCYLINDRICALSURFACE" => Surface::cylinder(self.placement(a.at(0))?, a.number(1)?, eps, s),
            "IFCSPHERICALSURFACE" => Surface::sphere(self.placement(a.at(0))?, a.number(1)?, eps, s),
            "IFCTOROIDALSURFACE" => Surface::torus(self.placement(a.at(0))?, a.number(1)?, a.number(2)?, eps, s),
            "IFCSURFACEOFREVOLUTION" => {
                let (line, tf) = swept(cx)?;
                let (_, axis) = self.type_and_args(a.reference(2)?)?;
                let dir = self.direction(axis.at(1)).unwrap_or(V3::Z);
                Surface::revolution(&line, tf.point(self.point(axis.at(0))?), tf.direction(dir), eps, s)
            }
            "IFCSURFACEOFLINEAREXTRUSION" => {
                let (line, tf) = swept(cx)?;
                let dir = tf.direction(self.direction(a.at(2)).unwrap_or(V3::Z));
                Surface::extrusion(&line, if alone { dir * a.number(3)? } else { dir }, alone, eps, s)
            }
            "IFCBSPLINESURFACEWITHKNOTS" | "IFCRATIONALBSPLINESURFACEWITHKNOTS" => {
                let weights: Vec<Vec<f64>> = a.at(12).as_list().unwrap_or(&[]).iter().filter_map(|r| r.as_f64s()).collect();
                let mut ctrl = vec![];
                for (i, r) in a.at(2).as_list().unwrap_or(&[]).iter().enumerate() {
                    let weight = |j: usize| weights.get(i).and_then(|w| w.get(j)).copied().unwrap_or(1.0);
                    ctrl.push(r.as_refs().into_iter().enumerate().map(|(j, p)| Ok((self.point(&Value::Ref(p))?, weight(j)))).collect::<Result<Vec<_>>>()?);
                }
                let n = [ctrl.len(), ctrl.first().map_or(0, Vec::len)];
                let deg = [0, 1].map(|k| a.at(k).as_int().and_then(|d| usize::try_from(d).ok()).unwrap_or(0));
                let knots = [0, 1].map(|k| super::curve::knot_vector(a.at(7 + k), a.at(9 + k), n[k], deg[k]));
                Surface::net(Net { deg, ctrl, knots }, eps, s)
            }
            _ => None,
        })
    }

    /// Shells, surface models and single faces.
    fn face_model(&self, id: u64, ty: &str, a: &[Value], cx: &mut ItemContext) -> Result<(Mesh, PostProcess)> {
        Ok(match ty {
            "IFCCLOSEDSHELL" => (self.shell(id, &mut FxMap::default(), cx)?, PostProcess::Orient),
            "IFCOPENSHELL" | "IFCCONNECTEDFACESET" => (self.shell(id, &mut FxMap::default(), cx)?, PostProcess::None),
            "IFCSHELLBASEDSURFACEMODEL" | "IFCFACEBASEDSURFACEMODEL" => {
                let mut cache = FxMap::default();
                let mut m = Mesh::default();
                for s in a.at(0).as_refs() {
                    append_limited(&mut m, &self.shell(s, &mut cache, cx)?)?;
                }
                (m, PostProcess::None)
            }
            _ => {
                let mut m = Mesh::default();
                self.face(id, &mut m, &mut FxMap::default(), cx)?;
                (m, PostProcess::None)
            }
        })
    }

    /// IfcTriangulatedFaceSet / IfcTriangulatedIrregularNetwork.
    /// `face_of`: gets the face (0-based) each triangle comes from.
    pub(super) fn triangulated_face_set(&self, ty: &str, a: &[Value], mut face_of: Option<&mut Vec<usize>>) -> Result<(Mesh, PostProcess)> {
        let pos = self.coords(a.reference(0)?)?;
        let pn = ints(a.at(4));
        let map = |i: i64| -> Option<u32> {
            let i = if pn.is_empty() { i } else { *pn.get(zero_based(i)?)? };
            let k = zero_based(i)?;
            (k < pos.len()).then_some(k as u32)
        };
        let mut tri = Vec::new();
        for (f, t) in a.at(3).as_list().unwrap_or(&[]).iter().enumerate() {
            // malformed entries (empty, wrong arity, non-integers) are skipped
            if let [i, j, k] = ints(t)[..] {
                if let (Some(x), Some(y), Some(z)) = (map(i), map(j), map(k)) {
                    tri.push([x, y, z]);
                    if let Some(v) = face_of.as_mut() {
                        v.push(f);
                    }
                }
            }
        }
        // a TIN is an open terrain surface: it is not re-oriented
        let post = if ty == "IFCTRIANGULATEDFACESET" { PostProcess::Orient } else { PostProcess::None };
        Ok((Mesh { pos, tri }, post))
    }

    /// IfcPolygonalFaceSet. `face_of`: gets the face (0-based) each triangle comes from.
    pub(super) fn polygonal_face_set(&self, a: &[Value], mut face_of: Option<&mut Vec<usize>>) -> Result<(Mesh, PostProcess)> {
        let pts = self.coords(a.reference(0)?)?;
        let n = pts.len();
        let pn = ints(a.at(3));
        // index of a point of the list, from a 1-based index of the face set
        let at = |i: i64| -> Option<u32> {
            let i = if pn.is_empty() { i } else { *pn.get(zero_based(i)?)? };
            let k = zero_based(i)?;
            (k < n).then_some(k as u32)
        };
        // the faces index the list's points: these are the mesh's vertices as
        // they are (the unused ones go when the mesh is welded)
        let mut m = Mesh { pos: pts, tri: Vec::new() };
        let (mut idx, mut ring) = (Vec::new(), Vec::new());
        for (nth, f) in a.at(2).as_refs().into_iter().enumerate() {
            // the triangles of the faces before it are all there
            if let Some(v) = face_of.as_mut() {
                v.resize(m.tri.len(), nth.saturating_sub(1));
            }
            // a plain face: its ring, read straight from its text
            if self.face_ring(f, &mut idx).is_some() {
                ring.clear();
                ring.extend(idx.iter().filter_map(|&i| at(i)));
                if !super::region::indexed_face(&ring, self.eps, &mut m) {
                    tess::triangulate_indexed_face(&m.pos, &ring, &mut m.tri);
                }
                continue;
            }
            let (_, fa) = self.type_and_args(f)?;
            let points = |v: &Value| -> Vec<V3> { ints(v).into_iter().filter_map(|i| at(i).map(|k| m.pos[k as usize])).collect() };
            let holes: Vec<Vec<V3>> = fa.at(1).as_list().unwrap_or(&[]).iter().map(points).collect();
            let outer = points(fa.at(0));
            super::region::face(&outer, &holes, self.eps, &mut m);
        }
        if let Some(v) = face_of {
            let last = a.at(2).as_refs().len().saturating_sub(1);
            v.resize(m.tri.len(), last);
        }
        Ok((m, PostProcess::Orient))
    }

    /// The points of an IfcCartesianPointList (attribute 0).
    fn coords(&self, id: u64) -> Result<Vec<V3>> {
        if let Some(pts) = self.model.get(id).and_then(|e| coords_scan(e.raw_args())) {
            return Ok(pts);
        }
        let (_, c) = self.type_and_args(id)?;
        Ok(coord_list(c.at(0).as_list().unwrap_or(&[])))
    }

    /// The indices of a face `((i, j, k, ..))` (an IfcIndexedPolygonalFace
    /// without voids) into `out`, read from its text; `None` when the face
    /// is written any other way.
    fn face_ring(&self, id: u64, out: &mut Vec<i64>) -> Option<()> {
        let text = self.model.get(id)?.args_text();
        out.clear();
        // as exporters write it: digits and commas only
        if let Some(t) = text.strip_prefix(b"((") {
            let mut i = 0u64;
            for (k, &c) in t.iter().enumerate() {
                match c {
                    // a longer number than any index: left to the scan below
                    b'0'..=b'9' if i < 1 << 32 => i = i * 10 + (c - b'0') as u64,
                    // (an index is at least 1: 0 is an empty place, or an error)
                    b',' | b')' if i > 0 => {
                        out.push(i as i64);
                        if c == b')' {
                            if t[k + 1..].starts_with(b");") {
                                return Some(());
                            }
                            break;
                        }
                        i = 0;
                    }
                    _ => break,
                }
            }
            out.clear();
        }
        let mut s = Scan::new(text);
        if s.next()? != Tok::Open || s.next()? != Tok::Open {
            return None;
        }
        loop {
            match s.next()? {
                Tok::Int(i) => out.push(i),
                Tok::Close => break,
                _ => return None,
            }
        }
        (s.next()? == Tok::Close && s.at_end()).then_some(())
    }

    /// The references of an entity written `((#a, #b, ..))` (an IfcFace's
    /// bounds, an IfcPolyLoop's points) into `out`; `None` when it is
    /// written any other way.
    fn ref_list(&self, id: u64, out: &mut Vec<u64>) -> Option<()> {
        let mut s = Scan::new(self.model.get(id)?.args_text());
        out.clear();
        if s.next()? != Tok::Open || s.next()? != Tok::Open {
            return None;
        }
        loop {
            match s.next()? {
                Tok::Ref(r) => out.push(r),
                Tok::Close => break,
                _ => return None,
            }
        }
        (s.next()? == Tok::Close && s.at_end()).then_some(())
    }

    /// An IfcFaceBound written `(#loop, .T.)`: its loop and orientation.
    fn bound(&self, id: u64) -> Option<(u64, bool)> {
        let mut s = Scan::new(self.model.get(id)?.args_text());
        let (Tok::Open, Tok::Ref(l), Tok::Enum(o), Tok::Close, true) = (s.next()?, s.next()?, s.next()?, s.next()?, s.at_end()) else { return None };
        match o {
            b"T" | b"TRUE" => Some((l, true)),
            b"F" | b"FALSE" => Some((l, false)),
            _ => None,
        }
    }

    /// Half space as a solid that covers its part of `bb` (in the operand's
    /// coordinates), and little more: the origin of its plane may be far away,
    /// and a solid that reaches there leaves few digits for the cut.
    /// A polygonal bounded one is a boolean result itself.
    fn half_space(&self, id: u64, bb: (V3, V3), cx: &mut ItemContext) -> Result<(Mesh, PostProcess)> {
        let (ty, a) = self.type_and_args(id)?;
        let (pty, pa) = self.type_and_args(a.reference(0)?)?;
        if pty != "IFCPLANE" {
            bail!("half space base surface {pty} is not supported");
        }
        let plane = self.placement(pa.at(0))?;
        let agreement = a.at(1).as_bool().unwrap_or(true);
        let centre = (bb.0 + bb.1) * 0.5;
        let size = (bb.1 - bb.0).len() + 1.0;
        let inv = plane.inverse().unwrap_or(Transform::IDENTITY);
        let c = inv.point(centre);
        // AgreementFlag TRUE: material is on the side opposite the plane normal
        let (z0, z1) = if agreement { (c.z.min(0.0) - size, (c.z + size).min(0.0)) } else { ((c.z - size).max(0.0), c.z.max(0.0) + size) };
        let hs = Mesh::cuboid(v3(c.x - size, c.y - size, z0), v3(c.x + size, c.y + size, z1)).transformed(&plane);
        if ty != "IFCPOLYGONALBOUNDEDHALFSPACE" {
            return Ok((hs, PostProcess::None));
        }
        let pos = self.placement(a.at(2))?;
        let pinv = pos.inverse().unwrap_or(Transform::IDENTITY);
        let pc = pinv.point(centre);
        let mut prof = Profile::new(self.curve(a.reference(3)?, cx)?.into_iter().map(|p| [p.x, p.y]).collect());
        if !prof.normalize(self.eps) {
            bail!("degenerate polygonal boundary");
        }
        let prism = extrude(&[prof], v3(0., 0., 2.0 * size)).transformed(&pos.mul(&Transform::translate(v3(0., 0., pc.z - size))));
        Ok((boolean(&hs, &prism, BooleanOp::Intersection), PostProcess::Repair))
    }

    fn shell(&self, id: u64, cache: &mut FxMap<u64, V3>, cx: &mut ItemContext) -> Result<Mesh> {
        let (_, a) = self.type_and_args(id)?;
        let mut m = Mesh::default();
        for f in a.at(0).as_refs() {
            self.face(f, &mut m, cache, cx)?;
        }
        Ok(m)
    }

    fn cached_point(&self, id: u64, cache: &mut FxMap<u64, V3>) -> Result<V3> {
        if let Some(p) = cache.get(&id) {
            return Ok(*p);
        }
        // `((x, y, z))`, read straight from the point's text when it is written so
        let p = match self.model.get(id).and_then(|e| point_coords_scan(e.args_text())) {
            Some(p) => p,
            None => self.point(&Value::Ref(id))?,
        };
        cache.insert(id, p);
        Ok(p)
    }

    fn vertex(&self, id: u64, cache: &mut FxMap<u64, V3>) -> Result<V3> {
        let (_, a) = self.type_and_args(id)?;
        self.cached_point(a.reference(0)?, cache)
    }

    /// The curve of the edge with attributes `a` and whether it runs the way of
    /// the edge. An IfcSubedge is on the curve of the edge it is a part of.
    fn edge_curve(&self, a: &[Value]) -> Result<(Option<u64>, bool)> {
        let (mut geometry, mut same) = (a.opt_reference(2), a.at(3).as_bool().unwrap_or(true));
        for _ in 0..16 {
            let Some(g) = geometry else { return Ok((None, same)) };
            let (parent, forward) = match self.model.type_of(g) {
                Some("IFCORIENTEDEDGE") => {
                    let (_, o) = self.type_and_args(g)?;
                    (o.reference(2)?, o.at(3).as_bool().unwrap_or(true))
                }
                Some("IFCEDGE" | "IFCEDGECURVE" | "IFCSUBEDGE") => (g, true),
                _ => return Ok((geometry, same)),
            };
            let (_, e) = self.type_and_args(parent)?;
            geometry = e.opt_reference(2);
            same = e.at(3).as_bool().unwrap_or(true) == forward;
        }
        bail!("edge nesting too deep")
    }

    fn loop_points(&self, id: u64, cache: &mut FxMap<u64, V3>, cx: &mut ItemContext) -> Result<Vec<V3>> {
        let mut out: Vec<V3> = Vec::new();
        let mut refs = Vec::new();
        if self.model.type_of(id) == Some("IFCPOLYLOOP") && self.ref_list(id, &mut refs).is_some() {
            for &p in &refs {
                out.push(self.cached_point(p, cache)?);
            }
            return Ok(close_loop(out));
        }
        let (ty, a) = self.type_and_args(id)?;
        match ty {
            "IFCPOLYLOOP" => {
                for p in a.at(0).as_refs() {
                    out.push(self.cached_point(p, cache)?);
                }
            }
            "IFCEDGELOOP" => {
                for e in a.at(0).as_refs() {
                    let (ety, ea) = self.type_and_args(e)?;
                    let (edge, orient) = if ety == "IFCORIENTEDEDGE" { (ea.reference(2)?, ea.at(3).as_bool().unwrap_or(true)) } else { (e, true) };
                    let (_, ca) = self.type_and_args(edge)?;
                    let (p0, p1) = (self.vertex(ca.reference(0)?, cache)?, self.vertex(ca.reference(1)?, cache)?);
                    let (curve, same) = self.edge_curve(&ca)?;
                    let mut pts = self.edge_points(curve, p0, p1, same, cx)?;
                    if !orient {
                        pts.reverse();
                    }
                    pts.pop();
                    out.extend(pts);
                }
            }
            // the one point of a whole sphere or the tip of a cone
            "IFCVERTEXLOOP" => out.push(self.vertex(a.reference(0)?, cache)?),
            _ => bail!("unsupported loop {ty}"),
        }
        Ok(close_loop(out))
    }

    /// The loops of a face's bounds `bounds` as `(points, is the outer bound)`.
    /// Those of fewer than three points are left out when only `polygons` count
    /// (on a curved surface an edge or a point may bound a face).
    fn bound_loops(&self, bounds: &[u64], polygons: bool, cache: &mut FxMap<u64, V3>, cx: &mut ItemContext) -> Result<Vec<(Vec<V3>, bool)>> {
        let mut loops: Vec<(Vec<V3>, bool)> = Vec::new();
        for &b in bounds {
            let (bty, lp, same) = match self.bound(b) {
                Some((lp, same)) => (self.model.type_of(b).unwrap_or(""), lp, same),
                None => {
                    let (bty, ba) = self.type_and_args(b)?;
                    (bty, ba.reference(0)?, ba.at(1).as_bool() != Some(false))
                }
            };
            let mut pts = self.loop_points(lp, cache, cx)?;
            if !same {
                pts.reverse();
            }
            if pts.len() >= 3 || !polygons {
                loops.push((pts, bty == "IFCFACEOUTERBOUND"));
            }
        }
        Ok(loops)
    }

    fn face(&self, id: u64, out: &mut Mesh, cache: &mut FxMap<u64, V3>, cx: &mut ItemContext) -> Result<()> {
        // a plain IfcFace `((#bound, ..))` is read straight from its text
        let mut bounds = Vec::new();
        let (ty, a) = match self.model.type_of(id) {
            Some("IFCFACE") if self.ref_list(id, &mut bounds).is_some() => ("IFCFACE", Vec::new()),
            _ => {
                let (ty, a) = self.type_and_args(id)?;
                bounds = a.at(0).as_refs();
                (ty, a)
            }
        };
        let surface = if ty == "IFCFACESURFACE" || ty == "IFCADVANCEDFACE" { a.opt_reference(1) } else { None };
        let surface = surface.and_then(|s| Some((s, self.model.type_of(s)?))).filter(|s| s.1 != "IFCPLANE");
        let mut loops = self.bound_loops(&bounds, surface.is_none(), cache, cx)?;
        if let Some((s, sty)) = surface {
            let all: Vec<Vec<V3>> = loops.iter().map(|l| l.0.clone()).collect();
            loops.retain(|l| l.0.len() >= 3);
            match self.curved_face(s, sty, &all, &loops, a.at(2).as_bool().unwrap_or(true), out, cx) {
                Ok(()) => return Ok(()),
                // one warning per item and type: a shell may have thousands of them
                Err(e) => {
                    let kind = format!("face on {sty} drawn flat between its edges");
                    if !cx.warnings.iter().any(|w| w.contains(&kind)) {
                        cx.warnings.push(format!("#{id}: {kind}: {e}"));
                    }
                }
            }
        }
        if loops.is_empty() {
            return Ok(());
        }
        if loops.iter().filter(|l| l.1).count() > 1 {
            face_parts(loops).iter().for_each(|(outer, holes)| super::region::face(outer, holes, self.eps, out));
            return Ok(());
        }
        let outer = loops.swap_remove(outer_loop(&loops)).0;
        let holes: Vec<Vec<V3>> = loops.into_iter().map(|l| l.0).collect();
        super::region::face(&outer, &holes, self.eps, out);
        Ok(())
    }

    /// Triangulate a face on the curved surface `s` of type `ty`, bounded by
    /// `all` its loops; `loops` are those of at least three points.
    #[allow(clippy::too_many_arguments)]
    fn curved_face(&self, s: u64, ty: &str, all: &[Vec<V3>], loops: &[(Vec<V3>, bool)], same_sense: bool, out: &mut Mesh, cx: &mut ItemContext) -> Result<()> {
        if ty == "IFCCYLINDRICALSURFACE" && !loops.is_empty() {
            let o = outer_loop(loops);
            let outer = &loops[o].0;
            let holes: Vec<Vec<V3>> = loops.iter().enumerate().filter(|(i, _)| *i != o).map(|(_, l)| l.0.clone()).collect();
            if self.cylinder_face(s, outer, &holes, out).is_ok() {
                return Ok(());
            }
            // a band between two full circles has no seam to unroll at
            if holes.len() == 1 && self.cylinder_band(s, outer, &holes[0], same_sense, out).is_ok() {
                return Ok(());
            }
        }
        let surface = self.surface(s, false, cx)?;
        cx.divided |= surface.as_ref().is_some_and(|f| f.is_net());
        match surface.map(|mut f| f.face(all, same_sense, out)) {
            Some(Ok(())) => Ok(()),
            Some(Err(e)) => bail!("{e}"),
            None => bail!("the surface is not supported or degenerate"),
        }
    }

    /// Triangulate a cylindrical face bounded by two loops that each go once
    /// round the axis (a hole or a shaft without a seam edge). The face
    /// normal points away from the axis when `same_sense`, towards it if not.
    fn cylinder_band(&self, surf: u64, r1: &[V3], r2: &[V3], same_sense: bool, out: &mut Mesh) -> Result<()> {
        let (_, sa) = self.type_and_args(surf)?;
        let pos = self.placement(sa.at(0))?;
        let inv = pos.inverse().unwrap_or(Transform::IDENTITY);
        let (Some(a), Some(b)) = (BandRing::new(&inv, r1), BandRing::new(&inv, r2)) else { bail!("cylinder band loops do not go round the axis") };
        // lower ring first: then (a_i, a_i+1, b_j) faces away from the axis
        let (lo, mut hi) = if a.z <= b.z { (a, b) } else { (b, a) };
        // start the upper ring at the vertex nearest in angle to the lower start
        let a0 = lo.ang[0];
        let wrap = |t: f64| unwrap_angle(t - a0, 0.0);
        let s = (0..hi.pts.len()).min_by(|&i, &j| wrap(hi.ang[i]).abs().total_cmp(&wrap(hi.ang[j]).abs())).unwrap_or(0);
        hi.pts.rotate_left(s);
        hi.ang.rotate_left(s);
        // rotating moves the -2π jump of the old start into the sequence:
        // unwrap again so the angles keep increasing
        for k in 1..hi.ang.len() {
            let pv = hi.ang[k - 1];
            hi.ang[k] = pv + wrap_pi(hi.ang[k] - pv);
        }
        let base_hi = a0 + wrap(hi.ang[0]);
        let shift = base_hi - hi.ang[0];
        hi.ang.iter_mut().for_each(|t| *t += shift);
        let (nl, nh) = (lo.pts.len(), hi.pts.len());
        let b0 = out.pos.len() as u32;
        out.pos.extend_from_slice(&lo.pts);
        out.pos.extend_from_slice(&hi.pts);
        let la = |i: usize| if i < nl { lo.ang[i] } else { lo.ang[0] + TAU };
        let ha = |j: usize| if j < nh { hi.ang[j] } else { hi.ang[0] + TAU };
        let li = |i: usize| b0 + (i % nl) as u32;
        let hj = |j: usize| b0 + nl as u32 + (j % nh) as u32;
        let (mut i, mut j) = (0, 0);
        while i < nl || j < nh {
            let t = if j >= nh || (i < nl && la(i + 1) <= ha(j + 1)) {
                i += 1;
                [li(i - 1), li(i), hj(j)]
            } else {
                j += 1;
                [li(i), hj(j), hj(j - 1)]
            };
            out.tri.push(if same_sense { t } else { [t[0], t[2], t[1]] });
        }
        Ok(())
    }

    /// Triangulate a cylindrical face in (angle·r, z) parameter space.
    fn cylinder_face(&self, surf: u64, outer: &[V3], holes: &[Vec<V3>], out: &mut Mesh) -> Result<()> {
        let (_, sa) = self.type_and_args(surf)?;
        let pos = self.placement(sa.at(0))?;
        let r = sa.number(1)?;
        let inv = pos.inverse().unwrap_or(Transform::IDENTITY);
        let uv = |ring: &[V3]| -> Option<Vec<P2>> {
            let mut prev: Option<f64> = None;
            let mut res = Vec::with_capacity(ring.len());
            for p in ring {
                let l = inv.point(*p);
                let th = l.y.atan2(l.x);
                let th = prev.map_or(th, |pv| unwrap_angle(th, pv));
                prev = Some(th);
                res.push([th * r, l.z]);
            }
            // a ring that winds around the axis cannot be unrolled
            let (f, e) = (res.first()?[0], res.last()?[0]);
            ((f - e).abs() < PI * r).then_some(res)
        };
        let o2 = uv(outer).ok_or_else(|| crate::Error("cylinder seam".into()))?;
        let h2: Vec<Vec<P2>> = holes.iter().map(|h| uv(h)).collect::<Option<_>>().ok_or_else(|| crate::Error("cylinder seam".into()))?;
        let flip = twice_signed_area(&o2) < 0.0;
        let mut tris = triangulate(&o2, &h2);
        // ear clipping makes long fans; Delaunay keeps triangles local so
        // that they follow the curved surface
        let mut all = o2.clone();
        h2.iter().filter(|h| h.len() >= 3).for_each(|h| all.extend_from_slice(h));
        tess::delaunay_flip(&all, &mut tris);
        let b = out.pos.len() as u32;
        out.pos.extend_from_slice(outer);
        holes.iter().filter(|h| h.len() >= 3).for_each(|h| out.pos.extend_from_slice(h));
        out.tri.extend(tris.into_iter().map(|t| if flip { [t[0] + b, t[2] + b, t[1] + b] } else { [t[0] + b, t[1] + b, t[2] + b] }));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(s: f64) -> Profile {
        let h = s / 2.0;
        Profile::new(vec![[-h, -h], [h, -h], [h, h], [-h, h]])
    }

    #[test]
    fn extrusion_volume_and_orientation() {
        let m = extrude(&[square(2.0)], v3(0., 0., 3.));
        assert!((m.volume() - 12.0).abs() < 1e-12);
        assert!(m.is_closed());
        // downward / oblique extrusion keeps a positive volume
        let d = extrude(&[square(2.0)], v3(1., 0., -3.));
        assert!((d.volume() - 12.0).abs() < 1e-12);
    }

    #[test]
    fn extrusion_with_hole() {
        let mut p = square(4.0);
        p.holes.push(vec![[-1., -1.], [-1., 1.], [1., 1.], [1., -1.]]);
        let m = extrude(&[p], v3(0., 0., 1.));
        assert!((m.volume() - 12.0).abs() < 1e-12);
        assert!(m.is_closed());
    }

    #[test]
    fn revolution() {
        // rectangle x∈[1,2], y∈[0,1] around the y axis: hollow cylinder
        let p = Profile::new(vec![[1., 0.], [2., 0.], [2., 1.], [1., 1.]]);
        let m = revolve(std::slice::from_ref(&p), None, V3::ZERO, V3::Y, TAU, 512);
        let exact = PI * (4.0 - 1.0);
        assert!((m.volume() - exact).abs() / exact < 1e-3, "{}", m.volume());
        let half = revolve(&[p], None, V3::ZERO, V3::Y, PI, 512);
        assert!((half.volume() - exact / 2.0).abs() / exact < 1e-3);
    }

    #[test]
    fn sweep_bends() {
        let p = Profile::new(circle(0.1, 64));
        let path = [V3::ZERO, v3(0., 0., 1.), v3(1., 0., 1.)];
        let m = sweep(std::slice::from_ref(&p), &path, None);
        let area = p.area();
        // mitred joint: volume equals area * centre-line length
        assert!((m.volume() - area * 2.0).abs() / (area * 2.0) < 1e-9, "{}", m.volume());
        let mut w = m.clone();
        w.weld(1e-9);
        assert!(w.is_closed());
    }

    /// Which item types get which clean-up: this list must not change by accident.
    #[test]
    #[expect(clippy::too_many_lines, reason = "mostly the model as text")]
    fn post_processing_by_type() {
        let data = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#23=IFCAXIS2PLACEMENT3D(#24,$,$);
#24=IFCCARTESIANPOINT((0.5,0.5,0.5));
#25=IFCDIRECTION((0.,0.,1.));
#40=IFCBLOCK(#21,1.,1.,1.);
#41=IFCBOOLEANRESULT(.DIFFERENCE.,#40,#42);
#42=IFCBLOCK(#23,1.,1.,1.);
#43=IFCCSGSOLID(#41);
#44=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#40,#45);
#45=IFCHALFSPACESOLID(#46,.F.);
#46=IFCPLANE(#23);
#47=IFCPOLYGONALBOUNDEDHALFSPACE(#46,.F.,#21,#48);
#48=IFCPOLYLINE((#22,#49,#50,#22));
#49=IFCCARTESIANPOINT((1.,0.));
#50=IFCCARTESIANPOINT((0.,1.));
#51=IFCEXTRUDEDAREASOLID(#52,$,#25,1.);
#52=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,1.,1.);
#80=IFCCARTESIANPOINT((0.,0.,0.));
#81=IFCCARTESIANPOINT((1.,0.,0.));
#82=IFCCARTESIANPOINT((0.,1.,0.));
#83=IFCCARTESIANPOINT((0.,0.,1.));
#84=IFCFACE((#88));
#85=IFCFACE((#89));
#86=IFCFACE((#90));
#87=IFCFACE((#91));
#88=IFCFACEOUTERBOUND(#92,.T.);
#89=IFCFACEOUTERBOUND(#93,.T.);
#90=IFCFACEOUTERBOUND(#94,.T.);
#91=IFCFACEOUTERBOUND(#95,.T.);
#92=IFCPOLYLOOP((#80,#82,#81));
#93=IFCPOLYLOOP((#80,#81,#83));
#94=IFCPOLYLOOP((#80,#83,#82));
#95=IFCPOLYLOOP((#81,#82,#83));
#60=IFCCLOSEDSHELL((#84,#85,#86,#87));
#61=IFCOPENSHELL((#84,#85,#86,#87));
#62=IFCCONNECTEDFACESET((#84,#85,#86,#87));
#63=IFCFACETEDBREP(#60);
#64=IFCFACETEDBREPWITHVOIDS(#60,());
#65=IFCSHELLBASEDSURFACEMODEL((#61));
#66=IFCFACEBASEDSURFACEMODEL((#62));
#67=IFCADVANCEDBREP(#60);
#68=IFCADVANCEDBREPWITHVOIDS(#60,());
#70=IFCTRIANGULATEDFACESET(#71,$,$,((1,3,2),(1,2,4),(1,4,3),(2,3,4)),$);
#71=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(0.,0.,1.)),$);
#72=IFCTRIANGULATEDIRREGULARNETWORK(#71,$,$,((1,2,3)),$,(1));
#73=IFCPOLYGONALFACESET(#71,$,(#74),$);
#74=IFCINDEXEDPOLYGONALFACE((1,2,3));
ENDSEC;
END-ISO-10303-21;
";
        let m = crate::Model::from_bytes(data.as_bytes().to_vec()).unwrap();
        let k = Kernel::new(&m, super::super::Settings::default());
        use PostProcess::*;
        let expect = [
            (40, None),
            (41, Repair),
            (43, Repair),
            (44, Repair),
            (51, None),
            (60, Orient),
            (61, None),
            (62, None),
            (63, Orient),
            (64, None),
            (65, None),
            (66, None),
            (67, Orient),
            (68, None),
            (84, None),
            (70, Orient),
            (72, None),
            (73, Orient),
        ];
        for (id, post) in expect {
            let (mesh, got) = k.solid_nested(id, 0, &mut ItemContext::new(k.sampling())).unwrap_or_else(|e| panic!("#{id}: {e}"));
            assert!(!mesh.is_empty(), "#{id}");
            assert_eq!(got, post, "#{id} {:?}", m.type_of(id));
        }
        let bb = (v3(-1., -1., -1.), v3(2., 2., 2.));
        assert_eq!(k.half_space(45, bb, &mut ItemContext::new(k.sampling())).unwrap().1, None);
        assert_eq!(k.half_space(47, bb, &mut ItemContext::new(k.sampling())).unwrap().1, Repair);
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "mostly the model as text")]
    fn faces_read_from_text_match_decoded_faces() {
        // a unit tetrahedron four times: a brep and a face set written plainly (read
        // straight from the text), and both written so that the entities are decoded
        // (a `$` in a loop, a bound without `.T.`, real indices, a point with a comment)
        let data = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#80=IFCCARTESIANPOINT((0.,0.,0.));
#81=IFCCARTESIANPOINT((1.,0.,0.));
#82=IFCCARTESIANPOINT((0.,1.,0.));
#83=IFCCARTESIANPOINT( ( 0 , 0. , 1. ) );
#84=IFCFACE((#88));
#85=IFCFACE((#89));
#86=IFCFACE((#90));
#87=IFCFACE((#91));
#88=IFCFACEOUTERBOUND(#92,.F.);
#89=IFCFACEOUTERBOUND(#93,.T.);
#90=IFCFACEOUTERBOUND(#94,.T.);
#91=IFCFACEBOUND(#95,.T.);
#92=IFCPOLYLOOP((#80,#81,#82));
#93=IFCPOLYLOOP((#80,#81,#83));
#94=IFCPOLYLOOP((#80,#83,#82));
#95=IFCPOLYLOOP((#81,#82,#83,#81));
#60=IFCCLOSEDSHELL((#84,#85,#86,#87));
#63=IFCFACETEDBREP(#60);
#184=IFCFACE((#188),$);
#185=IFCFACE((#189));
#186=IFCFACE((#190));
#187=IFCFACE((#191));
#188=IFCFACEOUTERBOUND(#192,.FALSE.);
#189=IFCFACEOUTERBOUND(#193,$);
#190=IFCFACEOUTERBOUND(#194,.T.);
#191=IFCFACEBOUND(#195,.T.);
#192=IFCPOLYLOOP((#80,#81,$,#82));
#193=IFCPOLYLOOP((#80,#81,#183));
#194=IFCPOLYLOOP((#80,#183,#82));
#195=IFCPOLYLOOP((#81,#82,#183,#81));
#183=IFCCARTESIANPOINT((0.,0.,IFCLENGTHMEASURE(1.)));
#160=IFCCLOSEDSHELL((#184,#185,#186,#187));
#163=IFCFACETEDBREP(#160);
#71=IFCCARTESIANPOINTLIST3D(((9.,9.,9.),(0.,0.,0.),(1.,0.,0.),(1.,1.,0.),(0.,1.,0.),(0.,0.,1.)),$);
#73=IFCPOLYGONALFACESET(#71,.T.,(#74,#75,#76,#77,#78),$);
#74=IFCINDEXEDPOLYGONALFACE((2,5,4,3));
#75=IFCINDEXEDPOLYGONALFACE((2,3,6));
#76=IFCINDEXEDPOLYGONALFACE((3,4,6));
#77=IFCINDEXEDPOLYGONALFACE((4,5,6));
#78=IFCINDEXEDPOLYGONALFACE( ( 5 , 2 , /* back to the start */ 6 ) );
#171=IFCCARTESIANPOINTLIST3D(((9.,9.,9.),(0.,0.,0.),(1.,0.,0.),(1.,1.,0.),(0.,1.,0.),(0.,0.,1.)),('a','b','c','d','e','f'));
#173=IFCPOLYGONALFACESET(#171,.T.,(#174,#175,#176,#177,#178),$);
#174=IFCINDEXEDPOLYGONALFACEWITHVOIDS((2,5,4,3),());
#175=IFCINDEXEDPOLYGONALFACE((2.,3.,6.));
#176=IFCINDEXEDPOLYGONALFACE((3,4,6));
#177=IFCINDEXEDPOLYGONALFACE((4,5,6));
#178=IFCINDEXEDPOLYGONALFACE((5,2,6));
#271=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(0.,0.,IFCLENGTHMEASURE(1.))));
#273=IFCPOLYGONALFACESET(#271,$,(#274,#275,#276,#277),(4,3,2,1));
#274=IFCINDEXEDPOLYGONALFACE((4,2,3));
#275=IFCINDEXEDPOLYGONALFACE((4,3,1));
#276=IFCINDEXEDPOLYGONALFACE((4,1,2));
#277=IFCINDEXEDPOLYGONALFACE((3,2,1,7));
ENDSEC;
END-ISO-10303-21;
";
        let m = crate::Model::from_bytes(data.as_bytes().to_vec()).unwrap();
        let k = Kernel::new(&m, super::super::Settings::default());
        let solid = |id: u64| k.solid_nested(id, 0, &mut ItemContext::new(k.sampling())).unwrap_or_else(|e| panic!("#{id}: {e}")).0;
        // the tetrahedron, as a brep: faces wound outward whatever the bounds say
        let (plain, decoded) = (solid(63), solid(163));
        for t in [&plain, &decoded] {
            assert!(t.is_closed());
            assert!((t.volume() - 1.0 / 6.0).abs() < 1e-12, "{}", t.volume());
        }
        assert_eq!((plain.pos.len(), plain.tri.len()), (4, 4));
        assert_eq!((&plain.pos, &plain.tri), (&decoded.pos, &decoded.tri));
        // a pyramid on the unit square, as a face set: the unused first point is dropped
        let (plain, decoded) = (solid(73), solid(173));
        for p in [&plain, &decoded] {
            assert!(p.is_closed());
            assert!((p.volume() - 1.0 / 3.0).abs() < 1e-12, "{}", p.volume());
            assert_eq!((p.pos.len(), p.tri.len()), (5, 6));
        }
        assert_eq!(plain.tri, decoded.tri);
        assert_eq!(plain.pos, decoded.pos);
        // a list that is decoded, a PnIndex, an index outside the list (dropped from its face)
        let t = solid(273);
        assert!(t.is_closed());
        assert!((t.volume() - 1.0 / 6.0).abs() < 1e-12, "{}", t.volume());
    }

    #[test]
    fn primitives() {
        let s = sphere(1.0, 128);
        assert!((s.volume() - 4.0 / 3.0 * PI).abs() < 0.01);
        let p = Profile::new(vec![[0., 0.], [2., 0.], [2., 2.], [0., 2.]]);
        let pyr = loft(&p, &[lift(&p, |q| v3(q[0], q[1], 0.0)), vec![v3(1., 1., 3.); 4]], false);
        assert!((pyr.volume() - 4.0).abs() < 1e-12);
    }

    #[test]
    fn repeated_parts_stop_at_the_triangle_limit() {
        // untouched zeroed memory: the triangles are never read
        let mut m = Mesh { pos: vec![V3::ZERO], tri: vec![[0; 3]; TRIANGLES_MAX - 1] };
        let one = Mesh { pos: vec![], tri: vec![[0; 3]] };
        let two = Mesh { pos: vec![], tri: vec![[0; 3]; 2] };
        assert!(append_limited(&mut m, &two).is_err());
        assert_eq!(m.tri.len(), TRIANGLES_MAX - 1, "checked before copying");
        assert!(append_limited(&mut Mesh::default(), &one).is_ok());
    }
}
