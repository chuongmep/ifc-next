//! Solid construction: extrusions, revolutions, sweeps, CSG primitives,
//! boundary representations, tessellated face sets and booleans.

use super::{boolean, repair, ArgsExt, Kernel, Op, Profile};
use crate::math::{frame, v3, Tf, V3};
use crate::mesh::Mesh;
use crate::tess::{self, area2, triangulate, P2};
use crate::{bail, FxMap, Result, Value};
use std::f64::consts::{PI, TAU};

/// Connect corresponding rings of successive sections of one profile.
/// `sections[k]` holds the 3D points of all rings (outer first, then holes).
pub fn loft(profile: &Profile, sections: &[Vec<V3>], closed_path: bool) -> Mesh {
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
            let edges = if profile.open { l - 1 } else { l };
            for i in 0..edges as u32 {
                let j = (i + 1) % l as u32;
                let (a0, b0, a1, b1) = (o1 + off + i, o1 + off + j, o2 + off + i, o2 + off + j);
                m.tri.push([a0, b0, b1]);
                m.tri.push([a0, b1, a1]);
            }
            off += l as u32;
        }
    }
    if !closed_path && !profile.open {
        let caps = triangulate(&profile.outer, &profile.holes);
        let last = ((ns - 1) * total) as u32;
        for t in &caps {
            m.tri.push([t[0], t[2], t[1]]);
            m.tri.push([t[0] + last, t[1] + last, t[2] + last]);
        }
        m.orient_outward();
    }
    m
}

fn lift(p: &Profile, f: impl Fn(P2) -> V3) -> Vec<V3> {
    p.rings().flatten().map(|q| f(*q)).collect()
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

/// Per-segment frames (x, y, tangent) along a polyline. With `reference`
/// the x axis follows the projected reference direction, otherwise frames
/// are parallel-transported (rotation minimising).
fn frames(path: &[V3], reference: Option<V3>) -> Vec<Tf> {
    let mut out: Vec<Tf> = Vec::with_capacity(path.len());
    for w in path.windows(2) {
        let t = (w[1] - w[0]).norm().unwrap_or(V3::Z);
        let x = match (reference.and_then(|r| (r - t * r.dot(t)).norm()), out.last()) {
            (Some(x), _) => x,
            (None, Some(prev)) => {
                let axis = prev.z.cross(t);
                match axis.norm() {
                    Some(ax) => Tf::rotate(V3::ZERO, ax, prev.z.dot(t).clamp(-1.0, 1.0).acos()).vec(prev.x),
                    None => prev.x,
                }
            }
            (None, None) => frame(V3::ZERO, Some(t), None).x,
        };
        let x = (x - t * x.dot(t)).norm().unwrap_or_else(|| t.any_perp());
        out.push(Tf { x, y: t.cross(x), z: t, t: V3::ZERO });
    }
    out
}

/// Sweep profiles along a 3D polyline with mitred joints.
pub fn sweep(profiles: &[Profile], path: &[V3], reference: Option<V3>) -> Mesh {
    let mut pts: Vec<V3> = Vec::with_capacity(path.len());
    for p in path {
        if pts.last().is_none_or(|l: &V3| (*l - *p).len() > 1e-9) {
            pts.push(*p);
        }
    }
    let mut m = Mesh::default();
    if pts.len() < 2 {
        return m;
    }
    let fr = frames(&pts, reference);
    let n = pts.len();
    for p in profiles {
        let sections: Vec<Vec<V3>> = (0..n)
            .map(|i| {
                let f = &fr[i.saturating_sub(1).min(n - 2)];
                let base = pts[i];
                lift(p, |q| {
                    let s = base + f.x * q[0] + f.y * q[1];
                    if i == 0 || i == n - 1 {
                        return s;
                    }
                    // project onto the bisecting (mitre) plane at this joint
                    match (fr[i - 1].z + fr[i].z).norm() {
                        Some(mn) => {
                            let d = fr[i - 1].z.dot(mn);
                            if d.abs() < 1e-9 { s } else { s - fr[i - 1].z * ((s - base).dot(mn) / d) }
                        }
                        None => s,
                    }
                })
            })
            .collect();
        m.append(&loft(p, &sections, false));
    }
    m
}

fn revolve(profiles: &[Profile], o: V3, axis: V3, angle: f64, segs: usize) -> Mesh {
    let full = angle.abs() >= TAU - 1e-9;
    let n = tess::segments_for(angle, segs).max(if full { 3 } else { 1 });
    let mut m = Mesh::default();
    for p in profiles {
        let base = lift(p, |q| v3(q[0], q[1], 0.0));
        let count = if full { n } else { n + 1 };
        let sections: Vec<Vec<V3>> = (0..count)
            .map(|k| {
                let r = Tf::rotate(o, axis, angle * k as f64 / n as f64);
                base.iter().map(|q| r.point(*q)).collect()
            })
            .collect();
        let mut s = loft(p, &sections, full);
        if full && !p.open {
            s.orient_outward();
        }
        m.append(&s);
    }
    m
}

fn sphere(r: f64, segs: usize) -> Mesh {
    let lon = segs.max(6);
    let lat = (segs / 2).max(3);
    let mut m = Mesh::default();
    let top = m.vertex(v3(0., 0., r));
    for i in 1..lat {
        let phi = PI * i as f64 / lat as f64;
        for j in 0..lon {
            let th = TAU * j as f64 / lon as f64;
            m.vertex(v3(r * phi.sin() * th.cos(), r * phi.sin() * th.sin(), r * phi.cos()));
        }
    }
    let bot = m.vertex(v3(0., 0., -r));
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

fn coord_list(v: &[Value]) -> Vec<V3> {
    v.iter()
        .map(|p| {
            let c = p.as_f64s().unwrap_or_default();
            v3(c.first().copied().unwrap_or(0.0), c.get(1).copied().unwrap_or(0.0), c.get(2).copied().unwrap_or(0.0))
        })
        .collect()
}

fn ints(v: &Value) -> Vec<i64> {
    v.as_list().unwrap_or(&[]).iter().filter_map(|x| x.as_int()).collect()
}

impl Kernel<'_> {
    pub(crate) fn solid(&self, id: u64) -> Result<Mesh> {
        let mut m = self.solid_d(id, 0)?;
        if matches!(self.model.type_of(id), Some("IFCBOOLEANRESULT" | "IFCBOOLEANCLIPPINGRESULT" | "IFCCSGSOLID")) {
            repair(&mut m);
        }
        Ok(m)
    }

    /// Angle in radians, guarding against degree values in radian models.
    fn angle(&self, v: f64) -> f64 {
        if (self.angle_unit - 1.0).abs() < 1e-9 && v.abs() > TAU + 1e-3 {
            v.to_radians()
        } else {
            v * self.angle_unit
        }
    }

    fn solid_d(&self, id: u64, depth: usize) -> Result<Mesh> {
        if depth > 128 {
            bail!("solid nesting too deep");
        }
        let (ty, a) = self.ent(id)?;
        let segs = self.settings.segments;
        let mut m = match ty {
            "IFCEXTRUDEDAREASOLID" | "IFCEXTRUDEDAREASOLIDTAPERED" => {
                let profiles = self.profile(a.r(0)?)?;
                let mut dir = self.direction(a.at(2)).unwrap_or(V3::Z);
                let mut d = a.f(3)?;
                if d < 0.0 {
                    dir = -dir;
                    d = -d;
                }
                if d < self.eps {
                    bail!("zero extrusion depth");
                }
                let v = dir * d;
                let mut m = Mesh::default();
                let end = if ty.ends_with("TAPERED") { self.profile(a.r(4)?).ok() } else { None };
                match end {
                    Some(end) if end.len() == profiles.len() && end.iter().zip(&profiles).all(|(e, p)| e.rings().map(|r| r.len()).eq(p.rings().map(|r| r.len()))) => {
                        for (p, e) in profiles.iter().zip(&end) {
                            m.append(&loft(p, &[lift(p, |q| v3(q[0], q[1], 0.0)), lift(e, |q| v3(q[0], q[1], 0.0) + v)], false));
                        }
                    }
                    _ => m = extrude(&profiles, v),
                }
                m.transformed(&self.placement(a.at(1))?)
            }
            "IFCREVOLVEDAREASOLID" | "IFCREVOLVEDAREASOLIDTAPERED" => {
                let profiles = self.profile(a.r(0)?)?;
                let (_, ax) = self.ent(a.r(2)?)?;
                let o = self.point(ax.at(0))?;
                let dir = self.direction(ax.at(1)).unwrap_or(V3::Z);
                let angle = self.angle(a.f(3)?).clamp(-TAU, TAU);
                revolve(&profiles, o, dir, angle, segs).transformed(&self.placement(a.at(1))?)
            }
            "IFCSWEPTDISKSOLID" | "IFCSWEPTDISKSOLIDPOLYGONAL" => {
                let path = self.curve(a.r(0)?)?;
                let r = a.f(1)?;
                let mut p = Profile::new(circle(r, segs.max(8)));
                if let Some(ri) = a.fo(2).filter(|ri| *ri > 0.0 && *ri < r) {
                    p.holes.push(circle(ri, segs.max(8)).into_iter().rev().collect());
                }
                sweep(&[p], &path, None)
            }
            "IFCFIXEDREFERENCESWEPTAREASOLID" | "IFCSURFACECURVESWEPTAREASOLID" | "IFCDIRECTRIXCURVESWEPTAREASOLID" => {
                let profiles = self.profile(a.r(0)?)?;
                let path = self.curve(a.r(2)?)?;
                let reference = match ty {
                    "IFCFIXEDREFERENCESWEPTAREASOLID" => self.direction(a.at(5)),
                    "IFCSURFACECURVESWEPTAREASOLID" => a.ro(5).and_then(|s| {
                        let (sty, sa) = self.ent(s).ok()?;
                        (sty == "IFCPLANE").then(|| self.placement(sa.at(0)).ok().map(|t| t.z)).flatten()
                    }),
                    _ => None,
                };
                sweep(&profiles, &path, reference).transformed(&self.placement(a.at(1))?)
            }
            "IFCBLOCK" => Mesh::cuboid(V3::ZERO, v3(a.f(1)?, a.f(2)?, a.f(3)?)).transformed(&self.placement(a.at(0))?),
            "IFCRECTANGULARPYRAMID" => {
                let (x, y, h) = (a.f(1)?, a.f(2)?, a.f(3)?);
                let p = Profile::new(vec![[0., 0.], [x, 0.], [x, y], [0., y]]);
                let apex = v3(x / 2.0, y / 2.0, h);
                loft(&p, &[lift(&p, |q| v3(q[0], q[1], 0.0)), vec![apex; 4]], false).transformed(&self.placement(a.at(0))?)
            }
            "IFCRIGHTCIRCULARCYLINDER" => extrude(&[Profile::new(circle(a.f(2)?, segs))], v3(0., 0., a.f(1)?)).transformed(&self.placement(a.at(0))?),
            "IFCRIGHTCIRCULARCONE" => {
                let p = Profile::new(circle(a.f(2)?, segs));
                let n = p.outer.len();
                loft(&p, &[lift(&p, |q| v3(q[0], q[1], 0.0)), vec![v3(0., 0., a.f(1)?); n]], false).transformed(&self.placement(a.at(0))?)
            }
            "IFCSPHERE" => sphere(a.f(1)?, segs).transformed(&self.placement(a.at(0))?),
            "IFCCSGSOLID" => self.solid_d(a.r(0)?, depth + 1)?,
            "IFCBOOLEANRESULT" | "IFCBOOLEANCLIPPINGRESULT" => {
                let op = match a.at(0).as_enum() {
                    Some("UNION") => Op::Union,
                    Some("INTERSECTION") => Op::Intersection,
                    _ => Op::Difference,
                };
                // the first operand may be a chain of earlier booleans: it is
                // used as-is (T-junctions do not disturb the BSP) and the whole
                // chain is repaired once in `solid`
                let first = self.solid_d(a.r(1)?, depth + 1)?;
                let second_id = a.r(2)?;
                let sty = self.model.type_of(second_id).unwrap_or("");
                let mut second = if sty.contains("HALFSPACE") {
                    match first.bbox() {
                        Some(bb) => self.half_space(second_id, bb)?,
                        None => Mesh::default(),
                    }
                } else {
                    self.solid_d(second_id, depth + 1)?
                };
                if sty.starts_with("IFCBOOLEAN") || sty == "IFCPOLYGONALBOUNDEDHALFSPACE" || sty == "IFCCSGSOLID" {
                    repair(&mut second);
                } else {
                    second.weld(self.eps * 10.0);
                }
                if op == Op::Difference && !second.is_closed() {
                    // an open cutter cannot be classified: keep the first operand
                    first
                } else {
                    boolean(&first, &second, op)
                }
            }
            "IFCFACETEDBREP" | "IFCADVANCEDBREP" | "IFCFACETEDBREPWITHVOIDS" | "IFCADVANCEDBREPWITHVOIDS" => {
                let mut cache = FxMap::default();
                let mut m = self.shell(a.r(0)?, &mut cache)?;
                for v in a.at(1).as_refs() {
                    let mut void = self.shell(v, &mut cache)?;
                    void.orient_outward();
                    void.flip();
                    m.append(&void);
                }
                m
            }
            "IFCCLOSEDSHELL" | "IFCOPENSHELL" | "IFCCONNECTEDFACESET" => self.shell(id, &mut FxMap::default())?,
            "IFCSHELLBASEDSURFACEMODEL" | "IFCFACEBASEDSURFACEMODEL" => {
                let mut cache = FxMap::default();
                let mut m = Mesh::default();
                for s in a.at(0).as_refs() {
                    m.append(&self.shell(s, &mut cache)?);
                }
                m
            }
            "IFCFACE" | "IFCFACESURFACE" | "IFCADVANCEDFACE" => {
                let mut m = Mesh::default();
                self.face(id, &mut m, &mut FxMap::default())?;
                m
            }
            "IFCTRIANGULATEDFACESET" | "IFCTRIANGULATEDIRREGULARNETWORK" => {
                let (_, c) = self.ent(a.r(0)?)?;
                let pts = coord_list(c.at(0).as_list().unwrap_or(&[]));
                let pn = ints(a.at(4));
                let map = |i: i64| -> Option<u32> {
                    let i = if pn.is_empty() { i } else { *pn.get((i - 1) as usize)? };
                    (i >= 1 && (i as usize) <= pts.len()).then(|| (i - 1) as u32)
                };
                let mut m = Mesh { pos: pts.clone(), tri: Vec::new() };
                for t in a.at(3).as_list().unwrap_or(&[]) {
                    let t = ints(t);
                    if let (3, Some(x), Some(y), Some(z)) = (t.len(), map(t[0]), t.get(1).and_then(|&i| map(i)), t.get(2).and_then(|&i| map(i))) {
                        m.tri.push([x, y, z]);
                    }
                }
                m
            }
            "IFCPOLYGONALFACESET" => {
                let (_, c) = self.ent(a.r(0)?)?;
                let pts = coord_list(c.at(0).as_list().unwrap_or(&[]));
                let pn = ints(a.at(3));
                let get = |i: i64| -> Option<V3> {
                    let i = if pn.is_empty() { i } else { *pn.get((i - 1) as usize)? };
                    pts.get((i - 1) as usize).copied().filter(|_| i >= 1)
                };
                let ring = |v: &Value| -> Vec<V3> { ints(v).into_iter().filter_map(get).collect() };
                let mut m = Mesh::default();
                for f in a.at(2).as_refs() {
                    let (_, fa) = self.ent(f)?;
                    let holes: Vec<Vec<V3>> = fa.at(1).as_list().unwrap_or(&[]).iter().map(ring).collect();
                    tess::face(&ring(fa.at(0)), &holes, &mut m);
                }
                m
            }
            "IFCHALFSPACESOLID" | "IFCPOLYGONALBOUNDEDHALFSPACE" | "IFCBOXEDHALFSPACE" => bail!("unbounded half space used outside a boolean"),
            _ => bail!("unsupported representation item {ty}"),
        };
        // shared clean-up: closed solids are made outward-facing
        if !m.is_empty() && matches!(ty, "IFCFACETEDBREP" | "IFCADVANCEDBREP" | "IFCCLOSEDSHELL" | "IFCTRIANGULATEDFACESET" | "IFCPOLYGONALFACESET") {
            m.weld(self.eps * 10.0);
            if m.is_closed() {
                m.orient_outward();
            }
        }
        Ok(m)
    }

    /// Half space as a large solid covering `bb` (in the operand's coordinates).
    fn half_space(&self, id: u64, bb: (V3, V3)) -> Result<Mesh> {
        let (ty, a) = self.ent(id)?;
        let (pty, pa) = self.ent(a.r(0)?)?;
        if pty != "IFCPLANE" {
            bail!("half space base surface {pty} is not supported");
        }
        let plane = self.placement(pa.at(0))?;
        let agreement = a.at(1).as_bool().unwrap_or(true);
        let centre = (bb.0 + bb.1) * 0.5;
        let size = (bb.1 - bb.0).len() + 1.0;
        let inv = plane.inverse().unwrap_or(Tf::IDENTITY);
        let c = inv.point(centre);
        let l = size + c.len();
        // AgreementFlag TRUE: material is on the side opposite the plane normal
        let (z0, z1) = if agreement { (-l + c.z.min(0.0), 0.0) } else { (0.0, l + c.z.max(0.0)) };
        let hs = Mesh::cuboid(v3(c.x - l, c.y - l, z0), v3(c.x + l, c.y + l, z1)).transformed(&plane);
        if ty != "IFCPOLYGONALBOUNDEDHALFSPACE" {
            return Ok(hs);
        }
        let pos = self.placement(a.at(2))?;
        let pinv = pos.inverse().unwrap_or(Tf::IDENTITY);
        let pc = pinv.point(centre);
        let h = size + pc.z.abs() + l;
        let mut prof = Profile::new(self.curve(a.r(3)?)?.into_iter().map(|p| [p.x, p.y]).collect());
        if !prof.normalize(self.eps) {
            bail!("degenerate polygonal boundary");
        }
        let prism = extrude(&[prof], v3(0., 0., 2.0 * h)).transformed(&pos.mul(&Tf::translate(v3(0., 0., -h))));
        Ok(boolean(&hs, &prism, Op::Intersection))
    }

    fn shell(&self, id: u64, cache: &mut FxMap<u64, V3>) -> Result<Mesh> {
        let (_, a) = self.ent(id)?;
        let mut m = Mesh::default();
        for f in a.at(0).as_refs() {
            self.face(f, &mut m, cache)?;
        }
        Ok(m)
    }

    fn cached_point(&self, id: u64, cache: &mut FxMap<u64, V3>) -> Result<V3> {
        if let Some(p) = cache.get(&id) {
            return Ok(*p);
        }
        let p = self.point(&Value::Ref(id))?;
        cache.insert(id, p);
        Ok(p)
    }

    fn vertex(&self, id: u64, cache: &mut FxMap<u64, V3>) -> Result<V3> {
        let (_, a) = self.ent(id)?;
        self.cached_point(a.r(0)?, cache)
    }

    fn loop_points(&self, id: u64, cache: &mut FxMap<u64, V3>) -> Result<Vec<V3>> {
        let (ty, a) = self.ent(id)?;
        let mut out: Vec<V3> = Vec::new();
        match ty {
            "IFCPOLYLOOP" => {
                for p in a.at(0).as_refs() {
                    out.push(self.cached_point(p, cache)?);
                }
            }
            "IFCEDGELOOP" => {
                for e in a.at(0).as_refs() {
                    let (ety, ea) = self.ent(e)?;
                    let (edge, orient) = if ety == "IFCORIENTEDEDGE" { (ea.r(2)?, ea.at(3).as_bool().unwrap_or(true)) } else { (e, true) };
                    let (_, ca) = self.ent(edge)?;
                    let (p0, p1) = (self.vertex(ca.r(0)?, cache)?, self.vertex(ca.r(1)?, cache)?);
                    let mut pts = self.edge_points(ca.ro(2), p0, p1, ca.at(3).as_bool().unwrap_or(true))?;
                    if !orient {
                        pts.reverse();
                    }
                    pts.pop();
                    out.extend(pts);
                }
            }
            _ => bail!("unsupported loop {ty}"),
        }
        // drop repeated points and an explicit closing point
        out.dedup_by(|a, b| (*a - *b).len() <= 1e-12);
        while out.len() > 1 && (out[0] - *out.last().unwrap()).len() <= 1e-12 {
            out.pop();
        }
        Ok(out)
    }

    fn face(&self, id: u64, out: &mut Mesh, cache: &mut FxMap<u64, V3>) -> Result<()> {
        let (ty, a) = self.ent(id)?;
        let mut loops: Vec<(Vec<V3>, bool)> = Vec::new();
        for b in a.at(0).as_refs() {
            let (bty, ba) = self.ent(b)?;
            let mut pts = self.loop_points(ba.r(0)?, cache)?;
            if ba.at(1).as_bool() == Some(false) {
                pts.reverse();
            }
            if pts.len() >= 3 {
                loops.push((pts, bty == "IFCFACEOUTERBOUND"));
            }
        }
        if loops.is_empty() {
            return Ok(());
        }
        // outer bound: the marked one, else the largest loop
        let oi = loops.iter().position(|l| l.1).unwrap_or_else(|| {
            (0..loops.len()).max_by(|&i, &j| tess::newell(&loops[i].0).len().total_cmp(&tess::newell(&loops[j].0).len())).unwrap()
        });
        let outer = loops.swap_remove(oi).0;
        let holes: Vec<Vec<V3>> = loops.into_iter().map(|l| l.0).collect();
        let surface = if ty == "IFCFACESURFACE" || ty == "IFCADVANCEDFACE" { a.ro(1) } else { None };
        if let Some(s) = surface {
            if self.model.type_of(s) == Some("IFCCYLINDRICALSURFACE") && self.cylinder_face(s, &outer, &holes, out).is_ok() {
                return Ok(());
            }
        }
        tess::face(&outer, &holes, out);
        Ok(())
    }

    /// Triangulate a cylindrical face in (angle·r, z) parameter space.
    fn cylinder_face(&self, surf: u64, outer: &[V3], holes: &[Vec<V3>], out: &mut Mesh) -> Result<()> {
        let (_, sa) = self.ent(surf)?;
        let pos = self.placement(sa.at(0))?;
        let r = sa.f(1)?;
        let inv = pos.inverse().unwrap_or(Tf::IDENTITY);
        let uv = |ring: &[V3]| -> Option<Vec<P2>> {
            let mut prev: Option<f64> = None;
            let mut res = Vec::with_capacity(ring.len());
            for p in ring {
                let l = inv.point(*p);
                let mut th = l.y.atan2(l.x);
                if let Some(pv) = prev {
                    while th - pv > PI {
                        th -= TAU;
                    }
                    while pv - th > PI {
                        th += TAU;
                    }
                }
                prev = Some(th);
                res.push([th * r, l.z]);
            }
            // a ring that winds around the axis cannot be unrolled
            let (f, e) = (res[0][0], res.last().unwrap()[0]);
            ((f - e).abs() < PI * r).then_some(res)
        };
        let o2 = uv(outer).ok_or_else(|| crate::Error("cylinder seam".into()))?;
        let h2: Vec<Vec<P2>> = holes.iter().map(|h| uv(h)).collect::<Option<_>>().ok_or_else(|| crate::Error("cylinder seam".into()))?;
        let flip = area2(&o2) < 0.0;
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
        let m = revolve(std::slice::from_ref(&p), V3::ZERO, V3::Y, TAU, 512);
        let exact = PI * (4.0 - 1.0);
        assert!((m.volume() - exact).abs() / exact < 1e-3, "{}", m.volume());
        let half = revolve(&[p], V3::ZERO, V3::Y, PI, 512);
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

    #[test]
    fn primitives() {
        let s = sphere(1.0, 128);
        assert!((s.volume() - 4.0 / 3.0 * PI).abs() < 0.01);
        let p = Profile::new(vec![[0., 0.], [2., 0.], [2., 2.], [0., 2.]]);
        let pyr = loft(&p, &[lift(&p, |q| v3(q[0], q[1], 0.0)), vec![v3(1., 1., 3.); 4]], false);
        assert!((pyr.volume() - 4.0).abs() < 1e-12);
    }
}
