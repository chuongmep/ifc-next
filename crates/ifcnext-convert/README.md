# ifcnext-convert

Convert IFC models to data and 3D formats, in pure Rust.

| Kind | Formats | Extensions |
|---|---|---|
| Tables | CSV, TSV, JSON, NDJSON, Excel, SQLite, Parquet, DuckDB | `.csv` `.tsv` `.json` `.ndjson` `.xlsx` `.sqlite` `.db` `.parquet` `.duckdb` |
| Schedule | Primavera P6 XER (from `IfcTask` work schedules) | `.xer` |
| Geometry | OBJ (+MTL), binary STL, glTF 2.0, GLB, USD | `.obj` `.stl` `.gltf` `.glb` `.usda` |

Every writer is part of this crate: there is no SQLite, Arrow, Excel or glTF library underneath, and
no C compiler is needed. The crate builds for every target the core builds for, WebAssembly
included, and the browser package converts models without a server. DuckDB is the exception: its
file format is not documented, so a `.duckdb` file is made by the `duckdb` program (see
[DuckDB](#duckdb)).

It is the engine behind `ifcnext convert`, the `convert` operation of the C ABI, the HTTP API and the
MCP server, and the `convert` methods of every SDK.

```rust
use ifcnext::Model;
use ifcnext_convert::{convert_bytes, convert_file, Format, Options};

let m = Model::open("house.ifc")?;

// the format comes from the extension
let report = convert_file(&m, "house.sqlite".as_ref(), &Options::default())?;
for t in &report.tables {
    println!("{}: {} rows, {} columns", t.name, t.rows, t.columns);
}

// only the walls, one column per property
let walls = Options { types: vec!["IfcWall*".into()], wide: Some(true), ..Options::default() };
convert_file(&m, "walls.xlsx".as_ref(), &walls)?;

// 3D, centred for a model far from its origin
convert_file(&m, "house.glb".as_ref(), &Options { center: true, ..Options::default() })?;

// in memory: a network reply, a browser download
let (bytes, _report) = convert_bytes(&m, &Options { format: Some(Format::Parquet), ..Options::default() })?;
```

Through the `ifcnext` facade crate the same API is `ifcnext::convert` (feature `convert`, on by default).

## The tables

Every data format holds the same tables, with the same columns:

| Table | One row per | Columns |
|---|---|---|
| `elements` | object (an `IfcRoot` with a GlobalId that is not a relationship or a property definition) | `id`, `type`, `guid`, `name`, `description`, `object_type`, `tag`, `storey`, `container`, `type_name`, `material`, `classification`; in the wide layout also one column per property, named `Pset.Property` |
| `properties` | property or quantity value | `element_id`, `pset`, `name`, `value` (text), `number` (when numeric), `unit` |
| `tree` | node of the spatial structure | `id`, `parent_id`, `depth`, `type`, `name`, `guid` |
| `model` | fact about the file | `key`, `value`: `source`, `schema`, `entities`, `elements`, the header, the project, the units |

Which tables a format gets by default:

| Format | Tables | Layout of `elements` |
|---|---|---|
| CSV, TSV, JSON, NDJSON, Parquet | `elements` (they hold one table) | wide |
| Excel | all four, one sheet each | wide |
| SQLite, DuckDB | all four | narrow: built-in columns only, the values are in `properties` |

`Options::tables` picks the tables. A one-table format accepts a single table (`--tables properties`
gives a CSV of property values). `Options::wide` changes the layout, `Options::select` picks the
columns of `elements` and their order, and `properties: false` leaves property values out.
A property column shows exactly one set and property, so `Pset.X` and `pset.x` are two columns.
Column names are unique without regard to case, as SQLite needs: a repeated name gets `_2`, `_3`, ...

Values keep their types: numbers are numbers in SQLite, Parquet, Excel and JSON, booleans are
booleans (`1`/`0` in SQLite), and lengths, areas and volumes are in the file's own units. The units
of the property columns are in the `unit` column of `properties`, in the `model` table, and in the
Parquet file's key-value metadata (`ifcnext.units`).

### Format notes

- **CSV / TSV**: RFC 4180 quoting, CRLF line ends, UTF-8 without a BOM. For a file to open in
  Excel, `for_excel` adds the BOM (without it Excel can show accented letters wrong) and puts a `'`
  before text that would run as a formula.
- **JSON / NDJSON**: an array of records, or one record per line; a missing value is `null`.
- **Excel**: Office Open XML. The header row is bold, frozen and has a filter. A table longer than
  Excel's 1,048,576 rows continues on another sheet (`elements 2`, ...), and text longer than a cell
  holds (32,767 characters) is cut. Both are reported as warnings. A workbook is limited to 4 GiB.
- **SQLite**: a SQLite 3 database written page by page. `elements.id` is the table's
  `INTEGER PRIMARY KEY` when ids are unique, so looking up an element by id is fast. No other index is
  created: run `CREATE INDEX` when a query needs one.
- **Parquet**: row groups of up to 65,536 rows (or 64 MiB of values), gzip pages; text is `STRING`, integers `INT64`,
  numbers `DOUBLE`, booleans `BOOLEAN`. Polars, pandas, DuckDB and Spark read it directly.
- **DuckDB**: <a id="duckdb"></a>the tables are written as Parquet next to the output, and the
  `duckdb` program loads them (`CREATE TABLE elements AS SELECT * FROM read_parquet(...)`). The
  program is `Options::duckdb`, else the `IFCNEXT_DUCKDB` environment variable, else `duckdb` on the
  `PATH`. A missing program is an `ErrorKind::Tool` error and leaves nothing behind. To skip the
  program altogether, write Parquet: DuckDB queries it in place (`SELECT * FROM 'walls.parquet'`).

## Schedules: Primavera P6 XER

`.xer` writes the model's work schedule as `PROJECT`, `CALENDAR`, `PROJWBS`, `TASK` and `TASKPRED`
tables, ready to import into Primavera P6.

- The project (`IfcProject`) is the P6 project and the root of the WBS.
- Each work schedule or plan (`IfcWorkSchedule`, `IfcWorkPlan`) that has tasks is a WBS node.
- A task with nested tasks (`IfcRelNests`) is a WBS node. A task without them is an activity, or a
  milestone when `IsMilestone` is set.
- Times come from `IfcTaskTime` (IFC4, IFC4X3) or `IfcScheduleTimeControl` (IFC2X3): scheduled start,
  finish and duration, actual start and finish, and completion. A finish date without a time is
  the end of that working day (17:00).
- `IfcRelSequence` gives the relationships (FS, SS, FF, SF) and their lags. A ratio lag
  (`IfcRatioMeasure`) is that share of the predecessor's duration (0.5 of 16 hours is 8 hours).
- A work calendar (`IfcWorkCalendar`, IFC4 and IFC4X3) becomes a P6 calendar, with its weekly working
  times and its exceptions (holidays). It counts for what it is assigned to (`IfcRelAssignsToControl`):
  a task, the tasks nested in it, or the tasks of a work schedule. Other tasks are on P6's standard
  calendar (Monday to Friday, 08:00 to 12:00 and 13:00 to 17:00).
- Durations are work hours on the calendar of the task. A day is its most common working day (8 hours on
  the standard calendar, where a week is 40 and a month 172, as in P6). A start outside working time
  moves to the next working hour, and the time of day counts: 8 hours from 13:00 end at 12:00 the
  next day. An elapsed duration (IFC4 `ELAPSEDTIME`) runs on the wall clock: its finish is the start
  plus 24 hours a day, and the activity's duration is the work hours in between.
- P6 needs what IFC does not enforce, so the schedule is cleaned, with a warning for each kind of
  change: a repeated activity code gets a suffix (`-2`, `-3`, ...); a task linked to itself, a second
  link of the same type between the same two tasks, and a link that closes a loop are left out. (One
  link of each type is fine: SS and FF for work that overlaps.) Leads (negative lags) keep their
  sign. A date that does not exist (`2024-02-31`) or a duration longer than 1,000 years is ignored,
  as if absent.

A model without tasks is an error, since there is no schedule to write. `activities: "elements"`
(`--activities elements`) instead makes one activity per element, grouped by building and storey
(buildings are a level only when there are several): a starting point for a 4D schedule.

## Geometry

The products are meshed in parallel, a batch at a time, while another thread writes the previous
batch, so a model of any size converts in bounded memory. The defaults match IfcOpenShell's
`IfcConvert`: `IfcOpeningElement`, `IfcSpace` and `IfcSpatialZone` are skipped, and openings are cut from their hosts.

| Format | Structure | Element metadata |
|---|---|---|
| GLB | one node per product, instanced meshes for mapped items, one material per colour | node name = GlobalId; `extras`: `id`, `type`, `name` |
| glTF | as GLB, with the buffer in a `.bin` next to it (or embedded with `embed`) | as GLB |
| OBJ + MTL | one group per product | group name = GlobalId; materials in the `.mtl` |
| STL | one binary triangle soup | none |
| USD (`.usda`) | one `Xform` per product (`IFCWALL_123`) under the default prim `/Model`, one `Mesh` per colour with `displayColor` / `displayOpacity` | `ifc:globalId`, `ifc:class`, `ifc:name`, `ifc:id` attributes |

Coordinates are in metres in every format, whatever the file's unit. GLB and glTF are Y-up, as glTF
requires. OBJ, STL and USD are Z-up, as IFC is, and the USD stage says so (`upAxis = "Z"`,
`metersPerUnit = 1`). `y_up` changes the up axis, and `center` moves the model's bounding-box centre
to the origin, for georeferenced models kilometres away from it.

A GLB is limited to 4 GiB, so `split_bytes` (default 1.5 GiB) starts a new file (`model.part1.glb`,
`model.part2.glb`, ...) when the binary buffer grows past it. Geometry that fails for a product is
reported in `Report::geometry` (`failed`, with the reason) and does not stop the conversion.

## Options

The fields of `Options`, with their names in the JSON request of the `convert` operation (C ABI,
HTTP, MCP, SDKs):

| Field | JSON | Default | Effect |
|---|---|---|---|
| `format` | `format` | from the output's extension | `csv`, `tsv`, `json`, `ndjson`, `xlsx`, `sqlite`, `parquet`, `duckdb`, `xer`, `obj`, `stl`, `glb`, `gltf`, `usd` |
| `overwrite` | `overwrite` | `false` | replace an existing output (otherwise an `Exists` error, and nothing is written) |
| `types` | `types` | every object | IFC classes, case-insensitive, `*` globs (`IfcWall*`) |
| `filters` | `where` | none | `FIELD OP VALUE` filters, all of which must match, as in `ifcnext elements --where` |
| `tables` | `tables` | per format | `elements`, `properties`, `tree`, `model` |
| `wide` | `wide` | per format | one column per property in `elements` |
| `select` | `select` | built-in fields (+ properties when wide) | the columns of `elements`, in order |
| `properties` | `properties` | `true` | include property and quantity values |
| `source` | `source` | none | the `source` row of the `model` table |
| `exclude` | `exclude` | `IfcOpeningElement`, `IfcSpace`, `IfcSpatialZone` | geometry: classes to skip (a class named in `types` is never skipped) |
| `openings` | `openings` | `true` | geometry: cut openings from their hosts |
| `segments` | `segments` | 24 | geometry: segments per full circle (3 to 1024) |
| `y_up` | `y_up` | Y-up for glTF/GLB, Z-up otherwise | geometry: the up axis |
| `center` | `center` | `false` | geometry: move the bounding-box centre to the origin |
| `split_bytes` | `split_mb` | 1.5 GiB | GLB: start a new part file when the buffer passes this size |
| `embed` | `embed` | `false` | glTF: the buffer as a `data:` URI inside the `.gltf` |
| `for_excel` | `for_excel` | `false` | CSV / TSV: a file to open in Excel, see [Format notes](#format-notes) |
| `activities` | `activities` | `tasks` | XER: `tasks` (the model's schedule) or `elements` (one per element) |
| `duckdb` | `duckdb` | `IFCNEXT_DUCKDB`, else `duckdb` | DuckDB: the program |

An option that does not apply to the format is ignored. An option with a bad value is an
`ErrorKind::Option` error, raised before anything is read or written. In JSON
(`Options::from_json`), a key that differs from an option only in case, `_` or `-` (`yUp`) is such an
error too, and the options must be an object (or null). Numbers are written in the shortest form that
reads back the same, with an exponent when very large or small (`1e300`).

## Files, bytes and errors

`convert_file` writes every file next to its target under a temporary name and renames it into place
at the end. A failed conversion leaves nothing behind, never a half-written file, and an existing
file is only replaced when `overwrite` is set. Several files (OBJ and its `.mtl`, glTF and its
`.bin`) are replaced together or not at all: if one cannot be moved into place, the others are put
back as they were. The output is never an IFC file (`.ifc`, `.ifczip`, `.ifcxml`, `.ifc.gz`), and
`ifcnext convert` refuses an output that is its input.

`convert_bytes` returns the file in memory. It handles every format that is a single file, which is
all of them except OBJ (geometry and materials are two files) and DuckDB (made by another program). In
memory a GLB is never split, and a glTF always embeds its buffer. An output over 2 GiB in memory is
an `ErrorKind::Limit` error. With `overwrite`, a GLB conversion also removes the parts an earlier
conversion to the same name left (`house.part3.glb` when there are now two), or its single file once
the output is split.

The `Report` tells what was written: the format, the files (main file first), the bytes, each table
with its rows and columns, the geometry counts (products, triangles, failures, warnings), warnings
that did not stop the conversion (a sheet continued, a cell cut), and the time taken.
`Report::to_json` gives the reply of the `convert` operation:

```json
{"format":"sqlite","files":["house.sqlite"],"bytes":20480,"seconds":0.004,"warnings":[],
 "tables":[{"name":"elements","rows":7,"columns":11},{"name":"properties","rows":3,"columns":6},
           {"name":"tree","rows":6,"columns":6},{"name":"model","rows":14,"columns":2}]}
```

Errors have a kind, which the C ABI, HTTP and the CLI map to their codes:

| `ErrorKind` | When | ABI code | HTTP | CLI exit |
|---|---|---|---|---|
| `Option` | an unknown format or extension, a bad option, a format that cannot hold the request | `bad_request` | 400 | 2 |
| `Model` | the model lacks what the format needs (an XER without tasks) | `bad_request` | 400 | 2 |
| `Exists` | the output exists and `overwrite` is off | `exists` | 409 | 2 |
| `Io` | reading or writing failed | `io` | 500 | 2 |
| `Limit` | a format limit (a ZIP over 4 GiB, a GLB part over 4 GiB, over 2 GiB in memory) | `too_large` | 413 | 2 |
| `Tool` | the `duckdb` program is missing or failed | `internal` | 500 | 3 |

## Compared with IfcConvert

IfcOpenShell's [IfcConvert](https://docs.ifcopenshell.org/ifcconvert/usage.html) writes `.obj`,
`.dae`, `.glb`, `.stp`, `.igs`, `.xml`, `.json`, `.rdb`, `.svg`, `.ttl` and `.ifc`. Its XML and JSON
hold the decomposition tree and property definitions. It has no tabular or schedule output.
ifcnext-convert covers what data and planning teams most often need from an IFC file, and leaves CAD
exchange to IfcConvert:

| | ifcnext-convert | IfcConvert |
|---|---|---|
| Tables (CSV, TSV, Excel, Parquet, SQLite, DuckDB, JSON) | yes, typed columns | no |
| P6 schedule (XER) | yes | no |
| OBJ, glTF / GLB | yes | yes |
| STL, USD | yes | no |
| DAE, STEP, IGES, SVG floor plans, TTL | no | yes |
| Runs in a browser | yes (WebAssembly) | no |

The geometry defaults are IfcConvert's: `IfcOpeningElement`, `IfcSpace` and `IfcSpatialZone` are left out, openings are
cut, and coordinates are in metres.

## License

LGPL-3.0-or-later, as the rest of ifcnext.
