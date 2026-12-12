//! Geometry in chunks, for models too big to mesh in one buffer.
//!
//! [`MeshStream::begin`] prepares the kernel and orders the products: building
//! structure first (slabs, walls, columns ...), small items last (furniture,
//! fittings, fasteners ...), and within each rank by position (Morton order of
//! their placements), so every chunk covers a compact region: the renderer can
//! cull it as a whole and its coordinates quantise well. [`MeshStream::next`]
//! tessellates products (in parallel where threads exist) until a triangle
//! budget is reached and returns one chunk buffer:
//!
//! ```text
//! u32 json_len | json (UTF-8) | padding to 4 | data
//! ```
//! JSON (byte offsets count from the start of `data`):
//! ```text
//! {"batches": [{vertices, triangles, position, color, index, quant}, ..],   // 0 opaque, 1 transparent
//!  "geometries": [{key, vertices, triangles, position, index, quant}, ..],   // shared meshes new in this chunk
//!  "instances": {count, keys, products, colors, matrices},                   // one per placed shared mesh
//!  "products": {count, types: [name, ..], ids, type, ranges, instances},
//!  "errors": [{id, error}], "progress": [done, total],
//!  "bounds": [[x, y, z], [x, y, z]] | null, "rank": 0 | 1 | 2}
//! ```
//! Tables are binary, at the offsets the JSON gives. Products (`count` rows):
//! `ids` STEP ids as `u32` pairs (low, high); `type` `u32`, an index into
//! `types`; `ranges` `u32 x8`, `v0, vn, t0, tn` in batch 0 then batch 1
//! (`vn = tn = 0` where it has nothing); `instances` `u32 x2`, its first
//! instance and how many (a product's instances are consecutive).
//! `bounds` is the chunk's world box (batches and instances); `rank` the
//! earliest group of its products (0 structure, 1 other, 2 small items), so a
//! renderer can draw, keep and drop whole chunks by position and importance.
//! Batch positions are world coordinates (metres, Y up, minus the stream's
//! `offset`): `f32 x3` per vertex, or with `quant: {center, half}` normalised
//! `i16 x3` meaning `center + q / 32767 * half`. Colours `u8 x4`, indices
//! `u32 x3`. A geometry (shared mesh, model units, its own coordinates) has
//! positions and indices only, the same way; a geometry key is sent once per
//! stream. Each instance draws a geometry: its key, the index of its product in
//! `products`, a colour (`u8 x4` at `colors`) and a world matrix (`f32 x16`,
//! column-major, at `matrices`); `keys` are `u32` pairs (low, high) and
//! `products` `u32` rows of the products table.

use ifcnext::export::{color_of, ExportOptions};
use ifcnext::geom::{Kernel, Settings, Shape};
use ifcnext::math::{v3, Tf, V3};
use ifcnext::mesh::Mesh;
use ifcnext::{FxMap, FxSet, Model};
use ifcnext_ops::args::str_list;
use ifcnext_ops::OpError;
use rayon::prelude::*;
use serde_json::{json, Value as Json};
use std::sync::Arc;

/// Types drawn first: what makes the building's shape.
const FIRST: &[&str] = &[
    "IFCSITE", "IFCSLAB", "IFCSLABSTANDARDCASE", "IFCSLABELEMENTEDCASE", "IFCROOF", "IFCWALL", "IFCWALLSTANDARDCASE", "IFCWALLELEMENTEDCASE",
    "IFCCURTAINWALL", "IFCCOLUMN", "IFCCOLUMNSTANDARDCASE", "IFCBEAM", "IFCBEAMSTANDARDCASE", "IFCFOOTING", "IFCPILE", "IFCPLATE", "IFCCOVERING",
    "IFCSTAIR", "IFCSTAIRFLIGHT", "IFCRAMP", "IFCRAMPFLIGHT", "IFCMEMBER", "IFCMEMBERSTANDARDCASE", "IFCDOOR", "IFCWINDOW", "IFCRAILING",
];
/// Types drawn last: many small items.
const LAST: &[&str] = &[
    "IFCFURNITURE", "IFCFURNISHINGELEMENT", "IFCSYSTEMFURNITUREELEMENT", "IFCMECHANICALFASTENER", "IFCFASTENER", "IFCDISCRETEACCESSORY",
    "IFCFLOWFITTING", "IFCPIPEFITTING", "IFCDUCTFITTING", "IFCCABLEFITTING", "IFCCABLECARRIERFITTING", "IFCFLOWTERMINAL", "IFCSANITARYTERMINAL",
    "IFCLIGHTFIXTURE", "IFCOUTLET", "IFCSWITCHINGDEVICE", "IFCVALVE", "IFCFLOWCONTROLLER", "IFCREINFORCINGBAR", "IFCREINFORCINGMESH",
    "IFCTENDON", "IFCVIRTUALELEMENT",
];

/// Share a mapped representation once this many mapped items place it (option `instancing`).
pub const DEFAULT_INSTANCING: usize = 4;
/// Products tessellated per parallel step, at least and at most.
const MIN_STEP: usize = 64;
const MAX_STEP: usize = 16_384;
/// Coarsest quantisation step accepted (metres); coarser chunks stay `f32`.
const QUANT_MAX_STEP: f64 = 0.0005;
/// Largest normalised `i16`.
const Q: f64 = 32767.0;
/// Colours with a lower alpha are transparent.
const OPAQUE_ALPHA: f32 = 0.999;

fn rank(ty: &str) -> u8 {
    if FIRST.contains(&ty) {
        0
    } else if LAST.contains(&ty) {
        2
    } else {
        1
    }
}

/// Interleave the low 21 bits of three cell numbers (Morton / Z order).
fn morton(c: [u32; 3]) -> u64 {
    fn spread(v: u32) -> u64 {
        let mut x = u64::from(v) & 0x1f_ffff;
        x = (x | x << 32) & 0x1f_0000_0000_ffff;
        x = (x | x << 16) & 0x1f_0000_ff00_00ff;
        x = (x | x << 8) & 0x100f_00f0_0f00_f00f;
        x = (x | x << 4) & 0x10c3_0c30_c30c_30c3;
        (x | x << 2) & 0x1249_2492_4924_9249
    }
    spread(c[0]) | spread(c[1]) << 1 | spread(c[2]) << 2
}

/// A stream of geometry chunks over one model (see the module docs).
pub struct MeshStream<'m> {
    k: Kernel<'m>,
    ids: Vec<u64>,
    done: usize,
    export: ExportOptions,
    quantize: bool,
    sent: FxSet<u64>,
    /// Running estimate of new triangles per product, to size the parallel steps.
    per_product: f64,
    /// Box of each shared mesh (its own coordinates), for chunk bounds.
    geom_box: FxMap<u64, (V3, V3)>,
}

impl<'m> MeshStream<'m> {
    /// Prepare a stream. `opts`: `{"types"?, "exclude"?, "center"?: true,
    /// "instancing"?: 4 (0: never share), "quantize"?: true, "skip"?: 0}`.
    /// `skip` resumes an interrupted stream: the first `skip` products (in
    /// stream order, which is the same for the same model and options) are not
    /// sent again. Returns the stream and `{"products": n, "offset": [x, y, z]}`
    /// (Y-up metres).
    pub fn begin(m: &'m Model, opts: &Json) -> Result<(MeshStream<'m>, Json), OpError> {
        let mut settings = Settings { include: str_list(opts, "types")?.unwrap_or_default(), ..Settings::default() };
        if let Some(ex) = str_list(opts, "exclude")? {
            settings.exclude = ex;
        }
        settings.instancing = opts.get("instancing").and_then(Json::as_u64).map_or(DEFAULT_INSTANCING, |n| n as usize);
        let center = opts.get("center").and_then(Json::as_bool).unwrap_or(true);
        let quantize = opts.get("quantize").and_then(Json::as_bool).unwrap_or(true);
        let k = Kernel::new(m, settings);
        let ids = k.products();
        // product origins in metres (Z up), from their placements: cheap, no tessellation
        let origins: Vec<V3> = ids
            .par_iter()
            .map(|&id| {
                let p = m.get(id).and_then(|e| e.args().ok()).and_then(|a| a.get(5).and_then(|v| v.as_ref()));
                p.map_or(V3::ZERO, |p| k.object_transform(p).t) * k.length_unit
            })
            .collect();
        let (lo, hi) = origins.iter().fold((v3(f64::MAX, f64::MAX, f64::MAX), v3(f64::MIN, f64::MIN, f64::MIN)), |(l, h), &p| (l.min(p), h.max(p)));
        let offset = if center && !ids.is_empty() { (lo + hi) * 0.5 } else { V3::ZERO };
        let cell = |p: V3| {
            let n = |v: f64, l: f64, h: f64| if h > l { ((v - l) / (h - l) * 2_097_151.0) as u32 } else { 0 };
            [n(p.x, lo.x, hi.x), n(p.y, lo.y, hi.y), n(p.z, lo.z, hi.z)]
        };
        let mut order: Vec<(u8, u64, u64)> = ids.iter().zip(&origins).map(|(&id, &p)| (rank(m.type_of(id).unwrap_or("")), morton(cell(p)), id)).collect();
        order.par_sort_unstable();
        let ids: Vec<u64> = order.into_iter().map(|(_, _, id)| id).collect();
        let export = ExportOptions { scale: k.length_unit, y_up: true, offset };
        let info = json!({"products": ids.len(), "offset": [offset.x, offset.z, -offset.y]});
        let done = opts.get("skip").and_then(Json::as_u64).map_or(0, |n| (n as usize).min(ids.len()));
        Ok((MeshStream { k, ids, done, export, quantize, sent: FxSet::default(), per_product: 100.0, geom_box: FxMap::default() }, info))
    }

    /// Products tessellated so far and in all.
    pub fn progress(&self) -> (usize, usize) {
        (self.done, self.ids.len())
    }

    /// The next chunk, holding about `max_triangles` new triangles (at least
    /// one product), or `None` when every product has been sent.
    pub fn next(&mut self, max_triangles: usize) -> Option<Vec<u8>> {
        if self.done >= self.ids.len() {
            return None;
        }
        let (mut shapes, mut errors, mut tris) = (Vec::new(), Vec::new(), 0usize);
        while self.done < self.ids.len() && tris < max_triangles {
            let want = ((max_triangles - tris) as f64 / self.per_product.max(1.0)).ceil() as usize;
            let n = want.clamp(MIN_STEP, MAX_STEP).min(self.ids.len() - self.done);
            let (k, export) = (&self.k, &self.export);
            let step: Vec<_> = self.ids[self.done..self.done + n].par_iter().map(|&id| (id, k.shape(id).map(|s| s.map(|s| Placed::new(s, export))))).collect();
            self.done += n;
            let before = tris;
            for (id, r) in step {
                match r {
                    Ok(Some(s)) => {
                        tris += s.shape.parts.iter().filter(|p| p.instance.is_none()).map(|p| p.mesh.tri.len()).sum::<usize>();
                        shapes.push(s);
                    }
                    Ok(None) => {}
                    Err(e) => errors.push(json!({"id": id, "error": e.to_string()})),
                }
            }
            self.per_product = ((tris - before) as f64 / n as f64).max(1.0);
        }
        Some(self.encode(&shapes, errors))
    }

    fn encode(&mut self, shapes: &[Placed], errors: Vec<Json>) -> Vec<u8> {
        let mut batches = [Batch::default(), Batch::default()];
        let mut geoms: Vec<(u64, Arc<Mesh>)> = Vec::new();
        let (mut keys, mut owners, mut colors, mut matrices) = (Vec::<u32>::new(), Vec::<u32>::new(), Vec::new(), Vec::<f32>::new());
        let (mut types, mut type_ix) = (Vec::<&str>::new(), FxMap::<&str, u32>::default());
        let mut t = Products::default();
        let (mut lo, mut hi) = (v3(f64::MAX, f64::MAX, f64::MAX), v3(f64::MIN, f64::MIN, f64::MIN));
        let mut chunk_rank = u8::MAX;
        for placed in shapes {
            let s = &placed.shape;
            let start = batches.each_ref().map(|b| (b.pos.len() / 3, b.idx.len() / 3));
            let first_instance = owners.len();
            for (p, world) in s.parts.iter().zip(&placed.world) {
                let c = color_of(p.color, &s.ty);
                let rgba = c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
                if let Some(inst) = &p.instance {
                    if self.sent.insert(inst.key) {
                        geoms.push((inst.key, inst.mesh.clone()));
                    }
                    let (gl, gh) = *self.geom_box.entry(inst.key).or_insert_with(|| {
                        inst.mesh.pos.iter().fold((v3(f64::MAX, f64::MAX, f64::MAX), v3(f64::MIN, f64::MIN, f64::MIN)), |(l, h), &q| (l.min(q), h.max(q)))
                    });
                    if gl.x <= gh.x {
                        let m = placed.tf.mul(&inst.transform);
                        for i in 0..8 {
                            let c = v3(if i & 1 == 0 { gl.x } else { gh.x }, if i & 2 == 0 { gl.y } else { gh.y }, if i & 4 == 0 { gl.z } else { gh.z });
                            let w = m.point(c);
                            (lo, hi) = (lo.min(w), hi.max(w));
                        }
                    }
                    keys.extend_from_slice(&split(inst.key));
                    owners.push(t.count);
                    colors.extend_from_slice(&rgba);
                    matrices.extend_from_slice(&columns(&placed.tf.mul(&inst.transform)));
                    continue;
                }
                for w in world.chunks_exact(3) {
                    let w = v3(w[0], w[1], w[2]);
                    (lo, hi) = (lo.min(w), hi.max(w));
                }
                let b = &mut batches[usize::from(c[3] < OPAQUE_ALPHA)];
                let v0 = (b.pos.len() / 3) as u32;
                b.pos.extend_from_slice(world);
                for _ in 0..world.len() / 3 {
                    b.col.extend_from_slice(&rgba);
                }
                b.idx.extend(p.mesh.tri.iter().flat_map(|t| t.map(|i| v0 + i)));
            }
            let instances = owners.len() - first_instance;
            let ranges: [[u32; 4]; 2] = std::array::from_fn(|i| {
                let (b, (v0, t0)) = (&batches[i], start[i]);
                let (vn, tn) = (b.pos.len() / 3 - v0, b.idx.len() / 3 - t0);
                if tn > 0 { [v0, vn, t0, tn].map(|x| x as u32) } else { [0; 4] }
            });
            if ranges.iter().all(|r| r[3] == 0) && instances == 0 {
                continue;
            }
            let ty = *type_ix.entry(s.ty.as_str()).or_insert_with(|| {
                types.push(&s.ty);
                types.len() as u32 - 1
            });
            chunk_rank = chunk_rank.min(rank(&s.ty));
            t.ids.extend_from_slice(&split(s.id));
            t.ty.push(ty);
            t.ranges.extend(ranges.iter().flatten());
            t.instances.extend_from_slice(&[first_instance as u32, instances as u32]);
            t.count += 1;
        }

        let mut data = Data::default();
        let batch_info: Vec<Json> = batches
            .iter()
            .map(|b| {
                let (position, quant) = data.positions(&b.pos, self.quantize);
                let color = data.bytes(&b.col);
                let index = data.u32s(&b.idx);
                json!({"vertices": b.pos.len() / 3, "triangles": b.idx.len() / 3, "position": position, "color": color, "index": index, "quant": quant})
            })
            .collect();
        let geom_info: Vec<Json> = geoms
            .iter()
            .map(|(key, m)| {
                let pos: Vec<f64> = m.pos.iter().flat_map(|p| [p.x, p.y, p.z]).collect();
                let (position, quant) = data.positions(&pos, self.quantize);
                let idx: Vec<u32> = m.tri.iter().flatten().copied().collect();
                let index = data.u32s(&idx);
                json!({"key": key, "vertices": m.pos.len(), "triangles": m.tri.len(), "position": position, "index": index, "quant": quant})
            })
            .collect();
        let instances = json!({
            "count": owners.len(), "keys": data.u32s(&keys), "products": data.u32s(&owners),
            "colors": data.bytes(&colors), "matrices": data.f32s(&matrices),
        });
        let products = json!({
            "count": t.count, "types": types, "ids": data.u32s(&t.ids), "type": data.u32s(&t.ty),
            "ranges": data.u32s(&t.ranges), "instances": data.u32s(&t.instances),
        });
        let (done, total) = self.progress();
        let head = json!({
            "batches": batch_info,
            "geometries": geom_info,
            "instances": instances,
            "products": products,
            "errors": errors,
            "progress": [done, total],
            "bounds": (lo.x <= hi.x).then_some([[lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]]),
            "rank": if t.count > 0 { chunk_rank } else { 1 },
        })
        .to_string();
        let start = align4(4 + head.len());
        let mut out = Vec::with_capacity(start + data.0.len());
        out.extend_from_slice(&(head.len() as u32).to_le_bytes());
        out.extend_from_slice(head.as_bytes());
        out.resize(start, b' ');
        out.extend_from_slice(&data.0);
        out
    }
}

/// A shape with its export transform and the world positions of its own
/// (not shared) parts, worked out on the thread that tessellated it.
struct Placed {
    shape: Shape,
    tf: Tf,
    /// Per part: `x, y, z` world positions (empty for instances).
    world: Vec<Vec<f64>>,
}

impl Placed {
    fn new(shape: Shape, export: &ExportOptions) -> Placed {
        let tf = export.world(&shape);
        let world = shape
            .parts
            .iter()
            .map(|p| if p.instance.is_some() { Vec::new() } else { p.mesh.pos.iter().flat_map(|&q| { let w = tf.point(q); [w.x, w.y, w.z] }).collect() })
            .collect();
        Placed { shape, tf, world }
    }
}

/// The products table of a chunk (see the module docs).
#[derive(Default)]
struct Products {
    count: u32,
    ids: Vec<u32>,
    ty: Vec<u32>,
    ranges: Vec<u32>,
    instances: Vec<u32>,
}

/// A 64-bit number as `u32` (low, high).
fn split(v: u64) -> [u32; 2] {
    [v as u32, (v >> 32) as u32]
}

/// Positions are kept in f64 until written, so quantising loses nothing extra.
#[derive(Default)]
struct Batch {
    pos: Vec<f64>,
    col: Vec<u8>,
    idx: Vec<u32>,
}

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

/// A transform as a column-major 4x4 `f32` matrix.
fn columns(t: &Tf) -> [f32; 16] {
    let c = |v: V3| [v.x as f32, v.y as f32, v.z as f32];
    let ([a, b, cc], [d, e, f], [g, h, i], [j, k, l]) = (c(t.x), c(t.y), c(t.z), c(t.t));
    [a, b, cc, 0.0, d, e, f, 0.0, g, h, i, 0.0, j, k, l, 1.0]
}

/// The data section, every array starting 4-byte aligned.
#[derive(Default)]
struct Data(Vec<u8>);

impl Data {
    fn at(&mut self) -> usize {
        self.0.resize(align4(self.0.len()), 0);
        self.0.len()
    }
    fn bytes(&mut self, b: &[u8]) -> usize {
        let at = self.at();
        self.0.extend_from_slice(b);
        at
    }
    fn u32s(&mut self, v: &[u32]) -> usize {
        let at = self.at();
        self.0.extend(v.iter().flat_map(|x| x.to_le_bytes()));
        at
    }
    fn f32s(&mut self, v: &[f32]) -> usize {
        let at = self.at();
        self.0.extend(v.iter().flat_map(|x| x.to_le_bytes()));
        at
    }
    /// `x, y, z` triples as normalised `i16` when the box is small enough for
    /// [`QUANT_MAX_STEP`], else as `f32`: `(offset, quant)`.
    fn positions(&mut self, p: &[f64], quantize: bool) -> (usize, Json) {
        if quantize && !p.is_empty() {
            let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
            for v in p.chunks_exact(3) {
                for a in 0..3 {
                    lo[a] = lo[a].min(v[a]);
                    hi[a] = hi[a].max(v[a]);
                }
            }
            let center: [f64; 3] = std::array::from_fn(|a| (lo[a] + hi[a]) * 0.5);
            // a flat axis still needs a non-zero scale
            let half: [f64; 3] = std::array::from_fn(|a| ((hi[a] - lo[a]) * 0.5).max(1e-9));
            if half.iter().all(|h| h / Q <= QUANT_MAX_STEP) {
                let at = self.at();
                for v in p.chunks_exact(3) {
                    for a in 0..3 {
                        let q = ((v[a] - center[a]) / half[a] * Q).round().clamp(-Q, Q) as i16;
                        self.0.extend_from_slice(&q.to_le_bytes());
                    }
                }
                return (at, json!({"center": center, "half": half}));
            }
        }
        let f: Vec<f32> = p.iter().map(|&x| x as f32).collect();
        (self.f32s(&f), Json::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(chunk: &[u8]) -> Json {
        let n = u32::from_le_bytes(chunk[..4].try_into().unwrap()) as usize;
        serde_json::from_slice(&chunk[4..4 + n]).unwrap()
    }

    /// STEP ids of a chunk's products.
    fn product_ids(chunk: &[u8]) -> Vec<u64> {
        let h = head(chunk);
        let n = u32::from_le_bytes(chunk[..4].try_into().unwrap()) as usize;
        let data = &chunk[align4(4 + n)..];
        let at = h["products"]["ids"].as_u64().unwrap() as usize;
        let u = |i: usize| u64::from(u32::from_le_bytes(data[at + i * 4..at + i * 4 + 4].try_into().unwrap()));
        (0..h["products"]["count"].as_u64().unwrap() as usize).map(|i| u(2 * i) | u(2 * i + 1) << 32).collect()
    }

    fn model(name: &str) -> Model {
        let path = format!("{}/../ifcnext-core/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
        Model::from_bytes(std::fs::read(path).unwrap()).unwrap()
    }

    /// Every product once, the same triangles as `meshes`, whatever the chunk size.
    #[test]
    fn chunks_cover_every_product_once() {
        for name in ["geometry.ifc", "wall_opening.ifc"] {
            let m = model(name);
            let whole = crate::meshes(&m, &json!({})).unwrap();
            let whole = head(&whole);
            let total: u64 = whole["batches"].as_array().unwrap().iter().map(|b| b["triangles"].as_u64().unwrap()).sum();
            for budget in [1, 50, 1_000_000] {
                let (mut s, info) = MeshStream::begin(&m, &json!({"instancing": 0})).unwrap();
                assert_eq!(info["products"].as_u64().unwrap() as usize, s.progress().1);
                let (mut ids, mut tris) = (Vec::new(), 0);
                while let Some(c) = s.next(budget) {
                    let h = head(&c);
                    ids.extend(product_ids(&c));
                    // product ranges tile each batch
                    let n = u32::from_le_bytes(c[..4].try_into().unwrap()) as usize;
                    let data = &c[align4(4 + n)..];
                    let at = h["products"]["ranges"].as_u64().unwrap() as usize;
                    let r = |i: usize| u64::from(u32::from_le_bytes(data[at + i * 4..at + i * 4 + 4].try_into().unwrap()));
                    let count = h["products"]["count"].as_u64().unwrap() as usize;
                    for (b, batch) in h["batches"].as_array().unwrap().iter().enumerate() {
                        let sum: u64 = (0..count).map(|p| r(p * 8 + b * 4 + 3)).sum();
                        assert_eq!(sum, batch["triangles"].as_u64().unwrap());
                    }
                    tris += h["batches"].as_array().unwrap().iter().map(|b| b["triangles"].as_u64().unwrap()).sum::<u64>();
                }
                assert_eq!(tris, total, "{name} budget {budget}");
                let mut sorted = ids.clone();
                sorted.sort_unstable();
                sorted.dedup();
                assert_eq!(sorted.len(), ids.len(), "{name}: a product came twice");
                let mut expect: Vec<u64> = whole["products"].as_array().unwrap().iter().map(|p| p["id"].as_u64().unwrap()).collect();
                expect.sort_unstable();
                assert_eq!(sorted, expect, "{name} budget {budget}");
            }
        }
    }

    /// `skip` resumes after the products already sent; every chunk has bounds.
    #[test]
    fn skip_resumes_and_bounds_cover_positions() {
        let m = model("geometry.ifc");
        let all: Vec<u64> = {
            let (mut s, _) = MeshStream::begin(&m, &json!({"instancing": 1})).unwrap();
            let mut ids = Vec::new();
            while let Some(c) = s.next(1) {
                let h = head(&c);
                let n = u32::from_le_bytes(c[..4].try_into().unwrap()) as usize;
                let data = &c[align4(4 + n)..];
                let (lo, hi) = (&h["bounds"][0], &h["bounds"][1]);
                for b in h["batches"].as_array().unwrap() {
                    let at = b["position"].as_u64().unwrap() as usize;
                    if !b["quant"].is_null() {
                        continue;
                    }
                    for v in 0..b["vertices"].as_u64().unwrap() as usize {
                        for a in 0..3 {
                            let x = f32::from_le_bytes(data[at + (v * 3 + a) * 4..at + (v * 3 + a) * 4 + 4].try_into().unwrap()) as f64;
                            assert!(x >= lo[a].as_f64().unwrap() - 1e-3 && x <= hi[a].as_f64().unwrap() + 1e-3);
                        }
                    }
                }
                ids.extend(product_ids(&c));
            }
            ids
        };
        let (mut s, _) = MeshStream::begin(&m, &json!({"instancing": 1})).unwrap();
        let first = product_ids(&s.next(1).unwrap());
        let (mut r, _) = MeshStream::begin(&m, &json!({"instancing": 1, "skip": s.progress().0})).unwrap();
        let mut rest = Vec::new();
        while let Some(c) = r.next(1) {
            rest.extend(product_ids(&c));
        }
        assert_eq!([first, rest].concat(), all);
    }

    #[test]
    fn morton_interleaves() {
        assert_eq!(morton([1, 0, 0]), 1);
        assert_eq!(morton([0, 1, 0]), 2);
        assert_eq!(morton([0, 0, 1]), 4);
        assert_eq!(morton([3, 0, 0]), 0b1001);
        assert!(morton([0, 0, 2]) > morton([1, 1, 1]));
    }

    #[test]
    fn quantised_positions_round_trip() {
        let p = [1.0, 2.0, 3.0, 1.5, 2.25, 3.0, 1.2, 2.1, 3.0];
        let mut d = Data::default();
        let (at, q) = d.positions(&p, true);
        let (c, h) = (q["center"].as_array().unwrap(), q["half"].as_array().unwrap());
        for (i, v) in p.chunks_exact(3).enumerate() {
            for a in 0..3 {
                let b = at + (i * 3 + a) * 2;
                let s = i16::from_le_bytes([d.0[b], d.0[b + 1]]) as f64;
                let back = c[a].as_f64().unwrap() + s / Q * h[a].as_f64().unwrap();
                assert!((back - v[a]).abs() < 1e-4, "{back} vs {}", v[a]);
            }
        }
        // a box too big for the step stays f32
        let (_, q) = Data::default().positions(&[0.0, 0.0, 0.0, 100.0, 0.0, 0.0], true);
        assert!(q.is_null());
    }
}
