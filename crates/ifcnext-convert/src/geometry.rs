//! Geometry formats: products are tessellated in parallel, [`BATCH`] at a
//! time, while another thread adds the previous batch to the output, so a
//! model of any size streams through bounded memory (GLB and glTF keep their
//! binary buffer until the file is written).

use crate::output::{sibling, Output, Sink};
use crate::usd::UsdWriter;
use crate::{Error, Format, GeometryReport, Options, Report, Result};
use ifcnext::export::{Bounds, ExportOptions, GlbNode, GlbWriter, ObjWriter, StlWriter};
use ifcnext::geom::{Kernel, Settings, Shape};
use ifcnext::query::Query;
use ifcnext::{FxSet, Model};
use rayon::prelude::*;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Products tessellated per batch.
const BATCH: usize = 4096;
/// Batches computed ahead of the writer.
#[cfg(not(target_arch = "wasm32"))]
const BATCHES_AHEAD: usize = 2;
/// Default GLB part size: a new file past 1.5 GiB of binary buffer.
pub(crate) const DEFAULT_SPLIT: usize = 1536 << 20;

/// How shapes are packed for a GLB or glTF: the export options, and whether shared meshes stay shared.
type Packing = (ExportOptions, bool);

/// A product of a batch: its shape (`None`: no geometry) or why it failed,
/// for a GLB or glTF the shape packed (its parts are then dropped), and how
/// far from the origin it is written, in metres (see [`reach`]).
type Item = (u64, std::result::Result<Option<Shape>, String>, Option<GlbNode>, f64);
type Batch = Vec<Item>;

/// From here on (metres from the origin) the 32-bit numbers of the geometry
/// formats are more than a millimetre apart.
const FAR: f64 = 16_384.0;

/// The largest coordinate a point of each part of `s` is written with. One
/// point is enough: next to [`FAR`] a product is small.
fn reach(o: &ExportOptions, s: &Shape) -> f64 {
    let world = o.world(s);
    let points = s.parts.iter().filter_map(|p| match &p.instance {
        Some(i) => i.mesh.pos.first().map(|&q| i.transform.point(q)),
        None => p.mesh.pos.first().copied(),
    });
    points.map(|q| world.point(q)).fold(0.0, |far, q| far.max(q.x.abs()).max(q.y.abs()).max(q.z.abs()))
}

/// What to tell when the model is written `reach` metres from the origin.
fn far_warning(reach: f64, centred: bool) -> Option<String> {
    // (f32: 23 binary digits behind the first)
    let step = (reach.log2().floor() - 23.0).exp2();
    let step = if step < 1.0 { format!("{:.0} mm", step * 1000.0) } else { format!("{step:.0} m") };
    let what = format!("points are written up to {:.0} km from the origin, where the 32-bit numbers of this format are {step} apart: shapes come out distorted", reach / 1000.0);
    (reach >= FAR && reach.is_finite()).then(|| if centred { what } else { format!("{what}. Move the model to the origin with \"center\" (--center)") })
}

/// Elements named in a warning, at most.
const NAMED: usize = 5;

/// What to tell when elements, or everything, are not in the file though nothing failed.
fn left_out(m: &Model, stats: &Stats, o: &Options) -> Option<String> {
    let (written, failed) = (stats.report.products, stats.report.failed.len());
    let named = |ids: &[u64]| {
        let list: Vec<String> = ids.iter().take(NAMED).map(|&id| format!("#{id} {}", m.type_of(id).unwrap_or("?"))).collect();
        format!("{}{}", list.join(", "), if ids.len() > NAMED { ", ..." } else { "" })
    };
    // nobody looks for a grid, a text, an alignment or an analysis model among the solids, unless there is nothing else
    let mut bodiless = stats.bodiless.clone();
    if written > 0 {
        let line_like = |ty: &str| ty.starts_with("IFCALIGNMENT") || ty.starts_with("IFCSTRUCTURAL") || !ifcnext::types::is_physical(ty);
        bodiless.retain(|&id| m.type_of(id).is_some_and(|ty| !line_like(ty)));
    }
    bodiless.sort_unstable();
    let empty = if written == 0 { ": the file is empty" } else { "" };
    if !bodiless.is_empty() {
        let (n, s, have) = if bodiless.len() == 1 { (1, "", "has") } else { (bodiless.len(), "s", "have") };
        return Some(format!("{n} element{s} {have} no solid or surface (only lines, points or a box, or openings take all of it away) and cannot be written{empty}: {}", named(&bodiless)));
    }
    if written > 0 {
        return None;
    }
    if failed > 0 {
        return Some(if failed == 1 { "the only element could not be built: the file is empty".into() } else { format!("none of the {failed} elements could be built: the file is empty") });
    }
    let types = if o.types.is_empty() && o.filters.is_empty() { types_with_shape(m) } else { vec![] };
    Some(if types.is_empty() {
        "no element with a shape was found: the file is empty".into()
    } else {
        format!("no element is placed in the model, only types have a shape (a product library): the file is empty: {}", named(&types))
    })
}

/// The type objects with a shape of their own (`IfcTypeProduct.RepresentationMaps`).
fn types_with_shape(m: &Model) -> Vec<u64> {
    const REPRESENTATION_MAPS: usize = 6;
    let counts = m.type_counts();
    let types = counts.iter().map(|(t, _)| *t).filter(|t| t.ends_with("TYPE") || t.ends_with("STYLE"));
    let shaped = |e: &ifcnext::Entity| e.args().is_ok_and(|a| a.get(REPRESENTATION_MAPS).is_some_and(|v| !v.as_refs().is_empty()));
    let mut ids: Vec<u64> = types.flat_map(|t| m.by_type(t).filter(shaped).map(|e| e.id()).collect::<Vec<_>>()).collect();
    ids.sort_unstable();
    ids
}

/// Tessellate `ids` in parallel; a panic fails only its product. With `glb`,
/// each shape is also packed for a GLB with these options, in the task that
/// built it: the writer that adds the batch in order is then left little to do.
fn shapes(k: &Kernel, ids: &[u64], opts: &ExportOptions, glb: Option<&Packing>) -> Batch {
    ids.par_iter()
        .map(|&id| {
            let mut r = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| k.shape(id))) {
                Ok(Ok(s)) => Ok(s),
                Ok(Err(e)) => Err(e.0),
                Err(p) => {
                    let msg = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
                    log::error!(target: "ifcnext::geom", "#{id}: panic while meshing: {msg}");
                    Err("internal error".into())
                }
            };
            let far = r.as_ref().ok().and_then(Option::as_ref).map_or(0.0, |s| reach(opts, s));
            let packed = match (&mut r, glb) {
                (Ok(Some(s)), Some((o, share))) if s.triangle_count() > 0 => {
                    let n = if *share { GlbNode::with_instances(o, s) } else { GlbNode::new(o, s) };
                    // freed here, in parallel, not by the writer
                    s.parts = Vec::new();
                    Some(n)
                }
                _ => None,
            };
            (id, r, packed, far)
        })
        .collect()
}

/// Base64 (RFC 4648, with padding), for a glTF `data:` URI.
fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(A[(n >> 18) as usize & 63] as char);
        s.push(A[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    s
}

/// A file name as a relative URI reference (RFC 3986): everything but the
/// unreserved characters percent-encoded, so `#`, `%`, `?` and spaces stay part of the name.
fn uri_encode(name: &str) -> String {
    let mut s = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// Largest picture file that is put into an output.
const PICTURE_MAX: u64 = 256 << 20;

/// The file `name` of a model whose pictures are in `folder`: there, or, as models often name the folder of the
/// computer that wrote them, the file of that name. Nothing outside of the folder is read.
fn picture(folder: &Path, name: &str) -> Option<Vec<u8>> {
    if name.contains("://") {
        return None;
    }
    let folder = folder.canonicalize().ok()?;
    let name = name.replace('\\', "/");
    let file_name = name.rsplit('/').next()?;
    let read = |n: &str| {
        let path = folder.join(n).canonicalize().ok().filter(|p| p.starts_with(&folder))?;
        let about = path.metadata().ok().filter(|a| a.is_file() && a.len() <= PICTURE_MAX)?;
        let mut bytes = Vec::with_capacity(about.len() as usize);
        std::fs::File::open(&path).ok()?.take(PICTURE_MAX).read_to_end(&mut bytes).ok()?;
        ifcnext::geom::mime(&bytes).map(|_| bytes)
    };
    read(&name).or_else(|| read(file_name))
}

/// The output of one geometry conversion.
enum GeomSink {
    Obj(ObjWriter<Sink, Sink>),
    Stl(StlWriter<Sink>),
    Glb { glb: GlbWriter, limit: usize, parts: usize },
    Gltf { glb: GlbWriter, embed: bool },
    Usd(UsdWriter<Sink>),
}

impl GeomSink {
    fn new(format: Format, o: &Options, opts: &ExportOptions, out: &mut Output) -> Result<GeomSink> {
        let main = out.main().to_path_buf();
        Ok(match format {
            Format::Obj => {
                // `mtllib` takes names separated by spaces and `#` starts a comment:
                // the material file's name has neither
                let stem: String = main.file_stem().map(|n| n.to_string_lossy().chars().map(|c| if c.is_whitespace() || c == '#' { '_' } else { c }).collect()).unwrap_or_else(|| "materials".into());
                let mtl_path = main.with_file_name(format!("{stem}.mtl"));
                let name = format!("{stem}.mtl");
                let obj = out.create(&main)?;
                let mtl = out.create(&mtl_path)?;
                GeomSink::Obj(ObjWriter::new(obj, mtl, &name, opts)?)
            }
            Format::Stl => GeomSink::Stl(StlWriter::new(out.create(&main)?, opts)?),
            Format::Glb => {
                let limit = if out.is_memory() { usize::MAX } else { o.split_bytes.filter(|&b| b > 0).unwrap_or(DEFAULT_SPLIT) };
                GeomSink::Glb { glb: GlbWriter::new(opts), limit, parts: 0 }
            }
            Format::Gltf => GeomSink::Gltf { glb: GlbWriter::new(opts), embed: o.embed || out.is_memory() },
            Format::Usda => GeomSink::Usd(UsdWriter::new(out.create(&main)?, opts, opts.y_up)?),
            _ => unreachable!("not a geometry format"),
        })
    }

    /// The options shapes are packed with for this output ([`GlbNode`]): GLB and glTF only.
    fn glb_options(&self) -> Option<Packing> {
        match self {
            GeomSink::Glb { glb, .. } | GeomSink::Gltf { glb, .. } => Some((glb.options().clone(), glb.shares_instances())),
            _ => None,
        }
    }

    /// Add a shape; `packed` is the shape packed for a GLB or glTF, whose parts are then gone.
    fn add(&mut self, s: &Shape, packed: Option<GlbNode>, out: &mut Output) -> Result<()> {
        match self {
            GeomSink::Obj(w) => w.add(s)?,
            GeomSink::Stl(w) => w.add(s)?,
            GeomSink::Glb { glb, limit, parts } => {
                match packed {
                    Some(n) => glb.add_node(n),
                    None => glb.add(s),
                }
                if glb.bin_len() > *limit {
                    *parts += 1;
                    let p = part_path(out, *parts);
                    write_glb(glb, out, p)?;
                }
            }
            GeomSink::Gltf { glb, .. } => match packed {
                Some(n) => glb.add_node(n),
                None => glb.add(s),
            },
            GeomSink::Usd(w) => w.add(s)?,
        }
        Ok(())
    }

    fn finish(self, out: &mut Output) -> Result<()> {
        match self {
            GeomSink::Obj(w) => {
                let (a, b) = w.finish()?;
                out.finish(a)?;
                out.finish(b)
            }
            GeomSink::Stl(w) => out.finish(w.finish()?),
            GeomSink::Glb { mut glb, parts, .. } => {
                let written = if parts == 0 {
                    let main = out.main().to_path_buf();
                    write_glb(&mut glb, out, main)?;
                    0
                } else if glb.node_count() > 0 {
                    let p = part_path(out, parts + 1);
                    write_glb(&mut glb, out, p)?;
                    parts + 1
                } else {
                    parts
                };
                // what an earlier conversion to this name left: its single file, or
                // parts past the last one written now
                if !out.is_memory() {
                    if written > 0 {
                        let main = out.main().to_path_buf();
                        out.remove_after_commit(main);
                    }
                    let mut n = written + 1;
                    while part_path(out, n).exists() {
                        let p = part_path(out, n);
                        out.remove_after_commit(p);
                        n += 1;
                    }
                }
                Ok(())
            }
            GeomSink::Gltf { mut glb, embed } => {
                let main = out.main().to_path_buf();
                let bin_path = sibling(&main, "bin");
                let bin_name = bin_path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "buffer.bin".into());
                let (json, bin) = glb.finish_parts(|b| Some(if embed { format!("data:application/octet-stream;base64,{}", base64(b)) } else { uri_encode(&bin_name) }));
                let mut j = out.create(&main)?;
                j.write_all(json.as_bytes())?;
                out.finish(j)?;
                if !embed && !bin.is_empty() {
                    let mut b = out.create(&bin_path)?;
                    b.write_all(&bin)?;
                    out.finish(b)?;
                }
                Ok(())
            }
            GeomSink::Usd(w) => out.finish(w.finish()?),
        }
    }
}

/// `out.part3.glb` next to `out.glb`.
fn part_path(out: &Output, n: usize) -> PathBuf {
    let main = out.main();
    let stem = main.file_stem().unwrap_or_default().to_string_lossy();
    main.with_file_name(format!("{stem}.part{n}.glb"))
}

/// Write what the GLB builder holds to `p` (the builder starts over empty).
fn write_glb(glb: &mut GlbWriter, out: &mut Output, p: PathBuf) -> Result<()> {
    let mut f = out.create(&p)?;
    glb.finish(&mut f).map_err(glb_error)?;
    out.finish(f)
}

/// The GLB writer's own error is the 4 GiB limit, of kind `Other`; those of the output have other kinds.
fn glb_error(e: std::io::Error) -> Error {
    if e.kind() == std::io::ErrorKind::Other {
        Error::limit(e.to_string())
    } else {
        e.into()
    }
}

/// What the writer saw.
#[derive(Default)]
struct Stats {
    report: GeometryReport,
    /// Products that have a representation but nothing with a surface in it.
    bodiless: Vec<u64>,
    /// The farthest a product is written from the origin, in metres.
    reach: f64,
}

impl Stats {
    fn add(&mut self, sink: &mut GeomSink, out: &mut Output, (id, r, packed, far): Item) -> Result<()> {
        self.reach = self.reach.max(far);
        match r {
            Ok(Some(s)) => {
                let n = packed.as_ref().map_or_else(|| s.triangle_count(), GlbNode::triangles);
                self.report.warnings += s.warnings.len();
                for w in &s.warnings {
                    log::debug!(target: "ifcnext::geom", "#{} {}: {w}", s.id, s.ty);
                }
                if n > 0 {
                    self.report.products += 1;
                    self.report.triangles += n;
                    sink.add(&s, packed, out)?;
                } else {
                    self.bodiless.push(id);
                }
                Ok(())
            }
            Ok(None) => {
                self.bodiless.push(id);
                Ok(())
            }
            Err(e) => {
                self.report.failed.push((id, e));
                Ok(())
            }
        }
    }
}

/// The products to convert, in id order.
/// `stand_ins`: the include list has the IFC2X3 occurrence classes of
/// stand-ins (`IfcFlowSegment` for `IfcDuctSegment`), so only the query's
/// own elements of those classes are kept.
fn selected_products(m: &Model, k: &Kernel, o: &Options, stand_ins: bool) -> Result<Vec<u64>> {
    let mut ids = k.products();
    if !o.filters.is_empty() || stand_ins {
        let q = Query { types: o.types.clone(), filters: o.parsed_filters()?, select: Some(vec!["id".into()]), limit: None };
        let mut keep: FxSet<u64> = FxSet::default();
        q.run(m, |r| {
            keep.insert(r.id);
            true
        })?;
        ids.retain(|id| keep.contains(id));
    }
    Ok(ids)
}

pub(crate) fn write(m: &Model, format: Format, o: &Options, out: &mut Output, report: &mut Report) -> Result<()> {
    let mut settings = Settings { segments: o.segments.clamp(3, 1024), openings: o.openings, ..Settings::default() };
    if let Some(ex) = &o.exclude {
        settings.exclude = ex.clone();
    }
    let share = o.instances > 0 && matches!(format, Format::Glb | Format::Gltf);
    if share {
        settings.min_uses_to_share = o.instances;
    }
    let mut stand_ins = false;
    if !o.types.is_empty() {
        let q = Query { types: o.types.clone(), ..Query::default() };
        settings.include = q.resolve_types(m);
        // IFC2X3: an IFC4 class (IfcDuctSegment) is occurrences of a generic one (IfcFlowSegment)
        for (_, occ, _, _) in q.stand_ins(m).summary() {
            if !settings.include.iter().any(|t| t == occ) {
                settings.include.push(occ.to_string());
                stand_ins = true;
            }
        }
        if settings.include.is_empty() {
            // no class matches: nothing to convert (an empty include would mean everything)
            settings.include = vec!["-".into()];
        }
    }
    let mut k = Kernel::new(m, settings);
    if matches!(format, Format::Glb | Format::Gltf) {
        report.warnings.extend(k.read_textures(|name| picture(o.pictures.as_deref()?, name)));
    }
    let ids = selected_products(m, &k, o, stand_ins)?;
    let y_up = o.y_up.unwrap_or(matches!(format, Format::Glb | Format::Gltf));
    let mut opts = ExportOptions { scale: k.length_unit, y_up, ..Default::default() };
    if o.center {
        // a first pass for the bounding box only
        let mut bounds = Bounds::default();
        for chunk in ids.chunks(BATCH) {
            for (_, r, ..) in shapes(&k, chunk, &opts, None) {
                if let Ok(Some(s)) = r {
                    bounds.add(&s, k.length_unit);
                }
            }
        }
        if let Some(c) = bounds.center() {
            opts.offset = c;
        }
    }
    let mut sink = GeomSink::new(format, o, &opts, out)?;
    if let GeomSink::Glb { glb, .. } | GeomSink::Gltf { glb, .. } = &mut sink {
        glb.share_instances(share);
    }
    let mut stats = Stats::default();
    pipeline(&k, &ids, &opts, &mut sink, out, &mut stats)?;
    sink.finish(out)?;
    stats.report.failed.sort_by_key(|f| f.0);
    report.warnings.extend(ifcnext::units::unit_warnings(m));
    // OBJ is text: its numbers keep the micrometre anywhere
    if format != Format::Obj {
        report.warnings.extend(far_warning(stats.reach, o.center));
    }
    report.warnings.extend(left_out(m, &stats, o));
    report.geometry = Some(stats.report);
    Ok(())
}

/// Tessellate batch after batch; the previous batch is written meanwhile.
#[cfg(not(target_arch = "wasm32"))]
fn pipeline(k: &Kernel, ids: &[u64], opts: &ExportOptions, sink: &mut GeomSink, out: &mut Output, stats: &mut Stats) -> Result<()> {
    // packed by the tasks that build the shapes, unless there is a single
    // thread: the writer's own thread then packs while the next batch is built
    let glb = if rayon::current_num_threads() > 1 { sink.glb_options() } else { None };
    let (tx, rx) = std::sync::mpsc::sync_channel::<Batch>(BATCHES_AHEAD);
    std::thread::scope(|sc| {
        let writer = sc.spawn(move || -> Result<()> {
            for b in rx {
                for item in b {
                    stats.add(sink, out, item)?;
                }
            }
            Ok(())
        });
        for chunk in ids.chunks(BATCH) {
            if tx.send(shapes(k, chunk, opts, glb.as_ref())).is_err() {
                break; // the writer failed; its error is returned below
            }
        }
        drop(tx);
        writer.join().unwrap_or_else(|_| Err(Error::new(crate::ErrorKind::Io, "the geometry writer panicked")))
    })
}

/// A browser has no threads to spare: tessellate and write in turn.
#[cfg(target_arch = "wasm32")]
fn pipeline(k: &Kernel, ids: &[u64], opts: &ExportOptions, sink: &mut GeomSink, out: &mut Output, stats: &mut Stats) -> Result<()> {
    let glb = sink.glb_options();
    for chunk in ids.chunks(BATCH) {
        for item in shapes(k, chunk, opts, glb.as_ref()) {
            stats.add(sink, out, item)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn glb_errors_keep_their_kind() {
        use crate::ErrorKind;
        use std::io;
        assert_eq!(super::glb_error(io::Error::other("too large")).kind, ErrorKind::Limit);
        assert_eq!(super::glb_error(io::ErrorKind::StorageFull.into()).kind, ErrorKind::Io);
    }

    #[test]
    fn far_from_the_origin_is_told() {
        use super::far_warning;
        assert_eq!(far_warning(0.0, false), None);
        assert_eq!(far_warning(10_000.0, false), None);
        let w = far_warning(6_600_000.0, false).unwrap();
        assert!(w.contains("6600 km") && w.contains("500 mm apart") && w.contains("--center"), "{w}");
        assert!(!far_warning(20_000.0, true).unwrap().contains("--center"), "already centred: the model itself is that wide");
    }

    #[test]
    fn base64_matches_rfc_4648() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(super::base64(&[0xff, 0xfe, 0xfd]), "//79");
    }
}
