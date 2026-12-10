//! `ifcnext` command line, designed for people, scripts and AI agents:
//! - every command can emit machine-readable output (`--format json|ndjson|csv`);
//! - errors are JSON on stderr in machine formats, with stable codes and
//!   exit codes (0 ok, 1 nothing found / problems, 2 bad input, 3 internal);
//! - `describe` prints a JSON description of all commands, fields and the
//!   filter syntax, generated from the same definitions as the parser;
//! - large files stream: results are produced in bounded batches.

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use ifcnext::export::{ExportOptions, GlbWriter, ObjWriter, StlWriter};
use ifcnext::geom::{Kernel, Settings, Shape};
use ifcnext::meta::{self, json_str};
use ifcnext::query::{self, Val};
use ifcnext::{Model, OpenOptions, Value};
use ifcnext_ops::ops::model as model_ops;
use ifcnext_ops::ErrorCode;
use serde_json::{json, Value as Json};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

mod http;
mod mcp;
mod workspace;
mod write;

#[derive(Parser)]
#[command(name = "ifcnext", version, about = "Fast IFC toolkit for people, scripts and AI agents: inspect, validate, query, index and convert IFC files")]
struct Cli {
    /// Worker threads (default: all cores)
    #[arg(short = 'j', long, global = true)]
    threads: Option<usize>,
    /// Output format (machine formats also report errors as JSON on stderr)
    #[arg(short = 'f', long, global = true, value_enum, default_value_t = Format::Text)]
    format: Format,
    /// Ignore a saved index (<file>.ifcx) and re-scan the file
    #[arg(long, global = true)]
    no_index: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    Text,
    Json,
    Ndjson,
    Csv,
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
    Validate {
        file: PathBuf,
        /// Maximum problems to list
        #[arg(long, default_value_t = 1000)]
        max: usize,
    },
    /// Build and save the index (<file>.ifcx) so later commands open instantly
    Index {
        file: PathBuf,
        /// Index location (default: <file>.ifcx)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Print raw entities by #id or by type name / glob (e.g. `#12 IfcWall Ifc*Type`)
    Query {
        file: PathBuf,
        selectors: Vec<String>,
        /// Same as --format ndjson
        #[arg(long)]
        json: bool,
    },
    /// Query objects as flat records: filter, select fields, group and count.
    ///
    /// Fields: id, type, guid, name, description, object_type, tag, storey,
    /// container, type_name, material, props, and any property or quantity
    /// as `Pset.Property`. Filters: `FIELD=VALUE` (`*` wildcard), `!=`, `~`
    /// (contains), `>`, `>=`, `<`, `<=`, `FIELD?` (exists), `!FIELD?` (missing).
    #[command(alias = "select")]
    Elements {
        file: PathBuf,
        /// Entity types or globs, case-insensitive (repeatable / comma separated)
        #[arg(short = 't', long = "type", value_delimiter = ',')]
        types: Vec<String>,
        /// Filter expression (repeatable, all must match)
        #[arg(short = 'w', long = "where")]
        filters: Vec<String>,
        /// Fields to output (comma separated; default: everything)
        #[arg(short, long, value_delimiter = ',')]
        select: Option<Vec<String>>,
        /// Group by these fields and count
        #[arg(short, long, value_delimiter = ',')]
        group_by: Vec<String>,
        /// With --group-by: also sum these numeric fields
        #[arg(long, value_delimiter = ',')]
        sum: Vec<String>,
        /// Stop after N records
        #[arg(short, long)]
        limit: Option<usize>,
        /// Only print the number of matches
        #[arg(long)]
        count: bool,
    },
    /// Print the spatial decomposition tree
    Tree { file: PathBuf },
    /// Export property sets of objects (or given ids) as JSON
    Props {
        file: PathBuf,
        /// Only these ids
        #[arg(long = "id", value_delimiter = ',')]
        ids: Vec<u64>,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Convert geometry to .obj, .stl, .glb (streamed in batches)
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
        /// Move the model bounding-box centre to the origin (needs an extra pass)
        #[arg(long)]
        center: bool,
        /// Start a new .glb part when the binary buffer exceeds this many MB
        #[arg(long, default_value_t = 1536)]
        glb_split_mb: usize,
        /// Print per-product warnings
        #[arg(short, long)]
        verbose: bool,
    },
    /// Write IFC from glTF / GLB / OBJ geometry plus a JSON metadata sidecar.
    ///
    /// Each glTF node with a mesh (each OBJ object or group) becomes one
    /// element. The sidecar sets schema, units, project, storeys, materials,
    /// types, and maps object names (`match` globs) to classes, property sets
    /// and quantities; see docs/ABI.md (Writer) for the element fields.
    Write {
        input: PathBuf,
        output: PathBuf,
        /// JSON metadata sidecar
        #[arg(short, long)]
        meta: Option<PathBuf>,
        /// IFC4 (default) or IFC2X3 (overrides the sidecar)
        #[arg(long)]
        schema: Option<String>,
        /// IFC length unit: m, cm, mm, ft, in (overrides the sidecar)
        #[arg(long)]
        units: Option<String>,
        /// Unit of the input coordinates (default m; glTF is always metres)
        #[arg(long)]
        input_units: Option<String>,
        /// Up axis of the input: y (glTF convention, default) or z
        #[arg(long)]
        up: Option<String>,
        /// Class for objects no rule matches (default IfcBuildingElementProxy)
        #[arg(long)]
        class: Option<String>,
    },
    /// Create an IFC file from a JSON spec: storeys, walls with doors and windows, slabs, spaces, ...
    ///
    /// The spec holds writer options (schema, units, project, ...) and `ops`,
    /// a list such as {"op":"wall","start":[0,0],"end":[8,0],"thickness":0.2,
    /// "height":3,"openings":[{"offset":1,"width":0.9,"height":2.1}]}. Same
    /// language as the SDK writers and the MCP tool ifc_create; see docs/ABI.md
    /// (Writer). Reads the spec from stdin when SPEC is `-`.
    Create {
        spec: PathBuf,
        /// Output file (default: `path` in the spec, else SPEC with .ifc)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Replace an existing output file (also `"overwrite": true` in the spec)
        #[arg(long)]
        overwrite: bool,
    },
    /// Edit an existing IFC file: attributes, properties, quantities, deletes, new elements.
    ///
    /// SPEC is a JSON list of operations (or {"ops": [...]}), e.g.
    /// [{"op":"set_property","element":123,"pset":"Pset_WallCommon","name":"FireRating","value":"REI60"},
    /// {"op":"delete_element","ids":[456]},{"op":"wall","storey":"Level 1","start":[0,0],"end":[5,0],"thickness":0.2,"height":3}].
    /// Untouched entities are copied byte for byte; the file is never loaded
    /// into memory. Saves in place (atomically) unless -o is given; nothing is
    /// written if an operation fails. Same operations as the SDK editors and
    /// the MCP tool ifc_edit; see docs/ABI.md (Editor). SPEC `-` reads stdin.
    Edit {
        file: PathBuf,
        spec: PathBuf,
        /// Write the result here instead of replacing FILE
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Let --output replace an existing file
        #[arg(long)]
        overwrite: bool,
    },
    /// Serve an HTTP API (and MCP at /mcp) over the IFC files in a folder
    ///
    /// GET /v1/models lists the models; GET or POST /v1/{op} runs an operation
    /// (info, count, group, get, elements, entities) on `model=<path>`;
    /// elements and entities stream NDJSON. Binding to a non-local address
    /// needs --token (or IFCNEXT_TOKEN) unless --no-auth is given.
    Serve {
        /// Folder whose IFC files are served (nothing outside it can be read)
        #[arg(long, default_value = ".")]
        root: PathBuf,
        /// Address to listen on (use 0.0.0.0:8080 to accept other machines)
        #[arg(long, default_value = "127.0.0.1:8080")]
        bind: String,
        /// Require `Authorization: Bearer <token>` on /v1 and /mcp
        #[arg(long, env = "IFCNEXT_TOKEN", hide_env_values = true)]
        token: Option<String>,
        /// Allow a non-local --bind without a token (only behind your own auth proxy)
        #[arg(long)]
        no_auth: bool,
        /// Origins of browser apps allowed to call the server, comma separated
        /// (e.g. https://app.example.com); `*` (any origin) needs --token
        #[arg(long, env = "IFCNEXT_CORS")]
        cors: Option<String>,
        /// Accept PUT /v1/files/{path} uploads into the folder
        #[arg(long, env = "IFCNEXT_ALLOW_UPLOAD")]
        allow_upload: bool,
        /// Largest upload in MB (0 = no limit)
        #[arg(long, env = "IFCNEXT_MAX_UPLOAD_MB", default_value_t = 0)]
        max_upload_mb: u64,
        /// Models kept open in memory
        #[arg(long, env = "IFCNEXT_MAX_MODELS", default_value_t = 16)]
        max_models: usize,
        /// Do not serve MCP at /mcp
        #[arg(long)]
        no_mcp: bool,
        /// Allow POST /v1/create, POST /v1/edit and the MCP tools ifc_create and ifc_edit to write IFC files in the folder
        #[arg(long, env = "IFCNEXT_ALLOW_WRITE")]
        allow_write: bool,
    },
    /// Run a Model Context Protocol server on stdin/stdout for AI agents
    ///
    /// Tools: ifc_list_models, ifc_info, ifc_count, ifc_group, ifc_elements,
    /// ifc_get over the IFC files in --root, plus ifc_create, which writes new
    /// IFC files into --root (never outside it; never over an existing file
    /// unless asked), and ifc_edit, which edits a model in place or into a
    /// new file, unless --read-only is given.
    Mcp {
        /// Folder whose IFC files are served (nothing outside it can be read)
        #[arg(long, default_value = ".")]
        root: PathBuf,
        /// Models kept open in memory
        #[arg(long, env = "IFCNEXT_MAX_MODELS", default_value_t = 16)]
        max_models: usize,
        /// Do not offer ifc_create and ifc_edit (no writes to the folder)
        #[arg(long)]
        read_only: bool,
    },
    /// Describe all commands, fields, filters, formats and exit codes as JSON
    Describe,
}

// ------------------------------------------------------------------ errors

/// The error codes of the command line (`describe` lists them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FailCode {
    BadInput,
    Io,
    Ifc,
    Internal,
}

impl FailCode {
    fn as_str(self) -> &'static str {
        match self {
            FailCode::BadInput => "bad_input",
            FailCode::Io => "io",
            FailCode::Ifc => "ifc",
            FailCode::Internal => "internal",
        }
    }
}

struct Fail {
    code: FailCode,
    exit: u8,
    message: String,
    /// The kind of the `io::Error` this failure came from, if any.
    io_kind: Option<std::io::ErrorKind>,
}

impl Fail {
    fn new(code: FailCode, exit: u8, message: impl Into<String>) -> Fail {
        Fail { code, exit, message: message.into(), io_kind: None }
    }
    fn input(m: impl Into<String>) -> Fail {
        Fail::new(FailCode::BadInput, 2, m)
    }
    fn internal(m: impl Into<String>) -> Fail {
        Fail::new(FailCode::Internal, 3, m)
    }
    /// An `io` failure from `e` (`message` usually ends with `e`).
    fn io(message: impl Into<String>, e: &std::io::Error) -> Fail {
        Fail { io_kind: Some(e.kind()), ..Fail::new(FailCode::Io, 2, message) }
    }
    /// The output was closed (e.g. `| head`): not an error. Failures that
    /// only came as text (`ifcnext::Error`) are recognised by their message.
    fn is_broken_pipe(&self) -> bool {
        self.io_kind == Some(std::io::ErrorKind::BrokenPipe) || (self.code == FailCode::Io && self.message.contains("pipe"))
    }
}

impl From<ifcnext::Error> for Fail {
    fn from(e: ifcnext::Error) -> Self {
        let code = if e.0.contains("os error") || e.0.contains("cannot find") { FailCode::Io } else { FailCode::Ifc };
        Fail::new(code, 2, e.0)
    }
}
impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        Fail::io(e.to_string(), &e)
    }
}

type R = Result<ExitCode, Fail>;

// ------------------------------------------------------------------ output

struct Out {
    w: BufWriter<std::io::StdoutLock<'static>>,
    fmt: Format,
}

impl Out {
    fn new(fmt: Format) -> Out {
        Out { w: BufWriter::with_capacity(1 << 20, std::io::stdout().lock()), fmt }
    }
    fn machine(&self) -> bool {
        self.fmt != Format::Text
    }
    fn line(&mut self, s: &str) -> std::io::Result<()> {
        self.w.write_all(s.as_bytes())?;
        self.w.write_all(b"\n")
    }
    /// A single JSON document (pretty in `json`, one line in `ndjson`).
    fn doc(&mut self, v: &Json) -> std::io::Result<()> {
        let s = if self.fmt == Format::Json { serde_json::to_string_pretty(v) } else { serde_json::to_string(v) }.unwrap_or_default();
        self.line(&s)
    }
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Streams records as a JSON array, NDJSON lines, CSV rows or text lines.
struct RecordSink<'a> {
    out: &'a mut Out,
    n: usize,
}

impl<'a> RecordSink<'a> {
    fn new(out: &'a mut Out, cols: Vec<String>) -> std::io::Result<Self> {
        match out.fmt {
            Format::Json => out.w.write_all(b"[")?,
            Format::Csv => {
                let h: Vec<String> = cols.iter().map(|c| csv_cell(c)).collect();
                out.line(&h.join(","))?;
            }
            _ => {}
        }
        Ok(RecordSink { out, n: 0 })
    }
    /// `json` renders the record; `cells` gives CSV/text cells.
    fn push(&mut self, json: &str, cells: impl FnOnce() -> Vec<String>) -> std::io::Result<()> {
        match self.out.fmt {
            Format::Json => {
                if self.n > 0 {
                    self.out.w.write_all(b",")?;
                }
                self.out.w.write_all(b"\n")?;
                self.out.w.write_all(json.as_bytes())?;
            }
            Format::Ndjson => self.out.line(json)?,
            Format::Csv => self.out.line(&cells().iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","))?,
            Format::Text => self.out.line(&cells().join("\t"))?,
        }
        self.n += 1;
        Ok(())
    }
    fn finish(self) -> std::io::Result<usize> {
        if self.out.fmt == Format::Json {
            self.out.w.write_all(if self.n > 0 { b"\n]\n" } else { b"]\n" })?;
        }
        self.out.w.flush()?;
        Ok(self.n)
    }
}

// ------------------------------------------------------------------ helpers

struct Ctx {
    fmt: Format,
    no_index: bool,
}

impl Ctx {
    fn load(&self, p: &Path) -> Result<(Model, f64), Fail> {
        let t = Instant::now();
        let m = Model::open_with(p, &OpenOptions { use_index: !self.no_index, ..OpenOptions::default() })?;
        Ok((m, t.elapsed().as_secs_f64()))
    }
}

fn found(n: usize) -> ExitCode {
    if n > 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

// ------------------------------------------------------------------ commands

/// A shared operation's error as a CLI failure (bad requests are bad input).
fn op_fail(e: ifcnext_ops::OpError) -> Fail {
    let code = match e.code {
        ErrorCode::Io => FailCode::Io,
        ErrorCode::Ifc => FailCode::Ifc,
        _ => FailCode::BadInput,
    };
    Fail::new(code, 2, e.message)
}

fn info(cx: &Ctx, file: &Path, top: usize) -> R {
    let (m, secs) = cx.load(file)?;
    let h = &m.header;
    let (lu, au) = Kernel::units(&m);
    let counts = m.type_counts();
    let n = if top == 0 { counts.len() } else { top.min(counts.len()) };
    let saved = ifcnext::index_path_for(file).exists() && !cx.no_index;
    let mut out = Out::new(cx.fmt);
    if out.machine() {
        // the `info` operation of the ABI / HTTP / MCP, plus what only the CLI knows
        let mut v = model_ops::info(&m, &json!({"top": top}));
        let extra = json!({
            "file": file.display().to_string(),
            "schemas": h.schemas,
            "header": {
                "description": h.description, "name": h.name, "time_stamp": h.time_stamp,
                "author": h.author, "organization": h.organization,
                "preprocessor": h.preprocessor_version, "application": h.originating_system,
                "authorization": h.authorization,
            },
            "units": {"length_m": lu, "angle_rad": au},
            "index": {"saved": saved, "bytes": m.index_bytes()},
            "open_seconds": secs,
        });
        if let (Some(o), Json::Object(e)) = (v.as_object_mut(), extra) {
            o.extend(e);
        }
        out.doc(&v)?;
    } else {
        let w = &mut out;
        let s = format!(
            "file          {}\nsize          {:.2} MB\nschema        {}\ndescription   {}\nname          {}\ntimestamp     {}\nauthor        {}\norganization  {}\napplication   {} / {}\nlength unit   {} m\nangle unit    {} rad\nentities      {}\nindex         {} ({:.1} MB)\nopen time     {:.3} s ({:.0} MB/s)\ntypes         {}",
            file.display(), m.file_size() as f64 / 1e6, h.schemas.join(", "), h.description.join("; "), h.name, h.time_stamp,
            h.author.join(", "), h.organization.join(", "), h.originating_system, h.preprocessor_version, lu, au, m.len(),
            if saved { "saved" } else { "in memory" }, m.index_bytes() as f64 / 1e6, secs, m.file_size() as f64 / 1e6 / secs.max(1e-9), counts.len()
        );
        w.line(&s)?;
        for (t, c) in &counts[..n] {
            w.line(&format!("  {c:>10}  {t}"))?;
        }
        if !m.duplicates.is_empty() {
            w.line(&format!("duplicates    {}", m.duplicates.len()))?;
        }
    }
    out.w.flush()?;
    Ok(ExitCode::SUCCESS)
}

fn validate(cx: &Ctx, file: &Path, max: usize) -> R {
    let (m, _) = cx.load(file)?;
    use rayon::prelude::*;
    let mut problems: Vec<(u64, String)> = m
        .par_iter()
        .flat_map_iter(|e| {
            let mut out = vec![];
            match e.args() {
                Err(er) => out.push((e.id(), er.0)),
                Ok(a) => {
                    fn walk(v: &Value, m: &Model, id: u64, out: &mut Vec<(u64, String)>) {
                        match v {
                            Value::Ref(r) if !m.contains(*r) => out.push((id, format!("#{id}: dangling reference #{r}"))),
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
    problems.par_sort_by_key(|p| p.0);
    let mut all: Vec<String> = m.duplicates.iter().map(|d| format!("duplicate id #{d}")).collect();
    all.extend(problems.into_iter().map(|p| p.1));
    let n = all.len();
    let mut out = Out::new(cx.fmt);
    match cx.fmt {
        Format::Text => {
            for p in all.iter().take(max) {
                out.line(p)?;
            }
            if n > max {
                out.line(&format!("... {} more", n - max))?;
            }
            out.line(&format!("{} entities checked, {} problem(s)", m.len(), n))?;
        }
        Format::Ndjson | Format::Csv => {
            for p in all.iter().take(max) {
                out.line(&json!({"problem": p}).to_string())?;
            }
        }
        Format::Json => out.doc(&json!({"entities": m.len(), "problem_count": n, "problems": all.iter().take(max).collect::<Vec<_>>(), "valid": n == 0}))?,
    }
    out.w.flush()?;
    Ok(if n == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

fn index(cx: &Ctx, file: &Path, output: Option<PathBuf>) -> R {
    let t = Instant::now();
    let path = output.unwrap_or_else(|| ifcnext::index_path_for(file));
    let m = Model::open_with(file, &OpenOptions { use_index: false, write_index: true, index_path: Some(path.clone()) })?;
    let secs = t.elapsed().as_secs_f64();
    let bytes = std::fs::metadata(&path)?.len();
    let mut out = Out::new(cx.fmt);
    if out.machine() {
        out.doc(&json!({"index": path.display().to_string(), "index_bytes": bytes, "entities": m.len(), "file_bytes": m.file_size(), "seconds": secs}))?;
    } else {
        out.line(&format!("indexed {} entities in {:.2} s -> {} ({:.1} MB)", m.len(), secs, path.display(), bytes as f64 / 1e6))?;
    }
    out.w.flush()?;
    Ok(ExitCode::SUCCESS)
}

fn raw_query(cx: &Ctx, file: &Path, sel: &[String], json: bool) -> R {
    let (m, _) = cx.load(file)?;
    let fmt = if json && cx.fmt == Format::Text { Format::Ndjson } else { cx.fmt };
    let mut out = Out::new(fmt);
    let mut sink = RecordSink::new(&mut out, vec!["id".into(), "type".into(), "step".into()])?;
    let types: Vec<&str> = m.type_counts().into_iter().map(|x| x.0).collect();
    for s in sel {
        let id = s.strip_prefix('#').unwrap_or(s).parse::<u64>().ok();
        let ents: Vec<ifcnext::Entity> = match id {
            Some(id) => m.get(id).into_iter().collect(),
            None => {
                let p = s.to_ascii_uppercase();
                types.iter().filter(|t| query::wildcard(t, &p)).flat_map(|t| m.by_type(t)).collect()
            }
        };
        for e in ents {
            // an entity whose arguments do not parse is an error, not "args":[]
            if fmt != Format::Text {
                e.args()?;
            }
            if fmt == Format::Text {
                sink.out.line(&e.to_step())?;
                sink.n += 1;
            } else {
                sink.push(&model_ops::entity_json(&e),|| vec![e.id().to_string(), e.type_name().to_string(), e.to_step()])?;
            }
        }
    }
    Ok(found(sink.finish()?))
}

#[allow(clippy::too_many_arguments)]
fn elements(cx: &Ctx, file: &Path, types: Vec<String>, filters: Vec<String>, select: Option<Vec<String>>, group_by: Vec<String>, sum: Vec<String>, limit: Option<usize>, count: bool) -> R {
    // the request of the `count` / `group` / `elements` operations (ABI, HTTP, MCP)
    let req = json!({"types": types, "where": filters, "select": select, "limit": limit, "by": group_by, "sum": sum});
    let mut q = model_ops::element_query(&req).map_err(op_fail)?;
    let (m, _) = cx.load(file)?;
    let mut out = Out::new(cx.fmt);
    if count {
        let v = model_ops::count(&m, &req).map_err(op_fail)?;
        let n = v["count"].as_u64().unwrap_or(0) as usize;
        if out.machine() {
            out.doc(&v)?;
        } else {
            out.line(&n.to_string())?;
        }
        out.w.flush()?;
        return Ok(found(n));
    }
    if !group_by.is_empty() {
        let v = model_ops::group(&m, &req).map_err(op_fail)?;
        let rows = v["rows"].as_array().cloned().unwrap_or_default();
        let mut cols = group_by.clone();
        cols.push("count".into());
        cols.extend(sum.iter().map(|s| format!("sum({s})")));
        let mut sink = RecordSink::new(&mut out, cols)?;
        for row in &rows {
            // The rows come from the `group` operation (one implementation);
            // the CLI prints each as a flat record `{<by...>, count, sum(<f>)...}`.
            let mut flat = serde_json::Map::new();
            for (k, val) in group_by.iter().zip(row["keys"].as_array().into_iter().flatten()) {
                flat.insert(k.clone(), val.clone());
            }
            flat.insert("count".into(), row["count"].clone());
            for (f, val) in sum.iter().zip(row["sums"].as_array().into_iter().flatten()) {
                flat.insert(format!("sum({f})"), val.clone());
            }
            sink.push(&Json::Object(flat).to_string(), || {
                let text = |x: &Json| match x {
                    Json::String(s) => s.clone(),
                    Json::Null => String::new(),
                    Json::Number(n) => n.as_f64().map(|f| f.to_string()).unwrap_or_else(|| n.to_string()),
                    _ => x.to_string(),
                };
                let mut c: Vec<String> = row["keys"].as_array().into_iter().flatten().map(text).collect();
                c.push(row["count"].to_string());
                c.extend(row["sums"].as_array().into_iter().flatten().map(text));
                c
            })?;
        }
        return Ok(found(sink.finish()?));
    }
    // CSV / text need fixed columns
    let cols: Vec<String> = match (&q.select, cx.fmt) {
        (Some(s), _) => s.clone(),
        (None, Format::Csv | Format::Text) => ["id", "type", "guid", "name", "storey", "type_name"].iter().map(|s| s.to_string()).collect(),
        (None, _) => vec![],
    };
    if matches!(cx.fmt, Format::Csv | Format::Text) && q.select.is_none() {
        q.select = Some(cols.clone());
    }
    let select = q.select.clone();
    let mut sink = RecordSink::new(&mut out, cols.clone())?;
    let mut err = None;
    q.run(&m, |r| {
        let j = r.to_json(select.as_deref());
        match sink.push(&j, || cols.iter().map(|c| r.get(c).map(Val::to_text).unwrap_or_default()).collect()) {
            Ok(()) => true,
            Err(e) => {
                err = Some(e);
                false
            }
        }
    })?;
    if let Some(e) = err {
        // a closed pipe (e.g. `| head`) is not an error
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            return Err(e.into());
        }
    }
    Ok(found(sink.finish()?))
}

fn tree(cx: &Ctx, file: &Path) -> R {
    let (m, _) = cx.load(file)?;
    let roots = meta::spatial_tree(&m);
    let mut out = Out::new(cx.fmt);
    if out.machine() {
        let v: Json = serde_json::from_str(&format!("[{}]", roots.iter().map(|r| r.to_json()).collect::<Vec<_>>().join(","))).unwrap_or(Json::Null);
        out.doc(&v)?;
    } else {
        let mut s = String::new();
        roots.iter().for_each(|r| r.render(&mut s, 0));
        out.w.write_all(s.as_bytes())?;
    }
    out.w.flush()?;
    Ok(found(roots.len()))
}

fn props(cx: &Ctx, file: &Path, ids: &[u64], output: Option<&Path>) -> R {
    let (m, _) = cx.load(file)?;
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
    // text and json: one JSON array; ndjson: one object per line; csv: rows
    // with the properties as a JSON cell
    let array = matches!(cx.fmt, Format::Text | Format::Json);
    match cx.fmt {
        Format::Csv => writeln!(w, "id,type,guid,name,properties")?,
        Format::Ndjson => {}
        _ => write!(w, "[")?,
    }
    let mut n = 0usize;
    for id in &ids {
        let Some(e) = m.get(*id) else {
            eprintln!("warning: no entity #{id}");
            continue;
        };
        let a = e.args()?;
        let s = |k: usize| a.get(k).and_then(|v| v.as_str()).map(|s| s.into_owned()).unwrap_or_default();
        let props = meta::properties_json(&m, &idx, *id);
        if cx.fmt == Format::Csv {
            let cells = [id.to_string(), e.type_name().to_string(), s(0), s(2), props];
            writeln!(w, "{}", cells.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","))?;
        } else {
            let sep = if !array { "" } else if n > 0 { ",\n" } else { "\n" };
            write!(w, r#"{sep}{{"id":{},"type":{},"guid":{},"name":{},"properties":{}}}"#, id, json_str(e.type_name()), json_str(&s(0)), json_str(&s(2)), props)?;
            if !array {
                writeln!(w)?;
            }
        }
        n += 1;
    }
    if array {
        writeln!(w, "{}]", if n > 0 { "\n" } else { "" })?;
    }
    w.flush()?;
    Ok(found(n))
}

#[allow(clippy::too_many_arguments)]
fn convert(
    cx: &Ctx,
    input: &Path,
    output: &Path,
    include: Vec<String>,
    exclude: Option<Vec<String>>,
    no_openings: bool,
    segments: usize,
    y_up: bool,
    z_up: bool,
    center: bool,
    glb_split_mb: usize,
    verbose: bool,
) -> R {
    use rayon::prelude::*;
    let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "obj" | "stl" | "glb") {
        return Err(Fail::input(format!("unsupported output format '.{ext}' (use .obj, .stl or .glb)")));
    }
    let (m, t_parse) = cx.load(input)?;
    let mut settings = Settings { segments: segments.clamp(3, 1024), openings: !no_openings, include, ..Settings::default() };
    if let Some(ex) = exclude {
        settings.exclude = ex;
    }
    let t = Instant::now();
    let k = Kernel::new(&m, settings);
    let ids = k.products();
    let t_prep = t.elapsed().as_secs_f64();
    const BATCH: usize = 4096;
    let batch = |chunk: &[u64]| -> Vec<(u64, Result<Option<Shape>, String>)> {
        chunk
            .par_iter()
            .map(|&id| {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| k.shape(id)));
                (
                    id,
                    match r {
                        Ok(Ok(s)) => Ok(s),
                        Ok(Err(e)) => Err(e.0),
                        Err(_) => Err("internal error".into()),
                    },
                )
            })
            .collect()
    };
    let mut opts = ExportOptions { scale: k.length_unit, y_up: if ext == "glb" { !z_up } else { y_up }, ..Default::default() };
    if center {
        // first pass: bounding box only
        let mut bounds = ifcnext::export::Bounds::default();
        for chunk in ids.chunks(BATCH) {
            for (_, r) in batch(chunk) {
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
    let (mut products, mut tris, mut warnings, mut errors) = (0usize, 0usize, 0usize, Vec::<(u64, String)>::new());
    let mut parts: Vec<PathBuf> = vec![output.to_path_buf()];
    enum W {
        Obj(ObjWriter<BufWriter<File>, BufWriter<File>>),
        Stl(StlWriter<BufWriter<File>>),
        Glb(GlbWriter),
    }
    let mut w = match ext.as_str() {
        "obj" => {
            let mtl_path = output.with_extension("mtl");
            let name = mtl_path.file_name().unwrap().to_string_lossy().to_string();
            W::Obj(ObjWriter::new(BufWriter::with_capacity(1 << 20, File::create(output)?), BufWriter::new(File::create(&mtl_path)?), &name, &opts)?)
        }
        "stl" => W::Stl(StlWriter::new(BufWriter::with_capacity(1 << 20, File::create(output)?), &opts)?),
        _ => W::Glb(GlbWriter::new(&opts)),
    };
    let part_path = |n: usize| -> PathBuf {
        let stem = output.file_stem().unwrap_or_default().to_string_lossy();
        output.with_file_name(format!("{stem}.part{n}.glb"))
    };
    // geometry of the next batch is computed while this one is written
    type Batch = Vec<(u64, Result<Option<Shape>, String>)>;
    let (tx, rx) = std::sync::mpsc::sync_channel::<Batch>(2);
    let written: Result<(), Fail> = std::thread::scope(|sc| {
        let writer = sc.spawn(|| -> Result<(), Fail> {
            for b in rx {
                for (id, r) in b {
                    match r {
                        Ok(Some(s)) => {
                            products += 1;
                            tris += s.triangle_count();
                            warnings += s.warnings.len();
                            if verbose {
                                for wm in &s.warnings {
                                    eprintln!("warning #{} {}: {wm}", s.id, s.ty);
                                }
                            }
                            match &mut w {
                                W::Obj(o) => o.add(&s)?,
                                W::Stl(o) => o.add(&s)?,
                                W::Glb(g) => {
                                    g.add(&s);
                                    if g.bin_len() > glb_split_mb << 20 {
                                        let p = if parts.len() == 1 { part_path(1) } else { part_path(parts.len()) };
                                        if parts.len() == 1 {
                                            parts[0] = p.clone();
                                        }
                                        let mut f = BufWriter::new(File::create(&p)?);
                                        g.finish(&mut f)?;
                                        f.flush()?;
                                        parts.push(part_path(parts.len() + 1));
                                    }
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(e) => errors.push((id, e)),
                    }
                }
            }
            Ok(())
        });
        for chunk in ids.chunks(BATCH) {
            if tx.send(batch(chunk)).is_err() {
                break; // the writer failed; its error is reported below
            }
        }
        drop(tx);
        writer.join().unwrap_or_else(|_| Err(Fail::internal("writer thread panicked")))
    });
    written?;
    match w {
        W::Obj(o) => {
            let (mut a, mut b) = o.finish()?;
            a.flush()?;
            b.flush()?;
        }
        W::Stl(o) => o.finish()?.flush()?,
        W::Glb(mut g) => {
            let p = parts.last().unwrap().clone();
            if parts.len() == 1 || g.node_count() > 0 {
                let mut f = BufWriter::new(File::create(&p)?);
                g.finish(&mut f)?;
                f.flush()?;
            } else {
                parts.pop();
            }
        }
    }
    let t_write = t.elapsed().as_secs_f64();
    for (id, e) in &errors {
        eprintln!("error #{id}: {e}");
    }
    let summary = format!(
        "{} products, {} triangles, {} failed, {} warnings | parse {:.3}s, prepare {:.3}s, geometry+write {:.3}s",
        products,
        tris,
        errors.len(),
        warnings,
        t_parse,
        t_prep,
        t_write
    );
    eprintln!("{summary}");
    if cx.fmt != Format::Text {
        let mut out = Out::new(cx.fmt);
        out.doc(&json!({
            "products": products, "triangles": tris, "failed": errors.len(), "warnings": warnings,
            "errors": errors.iter().map(|(id, e)| json!({"id": id, "error": e})).collect::<Vec<_>>(),
            "files": parts.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "seconds": {"parse": t_parse, "prepare": t_prep, "geometry_and_write": t_write},
        }))?;
        out.w.flush()?;
    }
    Ok(ExitCode::SUCCESS)
}

/// Machine-readable description generated from the clap definitions.
fn edit(cx: &Ctx, file: &Path, spec_path: &Path, output: Option<PathBuf>, overwrite: bool) -> R {
    let text = if spec_path.as_os_str() == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| Fail::input(format!("stdin: {e}")))?;
        s
    } else {
        std::fs::read_to_string(spec_path).map_err(|e| Fail::input(format!("{}: {e}", spec_path.display())))?
    };
    let spec: Json = serde_json::from_str(&text).map_err(|e| Fail::input(format!("{}: not JSON: {e}", spec_path.display())))?;
    let spec = if spec.is_array() { serde_json::json!({ "ops": spec }) } else { spec };
    if !file.is_file() {
        return Err(Fail::input(format!("{}: no such file", file.display())));
    }
    let r = ifcnext_ops::ops::edit::edit_at(file, output.as_deref(), &spec, overwrite).map_err(|e| Fail::input(e.message))?;
    if cx.fmt == Format::Text {
        let s = &r["saved"];
        println!(
            "wrote {}: {} operation(s); {} entities changed, {} added, {} deleted; {} entities, {} bytes",
            r["path"].as_str().unwrap_or_default(),
            r["results"].as_array().map(Vec::len).unwrap_or(0),
            s["changed"],
            s["added"],
            s["deleted"],
            s["entities"],
            s["bytes"]
        );
        for w in s["warnings"].as_array().into_iter().flatten() {
            eprintln!("warning: {}", w.as_str().unwrap_or_default());
        }
    } else {
        let mut o = Out::new(cx.fmt);
        o.doc(&r)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn create(cx: &Ctx, spec_path: &Path, output: Option<PathBuf>, overwrite: bool) -> R {
    let text = if spec_path.as_os_str() == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| Fail::input(format!("stdin: {e}")))?;
        s
    } else {
        std::fs::read_to_string(spec_path).map_err(|e| Fail::input(format!("{}: {e}", spec_path.display())))?
    };
    let spec: Json = serde_json::from_str(&text).map_err(|e| Fail::input(format!("{}: not JSON: {e}", spec_path.display())))?;
    let out = match (output, spec.get("path").and_then(Json::as_str)) {
        (Some(o), _) => o,
        (None, Some(p)) => PathBuf::from(p),
        (None, None) if spec_path.as_os_str() != "-" => spec_path.with_extension("ifc"),
        (None, None) => return Err(Fail::input("give -o out.ifc (or \"path\" in the spec) when the spec comes from stdin")),
    };
    let overwrite = overwrite || ifcnext_ops::ops::write::overwrite_arg(&spec).map_err(op_fail)?;
    let mut spec = spec;
    if let Some(m) = spec.as_object_mut() {
        m.remove("path");
    }
    let r = ifcnext_ops::ops::write::create_at(&out, &spec, overwrite).map_err(|e| Fail::input(e.message))?;
    let s = &r["summary"];
    if cx.fmt == Format::Text {
        println!(
            "wrote {}: {} elements, {} openings, {} spaces, {} storeys, {} entities",
            out.display(),
            s["elements"],
            s["openings"],
            s["spaces"],
            s["storeys"],
            s["entities"]
        );
        for w in s["warnings"].as_array().into_iter().flatten() {
            eprintln!("warning: {}", w.as_str().unwrap_or_default());
        }
    } else {
        let mut o = Out::new(cx.fmt);
        o.doc(&r)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn describe() -> R {
    let cmd = Cli::command();
    let arg = |a: &clap::Arg| {
        json!({
            "name": a.get_id().as_str(),
            "long": a.get_long(),
            "short": a.get_short().map(|c| c.to_string()),
            "positional": a.is_positional(),
            "required": a.is_required_set(),
            "takes_value": a.get_action().takes_values(),
            "repeatable": matches!(a.get_action(), clap::ArgAction::Append),
            "default": a.get_default_values().iter().map(|v| v.to_string_lossy().to_string()).collect::<Vec<_>>(),
            "values": a.get_possible_values().iter().map(|v| v.get_name().to_string()).collect::<Vec<_>>(),
            "help": a.get_help().map(|h| h.to_string()),
        })
    };
    let commands: Vec<Json> = cmd
        .get_subcommands()
        .map(|s| {
            json!({
                "name": s.get_name(),
                "aliases": s.get_all_aliases().collect::<Vec<_>>(),
                "about": s.get_about().map(|h| h.to_string()),
                "details": s.get_long_about().map(|h| h.to_string()),
                "args": s.get_arguments().filter(|a| !a.is_global_set() && a.get_id() != "help").map(arg).collect::<Vec<_>>(),
            })
        })
        .collect();
    let v = json!({
        "name": "ifcnext",
        "version": env!("CARGO_PKG_VERSION"),
        "global_args": cmd.get_arguments().filter(|a| a.get_id() != "help" && a.get_id() != "version").map(arg).collect::<Vec<_>>(),
        "commands": commands,
        "record_fields": query::FIELDS,
        "property_fields": "Any property or quantity as `PropertySetName.PropertyName` (case-insensitive fallback)",
        "filter_syntax": {
            "operators": {"=": "equals (numbers numerically, text case-insensitively, * and ? wildcards)", "!=": "not equal", "~": "contains (case-insensitive)", ">": "greater", ">=": "greater or equal", "<": "less", "<=": "less or equal", "FIELD?": "field present", "!FIELD?": "field absent"},
            "combine": "repeat --where; all must match",
            "examples": ["type=IFCWALL", "storey=Level 1", "Pset_WallCommon.IsExternal=true", "Qto_WallBaseQuantities.NetVolume>2.5", "name~door", "!Pset_DoorCommon.FireRating?"],
        },
        "formats": {"text": "human readable", "json": "one JSON document", "ndjson": "one JSON record per line (streaming)", "csv": "header + rows (records and groups)"},
        "exit_codes": {"0": "success", "1": "nothing found / validation problems", "2": "bad input (file, arguments, IFC syntax)", "3": "internal error"},
        "errors": "in json/ndjson/csv formats errors are printed to stderr as {\"error\":{\"code\":...,\"message\":...}}; codes: bad_input, io, ifc, internal",
        "large_files": "files are memory-mapped; run `ifcnext index FILE` once to save an index (<file>.ifcx) that makes later commands open instantly",
    });
    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    Ok(ExitCode::SUCCESS)
}

#[allow(clippy::too_many_arguments)]
fn serve(threads: &Option<usize>, root: PathBuf, bind: String, token: Option<String>, no_auth: bool, cors: Option<String>, allow_upload: bool, max_upload_mb: u64, max_models: usize, no_mcp: bool, allow_write: bool, no_index: bool) -> R {
    let token = token.filter(|t| !t.is_empty());
    let host = bind.rsplit_once(':').map(|(h, _)| h).unwrap_or(&bind);
    let local = http::is_loopback(host);
    if !local && token.is_none() && !no_auth {
        return Err(Fail::input(format!("refusing to serve {bind} without authentication: set --token or IFCNEXT_TOKEN (or pass --no-auth behind your own auth proxy)")));
    }
    let cors = http::parse_cors(cors.as_deref());
    if cors.iter().any(|c| c == "*") && token.is_none() {
        return Err(Fail::input("--cors '*' would let any web page use this server: name the origins (--cors https://app.example.com) or set --token"));
    }
    if let Some(bad) = cors.iter().find(|c| *c != "*" && !(c.starts_with("http://") || c.starts_with("https://"))) {
        return Err(Fail::input(format!("--cors {bad:?}: give origins as scheme://host[:port], comma separated")));
    }
    if allow_upload || allow_write {
        warn_if_read_only(&root);
    }
    let ws = workspace::Workspace::new(&root, max_models).map_err(|e| Fail::input(format!("--root {}: {e}", root.display())))?.with_writes(allow_write).with_index(!no_index);
    let workers = threads.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)).max(2);
    let cfg = http::Config { bind, token, cors, workers, allow_upload, max_upload_bytes: max_upload_mb.saturating_mul(1 << 20), mcp: !no_mcp, local, port: 0 };
    http::run(std::sync::Arc::new(ws), cfg)?;
    Ok(ExitCode::SUCCESS)
}

/// Writes are on but the folder is not writable (typically a Docker bind mount
/// owned by another user): say so at start-up, not on the first upload.
fn warn_if_read_only(root: &Path) {
    let probe = root.join(format!(".ifcnext-write-test-{}", std::process::id()));
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
        }
        Err(e) => eprintln!(
            "warning: uploads/edits are on, but {} is not writable ({e}); they will fail until the folder is writable by this user (Docker: set IFCNEXT_USER to the folder owner's uid:gid)",
            root.display()
        ),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(n) = cli.threads {
        let _ = rayon::ThreadPoolBuilder::new().num_threads(n.max(1)).build_global();
    }
    let cx = Ctx { fmt: cli.format, no_index: cli.no_index };
    let cli_threads = cli.threads;
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match cli.cmd {
        Cmd::Info { file, top } => info(&cx, &file, top),
        Cmd::Validate { file, max } => validate(&cx, &file, max),
        Cmd::Index { file, output } => index(&cx, &file, output),
        Cmd::Query { file, selectors, json } => raw_query(&cx, &file, &selectors, json),
        Cmd::Elements { file, types, filters, select, group_by, sum, limit, count } => elements(&cx, &file, types, filters, select, group_by, sum, limit, count),
        Cmd::Tree { file } => tree(&cx, &file),
        Cmd::Props { file, ids, output } => props(&cx, &file, &ids, output.as_deref()),
        Cmd::Convert { input, output, include, exclude, no_openings, segments, y_up, z_up, center, glb_split_mb, verbose } => {
            convert(&cx, &input, &output, include, exclude, no_openings, segments, y_up, z_up, center, glb_split_mb, verbose)
        }
        Cmd::Write { input, output, meta, schema, units, input_units, up, class } => write::run(cx.fmt, &input, &output, meta.as_deref(), schema, units, input_units, up, class),
        Cmd::Serve { root, bind, token, no_auth, cors, allow_upload, max_upload_mb, max_models, no_mcp, allow_write } => {
            serve(&cli_threads, root, bind, token, no_auth, cors, allow_upload, max_upload_mb, max_models, no_mcp, allow_write, cx.no_index)
        }
        Cmd::Create { spec, output, overwrite } => create(&cx, &spec, output, overwrite),
        Cmd::Edit { file, spec, output, overwrite } => edit(&cx, &file, &spec, output, overwrite),
        Cmd::Mcp { root, max_models, read_only } => {
            let ws = workspace::Workspace::new(&root, max_models).map_err(|e| Fail::input(format!("--root {}: {e}", root.display())))?.with_writes(!read_only).with_index(!cx.no_index);
            mcp::run_stdio(&ws)?;
            Ok(ExitCode::SUCCESS)
        }
        Cmd::Describe => describe(),
    }));
    let r = r.unwrap_or_else(|p| {
        let msg = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
        Err(Fail::internal(msg))
    });
    match r {
        Ok(c) => c,
        Err(f) if f.is_broken_pipe() => ExitCode::SUCCESS,
        Err(f) => {
            if cx.fmt == Format::Text {
                eprintln!("error: {}", f.message);
            } else {
                eprintln!("{}", json!({"error": {"code": f.code.as_str(), "message": f.message}}));
            }
            ExitCode::from(f.exit)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cli_definition_is_consistent() {
        use clap::CommandFactory;
        super::Cli::command().debug_assert();
    }
}
