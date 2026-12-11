//! `ifcnext convert`: geometry to .obj, .stl or .glb, streamed in batches.
//!
//! Products are tessellated in parallel, [`BATCH`] at a time, on the calling
//! thread while a writer thread adds the previous batch to the [`MeshSink`].

use super::Ctx;
use crate::cli::{ConvertArgs, Format};
use crate::error::{Fail, R};
use crate::output::Out;
use ifcnext::export::{Bounds, ExportOptions, GlbWriter, ObjWriter, StlWriter};
use ifcnext::geom::{Kernel, Settings, Shape};
use rayon::prelude::*;
use serde_json::json;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

/// Products tessellated per batch.
const BATCH: usize = 4096;
/// Batches computed ahead of the writer.
const BATCHES_AHEAD: usize = 2;
/// Write buffer of the .obj / .stl output.
const OUTPUT_BUFFER: usize = 1 << 20;
/// Bytes in a megabyte (`--glb-split-mb`).
const MB_SHIFT: u32 = 20;

/// Each product's shape (`None`: no geometry), or why it failed.
type Batch = Vec<(u64, Result<Option<Shape>, String>)>;

/// Tessellate `ids` in parallel; a panic fails only its product.
fn shapes(k: &Kernel, ids: &[u64]) -> Batch {
    ids.par_iter()
        .map(|&id| {
            let r = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| k.shape(id))) {
                Ok(Ok(s)) => Ok(s),
                Ok(Err(e)) => Err(e.0),
                Err(p) => {
                    ifcnext_ops::log::record(log::Level::Error, "ifcnext::geom", format_args!("#{id}: panic while meshing: {}", ifcnext_ops::panic_message(p.as_ref())));
                    Err("internal error".into())
                }
            };
            (id, r)
        })
        .collect()
}

/// The output file(s) of one conversion.
enum MeshSink {
    Obj(ObjWriter<BufWriter<File>, BufWriter<File>>, PathBuf),
    Stl(StlWriter<BufWriter<File>>, PathBuf),
    Glb(GlbSplitter),
}

impl MeshSink {
    /// The writer for `ext` (`obj`, `stl` or `glb`); .obj also writes a .mtl next to it.
    fn new(ext: &str, output: &Path, opts: &ExportOptions, glb_split_bytes: usize) -> io::Result<MeshSink> {
        let create = |p: &Path| File::create(p).map(|f| BufWriter::with_capacity(OUTPUT_BUFFER, f));
        Ok(match ext {
            "obj" => {
                let mtl_path = output.with_extension("mtl");
                let name = mtl_path.file_name().unwrap().to_string_lossy().to_string();
                MeshSink::Obj(ObjWriter::new(create(output)?, BufWriter::new(File::create(&mtl_path)?), &name, opts)?, output.to_path_buf())
            }
            "stl" => MeshSink::Stl(StlWriter::new(create(output)?, opts)?, output.to_path_buf()),
            _ => MeshSink::Glb(GlbSplitter::new(output, opts, glb_split_bytes)),
        })
    }

    fn add(&mut self, s: &Shape) -> io::Result<()> {
        match self {
            MeshSink::Obj(o, _) => o.add(s),
            MeshSink::Stl(o, _) => o.add(s),
            MeshSink::Glb(g) => g.add(s),
        }
    }

    /// Complete the output; the files written (the .mtl of an .obj is not listed).
    fn finish(self) -> io::Result<Vec<PathBuf>> {
        match self {
            MeshSink::Obj(o, p) => {
                let (mut a, mut b) = o.finish()?;
                a.flush()?;
                b.flush()?;
                Ok(vec![p])
            }
            MeshSink::Stl(o, p) => {
                o.finish()?.flush()?;
                Ok(vec![p])
            }
            MeshSink::Glb(g) => g.finish(),
        }
    }
}

/// A .glb output that starts a new file whenever the binary buffer grows past
/// `limit` bytes. Unsplit, the output is `out.glb`; split, it is
/// `out.part1.glb`, `out.part2.glb`, ... (no empty last part).
struct GlbSplitter {
    glb: GlbWriter,
    output: PathBuf,
    limit: usize,
    /// Parts written so far.
    parts: Vec<PathBuf>,
}

impl GlbSplitter {
    fn new(output: &Path, opts: &ExportOptions, limit: usize) -> GlbSplitter {
        GlbSplitter { glb: GlbWriter::new(opts), output: output.to_path_buf(), limit, parts: Vec::new() }
    }

    fn part_path(&self, n: usize) -> PathBuf {
        let stem = self.output.file_stem().unwrap_or_default().to_string_lossy();
        self.output.with_file_name(format!("{stem}.part{n}.glb"))
    }

    /// Write what was added so far to `p` (the writer starts over empty).
    fn write(&mut self, p: PathBuf) -> io::Result<()> {
        let mut f = BufWriter::new(File::create(&p)?);
        self.glb.finish(&mut f)?;
        f.flush()?;
        self.parts.push(p);
        Ok(())
    }

    fn add(&mut self, s: &Shape) -> io::Result<()> {
        self.glb.add(s);
        if self.glb.bin_len() > self.limit {
            self.write(self.part_path(self.parts.len() + 1))?;
        }
        Ok(())
    }

    fn finish(mut self) -> io::Result<Vec<PathBuf>> {
        if self.parts.is_empty() {
            self.write(self.output.clone())?;
        } else if self.glb.node_count() > 0 {
            self.write(self.part_path(self.parts.len() + 1))?;
        }
        Ok(self.parts)
    }
}

/// What the writer saw.
#[derive(Default)]
struct Stats {
    products: usize,
    triangles: usize,
    warnings: usize,
    errors: Vec<(u64, String)>,
}

impl Stats {
    /// Count one product's result and add its shape to `sink`.
    fn add(&mut self, sink: &mut MeshSink, id: u64, r: Result<Option<Shape>, String>, verbose: bool) -> io::Result<()> {
        match r {
            Ok(Some(s)) => {
                self.products += 1;
                self.triangles += s.triangle_count();
                self.warnings += s.warnings.len();
                if verbose {
                    for w in &s.warnings {
                        eprintln!("warning #{} {}: {w}", s.id, s.ty);
                    }
                }
                sink.add(&s)
            }
            Ok(None) => Ok(()),
            Err(e) => {
                self.errors.push((id, e));
                Ok(())
            }
        }
    }
}

/// Seconds spent in each phase.
struct Times {
    parse: f64,
    prepare: f64,
    write: f64,
}

pub fn run(cx: &Ctx, a: ConvertArgs) -> R {
    let ConvertArgs { input, output, include, exclude, no_openings, segments, y_up, z_up, center, glb_split_mb } = a;
    let verbose = cx.verbose > 0;
    let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "obj" | "stl" | "glb") {
        return Err(Fail::input(format!("unsupported output format '.{ext}' (use .obj, .stl or .glb)")));
    }
    let (m, parse) = cx.load(&input)?;
    let mut settings = Settings { segments: segments.clamp(3, 1024), openings: !no_openings, include, ..Settings::default() };
    if let Some(ex) = exclude {
        settings.exclude = ex;
    }
    let t = Instant::now();
    let k = Kernel::new(&m, settings);
    let ids = k.products();
    let prepare = t.elapsed().as_secs_f64();
    let mut opts = ExportOptions { scale: k.length_unit, y_up: if ext == "glb" { !z_up } else { y_up }, ..Default::default() };
    if center {
        // first pass: bounding box only
        let mut bounds = Bounds::default();
        for chunk in ids.chunks(BATCH) {
            for (_, r) in shapes(&k, chunk) {
                if let Ok(Some(s)) = r {
                    bounds.add(&s, k.length_unit);
                }
            }
        }
        if let Some(c) = bounds.center() {
            opts.offset = c;
        }
    }

    let t = Instant::now();
    let mut sink = MeshSink::new(&ext, &output, &opts, glb_split_mb << MB_SHIFT)?;
    let mut stats = Stats::default();
    // geometry of the next batch is computed while this one is written
    let (tx, rx) = std::sync::mpsc::sync_channel::<Batch>(BATCHES_AHEAD);
    let written: Result<(), Fail> = std::thread::scope(|sc| {
        let writer = sc.spawn(|| -> Result<(), Fail> {
            for b in rx {
                for (id, r) in b {
                    stats.add(&mut sink, id, r, verbose)?;
                }
            }
            Ok(())
        });
        for chunk in ids.chunks(BATCH) {
            if tx.send(shapes(&k, chunk)).is_err() {
                break; // the writer failed; its error is reported below
            }
        }
        drop(tx);
        writer.join().unwrap_or_else(|_| Err(Fail::internal("writer thread panicked")))
    });
    written?;
    let files = sink.finish()?;
    let times = Times { parse, prepare, write: t.elapsed().as_secs_f64() };
    summary(cx.fmt, &stats, &files, &times)?;
    Ok(ExitCode::SUCCESS)
}

/// Product errors and a one-line summary on stderr; in machine formats also a
/// JSON document on stdout.
fn summary(fmt: Format, st: &Stats, files: &[PathBuf], t: &Times) -> io::Result<()> {
    for (id, e) in &st.errors {
        eprintln!("error #{id}: {e}");
    }
    eprintln!(
        "{} products, {} triangles, {} failed, {} warnings | parse {:.3}s, prepare {:.3}s, geometry+write {:.3}s",
        st.products,
        st.triangles,
        st.errors.len(),
        st.warnings,
        t.parse,
        t.prepare,
        t.write
    );
    if fmt != Format::Text {
        let mut out = Out::new(fmt);
        out.doc(&json!({
            "products": st.products, "triangles": st.triangles, "failed": st.errors.len(), "warnings": st.warnings,
            "errors": st.errors.iter().map(|(id, e)| json!({"id": id, "error": e})).collect::<Vec<_>>(),
            "files": files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "seconds": {"parse": t.parse, "prepare": t.prepare, "geometry_and_write": t.write},
        }))?;
        out.w.flush()?;
    }
    Ok(())
}
