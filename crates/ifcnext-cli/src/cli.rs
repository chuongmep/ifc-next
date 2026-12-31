//! The command-line definitions (clap). `describe` prints them as JSON, so
//! the doc comments here are user-facing help.
//!
//! Commands with many flags take an `#[derive(Args)]` struct; its doc comment
//! stays on the `Cmd` variant (that is where clap reads the command's help).

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

/// Under the list of commands. The first paragraph of every description here is
/// one short line in plain words (`-h` shows it; a test keeps it so); what
/// else there is to say follows after an empty line (`--help`).
const MORE_HELP: &str = "Examples:
  ifcnext info house.ifc
  ifcnext elements house.ifc -t IfcDoor --count
  ifcnext convert house.ifc house.xlsx

More about a command: ifcnext convert --help
Documentation: https://ifcnext.org";

#[derive(Parser)]
#[command(name = "ifcnext", bin_name = "ifcnext", version, about = "Read, query, check, convert and edit IFC files", after_help = MORE_HELP)]
pub struct Cli {
    /// Use at most N processor threads
    #[arg(short = 'j', long, global = true, value_name = "N", display_order = 900)]
    pub threads: Option<usize>,
    /// Print as table, text, json, ndjson or csv
    #[arg(short = 'f', long, global = true, value_enum, hide_possible_values = true, display_order = 901)]
    pub format: Option<Shown>,
    /// Read the whole file again, without the cache
    #[arg(long, global = true, display_order = 902)]
    pub no_index: bool,
    /// Show what ifcnext is doing (-vv, -vvv: more)
    #[arg(short = 'v', long = "verbose", global = true, action = clap::ArgAction::Count, display_order = 903)]
    pub verbose: u8,
    /// Same, by name: error, warn, info, debug, trace
    #[arg(long, global = true, env = "IFCNEXT_LOG", value_name = "LEVEL", ignore_case = true, hide_env = true, hide_possible_values = true, value_parser = ["off", "error", "warn", "info", "debug", "trace"], display_order = 904)]
    pub log_level: Option<String>,
    /// Write that to a file instead of the screen
    #[arg(long, global = true, env = "IFCNEXT_LOG_FILE", hide_env = true, value_name = "PATH", display_order = 905)]
    pub log_file: Option<PathBuf>,
    #[command(subcommand)]
    pub cmd: Cmd,
}

/// What `--format` takes: the [`Format`]s, and a table for people.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Shown {
    Table,
    Text,
    Json,
    Ndjson,
    Csv,
}

impl Shown {
    /// The format of what has no table: text.
    pub fn format(self) -> Format {
        match self {
            Shown::Table | Shown::Text => Format::Text,
            Shown::Json => Format::Json,
            Shown::Ndjson => Format::Ndjson,
            Shown::Csv => Format::Csv,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
    Ndjson,
    Csv,
}

#[derive(Subcommand)]
pub enum KeysCmd {
    /// Make a key; it is shown only once
    Create {
        /// The server's folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT", value_name = "STORE", hide_env = true)]
        root: PathBuf,
        /// Who will use it, e.g. "Anna"
        #[arg(long, value_name = "NAME")]
        name: String,
        /// What it may do: read, write or admin
        #[arg(long, value_delimiter = ',', default_value = "read", value_name = "LIST")]
        permissions: Vec<String>,
        /// Where: full_access, project:ID or project:ID/FOLDER
        #[arg(long = "scope", value_delimiter = ',', default_value = "full_access", value_name = "LIST")]
        scopes: Vec<String>,
        /// Stop working after N days (default: never)
        #[arg(long, value_name = "N")]
        expires_in_days: Option<u64>,
        /// At most N requests per minute
        #[arg(long, value_name = "N")]
        rate_limit: Option<u32>,
    },
    /// List the keys (not their secrets)
    List {
        /// The server's folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT", value_name = "STORE", hide_env = true)]
        root: PathBuf,
    },
    /// Stop a key from working
    Revoke {
        /// The server's folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT", value_name = "STORE", hide_env = true)]
        root: PathBuf,
        /// The key's id, from `ifcnext keys list`
        id: String,
    },
}

#[derive(Subcommand)]
pub enum ProjectsCmd {
    /// Make a project
    Create {
        /// The server's folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT", value_name = "STORE", hide_env = true)]
        root: PathBuf,
        /// The project's id, e.g. hospital
        ///
        /// Lower case letters, digits, - and _. Its models are the files under ID/.
        id: String,
        /// A name to show (default: the id)
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
        /// A short description
        #[arg(long, value_name = "TEXT")]
        description: Option<String>,
    },
    /// List the projects
    List {
        /// The server's folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT", value_name = "STORE", hide_env = true)]
        root: PathBuf,
    },
    /// Delete an empty project
    Delete {
        /// The server's folder, or s3://, gs://, az://
        #[arg(long, env = "IFCNEXT_ROOT", value_name = "STORE", hide_env = true)]
        root: PathBuf,
        /// The project's id
        id: String,
        /// Delete all of its models too
        #[arg(long)]
        cascade: bool,
    },
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Show what is in a file: schema, units, elements
    #[command(after_help = "Examples:\n  ifcnext info house.ifc\n  ifcnext info house.ifc --point 12.5,8,0")]
    Info {
        /// The IFC file
        ///
        /// Also a .ifc.gz or .ifczip, `-` for standard input, or a location: https://, s3://bucket/key, gs://bucket/key,
        /// az://account/container/blob. Credentials for these come from the environment (AWS_*, GCS_HMAC_*,
        /// AZURE_STORAGE_*).
        file: PathBuf,
        /// Show the N most common types (0: all)
        #[arg(long, default_value_t = 20, value_name = "N")]
        top: usize,
        /// Find a point of the model on the map, in metres
        #[arg(long = "point", value_name = "X,Y,Z", allow_hyphen_values = true)]
        points: Vec<String>,
    },
    /// Check a file for errors, or against your own rules
    ///
    /// Without options: syntax, duplicate ids, references to nothing, and GlobalIds that are missing, not
    /// valid or used twice. With --rules or --rule every rule runs on the elements it names, and those that
    /// fail are listed. The exit code is 1 when a problem is found or a rule of severity error fails.
    #[command(after_help = "Examples:\n  ifcnext validate house.ifc\n  ifcnext validate house.ifc --rule \"IfcDoor: exists([Name])\"\n  ifcnext validate house.ifc --rules rules.ids")]
    Validate(ValidateArgs),
    /// Prepare a large file ahead of time (rarely needed)
    ///
    /// The first commands on a file of 8 MB or more do this by themselves: they save its index, and the
    /// table that queries answer from, in the cache (see `ifcnext doctor --cache`). So this is not in the
    /// list of commands. It is for scripts that prepare files, and to choose where the index goes.
    #[command(hide = true)]
    #[command(after_help = "Examples:\n  ifcnext index house.ifc")]
    Index {
        /// The IFC file
        ///
        /// Also a .ifc.gz or .ifczip, `-` for standard input, or a location: https://, s3://bucket/key, gs://bucket/key,
        /// az://account/container/blob. Credentials for these come from the environment (AWS_*, GCS_HMAC_*,
        /// AZURE_STORAGE_*).
        file: PathBuf,
        /// Save the result here
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Make the table of a file (started by its first query)
    #[command(hide = true)]
    MakeTable {
        /// The IFC file
        file: PathBuf,
    },
    /// Show raw IFC lines by #id or type
    #[command(after_help = "Examples:\n  ifcnext query house.ifc \"#12\"\n  ifcnext query house.ifc IfcWall")]
    Query {
        /// The IFC file
        ///
        /// Also a .ifc.gz or .ifczip, `-` for standard input, or a location: https://, s3://bucket/key, gs://bucket/key,
        /// az://account/container/blob. Credentials for these come from the environment (AWS_*, GCS_HMAC_*,
        /// AZURE_STORAGE_*).
        file: PathBuf,
        /// What to show: #12, IfcWall or "Ifc*Type"
        selectors: Vec<String>,
        /// Print as JSON
        #[arg(long)]
        json: bool,
    },
    /// List, filter, group and count elements
    ///
    /// In a terminal the result is a table of the first 20 elements (-l for more). Another program that
    /// reads it gets all of them as plain text, with tabs between the fields. -f chooses.
    ///
    /// Fields: id, type, guid, name, description, object_type, tag, storey, container, type_name, material,
    /// classification, props, and any property or quantity as SET.NAME, e.g. Pset_WallCommon.FireRating.
    #[command(alias = "select")]
    #[command(after_help = "Examples:\n  ifcnext elements house.ifc -t IfcDoor --count\n  ifcnext elements house.ifc -t IfcWall -s name,storey\n  ifcnext elements house.ifc -w \"storey=Level 1\"\n  ifcnext elements house.ifc -g storey\n  ifcnext elements house.ifc -f csv")]
    Elements(ElementsArgs),
    /// List the properties elements have, for -s, -w and -g
    ///
    /// Each property or quantity as SET.NAME, and how many of the elements have it.
    #[command(after_help = "Examples:\n  ifcnext fields house.ifc\n  ifcnext fields house.ifc -t IfcDoor\n  ifcnext fields house.ifc --search fire")]
    Fields(FieldsArgs),
    /// Show the project, buildings, storeys and their elements
    #[command(after_help = "Examples:\n  ifcnext tree house.ifc")]
    Tree {
        /// The IFC file
        ///
        /// Also a .ifc.gz or .ifczip, `-` for standard input, or a location: https://, s3://bucket/key, gs://bucket/key,
        /// az://account/container/blob. Credentials for these come from the environment (AWS_*, GCS_HMAC_*,
        /// AZURE_STORAGE_*).
        file: PathBuf,
    },
    /// Show the properties of elements, as JSON
    #[command(after_help = "Examples:\n  ifcnext props house.ifc -o properties.json\n  ifcnext props house.ifc --id 12,15")]
    Props {
        /// The IFC file
        ///
        /// Also a .ifc.gz or .ifczip, `-` for standard input, or a location: https://, s3://bucket/key, gs://bucket/key,
        /// az://account/container/blob. Credentials for these come from the environment (AWS_*, GCS_HMAC_*,
        /// AZURE_STORAGE_*).
        file: PathBuf,
        /// Only the elements with these #ids, e.g. 12,15
        #[arg(long = "id", value_delimiter = ',', value_name = "IDS")]
        ids: Vec<u64>,
        /// Save the result here
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Convert to Excel, CSV, Parquet, GLB, OBJ and more
    ///
    /// The ending of OUTPUT gives the format. Tables: csv, tsv, json, ndjson, xlsx, sqlite, parquet,
    /// duckdb. 3D: glb, gltf, obj, stl, usd. Schedule: xer (Primavera P6). OUTPUT appears only when it is
    /// complete.
    #[command(after_help = "Examples:\n  ifcnext convert house.ifc house.xlsx\n  ifcnext convert house.ifc doors.csv -t IfcDoor\n  ifcnext convert house.ifc house.glb")]
    Convert(ConvertArgs),
    /// Find elements that collide, in one or more files
    ///
    /// Distances are in metres: negative is how deep two elements overlap, positive the gap between them. A
    /// model is named after its file (arch.ifc is `arch`), or as NAME=FILE says. The exit code is 1 when
    /// nothing is found. With --rules, many tests come from a JSON file, each {"name", "kind":
    /// "hard|clearance|duplicate", "tolerance", "a": {"models", "types", "where"}, "b": {..}, "ignore":
    /// {"same": ["storey"], "related": true, "same_model": false}, "limit"}.
    #[command(after_help = "Examples:\n  ifcnext clash house.ifc\n  ifcnext clash walls.ifc pipes.ifc --cross\n  ifcnext clash house.ifc -k clearance -t 0.05 -a IfcWall -b \"IfcPipe*\"")]
    Clash(ClashArgs),
    /// Make an IFC file from a 3D model (glTF, GLB, OBJ)
    ///
    /// Each object of the 3D model becomes one element. The JSON file of --meta names the project and
    /// storeys, and says which object is a wall, a door and so on, with its properties: see docs/ABI.md
    /// (Writer).
    #[command(after_help = "Examples:\n  ifcnext write house.glb house.ifc\n  ifcnext write house.obj house.ifc --meta house.json")]
    Write(WriteArgs),
    /// Make an IFC file from a JSON description
    ///
    /// SPEC holds the project and a list `ops`, for example
    /// {"op":"wall","start":[0,0],"end":[8,0],"thickness":0.2,"height":3}: storeys, walls with doors and
    /// windows, slabs, spaces, columns, beams and more. See docs/ABI.md (Writer).
    #[command(after_help = "Examples:\n  ifcnext create house.json -o house.ifc")]
    Create {
        /// The JSON file (- for standard input)
        spec: PathBuf,
        /// Save the result here
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Replace OUTPUT if it exists
        #[arg(long)]
        overwrite: bool,
    },
    /// Change a file: properties, new or deleted elements
    ///
    /// SPEC is a list of changes, for example
    /// [{"op":"set_property","element":123,"pset":"Pset_WallCommon","name":"FireRating","value":"REI60"},
    /// {"op":"delete_element","ids":[456]}]. Everything else stays as it is. If one change fails, nothing
    /// is saved. See docs/ABI.md (Editor).
    #[command(after_help = "Examples:\n  ifcnext edit house.ifc changes.json -o new.ifc\n  ifcnext edit house.ifc changes.json     (changes house.ifc itself)")]
    Edit {
        /// The IFC file
        ///
        /// Also a .ifc.gz or .ifczip, `-` for standard input, or a location: https://, s3://bucket/key, gs://bucket/key,
        /// az://account/container/blob. Credentials for these come from the environment (AWS_*, GCS_HMAC_*,
        /// AZURE_STORAGE_*).
        file: PathBuf,
        /// The JSON file (- for standard input)
        spec: PathBuf,
        /// Save the result here
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Replace OUTPUT if it exists
        #[arg(long)]
        overwrite: bool,
    },
    /// Put several IFC files into one
    ///
    /// The first file gets all objects of the others. There is one project then, and one of each site,
    /// building and storey of the same name (--separate: each file keeps its own). Lengths and other
    /// numbers are converted to the units of the first file, and files that say where they are on the
    /// map are moved to their place. All files need the same schema.
    #[command(after_help = "Examples:\n  ifcnext merge architecture.ifc structure.ifc mep.ifc -o building.ifc")]
    Merge {
        /// The IFC files, the main one first
        #[arg(required = true, num_args = 2.., value_name = "FILE")]
        files: Vec<PathBuf>,
        /// Save the result here
        #[arg(short, long)]
        output: PathBuf,
        /// Keep the sites, buildings and storeys of each file
        #[arg(long)]
        separate: bool,
        /// Where files stand: map (default) or model
        ///
        /// map: at their places on the map, when all files have one in the same coordinate reference
        /// system. model: every file in its own coordinates.
        #[arg(long, value_name = "map|model")]
        coordinates: Option<String>,
        /// Replace OUTPUT if it exists
        #[arg(long)]
        overwrite: bool,
    },
    /// Start a web server for a folder of IFC files
    ///
    /// Programs ask it over HTTP (/api/v1), AI agents over MCP (/mcp). GET /api/v1/models lists the models;
    /// GET or POST /api/v1/{op} runs info, count, group, units, get, elements or entities on
    /// `model=<path>`; GET /api/v1/convert?model=..&format=.. downloads a model in another format.
    ///
    /// Only this computer can reach it unless you give --bind. Then it needs a --token of at least 16
    /// characters, and should run behind a reverse proxy (nginx, Caddy) for HTTPS.
    ///
    /// Most options can also be set as a variable: IFCNEXT_ROOT for --root, IFCNEXT_TOKEN for --token.
    #[command(after_help = "Examples:\n  ifcnext serve --root models\n  ifcnext serve --root models --bind 0.0.0.0:8080 --token <TOKEN>")]
    Serve(ServeArgs),
    /// Connect AI agents such as Claude to your IFC files
    ///
    /// The agent's program starts this command and talks to it over standard input and output (Model
    /// Context Protocol). The agent can list, query and compare the models in --root, and nothing outside
    /// it. Without --allow-write it changes no file: it can only say what it would change.
    #[command(after_help = "Examples:\n  ifcnext mcp --root models")]
    Mcp(McpArgs),
    /// Manage the API keys of a server
    ///
    /// A key may read, write or administer (--permissions) everything or one project (--scope). The server
    /// keeps no copy of it, and sees changes within seconds.
    #[command(subcommand)]
    #[command(after_help = "Examples:\n  ifcnext keys create --root models --name Anna\n  ifcnext keys list --root models")]
    Keys(KeysCmd),
    /// Manage the projects of a server
    ///
    /// A project is a named group of models, with keys of its own.
    #[command(subcommand)]
    #[command(after_help = "Examples:\n  ifcnext projects create hospital --root models\n  ifcnext projects list --root models")]
    Projects(ProjectsCmd),
    /// Print this help as JSON, for programs
    Describe,
    /// Find out what is wrong, or clean the cache
    ///
    /// Prints a report to attach to a bug report: version, system, settings and recent errors. With FILE it
    /// opens that file and says what happened. The report holds nothing of your model and no passwords or
    /// keys.
    #[command(after_help = "Examples:\n  ifcnext doctor\n  ifcnext doctor house.ifc\n  ifcnext doctor --cache")]
    Doctor {
        /// The IFC file
        ///
        /// Also a .ifc.gz or .ifczip, `-` for standard input, or a location: https://, s3://bucket/key, gs://bucket/key,
        /// az://account/container/blob. Credentials for these come from the environment (AWS_*, GCS_HMAC_*,
        /// AZURE_STORAGE_*).
        file: Option<PathBuf>,
        /// Build the 3D shape of every element too
        #[arg(long)]
        geometry: bool,
        /// Print as JSON
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        cache: CacheArgs,
    },
    /// Update ifcnext to the latest version
    ///
    /// Downloads it from GitHub and checks it (SHA-256). The new program has to run before it replaces this
    /// one. ifcnext never looks for updates by itself. IFCNEXT_DOWNLOAD names another place to download
    /// from.
    #[command(alias = "update")]
    #[command(after_help = "Examples:\n  ifcnext upgrade --check\n  ifcnext upgrade")]
    Upgrade {
        /// Install this version instead, e.g. 0.6.0
        version: Option<String>,
        /// Only say whether there is a newer version
        #[arg(long)]
        check: bool,
        /// Install even if it is not newer, or Cargo installed ifcnext
        #[arg(long, conflicts_with = "check")]
        force: bool,
    },
}

// `ifcnext doctor --cache ...`
#[derive(Args)]
pub struct CacheArgs {
    /// Show what is in the cache, and its size
    #[arg(long, conflicts_with_all = ["file", "geometry"])]
    pub cache: bool,
    /// Delete what is out of date or not used for long
    #[arg(long, conflicts_with_all = ["file", "geometry"])]
    pub clean: bool,
    /// Delete everything in the cache
    #[arg(long, conflicts_with_all = ["file", "geometry", "clean"])]
    pub clean_all: bool,
    /// Only show what would be deleted
    #[arg(long)]
    pub dry_run: bool,
}

// `ifcnext fields` (help: on `Cmd::Fields`)
#[derive(Args)]
pub struct FieldsArgs {
    /// The IFC file
    ///
    /// Also a .ifc.gz or .ifczip, `-` for standard input, or a location: https://, s3://bucket/key, gs://bucket/key,
    /// az://account/container/blob. Credentials for these come from the environment (AWS_*, GCS_HMAC_*,
    /// AZURE_STORAGE_*).
    pub file: PathBuf,
    /// Only of these types, e.g. IfcWall,IfcDoor or "IfcWall*"
    #[arg(short = 't', long = "type", value_delimiter = ',', value_name = "TYPES")]
    pub types: Vec<String>,
    /// Only of elements that match, e.g. "storey=Level 1"
    #[arg(short = 'w', long = "where", value_name = "FILTER")]
    pub filters: Vec<String>,
    /// Only names with this text, e.g. fire
    #[arg(long, value_name = "TEXT")]
    pub search: Option<String>,
}

// `ifcnext elements` (help: on `Cmd::Elements`)
#[derive(Args)]
pub struct ElementsArgs {
    /// The IFC file
    ///
    /// Also a .ifc.gz or .ifczip, `-` for standard input, or a location: https://, s3://bucket/key, gs://bucket/key,
    /// az://account/container/blob. Credentials for these come from the environment (AWS_*, GCS_HMAC_*,
    /// AZURE_STORAGE_*).
    pub file: PathBuf,
    /// Only these types, e.g. IfcWall,IfcDoor or "IfcWall*"
    #[arg(short = 't', long = "type", value_delimiter = ',', value_name = "TYPES")]
    pub types: Vec<String>,
    /// Only elements that match, e.g. "storey=Level 1"
    ///
    /// Can be repeated: all must match. FIELD=VALUE (* is any text), !=, ~ (contains), >, >=, <, <=, FIELD? (has a value), !FIELD? (has
    /// none).
    #[arg(short = 'w', long = "where", value_name = "FILTER")]
    pub filters: Vec<String>,
    /// Show only these fields, e.g. name,storey
    #[arg(short, long, value_delimiter = ',', value_name = "FIELDS")]
    pub select: Option<Vec<String>>,
    /// Count per value of these fields, e.g. storey
    #[arg(short, long, value_delimiter = ',', value_name = "FIELDS")]
    pub group_by: Vec<String>,
    /// Add up these numbers in each group; without -g: in all
    #[arg(long, value_delimiter = ',', value_name = "FIELDS")]
    pub sum: Vec<String>,
    /// Show at most N elements
    #[arg(short, long, value_name = "N")]
    pub limit: Option<usize>,
    /// Show only how many there are
    #[arg(long, conflicts_with_all = ["group_by", "sum"])]
    pub count: bool,
}

// `ifcnext clash` (help: on `Cmd::Clash`)
#[derive(Args)]
pub struct ClashArgs {
    /// The IFC files
    #[arg(required = true)]
    pub files: Vec<String>,
    /// Take the tests from a JSON file
    #[arg(short, long, conflicts_with_all = ["kind", "tolerance", "a", "b", "a_where", "b_where", "ignore_same", "cross", "limit"], value_name = "FILE")]
    pub rules: Option<PathBuf>,
    /// What to look for: hard, clearance or duplicate
    ///
    /// hard: elements that overlap (default). clearance: elements closer than --tolerance. duplicate: the
    /// same element twice.
    #[arg(short, long, value_parser = ["hard", "clearance", "duplicate"], value_name = "KIND", hide_possible_values = true)]
    pub kind: Option<String>,
    /// Distance in metres, e.g. 0.05
    ///
    /// hard: smaller overlaps are ignored. clearance: the gap to keep. duplicate: how much the boxes may
    /// differ.
    #[arg(short, long, value_name = "M")]
    pub tolerance: Option<f64>,
    /// Test these types, e.g. IfcWall (default: all)
    #[arg(short, long, value_delimiter = ',', value_name = "TYPES")]
    pub a: Vec<String>,
    /// ... against these, e.g. "IfcPipe*,IfcDuct*"
    #[arg(short, long, value_delimiter = ',', value_name = "TYPES")]
    pub b: Vec<String>,
    /// Only -a elements that match, as in `elements -w`
    #[arg(long, value_name = "FILTER")]
    pub a_where: Vec<String>,
    /// Only -b elements that match
    #[arg(long, value_name = "FILTER")]
    pub b_where: Vec<String>,
    /// Skip pairs with the same value, e.g. storey
    #[arg(long, value_delimiter = ',', value_name = "FIELDS")]
    pub ignore_same: Vec<String>,
    /// Only pairs from different files
    #[arg(long)]
    pub cross: bool,
    /// Compare by the place on the "map" (default) or in "model" axes
    ///
    /// map: when all files say where they are on the map (IfcMapConversion, IfcRigidOperation,
    /// ePSet_MapConversion) in the same coordinate reference system, each is moved to its place next to the
    /// first. model: every file in its own coordinates.
    #[arg(long, value_parser = ["map", "model"], value_name = "WHICH", hide_possible_values = true)]
    pub coordinates: Option<String>,
    /// Show at most N clashes per test
    #[arg(short, long, value_name = "N")]
    pub limit: Option<usize>,
}

// `ifcnext convert` (help: on `Cmd::Convert`)
#[derive(Args)]
pub struct ConvertArgs {
    /// The IFC file
    #[arg(required_unless_present = "formats")]
    pub input: Option<PathBuf>,
    /// The new file; its ending gives the format, e.g. .xlsx
    ///
    /// - writes to standard output, with the format in --to.
    #[arg(required_unless_present = "formats")]
    pub output: Option<PathBuf>,
    /// Give the format by name, e.g. xlsx
    #[arg(long, value_name = "FORMAT")]
    pub to: Option<String>,
    /// Stop if OUTPUT exists, instead of replacing it
    #[arg(short = 'n', long)]
    pub no_clobber: bool,
    /// Only these types, e.g. IfcWall,IfcDoor or "IfcWall*"
    #[arg(short = 't', long = "type", alias = "include", value_delimiter = ',', value_name = "TYPES")]
    pub types: Vec<String>,
    /// Only elements that match, e.g. "storey=Level 1"
    ///
    /// Can be repeated: all must match. FIELD=VALUE (* is any text), !=, ~ (contains), >, >=, <, <=, FIELD? (has a value), !FIELD? (has
    /// none).
    #[arg(short = 'w', long = "where", value_name = "FILTER")]
    pub filters: Vec<String>,
    /// Which tables: elements, properties, tree, model
    ///
    /// Default: elements; for xlsx, sqlite and duckdb all four.
    #[arg(long, value_delimiter = ',', value_name = "TABLES")]
    pub tables: Option<Vec<String>>,
    /// One column per property
    ///
    /// The default for csv, tsv, xlsx and parquet.
    #[arg(long)]
    pub wide: bool,
    /// Properties in a table of their own
    ///
    /// The default for sqlite and duckdb.
    #[arg(long, conflicts_with = "wide")]
    pub narrow: bool,
    /// Only these columns, e.g. name,storey
    #[arg(short, long, value_delimiter = ',', value_name = "FIELDS")]
    pub select: Option<Vec<String>>,
    /// Leave properties and quantities out
    #[arg(long)]
    pub no_properties: bool,
    /// Activities from: tasks (default) or elements
    #[arg(long, value_name = "tasks|elements", value_parser = ["tasks", "elements"], hide_possible_values = true)]
    pub activities: Option<String>,
    /// Where the duckdb program is
    ///
    /// Default: IFCNEXT_DUCKDB, else duckdb on the PATH.
    #[arg(long, value_name = "PROGRAM")]
    pub duckdb: Option<PathBuf>,
    /// Leave these types out (default: openings and spaces)
    #[arg(long, value_delimiter = ',', value_name = "TYPES")]
    pub exclude: Option<Vec<String>>,
    /// Do not cut doors and windows out of walls
    #[arg(long)]
    pub no_openings: bool,
    /// Smoothness of circles: at least N sides
    ///
    /// Large circles get more, to stay within 1 mm.
    #[arg(long, default_value_t = 24, value_name = "N")]
    pub segments: usize,
    /// Y axis up (default for glb and gltf)
    #[arg(long)]
    pub y_up: bool,
    /// Z axis up, as in IFC (default for obj, stl, usd)
    #[arg(long, conflicts_with = "y_up")]
    pub z_up: bool,
    /// Move the model to the origin
    #[arg(long)]
    pub center: bool,
    /// Split a .glb into parts of about N MB
    #[arg(long, default_value_t = 1536, value_name = "N")]
    pub glb_split_mb: usize,
    /// Put everything into the one .gltf file
    #[arg(long)]
    pub embed: bool,
    /// Store a shape once if N elements share it (0: off)
    ///
    /// The file gets smaller: elements with the same shape point to one copy of it.
    #[arg(long, value_name = "N", default_value_t = 0)]
    pub instances: usize,
    /// Write a .csv or .tsv that is safe to open in Excel
    ///
    /// Accented letters show right, and text such as "=1+2" stays text (it gets a ' in front).
    #[arg(long)]
    pub for_excel: bool,
    /// List all formats
    #[arg(long)]
    pub formats: bool,
}

// `ifcnext write` (help: on `Cmd::Write`)
#[derive(Args)]
pub struct WriteArgs {
    /// The 3D model: .gltf, .glb or .obj
    pub input: PathBuf,
    /// The new IFC file
    pub output: PathBuf,
    /// JSON file that names the elements and the project
    #[arg(short, long, value_name = "FILE")]
    pub meta: Option<PathBuf>,
    /// IFC4 (default), IFC2X3 or IFC4X3
    #[arg(long)]
    pub schema: Option<String>,
    /// Unit of the IFC file: m, cm, mm, ft or in
    #[arg(long, value_name = "UNIT")]
    pub units: Option<String>,
    /// Unit of an .obj file (default: m)
    #[arg(long, value_name = "UNIT")]
    pub input_units: Option<String>,
    /// Axis that points up: y (default) or z
    #[arg(long, value_name = "AXIS")]
    pub up: Option<String>,
    /// Type of objects that --meta does not name
    #[arg(long, value_name = "TYPE")]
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
    /// The folder with your IFC files
    ///
    /// A local folder, or s3://, gs://, az://, https:// (read-only). Nothing outside it can be read.
    #[arg(long, default_value = ".", value_name = "FOLDER")]
    pub root: PathBuf,
    /// Keep at most N models open
    #[arg(long, env = "IFCNEXT_MAX_MODELS", default_value_t = 16, value_name = "N", help_heading = "Limits", hide_env = true)]
    pub max_models: usize,
    /// Let the agent create and change files in the folder
    ///
    /// Off by default: text inside a model could mislead an agent. Without it the agent can try a
    /// change (a dry run): it is told what would change, and nothing is written.
    #[arg(long, env = "IFCNEXT_ALLOW_WRITE", hide_env = true)]
    pub allow_write: bool,
    /// Accepted for compatibility (writes are off unless --allow-write); wins over --allow-write
    #[arg(long, hide = true)]
    pub read_only: bool,
    /// Largest model to load, in MB (0: no limit)
    ///
    /// For a .ifc.gz or .ifczip, once unpacked, and models from https://, s3:// and the like; at most half of
    /// --memory-mb.
    #[arg(long, env = "IFCNEXT_MAX_MODEL_MB", default_value_t = DEFAULT_MAX_MODEL_MB, value_name = "MB", help_heading = "Limits", hide_env = true)]
    pub max_model_mb: u64,
    /// Memory for open models, in MB (0: no limit)
    ///
    /// Default: 40% of the memory of the computer or container.
    #[arg(long, env = "IFCNEXT_MEMORY_MB", value_parser = memory_mb, value_name = "MB", help_heading = "Limits", hide_env = true)]
    pub memory_mb: Option<MemoryMb>,
}

// `ifcnext serve` (help: on `Cmd::Serve`)
#[derive(Args)]
pub struct ServeArgs {
    /// Take the settings from a file
    ///
    /// For several servers at once, each with its own port, folder and token: see ifcnext.example.toml. The
    /// options below are not used then.
    #[arg(long, env = "IFCNEXT_CONFIG", value_name = "FILE", hide_env = true)]
    pub config: Option<PathBuf>,
    /// With --config: start only these servers
    #[arg(long, env = "IFCNEXT_ENV", value_delimiter = ',', requires = "config", value_name = "NAMES", hide_env = true)]
    pub env: Vec<String>,
    /// Test the settings and stop
    #[arg(long)]
    pub check: bool,
    /// The folder with your IFC files
    ///
    /// A local folder, s3://bucket/prefix, gs://bucket/prefix, az://account/container/prefix (credentials
    /// from the environment: AWS_*, GCS_HMAC_*, AZURE_STORAGE_*), or https://host/folder (read-only).
    /// Nothing outside it can be read.
    #[arg(long, env = "IFCNEXT_ROOT", default_value = ".", value_name = "FOLDER", hide_env = true)]
    pub root: PathBuf,
    /// Address and port (0.0.0.0:8080: other computers too)
    ///
    /// Default: 127.0.0.1:8080, or 0.0.0.0:$PORT when PORT is set, as hosting services do.
    #[arg(long, env = "IFCNEXT_BIND", value_name = "ADDRESS", hide_env = true)]
    pub bind: Option<String>,
    /// Folder for copies of models from cloud storage
    ///
    /// Default: the cache folder of ifcnext (see `ifcnext doctor --cache`).
    #[arg(long, env = "IFCNEXT_CACHE_DIR", value_name = "FOLDER", help_heading = "Limits", hide_env = true)]
    pub cache_dir: Option<PathBuf>,
    /// Largest size of that folder, in MB (0: no limit)
    #[arg(long, env = "IFCNEXT_CACHE_MAX_MB", default_value_t = DEFAULT_CACHE_MAX_MB, value_name = "MB", help_heading = "Limits", hide_env = true)]
    pub cache_max_mb: u64,
    /// Password that every request must send
    ///
    /// As the header `Authorization: Bearer <token>`.
    #[arg(long, env = "IFCNEXT_TOKEN", hide_env_values = true, value_name = "TOKEN", help_heading = "Access", hide_env = true)]
    pub token: Option<String>,
    /// Name of the administrator, to sign in
    #[arg(long, env = "IFCNEXT_ADMIN_USER", requires = "admin_password", value_name = "NAME", help_heading = "Access", hide_env = true)]
    pub admin_user: Option<String>,
    /// Password of the administrator
    ///
    /// Better in IFCNEXT_ADMIN_PASSWORD than on the command line. At least 12 characters with a public
    /// --bind.
    #[arg(long, env = "IFCNEXT_ADMIN_PASSWORD", hide_env_values = true, requires = "admin_user", value_name = "PASSWORD", help_heading = "Access", hide_env = true)]
    pub admin_password: Option<String>,
    /// Allow a public --bind without a token (unsafe)
    ///
    /// Only behind a proxy of your own that checks who may come in.
    #[arg(long, help_heading = "Access")]
    pub no_auth: bool,
    /// Websites that may call the server, e.g. https://a.com
    ///
    /// Comma separated; * is any website, and needs --token.
    #[arg(long, env = "IFCNEXT_CORS", value_name = "SITES", help_heading = "Access", hide_env = true)]
    pub cors: Option<String>,
    /// Allow uploading and deleting files
    #[arg(long, env = "IFCNEXT_ALLOW_UPLOAD", help_heading = "Access", hide_env = true)]
    pub allow_upload: bool,
    /// Largest upload, in MB (0: no limit)
    #[arg(long, env = "IFCNEXT_MAX_UPLOAD_MB", default_value_t = DEFAULT_MAX_UPLOAD_MB, value_name = "MB", help_heading = "Limits", hide_env = true)]
    pub max_upload_mb: u64,
    /// Largest model to load, in MB (0: no limit)
    ///
    /// For a .ifc.gz or .ifczip, once unpacked, and models from cloud storage; at most half of --memory-mb. Plain
    /// files in a local folder are not limited.
    #[arg(long, env = "IFCNEXT_MAX_MODEL_MB", default_value_t = DEFAULT_MAX_MODEL_MB, value_name = "MB", help_heading = "Limits", hide_env = true)]
    pub max_model_mb: u64,
    /// Keep at most N models open
    #[arg(long, env = "IFCNEXT_MAX_MODELS", default_value_t = 16, value_name = "N", help_heading = "Limits", hide_env = true)]
    pub max_models: usize,
    /// Memory for open models, in MB (0: no limit)
    ///
    /// Default: 40% of the memory of the computer or container. The models not used for longest are closed
    /// first.
    #[arg(long, env = "IFCNEXT_MEMORY_MB", value_parser = memory_mb, value_name = "MB", help_heading = "Limits", hide_env = true)]
    pub memory_mb: Option<MemoryMb>,
    /// Turn off the part for AI agents (/mcp)
    #[arg(long, help_heading = "Access")]
    pub no_mcp: bool,
    /// Allow creating and changing files
    #[arg(long, env = "IFCNEXT_ALLOW_WRITE", help_heading = "Access", hide_env = true)]
    pub allow_write: bool,
    /// Connections at the same time
    #[arg(long, env = "IFCNEXT_MAX_CONNECTIONS", default_value_t = DEFAULT_MAX_CONNECTIONS, value_parser = clap::value_parser!(u64).range(1..=65536), value_name = "N", help_heading = "Limits", hide_env = true)]
    pub max_connections: u64,
    /// Requests per minute for each API key (0: no limit)
    #[arg(long, env = "IFCNEXT_RATE_LIMIT", default_value_t = DEFAULT_RATE_LIMIT, value_parser = clap::value_parser!(u32).range(0..=1_000_000), value_name = "N", help_heading = "Limits", hide_env = true)]
    pub rate_limit: u32,
    /// Requests per minute without a key (0: no limit)
    #[arg(long, env = "IFCNEXT_RATE_LIMIT_ANONYMOUS", default_value_t = DEFAULT_RATE_LIMIT_ANONYMOUS, value_parser = clap::value_parser!(u32).range(0..=1_000_000), value_name = "N", help_heading = "Limits", hide_env = true)]
    pub rate_limit_anonymous: u32,
    /// Reverse proxies whose X-Forwarded-For names the client
    #[arg(long, env = "IFCNEXT_TRUSTED_PROXIES", default_value = "", hide_default_value = true, value_name = "LIST", help_heading = "Limits", hide_env = true)]
    pub trusted_proxies: crate::http::TrustedProxies,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn each_command(c: &clap::Command, path: &str, f: &mut dyn FnMut(&clap::Command, &str)) {
        f(c, path);
        for s in c.get_subcommands().filter(|s| s.get_name() != "help") {
            each_command(s, &format!("{path} {}", s.get_name()), f);
        }
    }

    /// What `-h` shows is for everybody: a short line for each command and option.
    #[test]
    fn every_description_is_one_short_line() {
        use clap::CommandFactory;
        each_command(&Cli::command(), "ifcnext", &mut |c, path| {
            let short = |what: &str, text: Option<String>, most: usize| {
                let text = text.unwrap_or_default();
                assert!(!text.is_empty() && text.len() <= most && !text.ends_with('.') && !text.contains('\n'), "{path} {what}: {text:?} ({} characters)", text.len());
            };
            short("", c.get_about().map(|a| a.to_string()), 60);
            for a in c.get_arguments().filter(|a| !a.is_hide_set()) {
                short(a.get_id().as_str(), a.get_help().map(|h| h.to_string()), 64);
            }
        });
    }

    /// The examples are commands that work as they are written.
    #[test]
    fn the_examples_are_commands() {
        use clap::CommandFactory;
        let mut n = 0;
        each_command(&Cli::command(), "ifcnext", &mut |c, path| {
            let text = c.get_after_help().map(|h| h.to_string()).unwrap_or_default();
            for line in text.lines().filter_map(|l| l.strip_prefix("  ")) {
                let line = line.split("     (").next().unwrap_or_default();
                // quoted parts are one word
                let words = line.split('"').enumerate().flat_map(|(k, part)| if k % 2 == 1 { vec![part] } else { part.split_whitespace().collect() });
                assert!(line.starts_with(path), "{path}: {line}");
                Cli::try_parse_from(words).map(drop).unwrap_or_else(|e| panic!("{line}: {e}"));
                n += 1;
            }
            assert!(!text.is_empty() || path.matches(' ').count() > 1 || ["describe", "make-table"].contains(&c.get_name()), "{path} has no example");
        });
        assert!(n > 30, "{n}");
    }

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
    /// The IFC file
    #[arg(required_unless_present_any = ["check", "rules"])]
    pub file: Option<PathBuf>,
    /// File with rules: JSON, IDS, CSV, Excel or text
    ///
    /// Text: one formula per line. Without an IFC file, the rules themselves are checked and listed. Can be
    /// repeated; `-` is standard input.
    #[arg(short, long, value_name = "FILE")]
    pub rules: Vec<PathBuf>,
    /// One rule, e.g. "IfcDoor: exists([Name])"
    #[arg(long, allow_hyphen_values = true, value_name = "RULE")]
    pub rule: Vec<String>,
    /// Check the file against its IFC schema, WHERE rules included
    #[arg(long, conflicts_with_all = ["eval", "check"])]
    pub schema: bool,
    /// Check what is valid IFC and may be wrong all the same
    ///
    /// Stated volumes against the shapes, shapes that cannot be built, elements far away,
    /// units that are not declared, types of another class, geometry that nothing uses and
    /// the heaviest elements. These are warnings: the exit code stays 0.
    #[arg(long, conflicts_with_all = ["eval", "check"])]
    pub quality: bool,
    /// Show the value of a formula for each element
    #[arg(short, long, allow_hyphen_values = true, conflicts_with_all = ["rules", "rule", "check"], value_name = "FORMULA")]
    pub eval: Option<String>,
    /// Only check that a formula is written correctly
    #[arg(long, allow_hyphen_values = true, conflicts_with_all = ["rules", "rule"], value_name = "FORMULA")]
    pub check: Option<String>,
    /// With --eval: only these types, e.g. IfcDoor
    #[arg(short, long, value_delimiter = ',', value_name = "TYPES")]
    pub r#type: Vec<String>,
    /// With --eval: only elements that match, e.g. "storey=Level 1"
    #[arg(short, long, value_name = "FILTER")]
    pub r#where: Vec<String>,
    /// Run only the rules with these ids
    #[arg(long, value_delimiter = ',', value_name = "IDS")]
    pub only: Vec<String>,
    /// Skip rules below this: error, warning or info
    #[arg(long, value_parser = ["error", "warning", "info"], value_name = "LEVEL", hide_possible_values = true)]
    pub severity: Option<String>,
    /// Do not show the values that failed
    #[arg(long)]
    pub no_values: bool,
    /// Show at most N problems per rule
    #[arg(long, default_value_t = 1000, value_name = "N")]
    pub max: usize,
}
