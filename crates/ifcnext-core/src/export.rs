//! Writers for OBJ (+MTL), binary STL and glTF binary (GLB).

use crate::geom::{default_color, Rgba, Shape};
use crate::math::{v3, Transform, V3};
use crate::mesh::Mesh;
use crate::meta::json_str;
use std::io::{self, Seek, SeekFrom, Write};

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
type MatKey = [u8; 4];

fn mat_key(c: Rgba) -> MatKey {
    c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn mat_name(k: MatKey) -> String {
    format!("m{:02x}{:02x}{:02x}{:02x}", k[0], k[1], k[2], k[3])
}

/// Materials in first-use order, one per [`MatKey`]: colours closer than
/// 1/255 share a material (the first one seen gives its exact value).
#[derive(Default)]
struct MaterialTable {
    colors: Vec<(MatKey, Rgba)>,
    index: crate::FxMap<MatKey, usize>,
}

impl MaterialTable {
    /// Index of the material for `c`, added if new.
    fn index(&mut self, c: Rgba) -> usize {
        let k = mat_key(c);
        *self.index.entry(k).or_insert_with(|| {
            self.colors.push((k, c));
            self.colors.len() - 1
        })
    }
    /// OBJ / MTL name of material `i`.
    fn name(&self, i: usize) -> String {
        mat_name(self.colors[i].0)
    }
    /// The colour of each material, in index order.
    fn colors(&self) -> impl Iterator<Item = Rgba> + '_ {
        self.colors.iter().map(|c| c.1)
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
        for (c, m) in world_parts(&self.o, s) {
            let mi = self.mats.index(c);
            writeln!(self.out, "usemtl {}", self.mats.name(mi))?;
            for v in &m.pos {
                writeln!(self.out, "v {} {} {}", v.x as f32, v.y as f32, v.z as f32)?;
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

/// Where one primitive landed in the GLB binary buffer.
struct Packed {
    /// Index into `GlbWriter::views`: its glTF buffer views are `2 * view`
    /// (positions) and `2 * view + 1` (indices).
    view: usize,
    /// Number of vertices.
    count: usize,
    /// Number of indices.
    indices: usize,
    /// `f32` bounds of the positions (glTF requires them for POSITION).
    lo: [f32; 3],
    hi: [f32; 3],
}

/// Incremental glTF 2.0 binary builder: one node per product (named by
/// GlobalId, with type / name / id in `extras`), one primitive per colour.
/// GLB files are limited to 4 GiB: check [`GlbWriter::bin_len`] and start a
/// new file when it grows too large.
#[derive(Default)]
pub struct GlbWriter {
    o: ExportOptions,
    bin: Vec<u8>,
    accessors: String,
    meshes: String,
    nodes: String,
    mats: MaterialTable,
    /// (positions, indices) as (byte offset, byte length), one pair per primitive.
    views: Vec<((usize, usize), (usize, usize))>,
    acc: usize,
    node_count: usize,
}

impl GlbWriter {
    /// An empty builder using the given export options.
    pub fn new(o: &ExportOptions) -> Self {
        GlbWriter { o: o.clone(), ..GlbWriter::default() }
    }
    /// Size in bytes of the binary buffer so far.
    pub fn bin_len(&self) -> usize {
        self.bin.len()
    }
    /// Number of nodes (non-empty products) added so far.
    pub fn node_count(&self) -> usize {
        self.node_count
    }
    /// Add a shape as one node, in world coordinates, with its parts merged by colour into primitives; shapes without triangles are skipped.
    pub fn add(&mut self, s: &Shape) {
        // merge parts drawn with the same material
        let mut groups: Vec<(usize, Mesh)> = Vec::new();
        for (c, m) in world_parts(&self.o, s) {
            let mi = self.mats.index(c);
            match groups.iter_mut().find(|g| g.0 == mi) {
                Some(g) => g.1.append(&m),
                None => groups.push((mi, m)),
            }
        }
        let mut prims = String::new();
        for (mi, m) in groups {
            if m.tri.is_empty() {
                continue;
            }
            let p = self.pack(&m);
            self.push_accessors(&p);
            if !prims.is_empty() {
                prims.push(',');
            }
            prims.push_str(&format!(r#"{{"attributes":{{"POSITION":{}}},"indices":{},"material":{}}}"#, self.acc, self.acc + 1, mi));
            self.acc += 2;
        }
        if !prims.is_empty() {
            self.push_node(s, &prims);
        }
    }

    /// Append the positions (`f32` VEC3) and indices (`u32`) of `m` to the
    /// binary buffer as two new buffer views.
    fn pack(&mut self, m: &Mesh) -> Packed {
        // a coordinate beyond f32 becomes its largest value: `inf` is not valid in the JSON bounds
        let to_f32 = |p: &V3| p.to_f32().map(|x| x.clamp(f32::MIN, f32::MAX));
        let (lo, hi) = m.pos.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(mut l, mut h), p| {
            let f = to_f32(p);
            for k in 0..3 {
                l[k] = l[k].min(f[k]);
                h[k] = h[k].max(f[k]);
            }
            (l, h)
        });
        let bin = &mut self.bin;
        let po = bin.len();
        for p in &m.pos {
            for f in to_f32(p) {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        let pv = (po, bin.len() - po);
        let io = bin.len();
        for t in &m.tri {
            for i in t {
                bin.extend_from_slice(&i.to_le_bytes());
            }
        }
        self.views.push((pv, (io, bin.len() - io)));
        Packed { view: self.views.len() - 1, count: m.pos.len(), indices: m.tri.len() * 3, lo, hi }
    }

    /// JSON accessors (positions, then indices) of a packed primitive.
    fn push_accessors(&mut self, p: &Packed) {
        if !self.accessors.is_empty() {
            self.accessors.push(',');
        }
        let (lo, hi) = (p.lo, p.hi);
        self.accessors.push_str(&format!(
            r#"{{"bufferView":{},"componentType":5126,"count":{},"type":"VEC3","min":[{},{},{}],"max":[{},{},{}]}},{{"bufferView":{},"componentType":5125,"count":{},"type":"SCALAR"}}"#,
            2 * p.view, p.count, lo[0], lo[1], lo[2], hi[0], hi[1], hi[2], 2 * p.view + 1, p.indices
        ));
    }

    /// JSON mesh and node of a product whose primitives are `prims`.
    fn push_node(&mut self, s: &Shape, prims: &str) {
        if self.node_count > 0 {
            self.meshes.push(',');
            self.nodes.push(',');
        }
        self.meshes.push_str(&format!(r#"{{"primitives":[{prims}]}}"#));
        self.nodes.push_str(&format!(
            r#"{{"mesh":{},"name":{},"extras":{{"id":{},"type":{},"name":{}}}}}"#,
            self.node_count,
            json_str(if s.guid.is_empty() { &s.ty } else { &s.guid }),
            s.id,
            json_str(&s.ty),
            json_str(&s.name)
        ));
        self.node_count += 1;
    }

    /// Write the GLB and reset the builder for the next file.
    pub fn finish(&mut self, out: &mut impl Write) -> io::Result<()> {
        let (json, bin) = self.finish_parts(|_| None);
        write_glb_container(json, bin, out)
    }

    /// The glTF JSON and its binary buffer (unpadded), and reset the builder
    /// for the next file. `uri` gives the buffer's `uri` from its bytes (a
    /// `.bin` file name or a `data:` URI) for a `.gltf`; `None` for a GLB,
    /// whose buffer is its BIN chunk. With no node added the JSON has an empty
    /// scene and no buffer.
    pub fn finish_parts(&mut self, uri: impl FnOnce(&[u8]) -> Option<String>) -> (String, Vec<u8>) {
        let me = std::mem::replace(self, GlbWriter::new(&self.o));
        let mut bin = me.bin;
        let mut views = String::new();
        for (k, ((po, pl), (io, il))) in me.views.iter().enumerate() {
            if k > 0 {
                views.push(',');
            }
            views.push_str(&format!(r#"{{"buffer":0,"byteOffset":{po},"byteLength":{pl},"target":34962}},{{"buffer":0,"byteOffset":{io},"byteLength":{il},"target":34963}}"#));
        }
        let materials: Vec<String> = me
            .mats
            .colors()
            .map(|c| {
                format!(
                    r#"{{"pbrMetallicRoughness":{{"baseColorFactor":[{},{},{},{}],"metallicFactor":0,"roughnessFactor":1}},"doubleSided":true{}}}"#,
                    c[0], c[1], c[2], c[3], if c[3] < 1.0 { r#","alphaMode":"BLEND""# } else { "" }
                )
            })
            .collect();
        let scene_nodes: Vec<String> = (0..me.node_count).map(|i| i.to_string()).collect();
        let uri = uri(&bin).map(|u| format!(r#","uri":{}"#, json_str(&u))).unwrap_or_default();
        let mut json = format!(
            r#"{{"asset":{{"version":"2.0","generator":"ifcnext"}},"scene":0,"scenes":[{{"nodes":[{}]}}],"nodes":[{}],"meshes":[{}],"materials":[{}],"accessors":[{}],"bufferViews":[{views}],"buffers":[{{"byteLength":{}{uri}}}]}}"#,
            scene_nodes.join(","),
            me.nodes,
            me.meshes,
            materials.join(","),
            me.accessors,
            bin.len()
        );
        if me.node_count == 0 {
            // glTF: a scene's `nodes` must not be empty, so the empty scene has none
            json = r#"{"asset":{"version":"2.0","generator":"ifcnext"},"scene":0,"scenes":[{}]}"#.to_string();
            bin.clear();
        }
        (json, bin)
    }
}

/// The GLB container (header, JSON chunk, BIN chunk) of a glTF JSON and its buffer.
fn write_glb_container(mut json: String, mut bin: Vec<u8>, out: &mut impl Write) -> io::Result<()> {
    while !json.len().is_multiple_of(4) {
        json.push(' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
    let total = u32::try_from(total).map_err(|_| io::Error::other("GLB is limited to 4 GiB: split the output"))?;
    out.write_all(b"glTF")?;
    out.write_all(&2u32.to_le_bytes())?;
    out.write_all(&total.to_le_bytes())?;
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

/// Write glTF 2.0 binary for all `shapes`.
pub fn write_glb(shapes: &[Shape], o: &ExportOptions, out: &mut impl Write) -> io::Result<()> {
    let mut g = GlbWriter::new(o);
    for s in shapes {
        g.add(s);
    }
    g.finish(out)
}
