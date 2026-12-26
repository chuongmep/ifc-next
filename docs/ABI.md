# ifcnext ABI and operation protocol

One native library (`ifcnext.dll` / `libifcnext.so` / `libifcnext.dylib`, built from
`crates/ifcnext-ffi`) exposes **8 frozen C functions** (`crates/ifcnext-ffi/include/ifcnext.h`).
Every feature is a JSON *operation*. Language bindings are thin: they marshal
strings and buffers and never need to change when operations are added.

```
binding (Python, C#, Java, Go, ...)  ──JSON request──▶  ifcnext_call / ifcnext_stream
                                     ◀─JSON + binary──  (ops registry in Rust)
```

## Compatibility

- **0.x releases.** Breaking changes happen only when the minor version goes up (0.1 to 0.2),
  and each one is listed in [CHANGELOG.md](../CHANGELOG.md). Patch releases never break anything.
- **The C functions are stable.** The 8 functions, their signatures and ABI version 1 do not
  change. A breaking change to them would ship as ABI version 2, and `ifcnext_abi_version()`
  lets bindings refuse a library they do not understand.
- **JSON operations only grow within a minor version.** New features are new operations, new
  optional request fields or new result fields. Removing or renaming an operation or a field
  counts as a breaking change.
- **Ignore what you do not know.** Clients must ignore result fields they do not recognise;
  the library ignores unknown request fields. Where a misspelt one would change the result
  (tests of `clash`, `convert`, the writer and the editor), `warnings` names it.

## Functions

| Function | Purpose |
|---|---|
| `ifcnext_abi_version()` | Must equal `IFCNEXT_ABI_VERSION` (1); check at load |
| `ifcnext_new(req, &h, &json)` | Create an object: `{"op":"open","path":...}`, `{"op":"open.stream"}`, `{"op":"writer.new",...}`, `{"op":"editor.open","path":...}` |
| `ifcnext_call(h, req, in, len, &json, &bin)` | One operation; `h` may be NULL for stateless ops |
| `ifcnext_stream(h, req, in, len, &s, &json)` | Start a lazy record stream |
| `ifcnext_next(s, &json, &bin)` | `0` record, `1` end, `<0` error |
| `ifcnext_stream_close(s)`, `ifcnext_close(h)` | Release; a stream keeps its object alive, and so does a call in flight (see [Threads and closing](#threads-and-closing)) |
| `ifcnext_free(bytes)` | Release every returned buffer |

## Conventions

- Request: UTF-8 JSON object with `"op"`. Unknown fields are ignored.
- Response: UTF-8 JSON; bulk data (vertices, indices, GLB, Arrow) goes in the
  binary buffer, described by the JSON (`{"bin": {"layout": ..., "offsets": ...}}`).
- Errors: status `-1` and `{"error":{"code":"...","message":"..."}}`. Codes:
  `bad_request`, `unknown_op`, `not_implemented`, `not_found`, `exists`, `ifc`, `io`,
  `too_large` (a model over `max_bytes`), `bad_handle` (a closed or unknown handle or
  stream), `panic` (`-2`).
- Panics never cross the boundary.
- Streams: a stream that fails part-way ends with an error record (`ifcnext_next` returns
  `-1` with code `panic` or the operation's own error), never with a plain end. A plain end
  (`1`) always means the result is complete.
- Batches: with `"batch": n` in the request a stream gives JSON arrays of records, at most `n`
  (up to 4096) in each, which saves a call per record. The first holds one record and each may be twice as long as the
  last. A library older than this field ignores it and gives single records, which are always objects.
- Threads: read operations on one handle may run concurrently, and threads may share a
  stream; closing is safe while other threads are in calls. See [Threads and closing](#threads-and-closing).
- Stateless discovery: `{"op":"version"}` lists the ABI version and all operations
  (`static_ops`: the ones called with a NULL handle, `["version","create","edit","clash","convert","validate","validate_check","log","diagnostics"]`),
  so bindings and agents can feature-detect.

## Operations (v1)

| Object | Operation | Kind | Notes |
|---|---|---|---|
| — | `version` | call | ABI version, crate version, operation lists |
| — | `log` | call | log settings and the in-memory log: see [Logging and diagnostics](#logging-and-diagnostics) |
| — | `diagnostics` | call | a report for bug reports: see [Logging and diagnostics](#logging-and-diagnostics) |
| model | `open` | new | `{"path","max_bytes"?}`; a gzip file (`.ifc.gz`) is unpacked into memory; see `max_bytes` below |
| model | `open.stream` | new | `{"size"?,"name"?,"max_bytes"?}`: a model read from bytes, see [Opening from bytes](#opening-from-bytes) |
| model | `info` | call | `{"top"?,"points"?}` → `{"schema","entities","bytes","duplicates","type_count","types":{TYPE: n},"map_position"?,"warnings"?}` (`top`: the n most frequent types; default all). `map_position`: `{"crs","east","north","height","rotation","scale"?,"source","id"}`, where the model's origin is on the map in metres and the angle from east to its x axis in degrees, when the file says so (`IfcMapConversion`, `IfcRigidOperation`, or `ePSet_MapConversion` in IFC2X3). `points`: `[[x, y, z], ..]` of the model in metres (or text, `"0,0,0; 1.5,2,0"`); `map_position.points` gives each as `[east, north, height]`, and a file without a place is refused |
| model | `get` | call | `{"ids":[1,2]}` → array of entity records |
| model | `entities` | stream | `{"type"?}` → one record per entity |
| model | `count` | call | `{"types"?,"where"?}` → `{"count":n}` (index only when no filters) |
| model | `group` | call | `{"types"?,"where"?,"by":[..],"sum"?:[..]}` → rows of keys, count, sums |
| model | `tree` | call | `{}` → `[{"id","type","name","guid","children":[..]}]`: the spatial structure, one root per `IfcProject` (aggregated, nested and contained objects, each once; an object that a place only refers to, as a fire zone, when it has no other place). The first root also has `"unplaced":[{"id","type","name","guid"}]` when elements are in no storey or other place |
| model | `clash` | call | `{"tests":[..],"name"?}`: clash tests on this model (see the static `clash`) |
| — | `clash` | call | `{"models":[{"path","name"?}\|path,..],"tests":[..],"coordinates"?:"map"\|"model"}`: opens the files and checks them together, by their places on the map when all have one in the same coordinate reference system (`map`, the default: points are then in the coordinates of the first model) or in their own coordinates (`model`); `warnings` in the report says when the places differ and what was done, and names tests that select nothing and models, classes, fields and keys that are not known; a test is `{"name"?,"kind":"hard"\|"clearance"\|"duplicate","tolerance"?,"a"?,"b"?,"ignore"?,"limit"?}`. At most 1000 tests; one with over 20 million pairs of elements near each other is not run, and `errors` then has an entry with id 0 |
| model | `convert` | call | `{"output"?,"format"?,"overwrite"?,"types"?,"where"?,"tables"?,"wide"?,"select"?,"properties"?,"source"?,"exclude"?,"openings"?,"segments"?,"y_up"?,"center"?,"split_mb"?,"embed"?,"for_excel"?,"activities"?,"duckdb"?}`: convert to tables, a schedule or 3D, see [Conversion](#conversion). With `output`: the report; without: the report, and the file in the binary reply |
| — | `convert` | call | `{"path", ..}` as the model's `convert`, opening the file; `{"formats":true}` → `{"formats":[{"name","extensions","kind","multi_table","bytes","description"}]}` |
| model | `validate` | call | `{"rules","max_failures"?,"values"?,"ids"?,"only"?,"severity"?,"format"?}`: check the data against rules, see [Validation](#validation) |
| model | `evaluate` | call | `{"formula","types"?,"where"?,"limit"?}` → `{"formula","values":[{"id","type","name","value"\|"error"}]}`: a formula's value per element (once, `id` 0, for a model formula) |
| — | `validate` | call | `{"path","rules"\|"rules_file", ..}` as the model's `validate`, opening the file |
| — | `validate_check` | call | `{"formula"?}` → `{"ok":true,"fields":[..]}` or `{"ok":false,"problem":{"message","line","column","snippet"}}`; no formula: `{"functions":[..]}` |
| model | `units` | call | `{"fields"?:["Pset.Prop",..]}` → `{"project":{"LENGTHUNIT":"mm",..},"fields":{"Pset.Prop":"mm",..}}`: the project's units, and the unit of each field that has one |
| model | `materials` | call | `{"types"?,"where"?,"shapes"?:true,"list"?:true}` → `{"units":{..},"materials":[{"material","category","density","elements","volume","weight","unknown"}],"elements":[{"id","guid","type","name","storey","type_name","volume","source","parts":[{"material","category","kind","name","thickness","share","volume"}]}]}`: material takeoff in m³, m and kg. A volume is the `NetVolume` of the element (`source` `stated`), else that of its shape (`shapes`), split by layer thickness, constituent fraction or the quantities the element gives for its layers; a material whose share the file does not say counts as `unknown`. An element whose aggregated parts have volumes is marked `counted_in_parts` and has none itself |
| model | `elements` | stream | `{"types"?,"where"?,"select"?,"limit"?}` → flat object records (see docs/CLI.md) |
| writer | `writer.new` | new | a new file: see [Writer](#writer) |
| — | `create` | call | a whole new file in one call: see [Writer](#writing-a-file-in-one-call) |
| editor | `editor.open` | new | edit an existing file: see [Editor](#editor) |
| — | `edit` | call | open, edit and save in one call: see [Editor](#editing-in-one-call) |

Entity record: `{"id":12,"type":"IFCWALL","args":[...]}`. References are strings `"#12"`.

Property values (`properties`, `elements`, the JSON formats of `convert`): text, numbers and booleans as
they are; lists as arrays; an `IfcPropertyBoundedValue` as `{"upper":3,"lower":1,"set_point":2}`, where a
missing bound is null and `set_point` is there only when the property has one; an `IfcPropertyTableValue` as
`{"defining":[1,2],"defined":[3,4]}`; an `IfcPropertyReferenceValue` as the entity it names (`"#81"`); an
unknown `IfcLogical` as `"UNKNOWN"`. The attributes of the predefined sets (`IfcDoorLiningProperties`,
`IfcWindowPanelProperties`, ...) are listed as properties of a set of that name.

`max_bytes` (`open`, `open.stream`, and the static `validate`, `clash` and `convert`): the largest model to accept, in bytes. For gzip it counts
the unpacked data, so a small `.ifc.gz` that unpacks to gigabytes is refused as soon as that many
bytes are in; for a plain file it is the file size. A larger model fails with `too_large`.
Absent, `null` or `0`: no limit. Use it for models from untrusted sources.

### Opening from bytes

A model can be read from memory or from any stream (object storage, HTTP, a pipe)
with no file on disk. `{"op":"open.stream","size"?,"name"?}` creates an object
that takes the file's bytes in order:

| Operation | Kind | Arguments | Result |
|---|---|---|---|
| `append` | call | the next piece of the file, as binary input | `{"bytes": n}`: bytes received so far (as sent) |
| `finish` | call | | the model's description (`{"kind":"model","path","schema","entities"}`); the object is now a model |

- `size`: bytes expected (e.g. `Content-Length`), so memory is reserved once. A size that
  cannot be reserved is not an error: the bytes are then kept as they arrive.
  `name`: what the description shows as `path` (default `<stream>`).
- `max_bytes`: as for `open`; once the model passes it, `append` (or `finish`) fails with `too_large`.
- Gzip data (first bytes `1f 8b`) is unpacked as it arrives, on a thread of its
  own: `append` returns at once, so reading the next piece overlaps unpacking.
  A damaged gzip stream fails an `append` or `finish` with `ifc`.
- The bytes are indexed as they arrive (every 64 MB, in parallel), so `finish`
  only indexes the last part: over a network the model is ready a fraction of a
  second after the last byte.
- Model operations before `finish`, and `append` or `finish` after it, fail with
  `bad_request`. Data that is not IFC, or gzip data cut short, fails `finish` with `ifc`.
- The bytes are consumed by `finish`, so after a failed `finish` every operation fails
  with the same code and a message starting "loading the model failed: ..."; close the
  handle and open the data again.
- The whole file is held in memory once (it is not memory-mapped), and a saved
  index is not used, nor one saved.

The CLI exposes the same operations (`ifcnext ... --json`/NDJSON), so agents can
use either the CLI or a binding with identical data shapes.

### Threads and closing

- A handle (`ifcnext_handle *`) and a stream (`struct ifcnext_stream *`) are opaque tokens
  into a registry inside the library, not pointers to memory. Tokens are never reused.
- Every call looks its object up and holds a reference to it while it runs. So
  `ifcnext_close` / `ifcnext_stream_close` on one thread while another thread is inside
  `ifcnext_call`, `ifcnext_stream` or `ifcnext_next` on the same object is safe: the
  call finishes normally, and the object is freed when the last call using it returns
  (or, for a model, when its last open stream is closed).
- After close, a call with the token fails with `bad_handle` (status `-1`); so does a
  token that was never returned by the library. Closing twice does nothing. NULL is still
  `bad_request` for streams, and the stateless operations for `ifcnext_call`.
- Threads may share a stream: `ifcnext_next` takes a lock, so each record goes to exactly
  one caller.
- Read operations on one handle run concurrently; writer and editor operations are
  serialised by the object itself.
- The bindings for languages whose threads share objects (Python, Go, Java and Kotlin,
  Ruby, Swift, C++; .NET through `SafeHandle`) add their own in-flight counter per handle
  and per stream: `close()` marks the object closed and the native close runs when the last
  call in flight returns; a call after `close()` raises the binding's `closed` error
  without reaching the library. The registry makes this a second line of defence: a
  binding that gets it wrong sees `bad_handle`, not a crash.

### Logging and diagnostics

Two static operations (`ifcnext_call` with a NULL handle; the header names them
`IFCNEXT_OP_LOG` and `IFCNEXT_OP_DIAGNOSTICS`). They were added without changing
the ABI version (still 1). Neither is offered over HTTP `/api/v1` or MCP.

| Operation | Request | Result |
|---|---|---|
| `log` | `{"level"?: "off\|error\|warn\|info\|debug\|trace", "file"?: path or null, "stderr"?: bool, "since"?: seq}` | `{"level","file","stderr","capacity","seq","records"?}` |
| `diagnostics` | `{"recent"?: n}` (default 200, at most 500) | `{"version","abi","host","target":{"os","arch","family","pointer_width"},"build","threads","log":{"level","file","stderr","installed"},"env":[names],"recent":[records],"last_error": record or null}` |

- `log`: fields left out keep their value; `"file": null` stops writing to the
  file; `since` returns the records after that sequence number (to follow the log).
  A bad value fails with `bad_request`; a file that cannot be opened fails with
  `io` and changes nothing. In WebAssembly the log is in memory only: `file` or
  `"stderr": true` is `bad_request`.
- The in-memory log keeps the last 500 records (`capacity`), at `warn` and above
  unless the level asks for more. Record:
  `{"seq":9,"time":"2026-12-11T12:21:21.435Z","level":"error","target":"ifcnext::op","op":"open","message":"open failed: io: ..."}`
  (`op` only when an operation logged it).
- `diagnostics`: `host` is `c-abi`, `wasm`, `cli` or `library`; `env` lists the
  names of the `IFCNEXT_*`, `AWS_*` and `AZURE_*` variables that are set, never
  their values.
- `IFCNEXT_LOG` (`off` ... `trace`, to stderr) and `IFCNEXT_LOG_FILE` (append to a
  file, at `info` unless `IFCNEXT_LOG` says otherwise) set the log at start-up.
  Nothing is printed by default. What is logged and never logged:
  `ifcnext.org/docs/logging.html`.

## Conversion

`convert` writes a model as tables (`csv`, `tsv`, `json`, `ndjson`, `xlsx`, `sqlite`, `parquet`,
`duckdb`), a Primavera P6 schedule (`xer`) or 3D (`obj`, `stl`, `glb`, `gltf`, `usd`). The engine is
the `ifcnext-convert` crate: its README describes the tables, the formats and every option.

```json
{"op":"convert","output":"walls.xlsx","types":["IfcWall"],"wide":true}
{"op":"convert","format":"parquet","tables":["properties"]}
```

- **To a file** (`output`): the format is `format`, else the extension of `output`. The file is
  written next to its target and renamed into place when complete, so a failed conversion leaves
  nothing. An existing file is an `exists` error unless `overwrite` is true.
- **To bytes** (no `output`): `format` is required. The reply's binary buffer is the file, and the JSON
  reply is the report. Every format except `obj` (two files) and `duckdb` (made by the `duckdb`
  program) works. A GLB is never split, and a glTF embeds its buffer. An output over 2 GiB is a
  `too_large` error: write it to a file.
- `source` names the model in the `model` table (default: the file name). Other keys (`op`, `path`,
  `output`) are left alone, but a key that differs from an option only in case, `_` or `-` (`yUp`,
  `splitMb`) is a `bad_request`, so a misspelt option is never ignored without a word.

The report: `{"format","files":[..],"bytes","tables":[{"name","rows","columns"}],"geometry"?:
{"products","triangles","failed","warnings","errors":[{"id","error"}]},"warnings":[..],"seconds"}`. `warnings` says so when elements have no solid or surface, when the file is
empty and why, and when an option or an excluded class is not known.
`geometry` is there for 3D formats. `files` is empty for bytes.

Errors: `bad_request` for an unknown format, a bad option or a model the format cannot hold (an
`xer` of a model without tasks: pass `"activities":"elements"`); `exists`; `io`; `too_large` for a
format limit (a workbook over 4 GiB); `internal` when the `duckdb` program is missing or fails.

## Validation

`validate` checks a model's data against rules. The engine is the `ifcnext-validate` crate: its
README and the site's Validate page describe the formula language (fields, `[Pset.Property]`,
relations such as `[Host]`, `[Type]`, `[Storey]`, `[Materials]`, operators, regular expressions,
functions and the aggregates `count_of`, `is_unique`, ...).

```json
{"op":"validate","rules":["IfcDoor, IfcWindow: exists([Identity Data].[Mark])",
  {"id":"F1","types":"IfcDoor","if":"exists([Host])","check":"[Host].[Pset_WallCommon.FireRating] is null or exists([Pset_DoorCommon.FireRating])","message":"{[Name]} in {[Host].[Name]}"}]}
```

- `rules`: a list of rules, a rule set `{"schema_version"?:1,"name"?,"description"?,"severity"?,"rules":[..]}`,
  or text (JSON, an IDS file, a check table in CSV, or one formula per line, `#` comments). A rule is `"TYPES: FORMULA"` or
  `{"id"?,"name"?,"description"?,"severity"?:"error"|"warning"|"info","scope"?:"elements"|"model","types"?,"where"?,"if"?,"check","message"?,"tags"?,"enabled"?}`.
  An unknown key, a misspelt function or a bad regular expression is a `bad_request` that names the
  rule, the line and column, with a caret under the mistake; every problem is reported at once.
- `"rules":"schema"`: check the model against its IFC schema (IFC2X3 TC1, IFC4 ADD2 TC1 or IFC4X3 ADD2)
  instead: entities, attribute types, list sizes, inverse and unique constraints, WHERE rules. For
  IFC2X3 the WHERE rules and inverse attributes are not checked: `schema.where` and `schema.inverses` are
  `not_applicable`, with a hint, and list sizes are not looked at. The report has a rule for each group that holds (`schema.entities`, `schema.attributes`,
  `schema.inverses`, `schema.unique`, `schema.where`, `schema.psets`) and one for each rule of the schema that does not,
  such as `IFCWALL.CorrectPredefinedType`. A set called `Pset_...` or `Qto_...` that is not as
  buildingSMART defines it is a `warning` (`Pset_WallCommon.FireRating`). `elements` counts every instance. A model of another
  schema is a `bad_request`.
- `"rules":"quality"`: check what is valid IFC and may be wrong all the same. One rule for each check: `quality.volume` (the
  stated `NetVolume` is more than 2 % off the volume of the shape), `quality.shape` (a shape that cannot be built),
  `quality.far` (an element at least 100 m, and 20 times the usual distance, from the middle of the model), `quality.units`
  (values in a unit the project does not declare: one failure for each kind of unit, on the first value), `quality.type` (the
  type is of another class than the element), `quality.unused` (geometry that nothing refers to: one failure for each entity
  type), all a `warning`, and `quality.heavy` (`info`: elements with 1000 triangles or more that are 2 % of the model, the heaviest first).
- `rules_file`: read the rules from a file (instead of `rules`): any of the text forms, or an Excel
  workbook (`.xlsx`) of check tables; CSV in UTF-8, UTF-16 or Windows-1252. Over HTTP the path is under
  the served folder. A mistake in a table names its row and column (and sheet), with "did you mean".
- A rule report may carry `hints`: a class the model has none of, or a field close to one it has.
- Options: `max_failures` (failures listed per rule; all are counted), `values` (`false`: leave out
  the values each failing check read), `ids` (only these STEP ids), `only` (rule ids), `severity`
  (the least severe level to run), `format` (`csv` or `text`: the reply is `{"ok","text"}`).

The report: `{"name","schema","ok","elements","ms","summary","rules":[{"id","name","severity",
"status","scope","applicable","passed","failed","missing","errors","failures":[{"id","guid","type",
"name","result","message","values"}],"truncated","fields_without_value",..}]}`. `status` is
`passed`, `failed`, `error`, `empty` (no element in scope) or `not_applicable` (no element where `if`
holds). A check that reads a missing value is `missing`, not passed. `ok` is false when a rule of
severity `error` did not pass. `fields_without_value` lists the fields no element in scope has
(often a misspelt property).

## Ownership of the source tree

| Area | Path |
|---|---|
| ABI + registry | `crates/ifcnext-ffi/src/lib.rs`, `crates/ifcnext-ops/src/ops/mod.rs` |
| Model ops | `crates/ifcnext-ops/src/ops/model/` |
| Writer ops | `crates/ifcnext-ops/src/ops/write.rs` |
| Editor | `crates/ifcnext-edit`, ops in `crates/ifcnext-ops/src/ops/edit.rs` |
| Bindings | `bindings/<language>/` |
| Host exporters | `exporters/<host>/` |

## Writer

A writer object streams an IFC4 (default), IFC2X3 or IFC4X3 file to disk: every
operation writes its entities immediately, so memory stays bounded no matter
how large the export is (the writer keeps 8 bytes per element for the
relationships written by `finish`). Implementation: `crates/ifcnext-write`
(also usable directly from Rust); ops: `crates/ifcnext-ops/src/ops/write.rs`.
Host exporters in any language use it through these operations
(`exporters/<host>/`); `ifcnext write` (docs/CLI.md) drives the same
operations from glTF / OBJ files. This section supersedes the "planned"
writer rows in the table above.

```
h = ifcnext_new({"op":"writer.new","path":"out.ifc","schema":"IFC4","units":"mm","project":"P"})
ifcnext_call(h, {"op":"storey","name":"Level 1","elevation":0})                  → {"id":28}
ifcnext_call(h, {"op":"material","name":"Concrete","color":[0.6,0.6,0.6]})        → {"id":33}
ifcnext_call(h, {"op":"mesh","vertices":8,"triangles":12}, <binary>)              → {"item":40}
ifcnext_call(h, {"op":"element","class":"IfcWall","name":"W1","storey":"Level 1",
                 "items":[40],"material":"Concrete","psets":{"Pset_WallCommon":{"IsExternal":true}}})
                                                                                   → {"id":45,"guid":"..."}
ifcnext_call(h, {"op":"finish"})                                                   → summary
ifcnext_close(h)   // releases the writer; without a successful `finish` there is no file
```

**Finishing, failures and closing.** The writer streams into a temporary file
next to `path` (`.<name>.<pid>.<n>.<nanos>.tmp`). Only a successful `finish`
completes it, syncs it to disk and renames it to `path` (replacing an existing
file atomically), so a file at `path` is always complete:

- A request refused **before anything was written** (bad or missing arguments,
  an unknown storey, material or type, a duplicate GlobalId, a zero-length wall)
  returns an error and the writer goes on; the file is unaffected.
- An operation that fails **after writing part of its entities** (or an I/O
  error) leaves the output incomplete: the writer is *failed*. Every later
  operation, `finish` included, returns `bad_request` ("the writer failed
  earlier (...) and its output is incomplete; start a new one"), `status`
  reports the reason in `failed`, and no file is written at `path` (an existing
  file there is left alone).
- `finish` errors are returned by `ifcnext_call` as usual (status `-1`, JSON
  error): code `bad_request` for a failed writer, `io` when the file cannot be
  completed or renamed into place (e.g. `path` is a folder), `exists` when the
  writer was opened with `"overwrite": false` and a file is at `path`. A
  `finish` that completed the output but could not move it into place leaves
  the writer *failed* (`status` reports why) and every later `finish` returns
  the same error. `finish` is idempotent once it succeeded.
- **Existing files.** `writer.new` does not check `path`: by default `finish`
  replaces an existing file there (atomically). Pass `"overwrite": false` to
  `writer.new` to make `finish` refuse (code `exists`, the file is left alone;
  the check is atomic). The one-call `create` is the other way round: it
  refuses an existing file unless `"overwrite": true`.
- `ifcnext_close(h)` returns nothing and never completes a file: closing a
  writer without a successful `finish` removes its temporary file and leaves
  nothing at `path`. Panics during close are caught. **Bindings must call
  `finish` before `ifcnext_close` and report its error**; a close that swallows
  the `finish` error would hide that the file was not written.

| Operation | Kind | Request | Reply |
|---|---|---|---|
| `writer.new` | new | `path`, `overwrite`? (default `true`: `finish` replaces an existing file), `schema`? (`IFC4`, `IFC2X3`, `IFC4X3`), `units`? (`m` default, `cm`, `mm`, `ft`, `in`), `project`?, `site`?, `building`?, `author`?, `organization`?, `application`?, `application_version`?, `timestamp`? (Unix s), `seed`? (reproducible GlobalIds), `project_key`? | `{"kind":"writer","path","schema","ops"}` |
| `storey` | call | `name`, `elevation`?, `long_name`?, `guid`?, `key`?, `psets`? | `{"id"}`; the same name returns the existing storey |
| `material` | call | `name`, `color`?, `category`? | `{"id"}`; the same name returns the existing material |
| `type` | call | `class` (`IfcWall` or `IfcWallType`), `name`?, `predefined_type`?, `element_type`?, `tag`?, `material`?, `attributes`?, `psets`?, `guid`?, `key`? | `{"id"}` |
| `mesh` | call | binary: `vertices`, `triangles`, `float`? (`f64` default, `f32`), `offset`?; or JSON `positions`, `indices`; `color`? | `{"item"}` |
| `extrusion` | call | `profile`, `depth`, `position`?, `direction`?, `color`? | `{"item"}` |
| `element` | call | `class`, `name`?, `description`?, `object_type`?, `tag`?, `predefined_type`?, `long_name`? (spaces), `guid`? / `key`?, `storey`?, `placement`?, `items`?, `mesh`?, `meshes`?, `extrusion`?, `extrusions`?, `type`?, `material`?, `color`?, `overall_height`?, `overall_width`?, `attributes`? (below), `psets`?, `quantities`? | `{"id","guid"}` |
| `opening` | call | `host` (element id), geometry as for `element` (world coordinates), `name`?, `guid`? / `key`?, `fill`? (an element id, or an element request that is created and placed in the opening) | `{"id","guid","fill"?}` |
| `wall` | call | `start` [x,y], `end` [x,y], `thickness`, `height`, `base`?, `external`?, `load_bearing`?, `extend_start`?, `extend_end`?, `openings`? (below), plus any `element` field | `{"id","guid","openings":[{"id","fill"?}]}` |
| `slab` | call | `rect` [x0,y0,x1,y1] or `outline` [[x,y],..], `thickness`, `elevation`? (top, default 0), `holes`?, `class`? (`IfcSlab`, `IfcRoof`, `IfcCovering`, ...; quantities the standard has no name for in the set of that class, such as the volume of a roof, are in `BaseQuantities`) | as `element` |
| `space` | call | `rect` or `outline`, `height`, `base`?, `name` (number), `long_name`? | as `element` |
| `column` | call | `at` [x,y], `height`, `width` + `depth`? or `diameter`, `rotation`? (degrees), `base`? | as `element` |
| `beam` | call | `start` [x,y,z], `end` [x,y,z], `width`, `height`, `justify`? (`center`, `top`, `bottom`) | as `element` |
| `box` | call | `class` (`IfcFurniture`, `IfcSanitaryTerminal`, ...), `min` [x,y,z], `max` [x,y,z] | as `element` |
| `pset` | call | `element` (id, storey name, `"project"`, `"site"`, `"building"`), `name`, and `properties` or `quantities` | `{"id"}` (`null` when empty) |
| `status` | call | | `{"finished","entities","failed"}` (`failed`: `null`, or why the output is incomplete) |
| `finish` | call | | `{"entities","elements","spaces","storeys","types","materials","items","triangles","psets","openings","warnings"}`; the file appears at `path` now; later operations fail; an error when the writer failed (see above) |
| `create` | static | `path`, `ops` (the operations above, in order), `overwrite`? (default `false`), and any `writer.new` option | `{"summary","results","path"}` |

Values and conventions:

- **Units.** Coordinates and lengths are in `units`; areas m², volumes m³, weights kg.
- **References.** `storey`, `material` and `type` take the returned id or the name.
  `items` are ids from `mesh` / `extrusion`; one item may be shared by several elements.
- **Binary meshes.** Little-endian; `vertices`×3 floats followed by `triangles`×3 `u32`
  (0-based) starting at byte `offset`. In `element`, `mesh` (one) or `meshes` (several)
  read the input buffer back to back unless each gives its own `offset`. Degenerate
  triangles are dropped; unused vertices are removed. IFC4 writes
  `IfcTriangulatedFaceSet` (`Closed` computed from the edges); IFC2X3 writes
  `IfcFacetedBrep` for closed meshes and `IfcShellBasedSurfaceModel` otherwise.
- **Placement.** `{"origin":[x,y,z],"x_axis":[..],"z_axis":[..]}` or a rigid 16-number
  column-major matrix (`{"matrix":[..]}` or the bare array). Geometry is in the
  placement's coordinates; the identity (default) means world coordinates. Scale and
  mirroring must be baked into meshes. Elements are placed relative to their storey.
- **Profiles.** `{"type":"rectangle","x","y"}` and `{"type":"circle","radius"}` are
  centred on the `position` origin; `{"type":"polygon","points":[[x,y],..],"holes"?:[..]}`.
  `direction` defaults to +Z of `position`.
- **Colours.** `[r,g,b]` / `[r,g,b,a]` in 0..1 or `"#RRGGBB"` / `"#RRGGBBAA"`. Item colour
  wins, then the element `color`, then the colour of its `material`.
- **GlobalIds.** `guid` (22-char IFC form or a UUID) is used as is; `key` (any stable host
  id, e.g. a Revit UniqueId) gives the same GlobalId on every export; otherwise random.
  GlobalIds are unique in a file: a `guid` or `key` that gives a GlobalId already used
  (by an earlier object, by another object of the same request such as two fills, or,
  when editing, by the file) is refused with `bad_request` ("duplicate GlobalId ...")
  before anything is written.
- **Classes.** Every element class of the chosen schema (`IfcWall`, `IfcDuctSegment`,
  `IfcReinforcingBar`, in IFC4X3 `IfcPavement`, `IfcRail`, ...) and `IfcSpace`, each with its
  type object. The attribute lists come from the EXPRESS files of buildingSMART. A class that
  only another schema has is written as its nearest supertype, typed where the schema can name
  it (in IFC2X3 `IfcDuctSegment` becomes an `IfcFlowSegment` typed by `IfcDuctSegmentType`,
  and door / window types become styles). Any other class is written as
  `IfcBuildingElementProxy`. When the file cannot keep the class, `ObjectType` holds its name
  and there is a warning. IFC2X3 `IfcReinforcingBar`, `IfcReinforcingMesh` and `IfcTendon` need
  their diameter and area (the mesh also its spacing) in `attributes`; without them they are
  proxies too, and the warning names what is missing.
- **Attributes.** `attributes` gives the attributes only one class has, by the name the schema
  uses (any case): `{"NominalDiameter":0.016,"CrossSectionArea":0.000201,"SteelGrade":"B500B"}` for
  a bar, `{"OperationType":"SINGLE_SWING_LEFT"}` for an IFC4 door. Values are strings, numbers,
  booleans and enumeration values, checked against the schema; references and lists are refused.
  An attribute only another class or schema has is left out with a warning, an unknown one is
  refused. Name, Tag, PredefinedType and the others with a field of their own are given there.
- **Predefined types** are checked against the schema. A value it does not have is written as
  `USERDEFINED` with the value in `ObjectType` (`ElementType` of a type), and a warning.
- **Properties.** `{"Pset_WallCommon":{"IsExternal":true,"FireRating":"REI60"}}`: strings →
  `IfcLabel` (`IfcText` over 255 chars), booleans → `IfcBoolean`, integers → `IfcInteger`,
  other numbers → `IfcReal`, `{"type":"IfcLengthMeasure","value":2.5}` for explicit types
  (a value that does not fit the type, such as a number for an `IfcLabel`, is an error);
  `null` is skipped. Quantities: `{"Qto_WallBaseQuantities":{"Length":4000,
  "NetVolume":{"type":"volume","value":2.4}}}` (type from the name when omitted:
  `*Area*`, `*Volume*`, `*Count*`, `*Weight*`, else length).

### Building operations

`wall`, `slab`, `space`, `column`, `beam` and `box` describe a building the way
an architect would and expand into ordinary `element` requests
(`crates/ifcnext-write/src/shapes.rs`): profile extrusions, `Qto_*BaseQuantities`
(lengths in `units`, areas m², volumes m³, net of openings) and the common
property set (`Pset_WallCommon.IsExternal`, `LoadBearing`). Every other
`element` field (`name`, `material`, `type`, `color`, `psets`, `quantities`,
`key`, ...) passes through; user values win over computed ones.

- **Storeys.** Heights (`base`, `elevation`, `sill`, the z of `beam` / `box`) are
  relative to the storey; the plan coordinates are world x/y. Without `storey`
  an operation goes to the last storey added.
- **Wall openings.** `openings: [{offset, width, height, sill?, kind?, name?, fill?}]`;
  `offset` runs along the wall from `start` to the near edge of the opening.
  Each one writes an `IfcOpeningElement` (`IfcRelVoidsElement`) through the wall
  and fills it (`IfcRelFillsElement`) with an `IfcDoor` when `sill` is 0 (the
  default) or an `IfcWindow` otherwise. `kind` (`door`, `window`, `opening`)
  overrides that; `fill: false` or `kind: "opening"` leaves a bare hole and
  `fill: {...}` adds element fields (name, type, psets) to the door or window.

### Writing a file in one call

The static `create` operation runs a whole list of operations and writes the
file atomically: it goes to a temporary file that is renamed into place only
when every operation succeeded, so a failed `create` never leaves a partial
file. An existing file is an error (code `exists`) unless `overwrite` is true;
the default is `false`. The check is atomic: the file is created without
replacing anything, so of two concurrent `create`s of one path only one
succeeds. Errors name the operation that failed, e.g.
`ops[2] (wall): wall needs "height"`.

```
ifcnext_call(NULL, {"op":"create","path":"flat.ifc","units":"mm","ops":[
  {"op":"storey","name":"Level 1"},
  {"op":"wall","start":[0,0],"end":[6000,0],"thickness":200,"height":3000,"external":true,
   "openings":[{"offset":1000,"width":900,"height":2100},
               {"offset":3500,"width":1200,"height":1200,"sill":900}]},
  {"op":"slab","rect":[0,0,6000,4000],"thickness":200}]})
→ {"path":"flat.ifc","summary":{"elements":4,"openings":2,...},"results":[{"id":28},...]}
```

The same list is the input of `ifcnext create spec.json -o out.ifc` (the spec
is `{"units":..,"ops":[..]}`), of the MCP tool `ifc_create` and of
`POST /api/v1/create` (`ifcnext serve --allow-write`).

## Editor

An editor object changes an existing IFC file (IFC2X3, IFC4, IFC4X3) without
loading it. The file stays memory-mapped. Edits live in an overlay of replaced,
added and deleted entities, and nothing else is decoded or held in memory, so
files larger than RAM can be edited. `save` streams the result: every untouched
statement is copied byte for byte from the original, edited statements are
written in their original place, and new entities (ids after the largest id of
the file) go before the end of the DATA section. The header is kept as it is.
Implementation: `crates/ifcnext-edit`; ops: `crates/ifcnext-ops/src/ops/edit.rs`.

```
h = ifcnext_new({"op":"editor.open","path":"model.ifc"})        → {"kind":"editor","schema","entities","ops","writer_ops"}
ifcnext_call(h, {"op":"set_attribute","id":294,"attribute":"Name","value":"Ground floor"})
ifcnext_call(h, {"op":"set_property","element":"2O2Fr$t4X7Zf8NOew3FLOH","pset":"Pset_WallCommon",
                 "properties":{"FireRating":"REI60","IsExternal":true}})  → {"element":51,"pset":402,"created":false}
ifcnext_call(h, {"op":"set_quantity","element":294,"qto":"Qto_SlabBaseQuantities","name":"Width","value":250})
ifcnext_call(h, {"op":"delete_element","ids":[245]})            → {"deleted":[245,263,274],"relationships":6,...}
ifcnext_call(h, {"op":"wall","storey":"Level 1","start":[0,4000],"end":[6000,4000],"thickness":200,"height":3000})
ifcnext_call(h, {"op":"save","path":"model-v2.ifc"})            → {"path","bytes","entities","changed","added","deleted"}
ifcnext_close(h)   // unsaved edits are dropped
```

| Operation | Kind | Request | Reply |
|---|---|---|---|
| `editor.open` | new | `path` | `{"kind":"editor","path","schema","entities","ops","writer_ops"}` |
| `set_attribute` | call | `id` (or `element`), `attribute` (name or 0-based index), `value`; or `attributes` `{name: value}` | `{"id","set":{name: index}}` |
| `set_property` | call | `element`, `pset`, `name` + `value`, or `properties` `{name: value}` | `{"element","pset","created"}` |
| `set_quantity` | call | `element`, `qto`, `name` + `value` + `kind`?, or `quantities` `{name: value or {"type","value"}}` | `{"element","qto","created"}` |
| `set_material` | call | `element` or `elements`, `material` (a name, added when the file has none of that name; the id of a material, layer set, ...; or null, or `remove`: true, to take it off), `category`? | `{"elements":[ids],"material","created"}` |
| `set_map_position` | call | `crs` (`"EPSG:25832"`), `east`, `north`, `height`?, `rotation`? | `{"ids":[..],"crs"}` |
| `remove_unused` | call | | `{"removed","types":{TYPE: n}}` |
| `delete_element` | call | `id` or `ids` | `{"deleted":[ids],"relationships","property_sets","updated"}`, and `"without_place":[ids]` when elements stay that are in no storey, building or site any more |
| `storey`, `material`, `type`, `mesh`, `extrusion`, `element`, `opening`, `pset`, `wall`, `slab`, `space`, `column`, `beam`, `box` | call | as for [writers](#writer) | as for writers |
| `get` | call | `ids` | entity records after the edits (`null` for deleted ids) |
| `status` | call | | `{"path","schema","entities","changed","added","deleted","next_id","warnings"}` |
| `save` | call | `path`? (default: the opened file, replaced atomically), `overwrite`? | `{"path","bytes","entities","changed","added","deleted"}` |
| `edit` | static | `path`, `ops`, `output`?, `overwrite`? | `{"path","saved","results"}` |
| `merge` | static | `models` (paths, the main one first), `output`, `join`? (true), `coordinates`? (`"map"` or `"model"`), `overwrite`? | `{"path","bytes","entities","models":[{"path","entities","joined":[{"type","name"}],"new_guids","converted","moved"}],"warnings"}` |

Values and conventions:

- **Objects** are named by id (`123`, or `"#123"`) or by GlobalId (`"2O2Fr$t4X7Zf8NOew3FLOH"`).
  The GlobalId index is built on first use.
- **Attributes by name** are resolved per entity type from the complete schema (IFC2X3,
  IFC4, IFC4X3): every attribute of every entity, with inherited ones (`Name`, `Tag`,
  `PredefinedType`, `NumberOfRisers`, `IsMilestone`, ...). A name the entity does not have is
  refused (`bad_request`, "has no attribute ..."; the message lists the names it has), and so
  is a value of the wrong kind: an enumeration takes only the values its schema has, a whole
  number no fraction, a reference or a list only raw STEP. `PredefinedType` also finds the
  IFC2X3 `ShapeType` of stairs, ramps and roofs. An attribute can also be set by its 0-based
  index. Values: string, number, boolean, `null` (`$`),
  `{"type":"IfcLabel","value":"x"}` for a typed value, or `{"step":"#12"}` for raw STEP
  (exactly one complete value). A GlobalId cannot be `null`.
  A number given for a text attribute is written as text (`2.5` → `'2.5'`); numbers
  and booleans are refused for enumerations and GlobalIds, booleans for text.
  Enumerations are upper-cased (`"floor"` → `.FLOOR.`); a GlobalId must be valid and
  must not be the GlobalId of another object of the file (`duplicate GlobalId`). New
  elements (writer operations) cannot repeat a GlobalId of the file either.
- **Which value changes.** The one that queries show: names are found in any case, `Mix: Depth` is `Depth` in the
  complex property `Mix`. A value that the element has from its type stays there for the other elements; this one
  gets a value of its own, of the same measure and in the same unit (`null` cannot take it away: a warning says so).
- **Values of `set_property`.** A list (`[1, 2, 3]`, or `{"type":"IfcLengthMeasure","value":[1,2]}`)
  is written as an `IfcPropertyListValue`; `{"lower":1,"upper":5,"set_point":3}`, with a `type` if
  need be, as an `IfcPropertyBoundedValue` (a part that is not given stays, `null` takes it away).
  A property keeps its kind: an enumerated one stays enumerated, a list stays a list. A value that
  does not fit the kind (one number for a bounded or table value) is refused.
- **Units of values.** Numbers are in the project's unit, as `elements` and `units` give them. A property or
  quantity that has a `Unit` of its own keeps it: the number is converted to it (3000 in a millimetre project
  is written as 3 where the unit is the metre), and `warnings` (of `status`, and `saved` of `edit`) says so.
  Without a known size of one of the two units the number is written as given.
- **The place on the map.** `set_map_position` takes metres, and the angle in degrees from east to the x axis of
  the model, counter-clockwise, as `info` gives them. It replaces the place that the file had, and writes an
  `IfcMapConversion` with an `IfcProjectedCRS` in metres; in IFC2X3 `ePSet_MapConversion` and `ePSet_ProjectedCRS`
  of the site. No coordinate of the model changes.
- **What nothing uses.** `remove_unused` takes out shapes, profiles, placements and styles that no object, type or
  material leads to, such as those of deleted elements, and the layers that are empty then. Objects, types,
  materials and properties stay, used or not.
- **Atomic operations.** An operation that fails changes nothing: `set_attribute`
  with several `attributes`, `set_property` with several `properties` (values are
  checked first, so a bad `{"type"}` creates no empty set), a `box` whose property
  set is refused, ... are all or nothing. The editor goes on after an error.
- **Ids of the file in writer operations** (`"type": 14`, `"material": 13`, a `pset`
  `element`) must exist and be of the right kind: a type object, a material
  (`IfcMaterial`, layer set, ...), an object (not a relationship, a property set or a type
  object: `set_property` and `set_quantity` change the sets of a type object).
- **Property sets in IFC4 lists.** `IfcRelDefinesByProperties` whose
  RelatingPropertyDefinition is a list (`(#1,#2)` or
  `IFCPROPERTYSETDEFINITIONSET((#1,#2))`) are read and edited like single sets.
- **Properties.** Values as for writers (strings → `IfcLabel`, booleans → `IfcBoolean`,
  integers → `IfcInteger`, numbers → `IfcReal`, `{"type","value"}` for measures). A new
  value keeps the measure type of the old one when it is of the same kind, so
  `IFCLENGTHMEASURE(200.)` becomes `IFCLENGTHMEASURE(250.)`; a fraction given for an
  integer is written as `IFCREAL`. The sets of a type object are in its `HasPropertySets`. `null` removes the
  property; a set left empty is removed with its relationship. A missing set is
  created (`IfcPropertySet` + `IfcRelDefinesByProperties`). Only occurrence sets are
  changed. A value that comes from the element's type is overridden by a new
  occurrence set with that name.
- **Shared sets.** When the set is also attached to other objects, it is copied first
  (same members, new GlobalId) and only the given object moves to the copy. A property
  listed by another set is replaced in this set rather than changed in place.
- **Quantities** (`IfcElementQuantity`): `kind` is `length`, `area`, `volume`, `count`,
  `weight` or `time`. It comes from the existing quantity, else it is guessed from the
  name (`*Area*`, `*Volume*`, ...). Lengths are in the file's unit.
- **Deleting** an element also deletes its openings (`IfcRelVoidsElement`), the doors and
  windows that fill them (`IfcRelFillsElement`), its aggregated or nested parts, the
  features added to it (`IfcRelProjectsElement`, `IfcRelAdheresToElement`) and its ports
  (`IfcRelConnectsPortToElement`). What a spatial element holds stays: the storeys, spaces
  and elements of a deleted building, storey, ... move up to its parent (elements only when
  that is not the project, which cannot contain any). Every `IfcRel*`
  that names a deleted element loses it. A relationship whose list becomes empty, or
  whose single reference was deleted, is deleted too, and so is a property set that
  nothing uses any more, with its properties, and a material layer or profile set usage
  (not the layers and materials). The element's `IfcProductDefinitionShape`,
  the `IfcShapeRepresentation`s in it and its `IfcLocalPlacement` go when nothing else uses
  them (a presentation layer loses the representations); the geometry items in them (solids,
  faces, points) stay, unreferenced. Only objects can be deleted: elements, spatial elements, types and
  other `IfcObject`s (grids, groups, ...). The project, relationships and other
  entities (owner histories, property sets, geometry, materials, ...) are refused
  (`bad_request`), and so is a delete that would leave a reference from an entity
  other than a relationship dangling.
- **New elements.** The writer operations run on the opened file. `storey`, `material`
  and `type` accept the names (or ids) of existing ones. Lengths are in the file's
  length unit (m, cm, mm, ft or in). Coordinates and heights are **local to the storey**
  (the building without a storey): the storey's own placement is not undone, so models
  placed at survey coordinates or rotated to true north are edited in their own frame.
  New elements join the storey's existing `IfcRelContainedInSpatialStructure`, types,
  materials and aggregates. New storeys are added to the building's relationship.
  `storey` with an existing name returns that storey.
- **Ids.** New entities get ids after the largest id of the file; `status` gives `next_id`.
- **Saving.** `save` without `path` replaces the opened file atomically: the result is
  written next to it (a temporary name unique per process, call and time), synced,
  then renamed over it while the target path is locked in the process, so concurrent
  saves to one path (e.g. through `ifcnext serve`) never mix: the file is the whole
  result of one of them. The editor then continues on the new file. If the file
  changed since the editor opened it (another editor saved it), the in-place save is
  refused with code `conflict` instead of silently discarding that change: open it
  again and redo the edits. With `path`, an existing file needs `overwrite` (the
  opened file itself excepted); the check is atomic (the file is created without
  replacing anything). A failed save leaves no file behind. If an in-place save
  wrote the file but it cannot be opened again, `save` still succeeds (the file is
  complete) and every later operation fails ("open the file again"). A symbolic link stays
  one: the file it names is replaced. The new file keeps the permissions of the old one; a
  read-only file is refused (`io`).
- **Concurrent edits.** The one-call `edit` locks the file (and `output`) in the
  process from opening to saving, so concurrent `edit`s of one file (e.g. through
  `ifcnext serve`) run one after the other and none is lost.
- **Unreadable entities.** `get` returns `{"id","type","args":null,"error":{"code":"ifc","message"}}`
  for an entity whose arguments do not parse (also the model `get` / `entities`).

### Editing in one call

The static `edit` operation opens `path`, runs `ops` in order and saves to `output` (in
place when absent). An error names the operation, e.g.
`ops[1] (delete_element): #999 does not exist`, and nothing is written. The same list is
the input of `ifcnext edit FILE SPEC [-o OUT]` (docs/CLI.md), of the MCP tool `ifc_edit`
and of `POST /api/v1/edit` (`ifcnext serve --allow-write`; there `model` and `output` are
paths in the served folder).

```
ifcnext_call(NULL, {"op":"edit","path":"flat.ifc","output":"flat-v2.ifc","ops":[
  {"op":"delete_element","id":245},
  {"op":"set_property","element":51,"pset":"Pset_WallCommon","name":"FireRating","value":"REI60"},
  {"op":"column","storey":"Level 1","at":[3000,2000],"width":300,"height":3000}]})
→ {"path":"flat-v2.ifc","saved":{"changed":5,"added":22,"deleted":26,...},"results":[...]}
```

### Merging files

The static `merge` operation writes the first of `models` with all objects of the others to `output`. All files
need the same schema. It works on paths of this computer only: `ifcnext serve` and MCP do not offer it.

- The first file is copied byte for byte, but for its project when that gets another context or unit. Entities of the others get new ids.
- There is one `IfcProject`, one context of each kind and one `IfcApplication` of each program. With `join`, a site,
  building, facility or storey that has the GlobalId of one in an earlier file, or its class, its name and its parent (and a
  storey its elevation, to 1 mm), is that one. Its elements go there. Its own attributes, properties and
  classifications are left out: those of the earlier file count. One with a shape of its own is not joined.
- Plain and typed measures (lengths, areas, volumes, angles, masses, ...) are converted to the units of the first
  file, but for values with a unit of their own. A unit the first file does not declare is added to its project.
- `"coordinates": "map"` moves the files to their places on the map as `clash` does: when all have one in
  the same coordinate reference system. Otherwise coordinates stay, and `warnings` says so when places differ.
- A GlobalId that an earlier file uses is replaced (`new_guids`), always by the same one for the same files.

