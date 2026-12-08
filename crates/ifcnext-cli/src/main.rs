//! `ifcnext` — native command line for IFC files.

use clap::{Parser, Subcommand};
use ifcnext::export::{self, ExportOptions};
use ifcnext::geom::{Kernel, Settings};
use ifcnext::meta::{self, json_str};
use ifcnext::{Model, Value};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

#[derive(Parser)]
#[command(name = "ifcnext", version, about = "Fast IFC toolkit: inspect, validate, query and convert IFC files")]
struct Cli {
    /// Worker threads (default: all cores)
    #[arg(short = 'j', long, global = true)]
    threads: Option<usize>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Header, schema, units and entity statistics
    Info {
        file: PathBuf,
        /// Number of entity types to list (0 = all)
        #[arg(long, default_value_t = 20)]
        top: usize,
    },
    /// Check syntax, duplicate ids and dangling references
    Validate { file: PathBuf },
    /// Print entities by #id or by type name (e.g. `#12 IfcWall`)
    Query {
        file: PathBuf,
        selectors: Vec<String>,
        /// Print decoded attributes as JSON lines
        #[arg(long)]
        json: bool,
    },
    /// Print the spatial decomposition tree
    Tree {
        file: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Export property sets of products (or given ids) as JSON
    Props {
        file: PathBuf,
        /// Only these ids
        #[arg(long = "id")]
        ids: Vec<u64>,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Convert geometry to .obj, .stl, .glb
    Convert {
        input: PathBuf,
        output: PathBuf,
        /// Only these entity types (repeatable / comma separated)
        #[arg(long, value_delimiter = ',')]
        include: Vec<String>,
        /// Skip these entity types (default: IfcOpeningElement,IfcSpace)
        #[arg(long, value_delimiter = ',')]
        exclude: Option<Vec<String>>,
        /// Do not subtract openings
        #[arg(long)]
        no_openings: bool,
        /// Segments per full circle
        #[arg(long, default_value_t = 24)]
        segments: usize,
        /// Y-up output (default for .glb)
        #[arg(long)]
        y_up: bool,
        /// Z-up output (IFC convention; default for .obj/.stl)
        #[arg(long, conflicts_with = "y_up")]
        z_up: bool,
        /// Move the model bounding-box centre to the origin
        #[arg(long)]
        center: bool,
        /// Print per-product warnings
        #[arg(short, long)]
        verbose: bool,
    },
}

type R = Result<ExitCode, Box<dyn std::error::Error>>;

fn load(p: &Path) -> Result<(Model, f64), Box<dyn std::error::Error>> {
    let t = Instant::now();
    let m = Model::open(p)?;
    Ok((m, t.elapsed().as_secs_f64()))
}

fn info(file: &Path, top: usize) -> R {
    let (m, secs) = load(file)?;
    let h = &m.header;
    let k = Kernel::new(&m, Settings::default());
    println!("file          {}", file.display());
    println!("size          {:.2} MB", m.file_size() as f64 / 1e6);
    println!("schema        {}", h.schemas.join(", "));
    println!("description   {}", h.description.join("; "));
    println!("name          {}", h.name);
    println!("timestamp     {}", h.time_stamp);
    println!("author        {}", h.author.join(", "));
    println!("organization  {}", h.organization.join(", "));
    println!("application   {} / {}", h.originating_system, h.preprocessor_version);
    println!("length unit   {} m", k.length_unit);
    println!("angle unit    {} rad", k.angle_unit);
    println!("entities      {}", m.len());
    println!("parse time    {:.3} s ({:.0} MB/s)", secs, m.file_size() as f64 / 1e6 / secs.max(1e-9));
    let counts = m.type_counts();
    println!("types         {}", counts.len());
    let n = if top == 0 { counts.len() } else { top.min(counts.len()) };
    for (t, c) in &counts[..n] {
        println!("  {c:>10}  {t}");
    }
    Ok(ExitCode::SUCCESS)
}

fn validate(file: &Path) -> R {
    let (m, _) = load(file)?;
    use rayon::prelude::*;
    let problems: Vec<String> = m
        .par_iter()
        .flat_map_iter(|e| {
            let mut out = vec![];
            match e.args() {
                Err(er) => out.push(er.0),
                Ok(a) => {
                    fn walk(v: &Value, m: &Model, id: u64, out: &mut Vec<String>) {
                        match v {
                            Value::Ref(r) if !m.contains(*r) => out.push(format!("#{id}: dangling reference #{r}")),
                            Value::List(l) => l.iter().for_each(|x| walk(x, m, id, out)),
                            Value::Typed(_, x) => walk(x, m, id, out),
                            _ => {}
                        }
                    }
                    a.iter().for_each(|v| walk(v, &m, e.id(), &mut out));
                }
            }
            out
        })
        .collect();
    for d in &m.duplicates {
        println!("duplicate id #{d}");
    }
    for p in problems.iter().take(1000) {
        println!("{p}");
    }
    if problems.len() > 1000 {
        println!("... {} more", problems.len() - 1000);
    }
    let n = problems.len() + m.duplicates.len();
    println!("{} entities checked, {} problem(s)", m.len(), n);
    Ok(if n == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

fn query(file: &Path, sel: &[String], json: bool) -> R {
    let (m, _) = load(file)?;
    let out = std::io::stdout();
    let mut out = BufWriter::new(out.lock());
    let mut emit = |e: ifcnext::Entity| -> std::io::Result<()> {
        if json {
            let a = e.args().unwrap_or_default();
            writeln!(out, r#"{{"id":{},"type":{},"args":[{}]}}"#, e.id(), json_str(e.type_name()), a.iter().map(meta::value_json).collect::<Vec<_>>().join(","))
        } else {
            writeln!(out, "{}", e.to_step())
        }
    };
    let mut found = 0;
    for s in sel {
        if let Some(id) = s.strip_prefix('#').and_then(|x| x.parse::<u64>().ok()).or_else(|| s.parse().ok()) {
            if let Some(e) = m.get(id) {
                emit(e)?;
                found += 1;
            }
        } else {
            for e in m.by_type(s) {
                emit(e)?;
                found += 1;
            }
        }
    }
    out.flush()?;
    Ok(if found > 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

fn tree(file: &Path, json: bool) -> R {
    let (m, _) = load(file)?;
    let roots = meta::spatial_tree(&m);
    if json {
        println!("[{}]", roots.iter().map(|r| r.to_json()).collect::<Vec<_>>().join(","));
    } else {
        let mut s = String::new();
        roots.iter().for_each(|r| r.render(&mut s, 0));
        print!("{s}");
    }
    Ok(ExitCode::SUCCESS)
}

fn props(file: &Path, ids: &[u64], output: Option<&Path>) -> R {
    let (m, _) = load(file)?;
    let idx = meta::pset_index(&m);
    let ids: Vec<u64> = if ids.is_empty() {
        let mut v: Vec<u64> = idx.keys().copied().collect();
        v.sort_unstable();
        v
    } else {
        ids.to_vec()
    };
    let mut w: Box<dyn Write> = match output {
        Some(p) => Box::new(BufWriter::new(File::create(p)?)),
        None => Box::new(BufWriter::new(std::io::stdout())),
    };
    writeln!(w, "[")?;
    for (i, id) in ids.iter().enumerate() {
        let Some(e) = m.get(*id) else { continue };
        let a = e.args().unwrap_or_default();
        let s = |k: usize| a.get(k).and_then(|v| v.as_str()).map(|s| s.into_owned()).unwrap_or_default();
        writeln!(
            w,
            r#"{{"id":{},"type":{},"guid":{},"name":{},"properties":{}}}{}"#,
            id,
            json_str(e.type_name()),
            json_str(&s(0)),
            json_str(&s(2)),
            meta::properties_json(&m, &idx, *id),
            if i + 1 < ids.len() { "," } else { "" }
        )?;
    }
    writeln!(w, "]")?;
    w.flush()?;
    Ok(ExitCode::SUCCESS)
}

#[allow(clippy::too_many_arguments)]
fn convert(
    input: &Path,
    output: &Path,
    include: Vec<String>,
    exclude: Option<Vec<String>>,
    no_openings: bool,
    segments: usize,
    y_up: bool,
    z_up: bool,
    center: bool,
    verbose: bool,
) -> R {
    let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "obj" | "stl" | "glb") {
        return Err(format!("unsupported output format '.{ext}' (use .obj, .stl or .glb)").into());
    }
    let (m, t_parse) = load(input)?;
    let mut settings = Settings { segments: segments.clamp(3, 1024), openings: !no_openings, include, ..Settings::default() };
    if let Some(ex) = exclude {
        settings.exclude = ex;
    }
    let t = Instant::now();
    let k = Kernel::new(&m, settings);
    let (shapes, errors) = k.shapes();
    let t_geom = t.elapsed().as_secs_f64();
    let mut opts = ExportOptions { scale: k.length_unit, y_up: if ext == "glb" { !z_up } else { y_up }, ..Default::default() };
    if center {
        opts.offset = export::center(&shapes, k.length_unit);
    }
    let t = Instant::now();
    let mut w = BufWriter::with_capacity(1 << 20, File::create(output)?);
    match ext.as_str() {
        "obj" => {
            let mtl_path = output.with_extension("mtl");
            let mut mtl = BufWriter::new(File::create(&mtl_path)?);
            let name = mtl_path.file_name().unwrap().to_string_lossy().to_string();
            export::write_obj(&shapes, &opts, &mut w, &mut mtl, &name)?;
            mtl.flush()?;
        }
        "stl" => export::write_stl(&shapes, &opts, &mut w)?,
        _ => export::write_glb(&shapes, &opts, &mut w)?,
    }
    w.flush()?;
    let t_write = t.elapsed().as_secs_f64();
    let tris: usize = shapes.iter().map(|s| s.triangle_count()).sum();
    let warnings: usize = shapes.iter().map(|s| s.warnings.len()).sum();
    if verbose {
        for s in &shapes {
            for wmsg in &s.warnings {
                eprintln!("warning #{} {}: {wmsg}", s.id, s.ty);
            }
        }
    }
    for (id, e) in &errors {
        eprintln!("error #{id}: {e}");
    }
    eprintln!(
        "{} products, {} triangles, {} failed, {} warnings | parse {:.3}s, geometry {:.3}s, write {:.3}s",
        shapes.len(),
        tris,
        errors.len(),
        warnings,
        t_parse,
        t_geom,
        t_write
    );
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(n) = cli.threads {
        let _ = rayon::ThreadPoolBuilder::new().num_threads(n.max(1)).build_global();
    }
    let r = match cli.cmd {
        Cmd::Info { file, top } => info(&file, top),
        Cmd::Validate { file } => validate(&file),
        Cmd::Query { file, selectors, json } => query(&file, &selectors, json),
        Cmd::Tree { file, json } => tree(&file, json),
        Cmd::Props { file, ids, output } => props(&file, &ids, output.as_deref()),
        Cmd::Convert { input, output, include, exclude, no_openings, segments, y_up, z_up, center, verbose } => {
            convert(&input, &output, include, exclude, no_openings, segments, y_up, z_up, center, verbose)
        }
    };
    match r {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}
