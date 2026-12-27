//! Writers for OBJ (+MTL), binary STL and glTF binary (GLB).

use crate::geom::{default_color, mime, Finish, Picture, Rgba, Shape, Texture};
use crate::math::{v3, Transform, V3};
use crate::mesh::Mesh;
use crate::meta::json_str;
use std::borrow::Cow;
use std::io::{self, Seek, SeekFrom, Write};
use std::sync::Arc;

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
    /// Object-to-export transform of a shape: placement, unit scale, offset and axis swap.
    pub fn world(&self, s: &Shape) -> Transform {
        let mut t = Transform::translate(-self.offset).mul(&Transform::scale(self.scale)).mul(&s.placement);
        if self.y_up {
            // (x, y, z) -> (x, z, -y)
            let r = Transform { x: V3::X, y: -V3::Z, z: V3::Y, t: V3::ZERO };
            t = r.mul(&t);
        }
        t
    }
}

/// Running bounding box of shapes in metres (Z-up), e.g. to centre an export
/// that is written in batches.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bounds {
    lo: V3,
    hi: V3,
    any: bool,
}

impl Bounds {
    /// Grow the box by a shape placed in the world (`scale`: metres per model unit).
    pub fn add(&mut self, s: &Shape, scale: f64) {
        let t = Transform::scale(scale).mul(&s.placement);
        for p in &s.parts {
            if let Some((a, b)) = p.resolved().bbox() {
                // all eight corners: a rotated placement moves the extremes
                for k in 0..8 {
                    let c = v3(if k & 1 == 0 { a.x } else { b.x }, if k & 2 == 0 { a.y } else { b.y }, if k & 4 == 0 { a.z } else { b.z });
                    let w = t.point(c);
                    if self.any {
                        self.lo = self.lo.min(w);
                        self.hi = self.hi.max(w);
                    } else {
                        (self.lo, self.hi, self.any) = (w, w, true);
                    }
                }
            }
        }
    }

    /// Centre of the box, or `None` when no shape had geometry.
    pub fn center(&self) -> Option<V3> {
        self.any.then(|| (self.lo + self.hi) * 0.5)
    }
}

/// Bounding-box centre of all shapes in metres (Z-up), for `offset` (origin when empty).
pub fn center(shapes: &[Shape], scale: f64) -> V3 {
    let mut b = Bounds::default();
    for s in shapes {
        b.add(s, scale);
    }
    b.center().unwrap_or(V3::ZERO)
}

/// The colour a part is drawn with: its style colour, or the default for its type.
pub fn color_of(c: Option<Rgba>, ty: &str) -> Rgba {
    c.unwrap_or_else(|| default_color(ty))
}

/// The parts of a shape in export coordinates, each with the colour it is drawn with.
fn world_parts<'s>(o: &ExportOptions, s: &'s Shape) -> impl Iterator<Item = (Rgba, Mesh)> + 's {
    let tf = o.world(s);
    s.parts.iter().map(move |p| (color_of(p.color, &s.ty), p.resolved().into_owned().transformed(&tf)))
}

/// Material key: the colour quantised to 8 bits per channel, which is all
/// the precision an OBJ material name carries.
type ColorKey = [u8; 4];

fn color_key(c: Rgba) -> ColorKey {
    c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// What a glTF material shows: a colour, the finish of its style, and a texture.
#[derive(Clone)]
struct Paint {
    color: Rgba,
    finish: Option<Arc<Finish>>,
    texture: Option<Arc<Texture>>,
}

/// The [`color_key`], and the places of the finish and the texture: equal ones share it.
type MatKey = (ColorKey, usize, usize);

impl Paint {
    fn key(&self) -> MatKey {
        (color_key(self.color), self.finish.as_ref().map_or(0, |f| Arc::as_ptr(f) as usize), self.texture.as_ref().map_or(0, |t| Arc::as_ptr(t) as usize))
    }
    /// The material; `texture`: the index of its texture in the file.
    fn json(&self, texture: Option<usize>) -> String {
        let (mut c, finish) = (self.color, self.finish.as_deref());
        let mut picture = String::new();
        if let Some(i) = texture {
            // glTF multiplies the picture with the colour: it has colours of its own
            c = [1.0, 1.0, 1.0, c[3]];
            picture = format!(r#""baseColorTexture":{{"index":{i}}},"#);
        }
        let blend = c[3] < 1.0 || self.texture.as_ref().is_some_and(|t| t.picture.has_alpha());
        let name = finish.and_then(|f| f.name.as_deref()).map(|n| format!(r#""name":{},"#, json_str(n))).unwrap_or_default();
        let roughness = finish.and_then(|f| f.roughness).unwrap_or(1.0);
        format!(
            r#"{{{name}"pbrMetallicRoughness":{{{picture}"baseColorFactor":[{},{},{},{}],"metallicFactor":0,"roughnessFactor":{roughness}}},"doubleSided":true{}}}"#,
            c[0], c[1], c[2], c[3], if blend { r#","alphaMode":"BLEND""# } else { "" }
        )
    }
}

/// The name of a file in a model as a URI reference: a path of Windows has other slashes, and what a URI
/// cannot have is percent-encoded. One that is a URL already stays as it is.
fn uri_reference(name: &str) -> String {
    let name = if name.contains("://") || name.starts_with("data:") { name.to_string() } else { name.replace('\\', "/") };
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn mat_name(k: ColorKey) -> String {
    format!("m{:02x}{:02x}{:02x}{:02x}", k[0], k[1], k[2], k[3])
}

/// Materials in first-use order, one per [`MatKey`]: equal finishes in colours closer than
/// 1/255 share a material (the first one seen gives its exact value).
#[derive(Default)]
struct MaterialTable {
    paints: Vec<Paint>,
    index: crate::FxMap<MatKey, usize>,
}

impl MaterialTable {
    /// Index of the material for `p`, added if new.
    fn index(&mut self, p: &Paint) -> usize {
        *self.index.entry(p.key()).or_insert_with(|| {
            self.paints.push(p.clone());
            self.paints.len() - 1
        })
    }
    /// OBJ / MTL name of material `i`.
    fn name(&self, i: usize) -> String {
        mat_name(color_key(self.paints[i].color))
    }
    /// The colour of each material, in index order.
    fn colors(&self) -> impl Iterator<Item = Rgba> + '_ {
        self.paints.iter().map(|p| p.color)
    }
}

/// A coordinate as OBJ has it. Text has no 32-bit limit: to a micrometre however far from
/// the origin, and finer where 32 bits are (below 8 m).
struct ObjNumber(f64);

impl std::fmt::Display for ObjNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.abs() < 8.0 {
            return write!(f, "{}", self.0 as f32);
        }
        write!(f, "{}", (self.0 * 1e6).round() / 1e6)
    }
}

/// Streaming Wavefront OBJ writer: shapes are written as they come.
pub struct ObjWriter<W: Write, M: Write> {
    out: W,
    mtl: M,
    o: ExportOptions,
    mats: MaterialTable,
    base: usize,
}

impl<W: Write, M: Write> ObjWriter<W, M> {
    /// Start an OBJ stream on `out` that references the material library `mtl_name`; materials are written to `mtl` by [`ObjWriter::finish`].
    pub fn new(mut out: W, mtl: M, mtl_name: &str, o: &ExportOptions) -> io::Result<Self> {
        writeln!(out, "# ifcnext\nmtllib {mtl_name}")?;
        Ok(ObjWriter { out, mtl, o: o.clone(), mats: MaterialTable::default(), base: 1 })
    }
    /// Append a shape as an OBJ group (named by GlobalId, or `id<n>` without one), in world coordinates, with one material per part colour.
    pub fn add(&mut self, s: &Shape) -> io::Result<()> {
        writeln!(self.out, "g {}", if s.guid.is_empty() { format!("id{}", s.id) } else { s.guid.clone() })?;
        for (c, m) in world_parts(&self.o, &s.by_colour()) {
            let mi = self.mats.index(&Paint { color: c, finish: None, texture: None });
            writeln!(self.out, "usemtl {}", self.mats.name(mi))?;
            for v in &m.pos {
                writeln!(self.out, "v {} {} {}", ObjNumber(v.x), ObjNumber(v.y), ObjNumber(v.z))?;
            }
            for t in &m.tri {
                writeln!(self.out, "f {} {} {}", t[0] as usize + self.base, t[1] as usize + self.base, t[2] as usize + self.base)?;
            }
            self.base += m.pos.len();
        }
        Ok(())
    }
    /// Write the collected materials to the MTL stream and return both streams.
    pub fn finish(mut self) -> io::Result<(W, M)> {
        for (i, c) in self.mats.colors().enumerate() {
            writeln!(self.mtl, "newmtl {}\nKd {} {} {}\nKa 0 0 0\nd {}\n", self.mats.name(i), c[0], c[1], c[2], c[3])?;
        }
        Ok((self.out, self.mtl))
    }
}

/// Write Wavefront OBJ; materials go to `mtl` (referenced as `mtl_name`).
pub fn write_obj(shapes: &[Shape], o: &ExportOptions, out: &mut impl Write, mtl: &mut impl Write, mtl_name: &str) -> io::Result<()> {
    let mut w = ObjWriter::new(out, mtl, mtl_name, o)?;
    for s in shapes {
        w.add(s)?;
    }
    w.finish().map(|_| ())
}

fn stl_tris(s: &Shape, o: &ExportOptions, out: &mut impl Write) -> io::Result<u64> {
    let mut n = 0;
    for (_, m) in world_parts(o, s) {
        for t in &m.tri {
            let nrm = m.tri_normal(t).normalized().unwrap_or(V3::Z);
            let mut rec = [0u8; 50];
            let vs = [nrm, m.pos[t[0] as usize], m.pos[t[1] as usize], m.pos[t[2] as usize]];
            for (k, v) in vs.iter().enumerate() {
                for (j, c) in v.to_f32().iter().enumerate() {
                    let off = k * 12 + j * 4;
                    rec[off..off + 4].copy_from_slice(&c.to_le_bytes());
                }
            }
            out.write_all(&rec)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Binary STL stores the triangle count as a `u32`.
fn stl_count(n: u64) -> io::Result<u32> {
    u32::try_from(n).map_err(|_| io::Error::other("binary STL is limited to 4G triangles"))
}

fn stl_header(out: &mut impl Write, n: u32) -> io::Result<()> {
    let mut header = [0u8; 80];
    header[..16].copy_from_slice(b"ifcnext STL file");
    out.write_all(&header)?;
    out.write_all(&n.to_le_bytes())
}

/// Write binary STL; fails (before writing anything) above `u32::MAX` triangles.
pub fn write_stl(shapes: &[Shape], o: &ExportOptions, out: &mut impl Write) -> io::Result<()> {
    let n: u64 = shapes.iter().map(|s| s.triangle_count() as u64).sum();
    stl_header(out, stl_count(n)?)?;
    for s in shapes {
        stl_tris(s, o, out)?;
    }
    Ok(())
}

/// Streaming binary STL writer; the triangle count is patched in at the end.
pub struct StlWriter<W: Write + Seek> {
    out: W,
    o: ExportOptions,
    n: u64,
}

impl<W: Write + Seek> StlWriter<W> {
    /// Start a binary STL stream; the header's triangle count is patched in by [`StlWriter::finish`].
    pub fn new(mut out: W, o: &ExportOptions) -> io::Result<Self> {
        stl_header(&mut out, 0)?;
        Ok(StlWriter { out, o: o.clone(), n: 0 })
    }
    /// Append the triangles of a shape, in world coordinates.
    pub fn add(&mut self, s: &Shape) -> io::Result<()> {
        self.n += stl_tris(s, &self.o, &mut self.out)?;
        Ok(())
    }
    /// Patch the triangle count into the header and return the stream; fails above `u32::MAX` triangles.
    pub fn finish(mut self) -> io::Result<W> {
        let n = stl_count(self.n)?;
        self.out.seek(SeekFrom::Start(80))?;
        self.out.write_all(&n.to_le_bytes())?;
        self.out.seek(SeekFrom::End(0))?;
        Ok(self.out)
    }
}

/// One colour of a [`GlbNode`]: positions (`f32` VEC3) and indices (`u32`) as GLB bytes.
struct GlbGroup {
    paint: Paint,
    pos: Vec<u8>,
    /// Texture coordinates (`f32` VEC2), when the paint has a texture.
    uv: Vec<u8>,
    idx: Vec<u8>,
    lo: [f32; 3],
    hi: [f32; 3],
    /// Vertices so far.
    base: u32,
}

impl GlbGroup {
    fn new(paint: Paint) -> GlbGroup {
        GlbGroup { paint, pos: Vec::new(), uv: Vec::new(), idx: Vec::new(), lo: [f32::MAX; 3], hi: [f32::MIN; 3], base: 0 }
    }

    /// Append `mesh` placed by `inner`, then `outer` (`None`: as it is), with
    /// the arithmetic of `Part::resolved` and `Mesh::transformed`, without their copies.
    fn push(&mut self, mesh: &Mesh, inner: Option<&Transform>, outer: Option<&Transform>) {
        let inner = inner.filter(|t| !t.is_identity());
        let outer = outer.filter(|t| !t.is_identity());
        let flip = inner.is_some_and(|t| t.det() < 0.0) != outer.is_some_and(|t| t.det() < 0.0);
        self.pos.reserve(mesh.pos.len() * 12);
        for &q in &mesh.pos {
            let q = inner.map_or(q, |t| t.point(q));
            let q = outer.map_or(q, |t| t.point(q));
            // a coordinate beyond f32 becomes its largest value: `inf` is not valid in the JSON bounds
            let f = q.to_f32().map(|x| x.clamp(f32::MIN, f32::MAX));
            for (k, x) in f.into_iter().enumerate() {
                self.lo[k] = self.lo[k].min(x);
                self.hi[k] = self.hi[k].max(x);
                self.pos.extend_from_slice(&x.to_le_bytes());
            }
        }
        self.idx.reserve(mesh.tri.len() * 12);
        for t in &mesh.tri {
            let t = if flip { [t[0], t[2], t[1]] } else { *t };
            for i in t {
                self.idx.extend_from_slice(&(i + self.base).to_le_bytes());
            }
        }
        self.base += mesh.pos.len() as u32;
    }

    /// The JSON accessor of the positions after its `bufferView`.
    fn accessor(&self) -> String {
        let (lo, hi) = (self.lo, self.hi);
        format!(r#""componentType":5126,"count":{},"type":"VEC3","min":[{},{},{}],"max":[{},{},{}]}}"#, self.pos.len() / 12, lo[0], lo[1], lo[2], hi[0], hi[1], hi[2])
    }
}

/// A shared part of a [`GlbNode`]: a mesh of a mapped representation, written once per file.
struct GlbInstance {
    key: u64,
    paint: Paint,
    mesh: Arc<Mesh>,
    /// Shared coordinates to export coordinates, column-major.
    matrix: [f64; 16],
}

/// A shape packed for a GLB: its parts in world coordinates merged by
/// material, as GLB bytes, and the parts of its JSON that do not depend on
/// where it lands in the file. Packing needs only the [`ExportOptions`], so
/// the shapes of a batch can be packed in parallel and then added in order
/// with [`GlbWriter::add_node`].
pub struct GlbNode {
    groups: Vec<(GlbGroup, String)>,
    /// Shared parts (with [`GlbNode::with_instances`]).
    instances: Vec<GlbInstance>,
    /// `,"name":..,"extras":{..}}`: the node after its mesh and children.
    tail: String,
    triangles: usize,
}

impl GlbNode {
    /// Pack `s` as [`GlbWriter::add`] does with options `o`: every part in world coordinates.
    pub fn new(o: &ExportOptions, s: &Shape) -> GlbNode {
        GlbNode::build(o, s, false)
    }

    /// Pack `s`, keeping the parts shared with other products
    /// ([`Part::instance`](crate::geom::Part::instance)) as instances: the
    /// writer writes their mesh once per file and places it by a node transform.
    pub fn with_instances(o: &ExportOptions, s: &Shape) -> GlbNode {
        GlbNode::build(o, s, true)
    }

    fn build(o: &ExportOptions, s: &Shape, share: bool) -> GlbNode {
        let s = &*s.by_look();
        let tf = o.world(s);
        let mut groups: Vec<(MatKey, GlbGroup)> = Vec::new();
        let mut instances = Vec::new();
        for p in &s.parts {
            let paint = Paint { color: color_of(p.color, &s.ty), finish: p.finish.clone(), texture: p.textured.as_ref().map(|t| t.texture.clone()) };
            match &p.instance {
                Some(i) if share => {
                    instances.push(GlbInstance { key: i.key, paint, mesh: i.mesh.clone(), matrix: tf.mul(&i.transform).to_cols() });
                    continue;
                }
                _ => {}
            }
            let k = paint.key();
            let gi = match groups.iter().position(|g| g.0 == k) {
                Some(i) => i,
                None => {
                    groups.push((k, GlbGroup::new(paint)));
                    groups.len() - 1
                }
            };
            let g = &mut groups[gi].1;
            g.uv.extend(p.textured.iter().flat_map(|t| t.coordinates.iter().flatten()).flat_map(|x| x.to_le_bytes()));
            match &p.instance {
                Some(i) => g.push(&i.mesh, Some(&i.transform), Some(&tf)),
                None => g.push(&p.mesh, None, Some(&tf)),
            }
        }
        let groups = groups
            .into_iter()
            .map(|(_, g)| {
                let acc = g.accessor();
                (g, acc)
            })
            .collect();
        let tail = format!(
            r#","name":{},"extras":{{"id":{},"type":{},"name":{}}}}}"#,
            json_str(if s.guid.is_empty() { &s.ty } else { &s.guid }),
            s.id,
            json_str(&s.ty),
            json_str(&s.name)
        );
        GlbNode { groups, instances, tail, triangles: s.triangle_count() }
    }

    /// Number of triangles of the shape, shared ones included.
    pub fn triangles(&self) -> usize {
        self.triangles
    }
}

/// Incremental glTF 2.0 binary builder: one node per product (named by
/// GlobalId, with type / name / id in `extras`), one primitive per
/// material: a colour, and the name and roughness of its style.
/// With [`GlbWriter::share_instances`], a mesh shared by several products is
/// written once and placed by child nodes. GLB files are limited to 4 GiB:
/// check [`GlbWriter::bin_len`] and start a new file when it grows too large.
#[derive(Default)]
pub struct GlbWriter {
    o: ExportOptions,
    share: bool,
    /// The binary buffer, in the pieces it was added in (each a multiple of 4 bytes).
    bin: Vec<Vec<u8>>,
    bin_len: usize,
    accessors: String,
    meshes: String,
    mesh_count: usize,
    nodes: String,
    /// Nodes, children included.
    node_index: usize,
    /// The products' nodes: the scene.
    scene: String,
    mats: MaterialTable,
    /// JSON buffer views: positions, indices and texture coordinates of the primitives, then the pictures.
    views: String,
    view_count: usize,
    acc: usize,
    node_count: usize,
    /// glTF mesh of each shared mesh and material.
    shared: crate::FxMap<(u64, MatKey), usize>,
}

impl GlbWriter {
    /// An empty builder using the given export options.
    pub fn new(o: &ExportOptions) -> Self {
        GlbWriter { o: o.clone(), ..GlbWriter::default() }
    }
    /// Write meshes shared by several products ([`Part::instance`](crate::geom::Part::instance))
    /// once per file, placed by node transforms, instead of a copy per product.
    pub fn share_instances(&mut self, on: bool) {
        self.share = on;
    }
    /// Whether shared meshes are written once (see [`GlbWriter::share_instances`]).
    pub fn shares_instances(&self) -> bool {
        self.share
    }
    /// Size in bytes of the binary buffer so far.
    pub fn bin_len(&self) -> usize {
        self.bin_len
    }
    /// Number of nodes (non-empty products) added so far.
    pub fn node_count(&self) -> usize {
        self.node_count
    }
    /// The export options the writer was made with.
    pub fn options(&self) -> &ExportOptions {
        &self.o
    }
    /// An empty builder with the same settings, for the next file.
    fn fresh(&self) -> GlbWriter {
        GlbWriter { o: self.o.clone(), share: self.share, ..GlbWriter::default() }
    }

    /// Add a shape as one node, in world coordinates, with its parts merged by colour into primitives; shapes without triangles are skipped.
    pub fn add(&mut self, s: &Shape) {
        let n = if self.share { GlbNode::with_instances(&self.o, s) } else { GlbNode::new(&self.o, s) };
        self.add_node(n);
    }

    /// Append `bytes` to the binary buffer as the next buffer view, `target` being the rest of its JSON; its index.
    fn push_view(&mut self, bytes: Vec<u8>, target: &str) -> usize {
        use std::fmt::Write as _;
        let sep = if self.view_count > 0 { "," } else { "" };
        let _ = write!(self.views, r#"{sep}{{"buffer":0,"byteOffset":{},"byteLength":{}{target}}}"#, self.bin_len, bytes.len());
        self.bin_len += bytes.len();
        self.bin.push(bytes);
        self.view_count += 1;
        self.view_count - 1
    }

    /// Append a primitive's bytes as buffer views with an accessor each; its JSON primitive.
    fn push_primitive(&mut self, g: GlbGroup, acc: &str, material: usize) -> String {
        use std::fmt::Write as _;
        let (count, sep) = (g.idx.len() / 4, if self.acc > 0 { "," } else { "" });
        let (vertices, first) = (g.uv.len() / 8, self.acc);
        // f32 and u32 numbers: every piece keeps the buffer 4-byte aligned
        let position = self.push_view(g.pos, r#","target":34962"#);
        let index = self.push_view(g.idx, r#","target":34963"#);
        let _ = write!(self.accessors, r#"{sep}{{"bufferView":{position},{acc},{{"bufferView":{index},"componentType":5125,"count":{count},"type":"SCALAR"}}"#);
        self.acc += 2;
        let mut texture = String::new();
        if vertices > 0 {
            let view = self.push_view(g.uv, r#","target":34962"#);
            let _ = write!(self.accessors, r#",{{"bufferView":{view},"componentType":5126,"count":{vertices},"type":"VEC2"}}"#);
            texture = format!(r#","TEXCOORD_0":{}"#, self.acc);
            self.acc += 1;
        }
        format!(r#"{{"attributes":{{"POSITION":{first}{texture}}},"indices":{},"material":{material}}}"#, first + 1)
    }

    /// A JSON mesh of primitives; its index.
    fn push_mesh(&mut self, prims: &str) -> usize {
        use std::fmt::Write as _;
        let sep = if self.mesh_count > 0 { "," } else { "" };
        let _ = write!(self.meshes, r#"{sep}{{"primitives":[{prims}]}}"#);
        self.mesh_count += 1;
        self.mesh_count - 1
    }

    /// A JSON node; its index.
    fn push_node_json(&mut self, json: std::fmt::Arguments) -> usize {
        use std::fmt::Write as _;
        if self.node_index > 0 {
            self.nodes.push(',');
        }
        let _ = self.nodes.write_fmt(json);
        self.node_index += 1;
        self.node_index - 1
    }

    /// The glTF mesh of a shared mesh in one material, written on first use.
    fn shared_mesh(&mut self, i: &GlbInstance) -> Option<usize> {
        let mi = self.mats.index(&i.paint);
        let key = (i.key, i.paint.key());
        if let Some(&m) = self.shared.get(&key) {
            return Some(m);
        }
        if i.mesh.tri.is_empty() {
            return None;
        }
        let mut g = GlbGroup::new(i.paint.clone());
        g.push(&i.mesh, None, None);
        let acc = g.accessor();
        let prim = self.push_primitive(g, &acc, mi);
        let m = self.push_mesh(&prim);
        self.shared.insert(key, m);
        Some(m)
    }

    /// Add a shape that [`GlbNode::new`] or [`GlbNode::with_instances`] packed
    /// with this writer's options: the output of [`GlbWriter::add`], with the
    /// packing done elsewhere, e.g. in parallel.
    pub fn add_node(&mut self, n: GlbNode) {
        use std::fmt::Write as _;
        let mut prims = String::new();
        for (g, acc) in n.groups {
            // every colour gets its material, also one whose triangles are all gone
            let mi = self.mats.index(&g.paint);
            if g.idx.is_empty() {
                continue;
            }
            let prim = self.push_primitive(g, &acc, mi);
            if !prims.is_empty() {
                prims.push(',');
            }
            prims.push_str(&prim);
        }
        let children: Vec<(usize, [f64; 16])> = n.instances.iter().filter_map(|i| self.shared_mesh(i).map(|m| (m, i.matrix))).collect();
        if prims.is_empty() && children.is_empty() {
            return;
        }
        let mut head = String::new();
        if !prims.is_empty() {
            let m = self.push_mesh(&prims);
            let _ = write!(head, r#""mesh":{m}"#);
        }
        if !children.is_empty() {
            // the children come right after their parent
            let first = self.node_index + 1;
            let list: Vec<String> = (first..first + children.len()).map(|c| c.to_string()).collect();
            let _ = write!(head, r#"{}"children":[{}]"#, if head.is_empty() { "" } else { "," }, list.join(","));
        }
        let p = self.push_node_json(format_args!("{{{head}{}", n.tail));
        for (m, t) in children {
            let cols: Vec<String> = t.iter().map(|x| x.to_string()).collect();
            self.push_node_json(format_args!(r#"{{"mesh":{m},"matrix":[{}]}}"#, cols.join(",")));
        }
        if self.node_count > 0 {
            self.scene.push(',');
        }
        let _ = write!(self.scene, "{p}");
        self.node_count += 1;
    }

    /// The glTF textures of the materials: `,"images":..,"samplers":..,"textures":..` or empty, the pictures
    /// added to the buffer, and for each material its texture.
    fn push_textures(&mut self) -> (String, Vec<Option<usize>>) {
        let mut textures: Vec<Arc<Texture>> = vec![];
        let used: Vec<Option<usize>> = self.mats.paints.iter().map(|p| {
            let t = p.texture.as_ref()?;
            let known = textures.iter().position(|k| Arc::ptr_eq(k, t));
            Some(known.unwrap_or_else(|| {
                textures.push(t.clone());
                textures.len() - 1
            }))
        }).collect();
        if textures.is_empty() || self.node_count == 0 {
            return (String::new(), used);
        }
        let mut images = vec![];
        for t in &textures {
            images.push(match &t.picture {
                Picture::Bytes(b) => {
                    let mut bytes = b.clone();
                    bytes.resize(b.len().next_multiple_of(4), 0);
                    let view = self.push_view(bytes, "");
                    format!(r#"{{"bufferView":{view},"mimeType":{}}}"#, json_str(mime(b).unwrap_or_default()))
                }
                Picture::Reference(name) => format!(r#"{{"uri":{}}}"#, json_str(&uri_reference(name))),
            });
        }
        let wrap = |repeat: bool| if repeat { 10497 } else { 33071 };
        let samplers: Vec<String> = textures.iter().map(|t| format!(r#"{{"wrapS":{},"wrapT":{}}}"#, wrap(t.repeat[0]), wrap(t.repeat[1]))).collect();
        let list: Vec<String> = (0..textures.len()).map(|i| format!(r#"{{"sampler":{i},"source":{i}}}"#)).collect();
        (format!(r#","images":[{}],"samplers":[{}],"textures":[{}]"#, images.join(","), samplers.join(","), list.join(",")), used)
    }

    /// Write the GLB and reset the builder for the next file.
    pub fn finish(&mut self, out: &mut impl Write) -> io::Result<()> {
        let mut me = std::mem::replace(self, self.fresh());
        let textures = me.push_textures();
        let json = me.json("", &textures);
        let json_len: usize = json.iter().map(|p| p.len()).sum();
        let json_pad = json_len.next_multiple_of(4) - json_len;
        let bin_len = if me.node_count == 0 { 0 } else { me.bin_len };
        let bin_pad = bin_len.next_multiple_of(4) - bin_len;
        let total = 12 + 8 + json_len + json_pad + if bin_len == 0 { 0 } else { 8 + bin_len + bin_pad };
        let total = u32::try_from(total).map_err(|_| io::Error::other("GLB is limited to 4 GiB: split the output"))?;
        out.write_all(b"glTF")?;
        out.write_all(&2u32.to_le_bytes())?;
        out.write_all(&total.to_le_bytes())?;
        out.write_all(&((json_len + json_pad) as u32).to_le_bytes())?;
        out.write_all(b"JSON")?;
        for p in &json {
            out.write_all(p.as_bytes())?;
        }
        out.write_all(&b"   "[..json_pad])?;
        if bin_len > 0 {
            out.write_all(&((bin_len + bin_pad) as u32).to_le_bytes())?;
            out.write_all(b"BIN\0")?;
            for b in &me.bin {
                out.write_all(b)?;
            }
            out.write_all(&[0u8; 3][..bin_pad])?;
        }
        // freeing the pieces (two per primitive) takes a while: not on the caller's
        // time (if no thread can be started, they are freed here)
        #[cfg(not(target_arch = "wasm32"))]
        let _ = std::thread::Builder::new().spawn(move || drop(me));
        Ok(())
    }

    /// The glTF JSON and its binary buffer (unpadded), and reset the builder
    /// for the next file. `uri` gives the buffer's `uri` from its bytes (a
    /// `.bin` file name or a `data:` URI) for a `.gltf`; `None` for a GLB,
    /// whose buffer is its BIN chunk. With no node added the JSON has an empty
    /// scene and no buffer.
    pub fn finish_parts(&mut self, uri: impl FnOnce(&[u8]) -> Option<String>) -> (String, Vec<u8>) {
        let mut me = std::mem::replace(self, self.fresh());
        let textures = me.push_textures();
        let mut bin = Vec::with_capacity(me.bin_len);
        for b in &me.bin {
            bin.extend_from_slice(b);
        }
        let uri = uri(&bin).map(|u| format!(r#","uri":{}"#, json_str(&u))).unwrap_or_default();
        if me.node_count == 0 {
            bin.clear();
        }
        (me.json(&uri, &textures).concat(), bin)
    }

    /// The glTF JSON in pieces to write one after the other; `uri` is the
    /// buffer's `,"uri":..` member or empty, the textures those of [`GlbWriter::push_textures`].
    fn json(&self, uri: &str, (textures, used): &(String, Vec<Option<usize>>)) -> Vec<Cow<'_, str>> {
        if self.node_count == 0 {
            // glTF: a scene's `nodes` must not be empty, so the empty scene has none
            return vec![Cow::Borrowed(r#"{"asset":{"version":"2.0","generator":"ifcnext"},"scene":0,"scenes":[{}]}"#)];
        }
        let materials: Vec<String> = self.mats.paints.iter().zip(used).map(|(p, t)| p.json(*t)).collect();
        vec![
            Cow::Owned(format!(r#"{{"asset":{{"version":"2.0","generator":"ifcnext"}},"scene":0,"scenes":[{{"nodes":[{}]}}],"nodes":["#, self.scene)),
            Cow::Borrowed(&self.nodes),
            Cow::Borrowed(r#"],"meshes":["#),
            Cow::Borrowed(&self.meshes),
            Cow::Owned(format!(r#"],"materials":[{}]{textures},"accessors":["#, materials.join(","))),
            Cow::Borrowed(&self.accessors),
            Cow::Borrowed(r#"],"bufferViews":["#),
            Cow::Borrowed(&self.views),
            Cow::Owned(format!(r#"],"buffers":[{{"byteLength":{}{uri}}}]}}"#, self.bin_len)),
        ]
    }
}

/// Write glTF 2.0 binary for all `shapes`.
pub fn write_glb(shapes: &[Shape], o: &ExportOptions, out: &mut impl Write) -> io::Result<()> {
    let mut g = GlbWriter::new(o);
    for s in shapes {
        g.add(s);
    }
    g.finish(out)
}
