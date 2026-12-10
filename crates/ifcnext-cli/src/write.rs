//! `ifcnext write`: glTF / GLB / OBJ (+ optional JSON metadata sidecar) → IFC.
//!
//! Every glTF node with a mesh (every OBJ object / group) becomes one IFC
//! element. The sidecar names the project, storeys, materials and types, and
//! maps object names (globs) to IFC classes, property sets and quantities:
//!
//! ```json
//! {
//!   "schema": "IFC4", "units": "mm", "project": "House",
//!   "storeys": [{"name": "Ground", "elevation": 0}, {"name": "First", "elevation": 3000}],
//!   "materials": [{"name": "Concrete", "color": [0.6, 0.6, 0.6]}],
//!   "types": [{"class": "IfcWall", "name": "Basic 200", "psets": {"Pset_WallCommon": {"LoadBearing": true}}}],
//!   "default": {"class": "IfcBuildingElementProxy"},
//!   "elements": [
//!     {"match": "Wall*", "class": "IfcWall", "type": "Basic 200", "material": "Concrete"},
//!     {"match": "Door*", "class": "IfcDoor", "psets": {"Pset_DoorCommon": {"FireRating": "EI30"}}}
//!   ]
//! }
//! ```
//!
//! A rule's `match` glob is tested against the object name and the element
//! name. Rules apply in order and later ones override earlier ones; glTF node
//! `extras` apply last (`extras.ifc` holds element fields; other scalar
//! extras become the `Extras` property set). Elements without a storey go to
//! the highest storey at or below their lowest point.

use super::{Fail, Format, Out, R};
use ifcnext::query::wildcard;
use ifcnext_write::json::{self as wj, Session};
use serde_json::{json, Map, Value as Json};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// One mesh piece in the source, in source coordinates.
struct Part {
    positions: Vec<f64>,
    indices: Vec<u32>,
    color: Option<[f64; 4]>,
    material: Option<String>,
    /// Key for sharing: identical source mesh pieces map to one IFC item.
    share: Option<(usize, usize)>,
}

/// One object of the source scene.
struct Object {
    name: String,
    /// Column-major object → source-world transform.
    matrix: [f64; 16],
    parts: Vec<Part>,
    extras: Option<Json>,
}

/// The OBJ object being read and its (part, source vertex) → part vertex map.
type Cur = Option<(Object, HashMap<(usize, u32), u32>)>;

const IDENTITY: [f64; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

fn mat_mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut o = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}

fn transform(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
    [
        m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
        m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
        m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
    ]
}

fn bad(m: impl Into<String>) -> Fail {
    Fail::input(m)
}

// ------------------------------------------------------------------ glTF

fn base64(s: &str) -> Result<Vec<u8>, Fail> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return Err(bad("invalid base64 in a glTF data URI")),
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

fn read_gltf(path: &Path) -> Result<Vec<Object>, Fail> {
    let data = std::fs::read(path)?;
    let (doc, glb_bin): (Json, Option<Vec<u8>>) = if data.starts_with(b"glTF") {
        if data.len() < 20 {
            return Err(bad("truncated GLB"));
        }
        let u32_at = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
        let (mut off, mut doc, mut bin) = (12, None, None);
        while off + 8 <= data.len() {
            let (len, kind) = (u32_at(off), u32_at(off + 4));
            let body = data.get(off + 8..off + 8 + len).ok_or_else(|| bad("truncated GLB chunk"))?;
            match kind {
                0x4E4F534A => doc = Some(serde_json::from_slice(body).map_err(|e| bad(format!("GLB JSON: {e}")))?),
                0x004E4942 => bin = Some(body.to_vec()),
                _ => {}
            }
            off += 8 + len;
        }
        (doc.ok_or_else(|| bad("GLB has no JSON chunk"))?, bin)
    } else {
        (serde_json::from_slice(&data).map_err(|e| bad(format!("glTF JSON: {e}")))?, None)
    };
    if let Some(ext) = doc.get("extensionsRequired").and_then(Json::as_array).and_then(|a| a.first()) {
        return Err(bad(format!("glTF extension {ext} is required but not supported (export without compression)")));
    }
    let arr = |k: &str| doc.get(k).and_then(Json::as_array).cloned().unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut buffers: Vec<Vec<u8>> = vec![];
    for (i, b) in arr("buffers").iter().enumerate() {
        buffers.push(match b.get("uri").and_then(Json::as_str) {
            None if i == 0 => glb_bin.clone().ok_or_else(|| bad("glTF buffer 0 has no data"))?,
            None => return Err(bad(format!("glTF buffer {i} has no uri"))),
            Some(u) if u.starts_with("data:") => base64(u.split_once(',').map(|x| x.1).unwrap_or(""))?,
            Some(u) => {
                let u = u.replace("%20", " ");
                std::fs::read(dir.join(&u)).map_err(|e| bad(format!("glTF buffer {u}: {e}")))?
            }
        });
    }
    let views = arr("bufferViews");
    let accessors = arr("accessors");
    let accessor = |i: usize, want_vec3: bool| -> Result<Vec<f64>, Fail> {
        let a = accessors.get(i).ok_or_else(|| bad(format!("glTF accessor {i} missing")))?;
        if a.get("sparse").is_some() {
            return Err(bad("sparse glTF accessors are not supported"));
        }
        let count = a.get("count").and_then(Json::as_u64).unwrap_or(0) as usize;
        let ncomp = match a.get("type").and_then(Json::as_str) {
            Some("SCALAR") => 1,
            Some("VEC3") => 3,
            t => return Err(bad(format!("unsupported glTF accessor type {t:?}"))),
        };
        if want_vec3 != (ncomp == 3) {
            return Err(bad("glTF accessor has the wrong type"));
        }
        let ct = a.get("componentType").and_then(Json::as_u64).unwrap_or(0);
        let csize = match ct {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(bad(format!("unsupported glTF component type {ct}"))),
        };
        let Some(vi) = a.get("bufferView").and_then(Json::as_u64) else { return Ok(vec![0.0; count * ncomp]) };
        let v = views.get(vi as usize).ok_or_else(|| bad("glTF bufferView missing"))?;
        let buf = buffers.get(v.get("buffer").and_then(Json::as_u64).unwrap_or(0) as usize).ok_or_else(|| bad("glTF buffer missing"))?;
        let start = v.get("byteOffset").and_then(Json::as_u64).unwrap_or(0) as usize + a.get("byteOffset").and_then(Json::as_u64).unwrap_or(0) as usize;
        let stride = v.get("byteStride").and_then(Json::as_u64).map(|s| s as usize).unwrap_or(csize * ncomp);
        let norm = a.get("normalized").and_then(Json::as_bool).unwrap_or(false);
        let mut out = Vec::with_capacity(count * ncomp);
        for k in 0..count {
            for c in 0..ncomp {
                let o = start + k * stride + c * csize;
                let b = buf.get(o..o + csize).ok_or_else(|| bad("glTF accessor reads past its buffer"))?;
                let x = match ct {
                    5120 => b[0] as i8 as f64 / if norm { 127.0 } else { 1.0 },
                    5121 => b[0] as f64 / if norm { 255.0 } else { 1.0 },
                    5122 => i16::from_le_bytes([b[0], b[1]]) as f64 / if norm { 32767.0 } else { 1.0 },
                    5123 => u16::from_le_bytes([b[0], b[1]]) as f64 / if norm { 65535.0 } else { 1.0 },
                    5125 => u32::from_le_bytes(b.try_into().unwrap()) as f64,
                    _ => f32::from_le_bytes(b.try_into().unwrap()) as f64,
                };
                out.push(x);
            }
        }
        Ok(out)
    };
    let materials = arr("materials");
    let meshes = arr("meshes");
    let nodes = arr("nodes");
    // mesh index → parts (decoded once, shared by every node using it)
    let mut decoded: HashMap<usize, Vec<Part>> = HashMap::new();
    let mut decode = |mi: usize| -> Result<Vec<Part>, Fail> {
        if let Some(p) = decoded.get(&mi) {
            return Ok(p.iter().map(|p| Part { positions: p.positions.clone(), indices: p.indices.clone(), color: p.color, material: p.material.clone(), share: p.share }).collect());
        }
        let mesh = meshes.get(mi).ok_or_else(|| bad(format!("glTF mesh {mi} missing")))?;
        let mut parts = vec![];
        for (pi, prim) in mesh.get("primitives").and_then(Json::as_array).into_iter().flatten().enumerate() {
            let mode = prim.get("mode").and_then(Json::as_u64).unwrap_or(4);
            let Some(pos) = prim.pointer("/attributes/POSITION").and_then(Json::as_u64) else { continue };
            let positions = accessor(pos as usize, true)?;
            let n = positions.len() / 3;
            let seq: Vec<u32> = match prim.get("indices").and_then(Json::as_u64) {
                Some(ii) => accessor(ii as usize, false)?.into_iter().map(|x| x as u32).collect(),
                None => (0..n as u32).collect(),
            };
            let indices: Vec<u32> = match mode {
                4 => seq,
                5 => (2..seq.len()).flat_map(|k| if k % 2 == 0 { [seq[k - 2], seq[k - 1], seq[k]] } else { [seq[k - 1], seq[k - 2], seq[k]] }).collect(),
                6 => (2..seq.len()).flat_map(|k| [seq[0], seq[k - 1], seq[k]]).collect(),
                _ => continue, // points and lines have no surface
            };
            let mat = prim.get("material").and_then(Json::as_u64).and_then(|m| materials.get(m as usize));
            let color = mat.and_then(|m| m.pointer("/pbrMetallicRoughness/baseColorFactor")).and_then(|c| wj::color(c).ok().flatten());
            let material = mat.and_then(|m| m.get("name")).and_then(Json::as_str).filter(|s| !s.is_empty()).map(str::to_string);
            parts.push(Part { positions, indices, color, material, share: Some((mi, pi)) });
        }
        let copy = parts.iter().map(|p| Part { positions: p.positions.clone(), indices: p.indices.clone(), color: p.color, material: p.material.clone(), share: p.share }).collect();
        decoded.insert(mi, copy);
        Ok(parts)
    };
    let local = |n: &Json| -> [f64; 16] {
        if let Some(m) = n.get("matrix").and_then(Json::as_array).filter(|a| a.len() == 16) {
            let mut o = [0.0; 16];
            for (i, x) in m.iter().enumerate() {
                o[i] = x.as_f64().unwrap_or(0.0);
            }
            return o;
        }
        let v = |k: &str, d: &[f64]| -> Vec<f64> { n.get(k).and_then(Json::as_array).map(|a| a.iter().filter_map(Json::as_f64).collect()).filter(|a: &Vec<f64>| a.len() == d.len()).unwrap_or_else(|| d.to_vec()) };
        let (t, q, s) = (v("translation", &[0.0; 3]), v("rotation", &[0.0, 0.0, 0.0, 1.0]), v("scale", &[1.0; 3]));
        let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
        let r = [
            1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w),
            2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w),
            2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y),
        ];
        [r[0] * s[0], r[1] * s[0], r[2] * s[0], 0.0, r[3] * s[1], r[4] * s[1], r[5] * s[1], 0.0, r[6] * s[2], r[7] * s[2], r[8] * s[2], 0.0, t[0], t[1], t[2], 1.0]
    };
    // roots: the default scene, else every node that is nobody's child
    let roots: Vec<usize> = match doc.get("scenes").and_then(Json::as_array).and_then(|s| s.get(doc.get("scene").and_then(Json::as_u64).unwrap_or(0) as usize)) {
        Some(sc) => sc.get("nodes").and_then(Json::as_array).into_iter().flatten().filter_map(|x| x.as_u64().map(|x| x as usize)).collect(),
        None => {
            let children: std::collections::HashSet<usize> = nodes.iter().flat_map(|n| n.get("children").and_then(Json::as_array).into_iter().flatten().filter_map(|x| x.as_u64().map(|x| x as usize))).collect();
            (0..nodes.len()).filter(|i| !children.contains(i)).collect()
        }
    };
    let mut out = vec![];
    let mut stack: Vec<(usize, [f64; 16], usize)> = roots.into_iter().rev().map(|r| (r, IDENTITY, 0)).collect();
    while let Some((ni, parent, depth)) = stack.pop() {
        let n = nodes.get(ni).ok_or_else(|| bad(format!("glTF node {ni} missing")))?;
        if depth > 64 {
            return Err(bad("glTF node hierarchy is too deep (cycle?)"));
        }
        let m = mat_mul(&parent, &local(n));
        if let Some(mi) = n.get("mesh").and_then(Json::as_u64) {
            let mesh_name = meshes.get(mi as usize).and_then(|x| x.get("name")).and_then(Json::as_str);
            let name = n.get("name").and_then(Json::as_str).or(mesh_name).map(str::to_string).unwrap_or_else(|| format!("Node {ni}"));
            out.push(Object { name, matrix: m, parts: decode(mi as usize)?, extras: n.get("extras").cloned() });
        }
        for c in n.get("children").and_then(Json::as_array).into_iter().flatten().rev() {
            if let Some(c) = c.as_u64() {
                stack.push((c as usize, m, depth + 1));
            }
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ OBJ

fn read_mtl(path: &Path, colors: &mut HashMap<String, [f64; 4]>) {
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let mut cur: Option<String> = None;
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let nums = |it: std::str::SplitWhitespace| it.filter_map(|x| x.parse::<f64>().ok()).collect::<Vec<_>>();
        match it.next() {
            Some("newmtl") => {
                let n = line.trim_start()[6..].trim().to_string();
                colors.insert(n.clone(), [0.8, 0.8, 0.8, 1.0]);
                cur = Some(n);
            }
            Some("Kd") => {
                let v = nums(it);
                if let (Some(c), 3..) = (cur.as_ref().and_then(|c| colors.get_mut(c)), v.len()) {
                    c[..3].copy_from_slice(&v[..3]);
                }
            }
            Some(k @ ("d" | "Tr")) => {
                let v = nums(it);
                if let (Some(c), Some(x)) = (cur.as_ref().and_then(|c| colors.get_mut(c)), v.first()) {
                    c[3] = if k == "d" { *x } else { 1.0 - *x };
                }
            }
            _ => {}
        }
    }
}

fn read_obj(path: &Path) -> Result<Vec<Object>, Fail> {
    let text = std::fs::read_to_string(path)?;
    let by_object = text.lines().any(|l| l.starts_with("o "));
    let split = if by_object { "o" } else { "g" };
    let mut colors: HashMap<String, [f64; 4]> = HashMap::new();
    let dir = path.parent().unwrap_or(Path::new("."));
    for l in text.lines().filter(|l| l.starts_with("mtllib ")) {
        read_mtl(&dir.join(l[7..].trim()), &mut colors);
    }
    let mut verts: Vec<[f64; 3]> = vec![];
    let mut out: Vec<Object> = vec![];
    // current object and its (part, source vertex) → part vertex map
    let mut cur: Cur = None;
    let mut mtl: Option<String> = None;
    let part_of = |cur: &mut Cur, mtl: &Option<String>| -> usize {
        let (o, _) = cur.get_or_insert_with(|| (Object { name: path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), matrix: IDENTITY, parts: vec![], extras: None }, HashMap::new()));
        match o.parts.iter().position(|p| p.material == *mtl) {
            Some(i) => i,
            None => {
                o.parts.push(Part { positions: vec![], indices: vec![], color: mtl.as_ref().and_then(|m| colors.get(m).copied()), material: mtl.clone(), share: None });
                o.parts.len() - 1
            }
        }
    };
    let flush = |cur: &mut Cur, out: &mut Vec<Object>| {
        if let Some((o, _)) = cur.take() {
            if o.parts.iter().any(|p| !p.indices.is_empty()) {
                out.push(o);
            }
        }
    };
    for (ln, line) in text.lines().enumerate() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let v: Vec<f64> = it.take(3).filter_map(|x| x.parse().ok()).collect();
                if v.len() != 3 {
                    return Err(bad(format!("{}:{}: bad vertex", path.display(), ln + 1)));
                }
                verts.push([v[0], v[1], v[2]]);
            }
            Some(k) if k == split => {
                flush(&mut cur, &mut out);
                let name = line.trim_start()[k.len()..].trim().to_string();
                cur = Some((Object { name, matrix: IDENTITY, parts: vec![], extras: None }, HashMap::new()));
            }
            Some("usemtl") => mtl = Some(line.trim_start()[6..].trim().to_string()),
            Some("f") => {
                let mut poly = vec![];
                for t in it {
                    let i: i64 = t.split('/').next().and_then(|x| x.parse().ok()).ok_or_else(|| bad(format!("{}:{}: bad face", path.display(), ln + 1)))?;
                    let g = if i < 0 { verts.len() as i64 + i } else { i - 1 };
                    if g < 0 || g as usize >= verts.len() {
                        return Err(bad(format!("{}:{}: face index {i} out of range", path.display(), ln + 1)));
                    }
                    poly.push(g as u32);
                }
                let pi = part_of(&mut cur, &mtl);
                let (o, map) = cur.as_mut().expect("created");
                let part = &mut o.parts[pi];
                // per-part vertex numbering: each material part is its own mesh
                let mut ids = Vec::with_capacity(poly.len());
                for g in poly {
                    let e = map.entry((pi, g)).or_insert_with(|| {
                        part.positions.extend_from_slice(&verts[g as usize]);
                        (part.positions.len() / 3 - 1) as u32
                    });
                    ids.push(*e);
                }
                for k in 2..ids.len() {
                    part.indices.extend_from_slice(&[ids[0], ids[k - 1], ids[k]]);
                }
            }
            _ => {}
        }
    }
    flush(&mut cur, &mut out);
    Ok(out)
}

// ------------------------------------------------------------------ command

/// Merge `src` object fields into `dst` (psets / quantities merge per set).
fn merge(dst: &mut Map<String, Json>, src: &Json) {
    let Some(src) = src.as_object() else { return };
    for (k, v) in src {
        if k == "match" {
            continue;
        }
        match (k.as_str(), dst.get_mut(k), v) {
            ("psets" | "quantities", Some(Json::Object(d)), Json::Object(s)) => {
                for (set, props) in s {
                    match (d.get_mut(set), props) {
                        (Some(Json::Object(dp)), Json::Object(sp)) => dp.extend(sp.clone()),
                        _ => {
                            d.insert(set.clone(), props.clone());
                        }
                    }
                }
            }
            _ => {
                dst.insert(k.clone(), v.clone());
            }
        }
    }
}

/// A temporary output file, removed unless committed.
struct TempFile(Option<PathBuf>);

impl TempFile {
    fn path(&self) -> &Path {
        self.0.as_deref().expect("not committed")
    }
    fn commit(mut self, to: &Path) -> Result<(), Fail> {
        let tmp = self.0.take().expect("not committed");
        ifcnext_write::atomic::commit(&tmp, to).map_err(|e| Fail { code: super::FailCode::Io, exit: 2, message: format!("cannot write {}: {e}", to.display()) })
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run(fmt: Format, input: &Path, output: &Path, meta: Option<&Path>, schema: Option<String>, units: Option<String>, input_units: Option<String>, up: Option<String>, class: Option<String>) -> R {
    let ext = input.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let objects = match ext.as_str() {
        "glb" | "gltf" => read_gltf(input)?,
        "obj" => read_obj(input)?,
        _ => return Err(bad(format!("unsupported input {:?}: use .glb, .gltf or .obj", input.display().to_string()))),
    };
    let mut side: Json = match meta {
        Some(p) => serde_json::from_slice(&std::fs::read(p)?).map_err(|e| bad(format!("{}: {e}", p.display())))?,
        None => json!({}),
    };
    if !side.is_object() {
        return Err(bad("the metadata sidecar must be a JSON object"));
    }
    if let Some(s) = schema {
        side["schema"] = json!(s);
    }
    if let Some(u) = units {
        side["units"] = json!(u);
    }
    if side.get("file_name").is_none() {
        side["file_name"] = json!(output.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    }
    if side.get("application").is_none() {
        side["application"] = json!("ifcnext write");
    }
    let opts = wj::options(&side).map_err(|e| bad(e.0))?;
    // source → IFC: up axis, then units
    let up = up.unwrap_or_else(|| "y".into()).to_ascii_lowercase();
    let mut conv: [f64; 16] = match up.as_str() {
        "y" => [1., 0., 0., 0., 0., 0., 1., 0., 0., -1., 0., 0., 0., 0., 0., 1.],
        "z" => IDENTITY,
        _ => return Err(bad("--up must be y or z")),
    };
    let in_m = match input_units.as_deref() {
        None => 1.0, // glTF is metres by definition; OBJ has no unit, metres assumed
        Some(u) => ifcnext_write::LengthUnit::parse(u).ok_or_else(|| bad(format!("unknown unit {u:?}")))?.metres(),
    };
    let k = in_m / opts.length_unit.metres();
    for v in conv.iter_mut().take(15) {
        *v *= k;
    }
    // written next to the output and moved into place only when complete
    let tmp = TempFile(Some(ifcnext_write::atomic::temp_path(output)));
    let file = std::fs::File::create(tmp.path()).map_err(|e| Fail { code: super::FailCode::Io, exit: 2, message: format!("cannot create {}: {e}", output.display()) })?;
    let mut s = Session::new(file, opts).map_err(|e| bad(e.0))?;
    let call = |s: &mut Session<std::fs::File>, op: &str, req: &Json, bin: &[u8]| s.call(op, req, bin).map_err(|e| bad(format!("{op}: {}", e.0)));
    // storeys, materials, types from the sidecar
    let mut storeys: Vec<(String, f64)> = vec![];
    for st in side.get("storeys").and_then(Json::as_array).cloned().unwrap_or_default() {
        call(&mut s, "storey", &st, &[])?;
        storeys.push((st.get("name").and_then(Json::as_str).unwrap_or("").to_string(), st.get("elevation").and_then(Json::as_f64).unwrap_or(0.0)));
    }
    if storeys.is_empty() {
        call(&mut s, "storey", &json!({"name": "Level 0", "elevation": 0}), &[])?;
        storeys.push(("Level 0".into(), 0.0));
    }
    storeys.sort_by(|a, b| a.1.total_cmp(&b.1));
    for m in side.get("materials").and_then(Json::as_array).cloned().unwrap_or_default() {
        call(&mut s, "material", &m, &[])?;
    }
    for t in side.get("types").and_then(Json::as_array).cloned().unwrap_or_default() {
        call(&mut s, "type", &t, &[])?;
    }
    let rules = side.get("elements").and_then(Json::as_array).cloned().unwrap_or_default();
    let default = side.get("default").cloned().unwrap_or(json!({}));
    let tol = 1e-3 / ifcnext_write::LengthUnit::parse(side.get("units").and_then(Json::as_str).unwrap_or("m")).map(|u| u.metres()).unwrap_or(1.0);
    let mut shared: HashMap<(usize, usize), u64> = HashMap::new();
    let mut materials_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let (mut n, mut tris) = (0u64, 0u64);
    for o in &objects {
        // element fields: default, matching rules, glTF extras
        let mut el: Map<String, Json> = Map::new();
        el.insert("class".into(), json!(class.clone().unwrap_or_else(|| "IfcBuildingElementProxy".into())));
        el.insert("name".into(), json!(o.name));
        let mut extra_props = Map::new();
        if let Some(Json::Object(x)) = &o.extras {
            // round trip of `ifcnext convert` GLB output: GlobalId name, type and name in extras
            if let Some(t) = x.get("type").and_then(Json::as_str).filter(|t| t.to_ascii_uppercase().starts_with("IFC")) {
                el.insert("class".into(), json!(t));
            }
            if let Some(nm) = x.get("name").and_then(Json::as_str) {
                el.insert("name".into(), json!(nm));
            }
            if ifcnext_write::guid::is_valid(&o.name) {
                el.insert("guid".into(), json!(o.name));
            }
        }
        merge(&mut el, &default);
        let shown = el.get("name").and_then(Json::as_str).unwrap_or("").to_string();
        for r in &rules {
            let pat = r.get("match").and_then(Json::as_str).unwrap_or("*");
            if wildcard(&o.name, pat) || wildcard(&shown, pat) {
                merge(&mut el, r);
            }
        }
        if let Some(Json::Object(x)) = &o.extras {
            if let Some(ifc) = x.get("ifc") {
                merge(&mut el, ifc);
            }
            for (k, v) in x {
                if !matches!(k.as_str(), "ifc" | "type" | "name" | "id") && (v.is_string() || v.is_number() || v.is_boolean()) {
                    extra_props.insert(k.clone(), v.clone());
                }
            }
        }
        if !extra_props.is_empty() {
            merge(&mut el, &json!({"psets": {"Extras": extra_props}}));
        }
        // geometry: keep the node transform as the placement when rigid,
        // otherwise bake it into the vertices
        let world = mat_mul(&conv, &o.matrix);
        let mut rigid_world = world;
        for c in 0..3 {
            for r in 0..3 {
                rigid_world[c * 4 + r] /= k;
            }
        }
        let placement = ifcnext_write::Placement::from_matrix(&rigid_world);
        let (bake, scale_only) = match placement {
            Some(_) => (None, k),
            None => (Some(world), 1.0),
        };
        let mut items = vec![];
        let mut min_z = f64::INFINITY;
        for p in &o.parts {
            if p.indices.is_empty() {
                continue;
            }
            for v in p.positions.chunks_exact(3) {
                min_z = min_z.min(transform(&world, [v[0], v[1], v[2]])[2]);
            }
            if let Some(m) = &p.material {
                if materials_seen.insert(m.clone()) {
                    call(&mut s, "material", &json!({"name": m, "color": p.color}), &[])?;
                }
                el.entry("material").or_insert(json!(m));
            }
            let key = p.share.filter(|_| bake.is_none());
            if let Some(id) = key.and_then(|k| shared.get(&k)) {
                items.push(*id);
                continue;
            }
            let mut bin = Vec::with_capacity(p.positions.len() * 8 + p.indices.len() * 4);
            for v in p.positions.chunks_exact(3) {
                let q = match &bake {
                    Some(m) => transform(m, [v[0], v[1], v[2]]),
                    None => [v[0] * scale_only, v[1] * scale_only, v[2] * scale_only],
                };
                q.iter().for_each(|x| bin.extend_from_slice(&x.to_le_bytes()));
            }
            p.indices.iter().for_each(|i| bin.extend_from_slice(&i.to_le_bytes()));
            let req = json!({"vertices": p.positions.len() / 3, "triangles": p.indices.len() / 3, "color": p.color});
            match s.call("mesh", &req, &bin) {
                Ok(r) => {
                    let id = r["item"].as_u64().unwrap_or(0);
                    tris += (p.indices.len() / 3) as u64;
                    if let Some(k) = key {
                        shared.insert(k, id);
                    }
                    items.push(id);
                }
                Err(e) if e.0.contains("no triangles") => {}
                Err(e) => return Err(bad(format!("{}: {}", o.name, e.0))),
            }
        }
        if items.is_empty() {
            continue;
        }
        if let Some(pl) = placement {
            // the origin is in IFC units already (conv includes the unit scale)
            el.insert("placement".into(), json!({"origin": pl.origin, "x_axis": pl.x_axis, "z_axis": pl.z_axis}));
        }
        if !el.contains_key("storey") || el.get("storey").and_then(Json::as_str) == Some("auto") {
            let st = storeys.iter().rev().find(|s| s.1 <= min_z + tol).or(storeys.first()).map(|s| s.0.clone()).unwrap_or_default();
            el.insert("storey".into(), json!(st));
        }
        el.insert("items".into(), json!(items));
        call(&mut s, "element", &Json::Object(el), &[])?;
        n += 1;
    }
    let sum = s.finish().map_err(|e| bad(e.0))?;
    drop(s);
    tmp.commit(output)?;
    let mut out = Out::new(fmt);
    if out.machine() {
        let mut v = wj::summary_json(&sum);
        v["file"] = json!(output.display().to_string());
        v["source_objects"] = json!(objects.len());
        out.doc(&v)?;
    } else {
        out.line(&format!(
            "wrote {}: {} elements, {} storeys, {} materials, {} geometry items, {} triangles, {} entities",
            output.display(),
            n,
            sum.storeys,
            sum.materials,
            sum.items,
            tris,
            sum.entities
        ))?;
        for w in &sum.warnings {
            out.line(&format!("warning: {w}"))?;
        }
    }
    out.w.flush()?;
    Ok(ExitCode::SUCCESS)
}
