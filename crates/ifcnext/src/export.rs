//! Writers for OBJ (+MTL), binary STL and glTF binary (GLB).

use crate::geom::{default_color, Rgba, Shape};
use crate::math::{Tf, V3};
use crate::meta::json_str;
use std::io::{self, Write};

/// World-space export options.
#[derive(Clone, Debug)]
pub struct ExportOptions {
    /// Metres per model unit (from [`crate::geom::Kernel::length_unit`]).
    pub scale: f64,
    /// Convert from IFC Z-up to Y-up.
    pub y_up: bool,
    /// Subtract this offset (metres, Z-up) — e.g. to recentre georeferenced models.
    pub offset: V3,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions { scale: 1.0, y_up: false, offset: V3::ZERO }
    }
}

impl ExportOptions {
    fn world(&self, s: &Shape) -> Tf {
        let mut t = Tf::translate(-self.offset).mul(&Tf::scale(self.scale)).mul(&s.placement);
        if self.y_up {
            // (x, y, z) -> (x, z, -y)
            let r = Tf { x: V3::X, y: -V3::Z, z: V3::Y, t: V3::ZERO };
            t = r.mul(&t);
        }
        t
    }
}

/// Bounding-box centre of all shapes in metres (Z-up), for `offset`.
pub fn center(shapes: &[Shape], scale: f64) -> V3 {
    let mut lo = V3::ZERO;
    let mut hi = V3::ZERO;
    let mut first = true;
    for s in shapes {
        let t = Tf::scale(scale).mul(&s.placement);
        for p in &s.parts {
            if let Some((a, b)) = p.mesh.bbox() {
                for c in [a, b] {
                    let w = t.point(c);
                    if first {
                        lo = w;
                        hi = w;
                        first = false;
                    }
                    lo = lo.min(w);
                    hi = hi.max(w);
                }
            }
        }
    }
    (lo + hi) * 0.5
}

fn color_of(c: Option<Rgba>, ty: &str) -> Rgba {
    c.unwrap_or_else(|| default_color(ty))
}

fn mat_name(c: Rgba) -> String {
    let b = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("m{:02x}{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]), b(c[3]))
}

/// Write Wavefront OBJ; materials go to `mtl` (referenced as `mtl_name`).
pub fn write_obj(shapes: &[Shape], o: &ExportOptions, out: &mut impl Write, mtl: &mut impl Write, mtl_name: &str) -> io::Result<()> {
    writeln!(out, "# ifcnext\nmtllib {mtl_name}")?;
    let mut mats: Vec<Rgba> = Vec::new();
    let mut base = 1usize;
    for s in shapes {
        writeln!(out, "g {}", if s.guid.is_empty() { format!("id{}", s.id) } else { s.guid.clone() })?;
        let tf = o.world(s);
        for p in &s.parts {
            let c = color_of(p.color, &s.ty);
            if !mats.contains(&c) {
                mats.push(c);
            }
            writeln!(out, "usemtl {}", mat_name(c))?;
            let mut m = p.mesh.clone();
            m.transform(&tf);
            for v in &m.pos {
                writeln!(out, "v {} {} {}", v.x as f32, v.y as f32, v.z as f32)?;
            }
            for t in &m.tri {
                writeln!(out, "f {} {} {}", t[0] as usize + base, t[1] as usize + base, t[2] as usize + base)?;
            }
            base += m.pos.len();
        }
    }
    for c in mats {
        writeln!(mtl, "newmtl {}\nKd {} {} {}\nKa 0 0 0\nd {}\n", mat_name(c), c[0], c[1], c[2], c[3])?;
    }
    Ok(())
}

/// Write binary STL.
pub fn write_stl(shapes: &[Shape], o: &ExportOptions, out: &mut impl Write) -> io::Result<()> {
    let mut header = [0u8; 80];
    header[..16].copy_from_slice(b"ifcnext STL file");
    out.write_all(&header)?;
    let n: usize = shapes.iter().map(|s| s.triangle_count()).sum();
    out.write_all(&(n as u32).to_le_bytes())?;
    for s in shapes {
        let tf = o.world(s);
        for p in &s.parts {
            let mut m = p.mesh.clone();
            m.transform(&tf);
            for t in &m.tri {
                let nrm = m.tri_normal(t).norm().unwrap_or(V3::Z);
                let mut rec = [0u8; 50];
                let vs = [nrm, m.pos[t[0] as usize], m.pos[t[1] as usize], m.pos[t[2] as usize]];
                for (k, v) in vs.iter().enumerate() {
                    for (j, c) in v.to_f32().iter().enumerate() {
                        let off = k * 12 + j * 4;
                        rec[off..off + 4].copy_from_slice(&c.to_le_bytes());
                    }
                }
                out.write_all(&rec)?;
            }
        }
    }
    Ok(())
}

/// Write glTF 2.0 binary: one node per product (named by GlobalId, with
/// type / name / id in `extras`), one primitive per colour.
pub fn write_glb(shapes: &[Shape], o: &ExportOptions, out: &mut impl Write) -> io::Result<()> {
    let mut bin: Vec<u8> = Vec::new();
    let mut accessors = String::new();
    let mut meshes = String::new();
    let mut nodes = String::new();
    let mut mats: Vec<Rgba> = Vec::new();
    let mut pos_views: Vec<(usize, usize)> = Vec::new(); // (offset, len) of position chunks
    let mut idx_views: Vec<(usize, usize)> = Vec::new();
    let mut acc = 0usize;
    let mut node_count = 0usize;
    for s in shapes {
        let tf = o.world(s);
        // merge parts with the same colour
        let mut groups: Vec<(Rgba, crate::mesh::Mesh)> = Vec::new();
        for p in &s.parts {
            let c = color_of(p.color, &s.ty);
            let mut m = p.mesh.clone();
            m.transform(&tf);
            match groups.iter_mut().find(|g| g.0 == c) {
                Some(g) => g.1.append(&m),
                None => groups.push((c, m)),
            }
        }
        let mut prims = String::new();
        for (c, m) in groups {
            if m.tri.is_empty() {
                continue;
            }
            let mi = match mats.iter().position(|x| *x == c) {
                Some(i) => i,
                None => {
                    mats.push(c);
                    mats.len() - 1
                }
            };
            let (lo, hi) = m.pos.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(mut l, mut h), p| {
                let f = p.to_f32();
                for k in 0..3 {
                    l[k] = l[k].min(f[k]);
                    h[k] = h[k].max(f[k]);
                }
                (l, h)
            });
            let po = bin.len();
            for p in &m.pos {
                for f in p.to_f32() {
                    bin.extend_from_slice(&f.to_le_bytes());
                }
            }
            pos_views.push((po, bin.len() - po));
            let io = bin.len();
            for t in &m.tri {
                for i in t {
                    bin.extend_from_slice(&i.to_le_bytes());
                }
            }
            idx_views.push((io, bin.len() - io));
            let view = pos_views.len() - 1;
            if !accessors.is_empty() {
                accessors.push(',');
            }
            accessors.push_str(&format!(
                r#"{{"bufferView":{},"componentType":5126,"count":{},"type":"VEC3","min":[{},{},{}],"max":[{},{},{}]}},{{"bufferView":{},"componentType":5125,"count":{},"type":"SCALAR"}}"#,
                2 * view, m.pos.len(), lo[0], lo[1], lo[2], hi[0], hi[1], hi[2], 2 * view + 1, m.tri.len() * 3
            ));
            if !prims.is_empty() {
                prims.push(',');
            }
            prims.push_str(&format!(r#"{{"attributes":{{"POSITION":{}}},"indices":{},"material":{}}}"#, acc, acc + 1, mi));
            acc += 2;
        }
        if prims.is_empty() {
            continue;
        }
        if node_count > 0 {
            meshes.push(',');
            nodes.push(',');
        }
        meshes.push_str(&format!(r#"{{"primitives":[{prims}]}}"#));
        nodes.push_str(&format!(
            r#"{{"mesh":{node_count},"name":{},"extras":{{"id":{},"type":{},"name":{}}}}}"#,
            json_str(if s.guid.is_empty() { &s.ty } else { &s.guid }),
            s.id,
            json_str(&s.ty),
            json_str(&s.name)
        ));
        node_count += 1;
    }
    let mut views = String::new();
    for (k, ((po, pl), (io, il))) in pos_views.iter().zip(&idx_views).enumerate() {
        if k > 0 {
            views.push(',');
        }
        views.push_str(&format!(r#"{{"buffer":0,"byteOffset":{po},"byteLength":{pl},"target":34962}},{{"buffer":0,"byteOffset":{io},"byteLength":{il},"target":34963}}"#));
    }
    let materials: Vec<String> = mats
        .iter()
        .map(|c| {
            format!(
                r#"{{"pbrMetallicRoughness":{{"baseColorFactor":[{},{},{},{}],"metallicFactor":0,"roughnessFactor":1}},"doubleSided":true{}}}"#,
                c[0], c[1], c[2], c[3], if c[3] < 1.0 { r#","alphaMode":"BLEND""# } else { "" }
            )
        })
        .collect();
    let scene_nodes: Vec<String> = (0..node_count).map(|i| i.to_string()).collect();
    let mut json = format!(
        r#"{{"asset":{{"version":"2.0","generator":"ifcnext"}},"scene":0,"scenes":[{{"nodes":[{}]}}],"nodes":[{nodes}],"meshes":[{meshes}],"materials":[{}],"accessors":[{accessors}],"bufferViews":[{views}],"buffers":[{{"byteLength":{}}}]}}"#,
        scene_nodes.join(","),
        materials.join(","),
        bin.len()
    );
    if node_count == 0 {
        json = r#"{"asset":{"version":"2.0","generator":"ifcnext"},"scene":0,"scenes":[{"nodes":[]}]}"#.to_string();
        bin.clear();
    }
    while json.len() % 4 != 0 {
        json.push(' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
    out.write_all(b"glTF")?;
    out.write_all(&2u32.to_le_bytes())?;
    out.write_all(&(total as u32).to_le_bytes())?;
    out.write_all(&(json.len() as u32).to_le_bytes())?;
    out.write_all(b"JSON")?;
    out.write_all(json.as_bytes())?;
    if !bin.is_empty() {
        out.write_all(&(bin.len() as u32).to_le_bytes())?;
        out.write_all(b"BIN\0")?;
        out.write_all(&bin)?;
    }
    Ok(())
}
