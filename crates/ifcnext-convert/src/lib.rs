//! `ifcnext-convert`: IFC models to data and 3D formats, in pure Rust.
//!
//! One call turns an open [`Model`] into a file (or bytes) of another format:
//!
//! | Kind | Formats |
//! |---|---|
//! | Tables | CSV, TSV, JSON, NDJSON, Excel (`.xlsx`), SQLite, Parquet, DuckDB |
//! | Schedule | Primavera P6 XER (from `IfcTask` work schedules) |
//! | Geometry | OBJ (+MTL), binary STL, glTF 2.0 (`.gltf` + `.bin`, or `.glb`), USD (`.usda`) |
//!
//! Every writer is written here, with no C library behind it, so the crate
//! builds for every target the core builds for (WebAssembly included). The
//! one exception is DuckDB, whose file format is not documented: a `.duckdb`
//! file is made by the `duckdb` program (see [`Format::Duckdb`]).
//!
//! # The tables
//!
//! Data formats hold up to four tables, the same in every format:
//!
//! * `elements`: one row per object (`id`, `type`, `guid`, `name`, `description`,
//!   `object_type`, `tag`, `storey`, `container`, `type_name`, `material`,
//!   `classification`); in the
//!   wide layout also one column per property (`Pset_WallCommon.FireRating`).
//! * `properties`: one row per property or quantity value (`element_id`, `pset`,
//!   `name`, `value`, `number`, `unit`).
//! * `tree`: the spatial structure (`id`, `parent_id`, `depth`, `type`, `name`, `guid`).
//! * `model`: facts about the file (`key`, `value`): schema, units, project, ...
//!
//! ```no_run
//! use ifcnext::Model;
//! use ifcnext_convert::{convert_file, Options};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let m = Model::open("house.ifc")?;
//! let report = convert_file(&m, "house.sqlite".as_ref(), &Options::default())?;
//! println!("{} rows in {:?}", report.tables.iter().map(|t| t.rows).sum::<u64>(), report.files);
//! convert_file(&m, "walls.parquet".as_ref(), &Options { types: vec!["IfcWall*".into()], ..Options::default() })?;
//! convert_file(&m, "house.glb".as_ref(), &Options::default())?;
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]

mod clock;
mod data;
mod duckdb;
mod error;
mod format;
mod geometry;
#[cfg(feature = "json")]
pub mod json;
mod output;
mod parquet;
mod sqlite;
mod table;
mod text;
mod unique;
mod usd;
mod xer;
mod xlsx;
mod zip;

pub use clock::set_clock;
pub use error::{Error, ErrorKind, Result};
pub use format::{Format, FormatInfo, Kind, FORMATS};

use ifcnext::query::Filter;
use ifcnext::Model;
use std::path::{Path, PathBuf};

/// One of the tables of a data format (see the crate docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Table {
    /// One row per object.
    Elements,
    /// One row per property or quantity value.
    Properties,
    /// The spatial structure, one row per node.
    Tree,
    /// Facts about the file (`key`, `value`).
    Model,
}

impl Table {
    /// Every table, in the order formats with several tables write them.
    pub const ALL: [Table; 4] = [Table::Elements, Table::Properties, Table::Tree, Table::Model];

    /// The table's name (`elements`, `properties`, `tree`, `model`).
    pub fn name(self) -> &'static str {
        match self {
            Table::Elements => "elements",
            Table::Properties => "properties",
            Table::Tree => "tree",
            Table::Model => "model",
        }
    }

    /// The table named `s` (case-insensitive).
    pub fn parse(s: &str) -> Result<Table> {
        Table::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(s.trim())).ok_or_else(|| Error::option(format!("unknown table {s:?} (elements, properties, tree or model)")))
    }
}

/// Where the activities of a schedule (XER) come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Activities {
    /// The model's work schedule: `IfcTask`s, their nesting, times and sequences.
    /// A model without tasks is an error.
    #[default]
    Tasks,
    /// One activity per element, grouped in a WBS by building and storey: a
    /// starting point for a 4D schedule of a model that has none.
    Elements,
}

/// What to convert and how. `Options::default()` converts every object (data
/// formats) or every product with geometry (3D formats).
#[derive(Clone, Debug)]
pub struct Options {
    /// The output format; `None` takes it from the output file's extension.
    pub format: Option<Format>,
    /// Replace an existing output file. Without it an existing file is an
    /// [`ErrorKind::Exists`] error and nothing is written.
    pub overwrite: bool,
    /// Only objects of these IFC classes (case-insensitive, `*` globs such as
    /// `IfcWall*`); empty: every object.
    pub types: Vec<String>,
    /// Filters every object must pass, as for `ifcnext elements --where`:
    /// `FIELD OP VALUE` such as `storey=Level 1` or `Pset_WallCommon.IsExternal=true`.
    pub filters: Vec<String>,

    /// Data formats: the tables to write. `None`: `elements` for formats that
    /// hold one table (CSV, TSV, JSON, NDJSON, Parquet), all four for the others
    /// (Excel, SQLite, DuckDB).
    pub tables: Option<Vec<Table>>,
    /// Data formats: one column per property in `elements` (`Pset.Property`).
    /// `None`: wide for CSV, TSV, Parquet and Excel, narrow (built-in columns
    /// only, properties in `properties`) for SQLite and DuckDB.
    pub wide: Option<bool>,
    /// Data formats: the columns of `elements`, in order (built-in fields and
    /// `Pset.Property` names). `None`: the built-in fields, then (wide) every property.
    pub select: Option<Vec<String>>,
    /// Data formats: include property and quantity values (the `properties`
    /// table and the property columns). Default true.
    pub properties: bool,
    /// Data formats: what the `model` table calls the source file (its `source` row).
    pub source: Option<String>,

    /// Geometry: skip these IFC classes (exact names). `None`: `IfcOpeningElement`,
    /// `IfcSpace` and `IfcSpatialZone`; a class also named in `types` is never skipped.
    pub exclude: Option<Vec<String>>,
    /// Geometry: subtract openings from their hosts. Default true.
    pub openings: bool,
    /// Geometry: fewest segments per full circle (3 to 1024). Default 24. Large
    /// radii get more, to stay within 1 mm of the arc
    /// ([`Settings::chord_tolerance`](ifcnext_core::geom::Settings::chord_tolerance)).
    pub segments: usize,
    /// Geometry: Y-up coordinates (IFC is Z-up). `None`: Y-up for glTF / GLB
    /// (the glTF convention), Z-up for the others.
    pub y_up: Option<bool>,
    /// Geometry: move the model's bounding-box centre to the origin (for
    /// georeferenced models far from it).
    pub center: bool,
    /// GLB: start a new file (`out.part1.glb`, `out.part2.glb`, ...) when the
    /// binary buffer passes this many bytes. `None` or 0: 1.5 GiB (a GLB is
    /// limited to 4 GiB).
    pub split_bytes: Option<usize>,
    /// glTF: the buffer inside the `.gltf` (base64 `data:` URI) instead of a
    /// `.bin` next to it. Always on for [`convert_bytes`].
    pub embed: bool,
    /// GLB / glTF: write the mesh of a mapped representation (IfcRepresentationMap)
    /// that at least this many products place once, placed by node transforms
    /// (instancing), instead of a copy per product. 0: a copy per product.
    pub instances: usize,
    /// GLB / glTF: the folder of the pictures that the model refers to (IfcImageTexture), to put them into the
    /// output. Only PNG and JPEG files in it or below are read. `None`: the output refers to them as the model does.
    pub pictures: Option<PathBuf>,
    /// CSV / TSV: a file to open in Excel or another spreadsheet. It starts with
    /// a byte order mark, so letters outside ASCII show as they are, and text
    /// that would run as a formula (`=...`, `+...`, `-...`, `@...`, except a
    /// number) gets a `'` in front. Off by default: other programs read both as data.
    pub for_excel: bool,

    /// XER: where the activities come from.
    pub activities: Activities,
    /// DuckDB: the `duckdb` program. `None`: `IFCNEXT_DUCKDB`, else `duckdb` on the `PATH`.
    pub duckdb: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            format: None,
            overwrite: false,
            types: Vec::new(),
            filters: Vec::new(),
            tables: None,
            wide: None,
            select: None,
            properties: true,
            source: None,
            exclude: None,
            openings: true,
            segments: 24,
            y_up: None,
            center: false,
            split_bytes: None,
            embed: false,
            instances: 0,
            pictures: None,
            for_excel: false,
            activities: Activities::Tasks,
            duckdb: None,
        }
    }
}

impl Options {
    /// The options that are set but change nothing in `format`: the key of each in the JSON
    /// options, and the formats (or the mode) it is for.
    pub fn without_effect(&self, format: Format) -> Vec<(&'static str, &'static str)> {
        let (data, geometry) = (format.kind() == Kind::Data, format.kind() == Kind::Geometry);
        let tasks = format == Format::Xer && self.activities == Activities::Tasks;
        const DATA: &str = "tables";
        const GEOMETRY: &str = "3D formats";
        const ELEMENTS: &str = "a schedule of elements, not of tasks";
        [
            (tasks && !self.types.is_empty(), "types", ELEMENTS),
            (tasks && !self.filters.is_empty(), "where", ELEMENTS),
            (!data && self.tables.is_some(), "tables", DATA),
            (!data && self.wide.is_some(), "wide", DATA),
            (!data && self.select.is_some(), "select", DATA),
            (!data && !self.properties, "properties", DATA),
            (!geometry && self.exclude.is_some(), "exclude", GEOMETRY),
            (!geometry && !self.openings, "openings", GEOMETRY),
            (!geometry && self.segments != Options::default().segments, "segments", GEOMETRY),
            (!geometry && self.y_up.is_some(), "y_up", GEOMETRY),
            (!geometry && self.center, "center", GEOMETRY),
            (format != Format::Glb && self.split_bytes.is_some_and(|b| b != geometry::DEFAULT_SPLIT), "split_mb", "glb"),
            (format != Format::Gltf && self.embed, "embed", "gltf"),
            (!matches!(format, Format::Glb | Format::Gltf) && self.instances > 0, "instances", "glb and gltf"),
            (!matches!(format, Format::Csv | Format::Tsv) && self.for_excel, "for_excel", "csv and tsv"),
            (format != Format::Xer && self.activities != Activities::Tasks, "activities", "xer"),
            (format != Format::Duckdb && self.duckdb.is_some(), "duckdb", "duckdb"),
        ]
        .into_iter()
        .filter_map(|(ignored, key, used_by)| ignored.then_some((key, used_by)))
        .collect()
    }

    /// [`Options::filters`], parsed.
    fn parsed_filters(&self) -> Result<Vec<Filter>> {
        self.filters.iter().map(|f| Filter::parse(f).map_err(|e| Error::option(format!("bad filter {f:?}: {e}")))).collect()
    }
}

/// Rows and columns written to one table.
#[derive(Clone, Debug, PartialEq)]
pub struct TableReport {
    /// The table (`elements`, ...), or the sheet name in Excel.
    pub name: String,
    /// Rows written (the header row of CSV and Excel not counted).
    pub rows: u64,
    /// Columns.
    pub columns: usize,
}

/// What the geometry writers saw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GeometryReport {
    /// Products written (with at least one triangle).
    pub products: usize,
    /// Triangles written.
    pub triangles: usize,
    /// Products whose geometry failed, with the reason.
    pub failed: Vec<(u64, String)>,
    /// Geometry warnings (parts skipped, fallbacks used).
    pub warnings: usize,
}

/// The result of a conversion.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// The format written.
    pub format: Format,
    /// Files written, main file first (empty for [`convert_bytes`]).
    pub files: Vec<PathBuf>,
    /// Bytes written, all files together.
    pub bytes: u64,
    /// Data and schedule formats: each table written.
    pub tables: Vec<TableReport>,
    /// Geometry formats.
    pub geometry: Option<GeometryReport>,
    /// Things worth knowing that did not stop the conversion (a cell cut to
    /// Excel's limit, a sheet continued on another, ...).
    pub warnings: Vec<String>,
    /// Wall-clock seconds.
    pub seconds: f64,
}

impl Report {
    fn new(format: Format) -> Report {
        Report { format, files: Vec::new(), bytes: 0, tables: Vec::new(), geometry: None, warnings: Vec::new(), seconds: 0.0 }
    }
}

/// Convert `model` to the file `path`. The format is [`Options::format`], else
/// the extension of `path`. Every file is written next to its target and
/// renamed into place at the end, so a failed conversion leaves nothing behind
/// and never a half-written file.
pub fn convert_file(model: &Model, path: &Path, o: &Options) -> Result<Report> {
    let t = clock::Timer::start();
    let format = match o.format {
        Some(f) => f,
        None => Format::from_path(path)?,
    };
    check_options(format, o)?;
    if is_ifc_path(path) {
        return Err(Error::option(format!("{} is an IFC file: the output would replace it (convert writes tables, schedules and 3D, not IFC)", path.display())));
    }
    let mut out = output::Output::files(path, o.overwrite);
    let mut report = Report::new(format);
    run(model, format, o, &mut out, &mut report)?;
    let (files, bytes) = out.commit()?;
    report.files = files;
    report.bytes = bytes;
    report.seconds = t.seconds();
    Ok(report)
}

/// Whether `path` names an IFC file (`.ifc`, `.ifczip`, `.ifcxml`, `.ifc.gz`).
fn is_ifc_path(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    [".ifc", ".ifczip", ".ifcxml", ".ifc.gz"].iter().any(|e| name.ends_with(e))
}

/// Convert `model` to bytes in memory (for a browser, a network reply, ...).
/// [`Options::format`] must be set. Every format that is one file works:
/// all but OBJ (geometry and materials are two files) and DuckDB (made by
/// another program); a GLB is never split and a glTF embeds its buffer.
pub fn convert_bytes(model: &Model, o: &Options) -> Result<(Vec<u8>, Report)> {
    let t = clock::Timer::start();
    let format = o.format.ok_or_else(|| Error::option("converting to bytes needs a format"))?;
    if !format.info().bytes {
        return Err(Error::option(format!("{} cannot be converted to bytes in memory: write it to a file", format.name())));
    }
    check_options(format, o)?;
    let mut out = output::Output::memory();
    let mut report = Report::new(format);
    run(model, format, o, &mut out, &mut report)?;
    let bytes = out.into_bytes()?;
    report.bytes = bytes.len() as u64;
    report.seconds = t.seconds();
    Ok((bytes, report))
}

/// Option errors found before anything is read or written.
fn check_options(format: Format, o: &Options) -> Result<()> {
    o.parsed_filters()?;
    if format.kind() == Kind::Data {
        let tables = data::tables(format, o)?;
        if tables.is_empty() {
            return Err(Error::option("no table to write"));
        }
    }
    if let Some(sel) = &o.select {
        if sel.iter().any(|s| s == "props") {
            return Err(Error::option("\"props\" is not a column: list the Pset.Property columns, or leave select out"));
        }
        if sel.is_empty() {
            return Err(Error::option("select lists no column"));
        }
    }
    Ok(())
}

fn run(model: &Model, format: Format, o: &Options, out: &mut output::Output, report: &mut Report) -> Result<()> {
    match format.kind() {
        Kind::Data => data::write(model, format, o, out, report),
        Kind::Schedule => xer::write(model, o, out, report),
        Kind::Geometry => geometry::write(model, format, o, out, report),
    }
}
