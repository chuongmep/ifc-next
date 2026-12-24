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
  gs://bucket/key.ifc                Google Cloud Storage
  az://account/container/blob.ifc    Azure Blob Storage
Credentials come from the environment (none: anonymous access):
  S3     AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY, AWS_SESSION_TOKEN, AWS_REGION,
         AWS_ENDPOINT_URL (R2: https://<account>.r2.cloudflarestorage.com)
  GCS    GCS_HMAC_ACCESS_ID, GCS_HMAC_SECRET (an HMAC key of a service account)
  Azure  AZURE_STORAGE_SAS_TOKEN, or AZURE_STORAGE_KEY (the account key)
`serve --root` and `mcp --root` take the same locations (a bucket prefix or
container folder); uploads and writes go to them too. `serve --config
ifcnext.toml` serves several environments, each with its own store and
credentials (see ifcnext.example.toml).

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
    /// served), -vv debug (timings, decisions, and
    /// the per-product warnings of `convert`), -vvv trace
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
pub enum KeysCmd {
    /// Make a key: prints it once (`ifk_...`)
    Create {
        /// The store: a folder, or s3://, gs://, az:// (credentials from the environment)
        #[arg(long, env = "IFCNEXT_ROOT")]
        root: PathBuf,
        /// Who or what uses it (e.g. "ci", "Anna, structural")
        #[arg(long)]
        name: String,
        /// read, write (with read), admin (everything, projects and keys too); comma separated
        #[arg(long, value_delimiter = ',', default_value = "read")]
        permissions: Vec<String>,
        /// full_access, project:ID or project:ID/FOLDER (repeat, or comma separated)
        #[arg(long = "scope", value_delimiter = ',', default_value = "full_access")]
        scopes: Vec<String>,
        /// Stops working after this many days (default: never)
        #[arg(long)]
        expires_in_days: Option<u64>,
        /// Its own requests per minute, instead of the server's --rate-limit
        #[arg(long)]
        rate_limit: Option<u32>,
    },
    /// The keys (never their secrets)
    List {
        /// The store: a folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT")]
        root: PathBuf,
    },
    /// Stop a key from working
    Revoke {
        /// The store: a folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT")]
        root: PathBuf,
        /// The key's id (`ifcnext keys list`)
        id: String,
    },
}

#[derive(Subcommand)]
pub enum ProjectsCmd {
    /// Make a project: its models are the paths that start with ID/
    Create {
        /// The store: a folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT")]
        root: PathBuf,
        /// Lower case letters, digits, - and _ (e.g. hospital)
        id: String,
        /// A name to show (default: the id)
        #[arg(long)]
        name: Option<String>,
        /// What it is
        #[arg(long)]
        description: Option<String>,
    },
    /// The projects
    List {
        /// The store: a folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT")]
        root: PathBuf,
    },
    /// Delete a project that has no models (--cascade: its models too)
    Delete {
        /// The store: a folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT")]
        root: PathBuf,
        /// The project's id
        id: String,
        /// Also delete every model of it (every version)
        #[arg(long)]
        cascade: bool,
    },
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
    /// Check a model's data against rules, or its syntax.
    ///
    /// With --rules FILE (JSON, IDS, a check table in CSV or Excel, or one formula per line) or --rule
    /// FORMULA, every rule runs on the elements it names and the failing
    /// elements are listed: `--rule "IfcDoor: exists([Identity Data].[Mark])"`.
    /// Exit code 1 when a rule of severity error fails. --eval prints a
    /// formula's value on each element, --check compiles a formula only.
    /// With none of these, checks syntax, duplicate ids and dangling
    /// references (exit code 1 on a problem).
    Validate(ValidateArgs),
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
    /// Convert a model to tables, a schedule or 3D: CSV, TSV, JSON, NDJSON,
    /// Excel, SQLite, Parquet, DuckDB, Primavera P6 XER, OBJ, STL, glTF, GLB, USD.
    ///
    /// The format comes from the output extension (or --to). Data formats
    /// hold the tables elements, properties, tree and model; 3D formats the
    /// geometry of every product. The output is written next to its target
    /// and renamed into place when complete. `--formats` lists the formats.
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
    /// GET /api/v1/models lists the models; GET or POST /api/v1/{op} runs an operation
    /// (info, count, group, units, get, elements, entities) on `model=<path>`;
    /// elements and entities stream NDJSON; GET /api/v1/convert?model=..&format=..
    /// downloads the model as CSV, Excel, Parquet, GLB, ... Binding to a non-local address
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
    /// ifc_edit, which edits a model in place or into a new file, and
    /// ifc_convert, which writes a model as tables, a schedule or 3D. Without
    /// --allow-write the folder is never changed.
    Mcp(McpArgs),
    /// API keys of a store (what `ifcnext serve` accepts besides its token)
    ///
    /// A key has permissions (read, write, admin) over scopes (full_access,
    /// project:ID, project:ID/FOLDER). The store keeps a hash: the key is
    /// printed once, when it is made. Servers on the store see a change
    /// within seconds, without a restart.
    #[command(subcommand)]
    Keys(KeysCmd),
    /// Projects of a store: named groups of models (`<id>/...`)
    #[command(subcommand)]
    Projects(ProjectsCmd),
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
    /// The IFC file
    #[arg(required_unless_present = "formats")]
    pub input: Option<PathBuf>,
    /// The output file; its extension gives the format unless --to does
    #[arg(required_unless_present = "formats")]
    pub output: Option<PathBuf>,
    /// Output format: csv, tsv, json, ndjson, xlsx, sqlite, parquet, duckdb,
    /// xer, obj, stl, glb, gltf, usd (default: from the output extension)
    #[arg(long, value_name = "FORMAT")]
    pub to: Option<String>,
    /// Keep an existing output file: fail instead of replacing it
    #[arg(short = 'n', long)]
    pub no_clobber: bool,
    /// Only these entity types or globs, case-insensitive (repeatable /
    /// comma separated; `--include` is the older name)
    #[arg(short = 't', long = "type", alias = "include", value_delimiter = ',')]
    pub types: Vec<String>,
    /// Filter expression, as for `elements` (repeatable, all must match)
    #[arg(short = 'w', long = "where")]
    pub filters: Vec<String>,
    /// Data formats: the tables to write (elements, properties, tree, model;
    /// default: elements, or all four for xlsx, sqlite and duckdb)
    #[arg(long, value_delimiter = ',')]
    pub tables: Option<Vec<String>>,
    /// Data formats: one column per property in `elements` (default for
    /// csv, tsv, xlsx and parquet)
    #[arg(long)]
    pub wide: bool,
    /// Data formats: built-in columns only, properties in `properties`
    /// (default for sqlite and duckdb)
    #[arg(long, conflicts_with = "wide")]
    pub narrow: bool,
    /// Data formats: the columns of `elements`, in order (comma separated)
    #[arg(short, long, value_delimiter = ',')]
    pub select: Option<Vec<String>>,
    /// Data formats: leave property and quantity values out
    #[arg(long)]
    pub no_properties: bool,
    /// XER: activities from the model's tasks (default) or one per element
    #[arg(long, value_name = "tasks|elements", value_parser = ["tasks", "elements"])]
    pub activities: Option<String>,
    /// DuckDB: the duckdb program (default: IFCNEXT_DUCKDB, else duckdb on the PATH)
    #[arg(long, value_name = "PROGRAM")]
    pub duckdb: Option<PathBuf>,
    /// Geometry: skip these entity types (default: IfcOpeningElement,IfcSpace)
    #[arg(long, value_delimiter = ',')]
    pub exclude: Option<Vec<String>>,
    /// Geometry: do not subtract openings
    #[arg(long)]
    pub no_openings: bool,
    /// Geometry: fewest segments per full circle (large radii get more, to stay within 1 mm)
    #[arg(long, default_value_t = 24)]
    pub segments: usize,
    /// Geometry: Y-up output (default for .glb and .gltf)
    #[arg(long)]
    pub y_up: bool,
    /// Geometry: Z-up output (IFC convention; default for .obj, .stl and .usda)
    #[arg(long, conflicts_with = "y_up")]
    pub z_up: bool,
    /// Geometry: move the model bounding-box centre to the origin (needs an extra pass)
    #[arg(long)]
    pub center: bool,
    /// GLB: start a new part when the binary buffer exceeds this many MB
    #[arg(long, default_value_t = 1536)]
    pub glb_split_mb: usize,
    /// glTF: the buffer inside the .gltf (base64) instead of a .bin next to it
    #[arg(long)]
    pub embed: bool,
    /// GLB / glTF: write geometry that at least N products share (IfcRepresentationMap) once, placed by node transforms (0: a copy per product)
    #[arg(long, value_name = "N", default_value_t = 0)]
    pub instances: usize,
    /// List the formats and exit (-f json: as JSON)
    #[arg(long)]
    pub formats: bool,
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

/// `--memory-mb`: MB, or `auto` or empty (the default: `compose.yaml` passes
/// `IFCNEXT_MEMORY_MB` empty when `.env` does not set it).
#[derive(Clone, Copy, Debug)]
pub struct MemoryMb(pub Option<u64>);

fn memory_mb(s: &str) -> Result<MemoryMb, String> {
    match s.trim() {
        "" | "auto" => Ok(MemoryMb(None)),
        n => n.parse().map(|n| MemoryMb(Some(n))).map_err(|_| format!("{n:?}: a number of MB, 0 (no limit) or auto")),
    }
}
const _: () = assert!(DEFAULT_MAX_MODEL_MB > 0, "the default model limit must not be 0 (no limit)");

/// `--max-connections` when not given.
pub const DEFAULT_MAX_CONNECTIONS: u64 = 512;
pub const DEFAULT_RATE_LIMIT: u32 = 1000;
pub const DEFAULT_RATE_LIMIT_ANONYMOUS: u32 = 100;

/// `--cache-max-mb` when not given: 10 GiB of models copied from object storage.
pub const DEFAULT_CACHE_MAX_MB: u64 = 10 << 10;

// `ifcnext mcp` (help: on `Cmd::Mcp`)
#[derive(Args)]
pub struct McpArgs {
    /// Folder whose IFC files are served (nothing outside it can be read):
    /// a local folder, or s3://, az://, https:// (read-only)
    #[arg(long, default_value = ".")]
    pub root: PathBuf,
    /// Models kept open in memory
    #[arg(long, env = "IFCNEXT_MAX_MODELS", default_value_t = 16)]
    pub max_models: usize,
    /// Offer ifc_create, ifc_edit and ifc_convert, which write files in the folder
    /// (off by default: text inside a model could steer an agent)
    #[arg(long, env = "IFCNEXT_ALLOW_WRITE")]
    pub allow_write: bool,
    /// Accepted for compatibility (writes are off unless --allow-write); wins over --allow-write
    #[arg(long, hide = true)]
    pub read_only: bool,
    /// Largest model held in memory in MB (a .ifc.gz once unpacked, or a
    /// model from s3://, az://, https://), at most half of --memory-mb; 0 = no limit but that
    #[arg(long, env = "IFCNEXT_MAX_MODEL_MB", default_value_t = DEFAULT_MAX_MODEL_MB)]
    pub max_model_mb: u64,
    /// Memory the open models may take, in MB (default: 40% of the
    /// machine's or container's memory; 0 = no limit)
    #[arg(long, env = "IFCNEXT_MEMORY_MB", value_parser = memory_mb)]
    pub memory_mb: Option<MemoryMb>,
}

// `ifcnext serve` (help: on `Cmd::Serve`)
#[derive(Args)]
pub struct ServeArgs {
    /// Environments to serve from a file (see `ifcnext.example.toml`): each
    /// `[env.NAME]` is a server with its own port, store, token and storage
    /// credentials. With it, the settings come from the file, not from the
    /// flags below
    #[arg(long, env = "IFCNEXT_CONFIG")]
    pub config: Option<PathBuf>,
    /// The environments of --config to serve, comma separated (default: all)
    #[arg(long, env = "IFCNEXT_ENV", value_delimiter = ',', requires = "config")]
    pub env: Vec<String>,
    /// Check the settings and that every store can be read (a bucket that
    /// exists, credentials that work), print them, and exit
    #[arg(long)]
    pub check: bool,
    /// Folder whose IFC files are served (nothing outside it can be read):
    /// a local folder, or s3://bucket/prefix, gs://bucket/prefix,
    /// az://account/container/prefix (credentials from the environment, see
    /// `ifcnext --help`), or https://host/folder (read-only)
    #[arg(long, env = "IFCNEXT_ROOT", default_value = ".")]
    pub root: PathBuf,
    /// Address to listen on (use 0.0.0.0:8080 to accept other machines).
    /// Default: 127.0.0.1:8080, or 0.0.0.0:$PORT when PORT is set (Render,
    /// Railway, Cloud Run, Heroku)
    #[arg(long, env = "IFCNEXT_BIND")]
    pub bind: Option<String>,
    /// Folder where models from object storage are copied before they are
    /// opened (default: the user cache folder, LOCALAPPDATA/ifcnext/cache or ~/.cache/ifcnext)
    #[arg(long, env = "IFCNEXT_CACHE_DIR")]
    pub cache_dir: Option<PathBuf>,
    /// Most MB kept in --cache-dir (the least recently used go first); 0 = no limit
    #[arg(long, env = "IFCNEXT_CACHE_MAX_MB", default_value_t = DEFAULT_CACHE_MAX_MB)]
    pub cache_max_mb: u64,
    /// Require `Authorization: Bearer <token>` on /api/v1 and /mcp
    #[arg(long, env = "IFCNEXT_TOKEN", hide_env_values = true)]
    pub token: Option<String>,
    /// The admin's username: POST /api/v1/auth/login with it and --admin-password gives an access token (12 hours)
    #[arg(long, env = "IFCNEXT_ADMIN_USER", requires = "admin_password")]
    pub admin_user: Option<String>,
    /// The admin's password (at least 12 characters on a non-local --bind); set it in the environment, not on the command line
    #[arg(long, env = "IFCNEXT_ADMIN_PASSWORD", hide_env_values = true, requires = "admin_user")]
    pub admin_password: Option<String>,
    /// Allow a non-local --bind without a token (only behind your own auth proxy)
    #[arg(long)]
    pub no_auth: bool,
    /// Origins of browser apps allowed to call the server, comma separated
    /// (e.g. https://app.example.com); `*` (any origin) needs --token
    #[arg(long, env = "IFCNEXT_CORS")]
    pub cors: Option<String>,
    /// Accept PUT /api/v1/files/{path} uploads (each a new version, under an id)
    /// and DELETE /api/v1/files/{id|path}
    #[arg(long, env = "IFCNEXT_ALLOW_UPLOAD")]
    pub allow_upload: bool,
    /// Largest upload in MB; 0 = no limit
    #[arg(long, env = "IFCNEXT_MAX_UPLOAD_MB", default_value_t = DEFAULT_MAX_UPLOAD_MB)]
    pub max_upload_mb: u64,
    /// Largest model held in memory in MB (a .ifc.gz once unpacked, or a
    /// model from s3://, az://, https://), at most half of --memory-mb;
    /// 0 = no limit but that. Plain local files are mapped and not limited
    #[arg(long, env = "IFCNEXT_MAX_MODEL_MB", default_value_t = DEFAULT_MAX_MODEL_MB)]
    pub max_model_mb: u64,
    /// Models kept open in memory
    #[arg(long, env = "IFCNEXT_MAX_MODELS", default_value_t = 16)]
    pub max_models: usize,
    /// Memory the open models may take, in MB, shared by the environments
    /// (default: 40% of the machine's or container's memory; 0 = no limit).
    /// The least recently used models close to make room
    #[arg(long, env = "IFCNEXT_MEMORY_MB", value_parser = memory_mb)]
    pub memory_mb: Option<MemoryMb>,
    /// Do not serve MCP at /mcp
    #[arg(long)]
    pub no_mcp: bool,
    /// Allow POST /api/v1/create, POST /api/v1/edit (each writes a new version), POST /api/v1/convert with an output (local folders only) and the MCP tools ifc_create, ifc_edit and ifc_convert
    #[arg(long, env = "IFCNEXT_ALLOW_WRITE")]
    pub allow_write: bool,
    /// Connections served at once; more are answered 503
    #[arg(long, env = "IFCNEXT_MAX_CONNECTIONS", default_value_t = DEFAULT_MAX_CONNECTIONS, value_parser = clap::value_parser!(u64).range(1..=65536))]
    pub max_connections: u64,
    /// Requests per minute per API key (a key may have its own); 0: no limit. The server's own token is not limited
    #[arg(long, env = "IFCNEXT_RATE_LIMIT", default_value_t = DEFAULT_RATE_LIMIT, value_parser = clap::value_parser!(u32).range(0..=1_000_000))]
    pub rate_limit: u32,
    /// Requests per minute per client address without an API key, and for wrong credentials; 0: no limit
    #[arg(long, env = "IFCNEXT_RATE_LIMIT_ANONYMOUS", default_value_t = DEFAULT_RATE_LIMIT_ANONYMOUS, value_parser = clap::value_parser!(u32).range(0..=1_000_000))]
    pub rate_limit_anonymous: u32,
    /// Reverse proxies on other machines (or containers) that may say who the client is in X-Forwarded-For:
    /// addresses or networks, comma separated (e.g. 10.0.0.5,172.30.80.0/24). Proxies on this machine always may
    #[arg(long, env = "IFCNEXT_TRUSTED_PROXIES", default_value = "", hide_default_value = true)]
    pub trusted_proxies: crate::http::TrustedProxies,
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

// `ifcnext validate` (help: on `Cmd::Validate`)
#[derive(Args)]
pub struct ValidateArgs {
    /// The model (not needed with --check, or with --rules alone: then the rule files are checked)
    #[arg(required_unless_present_any = ["check", "rules"])]
    pub file: Option<PathBuf>,
    /// Rule set file (JSON, an IDS file, a check table: CSV, TSV or an Excel .xlsx workbook, or one formula per line; repeatable); `-` reads stdin. Without a model, the files are checked and their rules listed
    #[arg(short, long)]
    pub rules: Vec<PathBuf>,
    /// A rule: "TYPES: FORMULA" or a formula over every element (repeatable)
    #[arg(long)]
    pub rule: Vec<String>,
    /// Print the value of a formula on each element (with --type / --where)
    #[arg(short, long, conflicts_with_all = ["rules", "rule", "check"])]
    pub eval: Option<String>,
    /// Compile a formula and list the fields it reads; no model is opened
    #[arg(long, conflicts_with_all = ["rules", "rule"])]
    pub check: Option<String>,
    /// Types for --eval (globs, comma separated)
    #[arg(short, long, value_delimiter = ',')]
    pub r#type: Vec<String>,
    /// Filter for --eval (repeatable), as in `elements -w`
    #[arg(short, long)]
    pub r#where: Vec<String>,
    /// Run only these rule ids (comma separated)
    #[arg(long, value_delimiter = ',')]
    pub only: Vec<String>,
    /// Least severe rules to run: error, warning or info
    #[arg(long, value_parser = ["error", "warning", "info"])]
    pub severity: Option<String>,
    /// Leave the values of the fields out of each failure
    #[arg(long)]
    pub no_values: bool,
    /// Maximum failures listed per rule (syntax check: problems listed; --eval: values)
    #[arg(long, default_value_t = 1000)]
    pub max: usize,
}
