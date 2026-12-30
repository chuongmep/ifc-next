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

use crate::cli::{Format, WriteArgs};
use crate::error::{CommandResult, Fail};
use crate::output::Out;
use ifcnext::math::V3;
use ifcnext::query::wildcard;
use ifcnext::tess::triangulate_indexed_face;
use ifcnext_write::atomic;
use ifcnext_write::json::{self as wj, Session};
use ifcnext_write::{LengthUnit, Placement, Summary};
use serde_json::{json, Map, Value as Json};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// One mesh piece in the source, in source coordinates.
#[derive(Clone)]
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

/// What a source file holds.
struct Source {
    objects: Vec<Object>,
    /// The files read next to it: the buffers of a glTF file, the materials of an OBJ file.
    files: Vec<PathBuf>,
    warnings: Vec<String>,
}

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

/// Whether `m` mirrors: a mesh worked through it has its faces inside out.
fn mirrors(m: &[f64; 16]) -> bool {
    let cross = [m[1] * m[6] - m[2] * m[5], m[2] * m[4] - m[0] * m[6], m[0] * m[5] - m[1] * m[4]];
    cross[0] * m[8] + cross[1] * m[9] + cross[2] * m[10] < 0.0
}

fn input_error(m: impl Into<String>) -> Fail {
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
            _ => return Err(input_error("invalid base64 in a glTF data URI")),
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

/// glTF constants (glTF 2.0 specification).
mod gl {
    /// `accessor.componentType`
    pub const BYTE: u64 = 5120;
    pub const UNSIGNED_BYTE: u64 = 5121;
    pub const SHORT: u64 = 5122;
    pub const UNSIGNED_SHORT: u64 = 5123;
    pub const UNSIGNED_INT: u64 = 5125;
    pub const FLOAT: u64 = 5126;
    /// `primitive.mode` (points and lines have no surface)
    pub const TRIANGLES: u64 = 4;
    pub const TRIANGLE_STRIP: u64 = 5;
    pub const TRIANGLE_FAN: u64 = 6;
    /// GLB container: magic, header length, chunk header length, chunk types
    pub const GLB_MAGIC: &[u8] = b"glTF";
    pub const GLB_HEADER: usize = 12;
    pub const GLB_CHUNK_HEADER: usize = 8;
    pub const GLB_CHUNK_JSON: usize = 0x4E4F_534A; // "JSON"
    pub const GLB_CHUNK_BIN: usize = 0x004E_4942; // "BIN\0"
}

/// Most values of an accessor without a bufferView (all zeros).
const MAX_ZERO_VALUES: usize = 1 << 24;

/// A buffer `uri` as a path: relative, inside the glTF file's folder (no
/// `..`, no root, no drive, no URL scheme), so a model cannot pull in the
/// bytes of any other file.
fn buffer_path(uri: &str) -> Result<&Path, Fail> {
    let p = Path::new(uri);
    let refuse = || input_error(format!("glTF buffer {uri:?}: only a relative path inside the file's folder (or a data: URI) is read"));
    if uri.is_empty() || uri.contains("://") || p.has_root() || p.is_absolute() {
        return Err(refuse());
    }
    if p.components().any(|c| !matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
        return Err(refuse());
    }
    Ok(p)
}

/// Deeper node hierarchies are taken for cycles.
const MAX_NODE_DEPTH: usize = 64;

/// The JSON and the binary chunk of a .glb file.
fn read_glb(data: &[u8]) -> Result<(Json, Option<Vec<u8>>), Fail> {
    if data.len() < gl::GLB_HEADER + gl::GLB_CHUNK_HEADER {
        return Err(input_error("truncated GLB"));
    }
    let u32_at = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
    let (mut off, mut doc, mut bin) = (gl::GLB_HEADER, None, None);
    while off + gl::GLB_CHUNK_HEADER <= data.len() {
        let (len, kind) = (u32_at(off), u32_at(off + 4));
        let body = data.get(off + gl::GLB_CHUNK_HEADER..off + gl::GLB_CHUNK_HEADER + len).ok_or_else(|| input_error("truncated GLB chunk"))?;
        match kind {
            gl::GLB_CHUNK_JSON => doc = Some(serde_json::from_slice(body).map_err(|e| input_error(format!("GLB JSON: {e}")))?),
            gl::GLB_CHUNK_BIN => bin = Some(body.to_vec()),
            _ => {}
        }
        off += gl::GLB_CHUNK_HEADER + len;
    }
    Ok((doc.ok_or_else(|| input_error("GLB has no JSON chunk"))?, bin))
}

/// The bytes of one value of component type `ty`.
fn component_size(ty: u64) -> Result<usize, Fail> {
    match ty {
        gl::BYTE | gl::UNSIGNED_BYTE => Ok(1),
        gl::SHORT | gl::UNSIGNED_SHORT => Ok(2),
        gl::UNSIGNED_INT | gl::FLOAT => Ok(4),
        _ => Err(input_error(format!("unsupported glTF component type {ty}"))),
    }
}

/// The value of component type `ty` in `b` ([`component_size`] bytes).
fn component_value(ty: u64, b: &[u8], normalized: bool) -> f64 {
    let norm = |max: f64| if normalized { max } else { 1.0 };
    match ty {
        gl::BYTE => b[0] as i8 as f64 / norm(127.0),
        gl::UNSIGNED_BYTE => b[0] as f64 / norm(255.0),
        gl::SHORT => i16::from_le_bytes([b[0], b[1]]) as f64 / norm(32767.0),
        gl::UNSIGNED_SHORT => u16::from_le_bytes([b[0], b[1]]) as f64 / norm(65535.0),
        gl::UNSIGNED_INT => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
        _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
    }
}

/// A parsed .gltf / .glb file with its buffers loaded.
struct GltfDoc {
    doc: Json,
    buffers: Vec<Vec<u8>>,
    /// The files of the buffers.
    files: Vec<PathBuf>,
}

impl GltfDoc {
    fn load(path: &Path) -> Result<GltfDoc, Fail> {
        let data = std::fs::read(path)?;
        let (doc, mut glb_bin) = if data.starts_with(gl::GLB_MAGIC) {
            read_glb(&data)?
        } else {
            (serde_json::from_slice(&data).map_err(|e| input_error(format!("glTF JSON: {e}")))?, None)
        };
        if let Some(ext) = doc.get("extensionsRequired").and_then(Json::as_array).and_then(|a| a.first()) {
            return Err(input_error(format!("glTF extension {ext} is required but not supported (export without compression)")));
        }
        let dir = path.parent().unwrap_or(Path::new("."));
        let mut buffers: Vec<Vec<u8>> = vec![];
        let mut files = vec![];
        for (i, b) in doc.get("buffers").and_then(Json::as_array).into_iter().flatten().enumerate() {
            buffers.push(match b.get("uri").and_then(Json::as_str) {
                None if i == 0 => glb_bin.take().ok_or_else(|| input_error("glTF buffer 0 has no data"))?,
                None => return Err(input_error(format!("glTF buffer {i} has no uri"))),
                Some(u) if u.starts_with("data:") => base64(u.split_once(',').map(|x| x.1).unwrap_or(""))?,
                Some(u) => {
                    let u = u.replace("%20", " ");
                    let file = dir.join(buffer_path(&u)?);
                    let bytes = std::fs::read(&file).map_err(|e| input_error(format!("glTF buffer {u}: {e}")))?;
                    files.push(file);
                    bytes
                }
            });
        }
        Ok(GltfDoc { doc, buffers, files })
    }

    /// Top-level array `k` (empty when absent).
    fn top_level_array(&self, k: &str) -> &[Json] {
        self.doc.get(k).and_then(Json::as_array).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The values of accessor `i` as f64 (normalised integers scaled to 0..1 / -1..1).
    fn accessor(&self, i: usize, want_vec3: bool) -> Result<Vec<f64>, Fail> {
        let a = self.top_level_array("accessors").get(i).ok_or_else(|| input_error(format!("glTF accessor {i} missing")))?;
        if a.get("sparse").is_some() {
            return Err(input_error("sparse glTF accessors are not supported"));
        }
        let count = a.get("count").and_then(Json::as_u64).unwrap_or(0);
        let ncomp = match a.get("type").and_then(Json::as_str) {
            Some("SCALAR") => 1,
            Some("VEC3") => 3,
            t => return Err(input_error(format!("unsupported glTF accessor type {t:?}"))),
        };
        if want_vec3 != (ncomp == 3) {
            return Err(input_error("glTF accessor has the wrong type"));
        }
        let ct = a.get("componentType").and_then(Json::as_u64).unwrap_or(0);
        let csize = component_size(ct)?;
        let too_big = || input_error(format!("glTF accessor {i}: count {count} does not fit its buffer"));
        let Some(vi) = a.get("bufferView").and_then(Json::as_u64) else {
            // no data: zeros (glTF 2.0 3.6.2.4), so nothing bounds `count` but a limit
            let n = usize::try_from(count).ok().and_then(|c| c.checked_mul(ncomp)).filter(|&n| n <= MAX_ZERO_VALUES).ok_or_else(too_big)?;
            return Ok(vec![0.0; n]);
        };
        let v = self.top_level_array("bufferViews").get(vi as usize).ok_or_else(|| input_error("glTF bufferView missing"))?;
        let buf = self.buffers.get(v.get("buffer").and_then(Json::as_u64).unwrap_or(0) as usize).ok_or_else(|| input_error("glTF buffer missing"))?;
        let offset = |x: &Json| usize::try_from(x.get("byteOffset").and_then(Json::as_u64).unwrap_or(0)).map_err(|_| too_big());
        let start = offset(v)?.checked_add(offset(a)?).ok_or_else(too_big)?;
        let elem = csize * ncomp;
        let stride = match v.get("byteStride").and_then(Json::as_u64) {
            None => elem,
            Some(s) => usize::try_from(s).ok().filter(|&s| s >= elem).ok_or_else(|| input_error(format!("glTF bufferView {vi}: byteStride {s} is smaller than an element ({elem} bytes)")))?,
        };
        // every element must lie in the buffer before anything is allocated
        let count = usize::try_from(count).map_err(|_| too_big())?;
        if count > 0 {
            let end = (count - 1).checked_mul(stride).and_then(|x| x.checked_add(start)).and_then(|x| x.checked_add(elem)).ok_or_else(too_big)?;
            if end > buf.len() {
                return Err(too_big());
            }
        }
        let normalized = a.get("normalized").and_then(Json::as_bool).unwrap_or(false);
        let mut out = Vec::with_capacity(count * ncomp);
        for k in 0..count {
            for c in 0..ncomp {
                let o = start + k * stride + c * csize;
                let b = buf.get(o..o + csize).ok_or_else(|| input_error("glTF accessor reads past its buffer"))?;
                out.push(component_value(ct, b, normalized));
            }
        }
        Ok(out)
    }

    /// The parts of mesh `mi`, decoded once into `cache` (shared by every node using it).
    fn mesh_parts(&self, mi: usize, cache: &mut HashMap<usize, Vec<Part>>) -> Result<Vec<Part>, Fail> {
        if let Some(p) = cache.get(&mi) {
            return Ok(p.clone());
        }
        let mesh = self.top_level_array("meshes").get(mi).ok_or_else(|| input_error(format!("glTF mesh {mi} missing")))?;
        let mut parts = vec![];
        for (pi, prim) in mesh.get("primitives").and_then(Json::as_array).into_iter().flatten().enumerate() {
            let mode = prim.get("mode").and_then(Json::as_u64).unwrap_or(gl::TRIANGLES);
            let Some(pos) = prim.pointer("/attributes/POSITION").and_then(Json::as_u64) else { continue };
            let positions = self.accessor(pos as usize, true)?;
            let n = positions.len() / 3;
            let seq: Vec<u32> = match prim.get("indices").and_then(Json::as_u64) {
                Some(ii) => self.accessor(ii as usize, false)?.into_iter().map(|x| x as u32).collect(),
                None => (0..n as u32).collect(),
            };
            let indices: Vec<u32> = match mode {
                gl::TRIANGLES => seq,
                gl::TRIANGLE_STRIP => (2..seq.len()).flat_map(|k| if k % 2 == 0 { [seq[k - 2], seq[k - 1], seq[k]] } else { [seq[k - 1], seq[k - 2], seq[k]] }).collect(),
                gl::TRIANGLE_FAN => (2..seq.len()).flat_map(|k| [seq[0], seq[k - 1], seq[k]]).collect(),
                _ => continue, // points and lines have no surface
            };
            let mat = prim.get("material").and_then(Json::as_u64).and_then(|m| self.top_level_array("materials").get(m as usize));
            let color = mat.and_then(|m| m.pointer("/pbrMetallicRoughness/baseColorFactor")).and_then(|c| wj::color(c).ok().flatten());
            let material = mat.and_then(|m| m.get("name")).and_then(Json::as_str).filter(|s| !s.is_empty()).map(str::to_string);
            parts.push(Part { positions, indices, color, material, share: Some((mi, pi)) });
        }
        cache.insert(mi, parts.clone());
        Ok(parts)
    }

    /// The nodes to start from: the default scene's, else every node that is nobody's child.
    fn roots(&self) -> Vec<usize> {
        let index = |x: &Json| x.as_u64().map(|x| x as usize);
        let scene = self.doc.get("scene").and_then(Json::as_u64).unwrap_or(0) as usize;
        match self.top_level_array("scenes").get(scene) {
            Some(sc) => sc.get("nodes").and_then(Json::as_array).into_iter().flatten().filter_map(index).collect(),
            None => {
                let nodes = self.top_level_array("nodes");
                let children: HashSet<usize> = nodes.iter().flat_map(|n| n.get("children").and_then(Json::as_array).into_iter().flatten().filter_map(index)).collect();
                (0..nodes.len()).filter(|i| !children.contains(i)).collect()
            }
        }
    }

    /// Every node with a mesh, depth first from the roots, with its world matrix.
    fn objects(&self) -> Result<Vec<Object>, Fail> {
        let mut out = vec![];
        let mut meshes = HashMap::new();
        let mut seen = HashSet::new();
        let mut stack: Vec<(usize, [f64; 16], usize)> = self.roots().into_iter().rev().map(|r| (r, IDENTITY, 0)).collect();
        while let Some((ni, parent, depth)) = stack.pop() {
            let n = self.top_level_array("nodes").get(ni).ok_or_else(|| input_error(format!("glTF node {ni} missing")))?;
            if depth > MAX_NODE_DEPTH {
                return Err(input_error("glTF node hierarchy is too deep (cycle?)"));
            }
            // glTF nodes form trees; shared children would be read once per path to them
            if !seen.insert(ni) {
                return Err(input_error(format!("glTF node {ni} has more than one parent")));
            }
            let m = mat_mul(&parent, &node_matrix(n));
            if let Some(mi) = n.get("mesh").and_then(Json::as_u64) {
                let mesh_name = self.top_level_array("meshes").get(mi as usize).and_then(|x| x.get("name")).and_then(Json::as_str);
                let name = n.get("name").and_then(Json::as_str).or(mesh_name).map(str::to_string).unwrap_or_else(|| format!("Node {ni}"));
                out.push(Object { name, matrix: m, parts: self.mesh_parts(mi as usize, &mut meshes)?, extras: n.get("extras").cloned() });
            }
            for c in n.get("children").and_then(Json::as_array).into_iter().flatten().rev() {
                if let Some(c) = c.as_u64() {
                    stack.push((c as usize, m, depth + 1));
                }
            }
        }
        Ok(out)
    }
}

/// A node's local matrix: `matrix`, else translation × rotation × scale.
fn node_matrix(n: &Json) -> [f64; 16] {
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
}

fn read_gltf(path: &Path) -> Result<Source, Fail> {
    let doc = GltfDoc::load(path)?;
    Ok(Source { objects: doc.objects()?, files: doc.files, warnings: vec![] })
}

// ------------------------------------------------------------------ OBJ

/// The text of `bytes`, and whether it is UTF-8. OBJ files name no encoding: any other is
/// read as Latin-1, where each byte is a character, so that at most some names are wrong.
fn obj_text(bytes: Vec<u8>) -> (String, bool) {
    match String::from_utf8(bytes) {
        Ok(text) => (text, true),
        Err(e) => (e.as_bytes().iter().map(|&b| b as char).collect(), false),
    }
}

/// The lines of an OBJ file with their numbers; a `\` at the end of a line goes on with the next.
fn obj_lines(text: &str) -> Vec<(usize, Cow<'_, str>)> {
    let mut out: Vec<(usize, Cow<str>)> = vec![];
    let mut open = false;
    for (i, line) in text.lines().enumerate() {
        let (part, goes_on) = match line.trim_end().strip_suffix('\\') {
            Some(part) => (part, true),
            None => (line, false),
        };
        match out.last_mut().filter(|_| open) {
            Some((_, whole)) => {
                let whole = whole.to_mut();
                whole.push(' ');
                whole.push_str(part);
            }
            None => out.push((i + 1, Cow::Borrowed(part))),
        }
        open = goes_on;
    }
    out
}

fn read_mtl(path: &Path, colors: &mut HashMap<String, [f64; 4]>) -> std::io::Result<()> {
    let (text, _) = obj_text(std::fs::read(path)?);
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
    Ok(())
}

/// The object being read, and the number of each source vertex in each of
/// its parts: (part, source vertex) -> part vertex. Each material part is a
/// mesh of its own.
struct OpenObject {
    object: Object,
    vertex_ids: HashMap<(usize, u32), u32>,
}

impl OpenObject {
    fn new(name: String) -> OpenObject {
        OpenObject { object: Object { name, matrix: IDENTITY, parts: vec![], extras: None }, vertex_ids: HashMap::new() }
    }
}

/// What has been read of an OBJ file.
struct ObjReader<'a> {
    path: &'a Path,
    /// The colours of its materials.
    colors: HashMap<String, [f64; 4]>,
    vertices: Vec<[f64; 3]>,
    material: Option<String>,
    open: Option<OpenObject>,
    objects: Vec<Object>,
}

impl ObjReader<'_> {
    /// An error in line `line` of the file.
    fn error(&self, line: usize, what: impl std::fmt::Display) -> Fail {
        input_error(format!("{}:{line}: {what}", self.path.display()))
    }

    fn add_vertex(&mut self, line: usize, words: std::str::SplitWhitespace) -> Result<(), Fail> {
        let v: Vec<f64> = words.take(3).filter_map(|x| x.parse().ok()).collect();
        let [x, y, z] = v[..] else { return Err(self.error(line, "bad vertex")) };
        self.vertices.push([x, y, z]);
        Ok(())
    }

    /// Add a face (`f 1/1 2/2 3/3`) to the open object, as triangles.
    fn add_face(&mut self, line: usize, words: std::str::SplitWhitespace) -> Result<(), Fail> {
        let mut corners = vec![];
        for word in words {
            let i: i64 = word.split('/').next().and_then(|x| x.parse().ok()).ok_or_else(|| self.error(line, "bad face"))?;
            // from 1, or back from the last vertex
            let vertex = if i < 0 { self.vertices.len() as i64 + i } else { i - 1 };
            if vertex < 0 || vertex as usize >= self.vertices.len() {
                return Err(self.error(line, format!("face index {i} out of range")));
            }
            corners.push(vertex as u32);
        }
        let path = self.path;
        // a face before any object: the file is the object
        let open = self.open.get_or_insert_with(|| OpenObject::new(path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()));
        let pi = part_with_material(&mut open.object, &self.material, &self.colors);
        let part = &mut open.object.parts[pi];
        let mut ids = Vec::with_capacity(corners.len());
        for vertex in corners {
            let id = open.vertex_ids.entry((pi, vertex)).or_insert_with(|| {
                part.positions.extend_from_slice(&self.vertices[vertex as usize]);
                (part.positions.len() / 3 - 1) as u32
            });
            ids.push(*id);
        }
        // the corners of a face may go in and out: no fan from the first one
        let at = |i: u32| V3 { x: part.positions[i as usize * 3], y: part.positions[i as usize * 3 + 1], z: part.positions[i as usize * 3 + 2] };
        let corners: Vec<V3> = ids.iter().map(|&i| at(i)).collect();
        let ring: Vec<u32> = (0..ids.len() as u32).collect();
        let mut triangles = vec![];
        triangulate_indexed_face(&corners, &ring, &mut triangles);
        part.indices.extend(triangles.iter().flatten().map(|&i| ids[i as usize]));
        Ok(())
    }

    /// The open object is read: kept, if it has a face.
    fn finish_object(&mut self) {
        if let Some(open) = self.open.take() {
            if open.object.parts.iter().any(|p| !p.indices.is_empty()) {
                self.objects.push(open.object);
            }
        }
    }
}

/// The part of `object` with `material`, added if it has none.
fn part_with_material(object: &mut Object, material: &Option<String>, colors: &HashMap<String, [f64; 4]>) -> usize {
    if let Some(i) = object.parts.iter().position(|p| p.material == *material) {
        return i;
    }
    let color = material.as_ref().and_then(|m| colors.get(m).copied());
    object.parts.push(Part { positions: vec![], indices: vec![], color, material: material.clone(), share: None });
    object.parts.len() - 1
}

fn read_obj(path: &Path) -> Result<Source, Fail> {
    let (text, utf8) = obj_text(std::fs::read(path)?);
    let mut warnings = vec![];
    if !utf8 {
        warnings.push(format!("{} is not UTF-8: its names are read as Latin-1", path.display()));
    }
    let lines = obj_lines(&text);
    let by_object = lines.iter().any(|(_, l)| l.starts_with("o "));
    let split = if by_object { "o" } else { "g" };
    let mut colors = HashMap::new();
    let dir = path.parent().unwrap_or(Path::new("."));
    let files: Vec<PathBuf> = lines.iter().filter_map(|(_, l)| l.strip_prefix("mtllib ")).map(|f| dir.join(f.trim())).collect();
    for f in &files {
        if let Err(e) = read_mtl(f, &mut colors) {
            warnings.push(format!("the material file {} cannot be read, so its materials have no colour: {e}", f.display()));
        }
    }
    let mut reader = ObjReader { path, colors, vertices: vec![], material: None, open: None, objects: vec![] };
    for (number, line) in &lines {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("v") => reader.add_vertex(*number, words)?,
            Some(k) if k == split => {
                reader.finish_object();
                reader.open = Some(OpenObject::new(line.trim_start()[k.len()..].trim().to_string()));
            }
            Some("usemtl") => reader.material = Some(line.trim_start()[6..].trim().to_string()),
            Some("f") => reader.add_face(*number, words)?,
            _ => {}
        }
    }
    reader.finish_object();
    Ok(Source { objects: reader.objects, files, warnings })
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

pub fn run(fmt: Format, a: WriteArgs) -> CommandResult {
    let Source { objects, files, mut warnings } = read_source(&a.input)?;
    for read in [&a.input].into_iter().chain(&a.meta).chain(&files) {
        crate::cmd::not_the_input(read, &a.output)?;
    }
    let sidecar = read_sidecar(&a)?;
    warnings.extend(wj::unread_sidecar(&sidecar));
    let options = wj::options(&sidecar).map_err(|e| input_error(e.message))?;
    let conversion = Conversion::new(a.up.as_deref(), a.input_units.as_deref(), options.length_unit)?;
    // written next to the output and moved into place only when complete
    let cannot = |what: &str, e: std::io::Error| Fail::io(format!("cannot {what} {}: {e}", a.output.display()), &e);
    let tmp = atomic::TempFile::new(&a.output);
    let file = atomic::create(tmp.path(), &a.output).map_err(|e| cannot("create", e))?;
    let session = Session::new(file, options).map_err(|e| input_error(e.message))?;
    let mut writer = IfcWriter::new(session, &sidecar, a.class.as_deref(), conversion)?;
    for object in &objects {
        writer.write_object(object)?;
    }
    warnings.extend(writer.unused_rules());
    let IfcWriter { mut session, elements, triangles, .. } = writer;
    if elements == 0 {
        warnings.push(format!("{} has no object with faces: the IFC file has no elements", a.input.display()));
    }
    let mut summary = session.finish().map_err(|e| input_error(e.message))?;
    summary.warnings.splice(0..0, warnings);
    drop(session);
    atomic::commit(tmp.path(), &a.output).map_err(|e| cannot("write", e))?;
    let mut out = Out::new(fmt);
    if out.machine() {
        let mut v = wj::summary_json(&summary);
        v["file"] = json!(a.output.display().to_string());
        v["source_objects"] = json!(objects.len());
        out.doc(&v)?;
    } else {
        let Summary { storeys, materials, items, entities, .. } = &summary;
        out.line(&format!("wrote {}: {elements} elements, {storeys} storeys, {materials} materials, {items} geometry items, {triangles} triangles, {entities} entities", a.output.display()))?;
        for w in &summary.warnings {
            out.line(&format!("warning: {w}"))?;
        }
    }
    out.w.flush()?;
    Ok(ExitCode::SUCCESS)
}

/// The source file, by its extension.
fn read_source(input: &Path) -> Result<Source, Fail> {
    let ext = input.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "glb" | "gltf" => read_gltf(input),
        "obj" => read_obj(input),
        _ => Err(input_error(format!("unsupported input {:?}: use .glb, .gltf or .obj", input.display().to_string()))),
    }
}

/// The metadata sidecar (empty without one), with what the flags say instead.
fn read_sidecar(a: &WriteArgs) -> Result<Json, Fail> {
    let mut sidecar: Json = match &a.meta {
        Some(p) => serde_json::from_slice(&std::fs::read(p)?).map_err(|e| input_error(format!("{}: {e}", p.display())))?,
        None => json!({}),
    };
    if !sidecar.is_object() {
        return Err(input_error("the metadata sidecar must be a JSON object"));
    }
    for key in SIDECAR_LISTS {
        if sidecar.get(key).is_some_and(|v| !v.is_array() && !v.is_null()) {
            return Err(input_error(format!("--meta: {key:?} is a list, e.g. [{{..}}]")));
        }
    }
    if let Some(s) = &a.schema {
        sidecar["schema"] = json!(s);
    }
    if let Some(u) = &a.units {
        sidecar["units"] = json!(u);
    }
    if sidecar.get("file_name").is_none() {
        sidecar["file_name"] = json!(a.output.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    }
    if sidecar.get("application").is_none() {
        sidecar["application"] = json!("ifcnext write");
    }
    Ok(sidecar)
}

/// The keys of the sidecar that are lists of objects.
const SIDECAR_LISTS: [&str; 4] = ["storeys", "materials", "types", "elements"];

/// The list `key` of the sidecar (empty when absent).
fn sidecar_list<'a>(sidecar: &'a Json, key: &str) -> &'a [Json] {
    sidecar.get(key).and_then(Json::as_array).map_or(&[], Vec::as_slice)
}

/// From source coordinates to IFC's: Z up, in the units of the IFC file.
struct Conversion {
    matrix: [f64; 16],
    /// The unit scale of `matrix`.
    scale: f64,
}

impl Conversion {
    fn new(up: Option<&str>, input_units: Option<&str>, unit: LengthUnit) -> Result<Conversion, Fail> {
        let mut matrix = match up.unwrap_or("y").to_ascii_lowercase().as_str() {
            "y" => [1., 0., 0., 0., 0., 0., 1., 0., 0., -1., 0., 0., 0., 0., 0., 1.],
            "z" => IDENTITY,
            _ => return Err(input_error("--up must be y or z")),
        };
        let input_metres = match input_units {
            None => 1.0, // glTF is metres by definition; OBJ has no unit, metres assumed
            Some(u) => LengthUnit::parse(u).ok_or_else(|| input_error(format!("unknown unit {u:?}")))?.metres(),
        };
        let scale = input_metres / unit.metres();
        for v in matrix.iter_mut().take(15) {
            *v *= scale;
        }
        Ok(Conversion { matrix, scale })
    }

    /// How an object with the matrix `world` is written: where it stands and
    /// what is done to its vertices. A rigid matrix is kept as the placement,
    /// any other is worked into the vertices.
    fn place(&self, world: &[f64; 16]) -> (Option<Placement>, VertexTransform) {
        let mut rigid = *world;
        for column in 0..3 {
            for row in 0..3 {
                rigid[column * 4 + row] /= self.scale;
            }
        }
        match Placement::from_matrix(&rigid) {
            Some(placement) => (Some(placement), VertexTransform::Scale(self.scale)),
            None => (None, VertexTransform::Matrix(*world)),
        }
    }
}

/// What is done to the vertices of an object.
enum VertexTransform {
    Scale(f64),
    Matrix([f64; 16]),
}

impl VertexTransform {
    fn apply(&self, v: [f64; 3]) -> [f64; 3] {
        match self {
            VertexTransform::Scale(k) => [v[0] * k, v[1] * k, v[2] * k],
            VertexTransform::Matrix(m) => transform(m, v),
        }
    }

    /// The corners of a triangle, in the order that keeps its outside outside.
    fn corners(&self, t: [u32; 3]) -> [u32; 3] {
        match self {
            VertexTransform::Matrix(m) if mirrors(m) => [t[0], t[2], t[1]],
            _ => t,
        }
    }
}

/// The names a rule of the sidecar is for (all of them when it does not say).
fn rule_pattern(rule: &Json) -> &str {
    rule.get("match").and_then(Json::as_str).unwrap_or("*")
}

struct Storey {
    name: String,
    elevation: f64,
}

/// Writes the objects of the source as IFC elements, and counts them.
struct IfcWriter<'a> {
    session: Session<File>,
    conversion: Conversion,
    /// The class of an element nothing else gives one.
    class: &'a str,
    /// The sidecar's fields for every element, and for those its rules match.
    default: &'a Json,
    rules: &'a [Json],
    /// Whether each of the rules matched an object.
    used: Vec<bool>,
    /// Lowest first.
    storeys: Vec<Storey>,
    /// 1 mm, in the units of the file: an element this far below a storey is on it.
    tolerance: f64,
    /// The geometry items written, by source mesh piece.
    shared_items: HashMap<(usize, usize), u64>,
    materials: HashSet<String>,
    elements: u64,
    triangles: u64,
}

impl<'a> IfcWriter<'a> {
    /// Writes the storeys, materials and types of the sidecar.
    fn new(mut session: Session<File>, sidecar: &'a Json, class: Option<&'a str>, conversion: Conversion) -> Result<IfcWriter<'a>, Fail> {
        let mut storeys: Vec<Storey> = vec![];
        for st in sidecar_list(sidecar, "storeys") {
            call(&mut session, "storey", st)?;
            storeys.push(Storey { name: st.get("name").and_then(Json::as_str).unwrap_or("").to_string(), elevation: st.get("elevation").and_then(Json::as_f64).unwrap_or(0.0) });
        }
        if storeys.is_empty() {
            call(&mut session, "storey", &json!({"name": "Level 0", "elevation": 0}))?;
            storeys.push(Storey { name: "Level 0".into(), elevation: 0.0 });
        }
        storeys.sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
        for (key, op) in [("materials", "material"), ("types", "type")] {
            for definition in sidecar_list(sidecar, key) {
                call(&mut session, op, definition)?;
            }
        }
        Ok(IfcWriter {
            session,
            conversion,
            class: class.unwrap_or("IfcBuildingElementProxy"),
            default: sidecar.get("default").unwrap_or(&Json::Null),
            rules: sidecar_list(sidecar, "elements"),
            used: vec![false; sidecar_list(sidecar, "elements").len()],
            storeys,
            tolerance: 1e-3 / LengthUnit::parse(sidecar.get("units").and_then(Json::as_str).unwrap_or("m")).map(|u| u.metres()).unwrap_or(1.0),
            shared_items: HashMap::new(),
            materials: HashSet::new(),
            elements: 0,
            triangles: 0,
        })
    }

    /// Write `object` as one element; nothing when it has no triangles.
    fn write_object(&mut self, object: &Object) -> Result<(), Fail> {
        let mut element = self.element_fields(object);
        let world = mat_mul(&self.conversion.matrix, &object.matrix);
        let (placement, vertices) = self.conversion.place(&world);
        let mut items = vec![];
        for part in object.parts.iter().filter(|p| !p.indices.is_empty()) {
            if let Some(m) = &part.material {
                if self.materials.insert(m.clone()) {
                    call(&mut self.session, "material", &json!({"name": m, "color": part.color}))?;
                }
                element.entry("material").or_insert(json!(m));
            }
            items.extend(self.write_part(&object.name, part, &vertices)?);
        }
        if items.is_empty() {
            return Ok(());
        }
        if let Some(p) = placement {
            // the origin is in IFC units already (the conversion includes the unit scale)
            element.insert("placement".into(), json!({"origin": p.origin, "x_axis": p.x_axis, "z_axis": p.z_axis}));
        }
        if !element.contains_key("storey") || element.get("storey").and_then(Json::as_str) == Some("auto") {
            element.insert("storey".into(), json!(self.storey_at(lowest_point(object, &world))));
        }
        element.insert("items".into(), json!(items));
        call(&mut self.session, "element", &Json::Object(element))?;
        self.elements += 1;
        Ok(())
    }

    /// The fields of the element for `object`: the sidecar's default, then
    /// its matching rules, then the glTF extras.
    fn element_fields(&mut self, object: &Object) -> Map<String, Json> {
        let mut element: Map<String, Json> = Map::new();
        element.insert("class".into(), json!(self.class));
        element.insert("name".into(), json!(object.name));
        let extras = object.extras.as_ref().and_then(Json::as_object);
        if let Some(x) = extras {
            // round trip of `ifcnext convert` GLB output: GlobalId name, type and name in extras
            if let Some(t) = x.get("type").and_then(Json::as_str).filter(|t| t.to_ascii_uppercase().starts_with("IFC")) {
                element.insert("class".into(), json!(t));
            }
            if let Some(name) = x.get("name").and_then(Json::as_str) {
                element.insert("name".into(), json!(name));
            }
            if ifcnext_write::guid::is_valid(&object.name) {
                element.insert("guid".into(), json!(object.name));
            }
        }
        merge(&mut element, self.default);
        let name = element.get("name").and_then(Json::as_str).unwrap_or("").to_string();
        for (rule, used) in self.rules.iter().zip(&mut self.used) {
            let pattern = rule_pattern(rule);
            if wildcard(&object.name, pattern) || wildcard(&name, pattern) {
                *used = true;
                merge(&mut element, rule);
            }
        }
        if let Some(x) = extras {
            merge_extras(&mut element, x);
        }
        element
    }

    /// A warning for each rule of the sidecar that matched no object.
    fn unused_rules(&self) -> Vec<String> {
        let unused = self.rules.iter().zip(&self.used).enumerate().filter(|(_, (_, used))| !**used);
        unused.map(|(i, (rule, _))| format!("--meta: elements[{i}]: no object has a name like {:?}", rule_pattern(rule))).collect()
    }

    /// The item of `part`, written unless the same mesh piece was before;
    /// `None` when it has no triangles with an area.
    fn write_part(&mut self, object_name: &str, part: &Part, vertices: &VertexTransform) -> Result<Option<u64>, Fail> {
        // vertices changed for one object cannot be shared with others
        let share = part.share.filter(|_| matches!(vertices, VertexTransform::Scale(_)));
        if let Some(id) = share.and_then(|key| self.shared_items.get(&key)) {
            return Ok(Some(*id));
        }
        let mut bin = Vec::with_capacity(part.positions.len() * 8 + part.indices.len() * 4);
        for v in part.positions.chunks_exact(3) {
            vertices.apply([v[0], v[1], v[2]]).iter().for_each(|x| bin.extend_from_slice(&x.to_le_bytes()));
        }
        for t in part.indices.chunks_exact(3) {
            vertices.corners([t[0], t[1], t[2]]).iter().for_each(|i| bin.extend_from_slice(&i.to_le_bytes()));
        }
        let request = json!({"vertices": part.positions.len() / 3, "triangles": part.indices.len() / 3, "color": part.color});
        let reply = match self.session.call("mesh", &request, &bin) {
            Ok(reply) => reply,
            Err(e) if e.message.contains("no triangles") => return Ok(None),
            Err(e) => return Err(input_error(format!("{object_name}: {e}"))),
        };
        let id = reply["item"].as_u64().unwrap_or(0);
        self.triangles += (part.indices.len() / 3) as u64;
        if let Some(key) = share {
            self.shared_items.insert(key, id);
        }
        Ok(Some(id))
    }

    /// The highest storey at or below `z`, else the lowest one.
    fn storey_at(&self, z: f64) -> &str {
        self.storeys.iter().rev().find(|s| s.elevation <= z + self.tolerance).or(self.storeys.first()).map_or("", |s| &s.name)
    }
}

/// Run a writer operation that takes no bytes.
fn call(session: &mut Session<File>, op: &str, request: &Json) -> Result<(), Fail> {
    session.call(op, request, &[]).map(drop).map_err(|e| input_error(format!("{op}: {e}")))
}

/// Merge glTF extras into `element`: `ifc` holds element fields, the other
/// plain values become the property set `Extras`.
fn merge_extras(element: &mut Map<String, Json>, extras: &Map<String, Json>) {
    if let Some(ifc) = extras.get("ifc") {
        merge(element, ifc);
    }
    let is_property = |k: &str, v: &Json| !matches!(k, "ifc" | "type" | "name" | "id") && (v.is_string() || v.is_number() || v.is_boolean());
    let properties: Map<String, Json> = extras.iter().filter(|(k, v)| is_property(k, v)).map(|(k, v)| (k.clone(), v.clone())).collect();
    if !properties.is_empty() {
        merge(element, &json!({"psets": {"Extras": properties}}));
    }
}

/// The lowest height of `object` once it is placed by `world`.
fn lowest_point(object: &Object, world: &[f64; 16]) -> f64 {
    let mut lowest = f64::INFINITY;
    for part in object.parts.iter().filter(|p| !p.indices.is_empty()) {
        for v in part.positions.chunks_exact(3) {
            lowest = lowest.min(transform(world, [v[0], v[1], v[2]])[2]);
        }
    }
    lowest
}
