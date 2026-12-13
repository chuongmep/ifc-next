//! The command-line definitions (clap). `describe` prints them as JSON, so
//! the doc comments here are user-facing help.
//!
//! Commands with many flags take an `#[derive(Args)]` struct; its doc comment
//! stays on the `Cmd` variant (that is where clap reads the command's help).

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

/// Where a model can come from (shown under `ifcnext --help`).
const REMOTE_HELP: &str = "Models: a FILE is a path, `-` (standard input), a .ifc.gz (unpacked as it is read),
or a location read straight into memory (no copy on disk):
  https://host/path/model.ifc        a web server, a presigned S3 or SAS Azure URL
  s3://bucket/key.ifc.gz             AWS S3, or an S3-compatible store (R2, MinIO)
  az://account/container/blob.ifc    Azure Blob Storage
Credentials come from the environment (none: anonymous access):
  S3     AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY, AWS_SESSION_TOKEN, AWS_REGION,
         AWS_ENDPOINT_URL (R2: https://<account>.r2.cloudflarestorage.com)
  Azure  AZURE_STORAGE_SAS_TOKEN, or AZURE_STORAGE_KEY (the account key)
`serve --root` and `mcp --root` take the same locations (a bucket prefix or
container folder), served read-only.

Something wrong? `ifcnext doctor [FILE]` prints a report to attach to a bug
report; -v / -vv (or --log-level, IFCNEXT_LOG) print what ifcnext does on
stderr, --log-file (IFCNEXT_LOG_FILE) appends it to a file.";

#[derive(Parser)]
#[command(name = "ifcnext", version, about = "Fast IFC toolkit for people, scripts and AI agents: inspect, validate, query, index and convert IFC files", after_help = REMOTE_HELP)]
pub struct Cli {
    /// Worker threads (default: all cores)
    #[arg(short = 'j', long, global = true)]
    pub threads: Option<usize>,
    /// Output format (machine formats also report errors as JSON on stderr)
    #[arg(short = 'f', long, global = true, value_enum, default_value_t = Format::Text)]
    pub format: Format,
    /// Ignore a saved index (<file>.ifcx) and re-scan the file
    #[arg(long, global = true)]
    pub no_index: bool,
    /// Log what ifcnext does on stderr: -v info (models opened, requests
    /// served), -vv debug (timings, decisions), -vvv trace; `convert -v`
    /// also prints per-product warnings
    #[arg(short = 'v', long = "verbose", global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
    /// Log level: off, error, warn, info, debug or trace (printed on stderr,
    /// or into --log-file when given; default: nothing printed)
    #[arg(long, global = true, env = "IFCNEXT_LOG", value_name = "LEVEL", ignore_case = true, value_parser = ["off", "error", "warn", "info", "debug", "trace"])]
    pub log_level: Option<String>,
    /// Append the log to this file (level info unless --log-level or -v says more)
    #[arg(long, global = true, env = "IFCNEXT_LOG_FILE", value_name = "PATH")]
    pub log_file: Option<PathBuf>,
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Text,
    Json,
    Ndjson,
    Csv,
}

#[derive(Subcommand)]
pub enum Cmd {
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
    Elements(ElementsArgs),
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
    Convert(ConvertArgs),
    /// Find clashes in one model or between several (hard, clearance, duplicates).
    ///
    /// Each FILE is a model named after its file (`arch.ifc` is `arch`; give
    /// `NAME=FILE` to choose). A quick test comes from the flags
    /// (`-k clearance -t 0.05 -a IfcWall -b 'IfcPipe*,IfcDuct*'`); --rules
    /// reads a JSON list of tests instead, each
    /// {"name","kind":"hard|clearance|duplicate","tolerance":m,
    /// "a":{"models","types","where"},"b":{..},
    /// "ignore":{"same":["storey"],"related":true,"same_model":false},"limit"}.
    /// Distances are metres: negative is how deep elements overlap, positive
    /// the gap left (clearance). Exit code 1 when no clash is found.
    Clash(ClashArgs),
    /// Write IFC from glTF / GLB / OBJ geometry plus a JSON metadata sidecar.
    ///
    /// Each glTF node with a mesh (each OBJ object or group) becomes one
    /// element. The sidecar sets schema, units, project, storeys, materials,
    /// types, and maps object names (`match` globs) to classes, property sets
    /// and quantities; see docs/ABI.md (Writer) for the element fields.
    Write(WriteArgs),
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
    /// (info, count, group, units, get, elements, entities) on `model=<path>`;
    /// elements and entities stream NDJSON. Binding to a non-local address
    /// needs --token (or IFCNEXT_TOKEN) unless --no-auth is given.
    ///
    /// A non-local --bind also needs a token of at least 16 characters (not a
    /// placeholder such as change-me). The built-in server caps request
    /// headers (8 KiB a line, 100 headers), times out slow clients and
    /// serves at most --max-connections at once; reachable from other
    /// machines, still run it behind a reverse proxy (nginx, Caddy) for TLS
    /// and rate limits (a warning is printed at start-up for a non-local
    /// --bind).
    Serve(ServeArgs),
    /// Run a Model Context Protocol server on stdin/stdout for AI agents
    ///
    /// Tools: ifc_list_models, ifc_info, ifc_count, ifc_group, ifc_elements,
    /// ifc_clash (clash detection), ifc_get over the IFC files in --root, plus
    /// with --allow-write, ifc_create, which writes new IFC files into --root
    /// (never outside it; never over an existing file unless asked), and
    /// ifc_edit, which edits a model in place or into a new file. Without
    /// --allow-write the folder is never changed.
    Mcp {
        /// Folder whose IFC files are served (nothing outside it can be read):
        /// a local folder, or s3://, az://, https:// (read-only)
        #[arg(long, default_value = ".")]
        root: PathBuf,
        /// Models kept open in memory
        #[arg(long, env = "IFCNEXT_MAX_MODELS", default_value_t = 16)]
        max_models: usize,
        /// Offer ifc_create and ifc_edit, which write IFC files in the folder
        /// (off by default: text inside a model could steer an agent)
        #[arg(long, env = "IFCNEXT_ALLOW_WRITE")]
        allow_write: bool,
        /// Accepted for compatibility (writes are off unless --allow-write); wins over --allow-write
        #[arg(long, hide = true)]
        read_only: bool,
        /// Largest model held in memory in MB (a .ifc.gz once unpacked, or a
        /// model from s3://, az://, https://); 0 = no limit
        #[arg(long, env = "IFCNEXT_MAX_MODEL_MB", default_value_t = DEFAULT_MAX_MODEL_MB)]
        max_model_mb: u64,
    },
    /// Describe all commands, fields, filters, formats and exit codes as JSON
    Describe,
    /// Print a report to attach to a bug report: version, platform, log settings, recent log records
    ///
    /// With FILE, the model is also opened (as the other commands open it:
    /// a path, `-`, a .ifc.gz or a URL) with debug log records captured, and
    /// the report says what happened. The report holds no model contents
    /// and no secrets: environment variables are listed by name only, and
    /// URLs without their query string. Exit code 1 when FILE cannot be
    /// opened (or, with --geometry, a product fails).
    Doctor {
        file: Option<PathBuf>,
        /// Also tessellate every product of FILE and report the failures
        #[arg(long)]
        geometry: bool,
        /// Print the report as JSON (as --format json does)
        #[arg(long)]
        json: bool,
    },
}

// `ifcnext elements` (help: on `Cmd::Elements`)
#[derive(Args)]
pub struct ElementsArgs {
    pub file: PathBuf,
    /// Entity types or globs, case-insensitive (repeatable / comma separated)
    #[arg(short = 't', long = "type", value_delimiter = ',')]
    pub types: Vec<String>,
    /// Filter expression (repeatable, all must match)
    #[arg(short = 'w', long = "where")]
    pub filters: Vec<String>,
    /// Fields to output (comma separated; default: everything)
    #[arg(short, long, value_delimiter = ',')]
    pub select: Option<Vec<String>>,
    /// Group by these fields and count
    #[arg(short, long, value_delimiter = ',')]
    pub group_by: Vec<String>,
    /// With --group-by: also sum these numeric fields
    #[arg(long, value_delimiter = ',')]
    pub sum: Vec<String>,
    /// Stop after N records
    #[arg(short, long)]
    pub limit: Option<usize>,
    /// Only print the number of matches
    #[arg(long)]
    pub count: bool,
}

// `ifcnext clash` (help: on `Cmd::Clash`)
#[derive(Args)]
pub struct ClashArgs {
    /// Models: FILE or NAME=FILE
    #[arg(required = true)]
    pub files: Vec<String>,
    /// JSON file of tests (a list, or {"tests": [..]}); `-` reads stdin
    #[arg(short, long, conflicts_with_all = ["kind", "tolerance", "a", "b", "a_where", "b_where", "ignore_same", "cross", "limit"])]
    pub rules: Option<PathBuf>,
    /// What the quick test looks for: hard, clearance or duplicate
    #[arg(short, long, value_parser = ["hard", "clearance", "duplicate"])]
    pub kind: Option<String>,
    /// Metres: overlap ignored (hard), distance to keep (clearance), box difference (duplicate)
    #[arg(short, long)]
    pub tolerance: Option<f64>,
    /// Types of side A (globs, comma separated; default: every element)
    #[arg(short, long, value_delimiter = ',')]
    pub a: Vec<String>,
    /// Types of side B (default: the same elements as A)
    #[arg(short, long, value_delimiter = ',')]
    pub b: Vec<String>,
    /// Filter on side A (repeatable), as in `elements -w`
    #[arg(long)]
    pub a_where: Vec<String>,
    /// Filter on side B (repeatable)
    #[arg(long)]
    pub b_where: Vec<String>,
    /// Skip pairs with the same value of these fields (e.g. storey, Pset_X.System)
    #[arg(long, value_delimiter = ',')]
    pub ignore_same: Vec<String>,
    /// Only pairs from different models
    #[arg(long)]
    pub cross: bool,
    /// Most clashes listed per test (deepest first)
    #[arg(short, long)]
    pub limit: Option<usize>,
}

// `ifcnext convert` (help: on `Cmd::Convert`)
#[derive(Args)]
pub struct ConvertArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    /// Only these entity types (repeatable / comma separated)
    #[arg(long, value_delimiter = ',')]
    pub include: Vec<String>,
    /// Skip these entity types (default: IfcOpeningElement,IfcSpace)
    #[arg(long, value_delimiter = ',')]
    pub exclude: Option<Vec<String>>,
    /// Do not subtract openings
    #[arg(long)]
    pub no_openings: bool,
    /// Segments per full circle
    #[arg(long, default_value_t = 24)]
    pub segments: usize,
    /// Y-up output (default for .glb)
    #[arg(long)]
    pub y_up: bool,
    /// Z-up output (IFC convention; default for .obj/.stl)
    #[arg(long, conflicts_with = "y_up")]
    pub z_up: bool,
    /// Move the model bounding-box centre to the origin (needs an extra pass)
    #[arg(long)]
    pub center: bool,
    /// Start a new .glb part when the binary buffer exceeds this many MB
    #[arg(long, default_value_t = 1536)]
    pub glb_split_mb: usize,
}

// `ifcnext write` (help: on `Cmd::Write`)
#[derive(Args)]
pub struct WriteArgs {
    pub input: PathBuf,
    pub output: PathBuf,
    /// JSON metadata sidecar
    #[arg(short, long)]
    pub meta: Option<PathBuf>,
    /// IFC4 (default) or IFC2X3 (overrides the sidecar)
    #[arg(long)]
    pub schema: Option<String>,
    /// IFC length unit: m, cm, mm, ft, in (overrides the sidecar)
    #[arg(long)]
    pub units: Option<String>,
    /// Unit of the input coordinates (default m; glTF is always metres)
    #[arg(long)]
    pub input_units: Option<String>,
    /// Up axis of the input: y (glTF convention, default) or z
    #[arg(long)]
    pub up: Option<String>,
    /// Class for objects no rule matches (default IfcBuildingElementProxy)
    #[arg(long)]
    pub class: Option<String>,
}

/// `--max-upload-mb` when not given: 1 GiB, larger than most IFC files; 0
/// (no limit) must be asked for.
pub const DEFAULT_MAX_UPLOAD_MB: u64 = 1024;
const _: () = assert!(DEFAULT_MAX_UPLOAD_MB > 0, "the default upload limit must not be 0 (no limit)");

/// `--max-model-mb` when not given: the largest model `serve` and `mcp` hold
/// in memory (a gzip file once unpacked, or a model from a remote root).
pub const DEFAULT_MAX_MODEL_MB: u64 = 4096;
const _: () = assert!(DEFAULT_MAX_MODEL_MB > 0, "the default model limit must not be 0 (no limit)");

/// `--max-connections` when not given.
pub const DEFAULT_MAX_CONNECTIONS: u64 = 512;

// `ifcnext serve` (help: on `Cmd::Serve`)
#[derive(Args)]
pub struct ServeArgs {
    /// Folder whose IFC files are served (nothing outside it can be read):
    /// a local folder, or s3://bucket/prefix, az://account/container/prefix,
    /// https://host/folder (read-only; credentials from the environment, see
    /// `ifcnext --help`)
    #[arg(long, default_value = ".")]
    pub root: PathBuf,
    /// Address to listen on (use 0.0.0.0:8080 to accept other machines)
    #[arg(long, default_value = "127.0.0.1:8080")]
    pub bind: String,
    /// Require `Authorization: Bearer <token>` on /v1 and /mcp
    #[arg(long, env = "IFCNEXT_TOKEN", hide_env_values = true)]
    pub token: Option<String>,
    /// Allow a non-local --bind without a token (only behind your own auth proxy)
    #[arg(long)]
    pub no_auth: bool,
    /// Origins of browser apps allowed to call the server, comma separated
    /// (e.g. https://app.example.com); `*` (any origin) needs --token
    #[arg(long, env = "IFCNEXT_CORS")]
    pub cors: Option<String>,
    /// Accept PUT /v1/files/{path} uploads into the folder
    #[arg(long, env = "IFCNEXT_ALLOW_UPLOAD")]
    pub allow_upload: bool,
    /// Largest upload in MB; 0 = no limit
    #[arg(long, env = "IFCNEXT_MAX_UPLOAD_MB", default_value_t = DEFAULT_MAX_UPLOAD_MB)]
    pub max_upload_mb: u64,
    /// Largest model held in memory in MB (a .ifc.gz once unpacked, or a
    /// model from s3://, az://, https://); 0 = no limit. Plain local files
    /// are mapped and not limited
    #[arg(long, env = "IFCNEXT_MAX_MODEL_MB", default_value_t = DEFAULT_MAX_MODEL_MB)]
    pub max_model_mb: u64,
    /// Models kept open in memory
    #[arg(long, env = "IFCNEXT_MAX_MODELS", default_value_t = 16)]
    pub max_models: usize,
    /// Do not serve MCP at /mcp
    #[arg(long)]
    pub no_mcp: bool,
    /// Allow POST /v1/create, POST /v1/edit and the MCP tools ifc_create and ifc_edit to write IFC files in the folder
    #[arg(long, env = "IFCNEXT_ALLOW_WRITE")]
    pub allow_write: bool,
    /// Connections served at once; more are answered 503
    #[arg(long, env = "IFCNEXT_MAX_CONNECTIONS", default_value_t = DEFAULT_MAX_CONNECTIONS, value_parser = clap::value_parser!(u64).range(1..=65536))]
    pub max_connections: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serve_args(extra: &[&str]) -> ServeArgs {
        let args = ["ifcnext", "serve"].iter().chain(extra).copied();
        match Cli::try_parse_from(args).unwrap().cmd {
            Cmd::Serve(a) => a,
            _ => unreachable!(),
        }
    }

    /// Uploads are capped unless the limit is lifted explicitly (0).
    #[test]
    fn uploads_are_limited_by_default() {
        if std::env::var_os("IFCNEXT_MAX_UPLOAD_MB").is_none() {
            assert_eq!(serve_args(&[]).max_upload_mb, DEFAULT_MAX_UPLOAD_MB);
        }
        assert_eq!(serve_args(&["--max-upload-mb", "0"]).max_upload_mb, 0);
        assert_eq!(serve_args(&["--max-upload-mb", "5"]).max_upload_mb, 5);
    }
}
