# ifcnext CLI — for people, scripts and AI agents

```
ifcnext [-j THREADS] [-f table|text|json|ndjson|csv] [--no-index] [-v...] [--log-level LEVEL] [--log-file PATH] <command> ...
```

Run `ifcnext describe` to get this whole interface as JSON: commands, arguments,
record fields, filter syntax, formats and exit codes. It is generated from the
argument parser, so it is always in sync with the binary.

## Install

One self-contained executable for Windows, Linux and macOS (x64 and ARM64). The script downloads
the latest release, checks it against `SHA256SUMS.txt` and puts it on your `PATH`:

```sh
curl -fsSL https://ifcnext.org/install.sh | sh  # Linux, macOS: ~/.local/bin
irm https://ifcnext.org/install.ps1 | iex       # Windows: %LOCALAPPDATA%\Programs\ifcnext
```

Run it again to update; `IFCNEXT_VERSION=X.Y.Z` picks a version, `IFCNEXT_INSTALL=<dir>` the folder.
Or download `ifcnext-cli-<version>-<platform>` from
[Releases](https://github.com/chuongmep/ifc-next/releases), `docker pull ghcr.io/chuongmep/ifc-next`,
or `cargo install ifcnext-cli`.

## Contract

| | |
|---|---|
| Output | `table` for people: what `elements` prints in a terminal (the first 20 rows, `-l` for more, and the total), also for `query` with `-f table`; `text`, the default of everything else and when another program reads the output: all rows, tabs between the fields; `json` (one document), `ndjson` (one record per line, streamed), `csv` (header + rows) |
| Errors | machine formats print `{"error":{"code":"...","message":"..."}}` on stderr; codes `bad_input`, `io`, `ifc`, `internal` |
| Exit codes | `0` success · `1` nothing found / validation problems · `2` bad input · `3` internal error |
| Streaming | `ndjson` / `csv` results are produced in bounded batches, so `| head` stops the work early |
| Big files | the file is memory-mapped; the first command that opens a file of 8 MB or more saves its index in the cache, and later commands open it instantly (see [The cache](#the-cache)) |
| Any source | `FILE` may be `-` (standard input), a gzip file (`.ifc.gz`), or a location: `https://...`, `s3://bucket/key`, `az://account/container/blob` (credentials from `AWS_*` / `AZURE_STORAGE_*` variables, see `ifcnext info --help`), for every reading command; these are read into memory |

S3 and Azure requests follow no redirect, so their signature headers never go to another
host: a redirect is an error (HTTP 3xx). For S3, set `AWS_REGION` to the bucket's region
(ifcnext also follows the region S3 names itself). `https://` locations do follow redirects.
Error messages and logs show URLs without their query string, and never include SAS tokens,
session tokens or presigned signatures.

## Commands

| Command | What it does |
|---|---|
| `info FILE` | header, schema, units, entity and type counts, index status; with `-f json` the `info` operation's record (`schema`, `entities`, `bytes`, `duplicates`, `type_count`, `types`) plus `file`, `schemas` (all names in the header), `header`, `units`, `index`, `open_seconds`; with `csv` the same as `key,value` rows (`units.length_m`) |
| `validate FILE` | syntax errors, duplicate ids, dangling references; with `--schema` the IFC schema; with `--quality` what is valid and may be wrong all the same; with `--rules` / `--rule` the data against rules, see [validate](#validate) |
| `index FILE [-o PATH]` | rarely needed (the first commands on a file do it by themselves; not in `--help`): build and save the index and the table for queries in the cache, or only the index at `PATH` (`FILE.ifcx` next to the file is used too) |
| `query FILE SEL...` | raw STEP entities by `#id`, type, or glob (`Ifc*Type`); in machine formats an entity whose arguments do not parse is an error (`ifc`, exit 2) |
| `elements FILE` (alias `select`) | objects as flat records with filters, projection, grouping |
| `fields FILE [-t TYPES] [-w FILTER]... [--search TEXT]` | the properties and quantities elements have, as `-s`, `-w` and `-g` name them, with counts |
| `tree FILE` | spatial decomposition; with `csv` one row per object: `id,parent_id,depth,type,name,guid` |
| `props FILE [--id N,...]` | property sets per object: a JSON array (`text`, `json`), one object per line (`ndjson`) or `id,type,guid,name,properties` rows (`csv`); values are as the file has them, and `own_units` (`{"Pset":{"Prop":"mm"}}`, not in csv) lists those whose own unit is not the one of the project; ids that do not exist are reported on stderr, and nothing found exits 1 |
| `convert IN OUT` | the model as tables (`.csv` `.tsv` `.json` `.ndjson` `.xlsx` `.sqlite` `.parquet` `.duckdb`), a Primavera P6 schedule (`.xer`) or 3D (`.obj` `.stl` `.glb` `.gltf` `.usda`), the format from the extension or `--to`; see [convert](#convert) |
| `create SPEC -o OUT.ifc [--overwrite]` | build an IFC file from JSON operations (walls with doors and windows, slabs, spaces, ...; see docs/ABI.md, Writer); an existing `OUT` is kept (exit 2) unless `--overwrite` (or `"overwrite": true` in the spec); the file appears only when every operation succeeded |
| `edit FILE SPEC [-o OUT.ifc]` | edit an existing file: attributes, properties, quantities, deletes, new elements in its storeys; in place (atomically) unless `-o`; see docs/ABI.md, Editor |
| `doctor [FILE] [--geometry] [--json]` | a report for bug reports: version, platform, threads, log settings, names of the `IFCNEXT_*` / `AWS_*` / `AZURE_*` variables that are set (never values), recent warnings and errors, last error; with `FILE` it opens the model and shows what was logged (`file`: `path`, `ok`, `schema`, `entities`, `bytes`, `duplicate_ids`, `seconds`, `records`); `--geometry` also meshes every product (products with and without geometry, failed, warnings, up to 20 failures); exit 1 if the file or a product fails |
| `doctor --cache`, `--clean`, `--clean-all` `[--dry-run] [--json]` | what the cache holds and may hold; clean it; empty it: see [The cache](#the-cache) |
| `upgrade [VERSION] [--check] [--force]` | replace this program with the latest release from GitHub (or `VERSION`, or the mirror `IFCNEXT_DOWNLOAD`), checked against its `SHA256SUMS.txt` and run once first; `--check` only looks; a program of Cargo, a package manager or a container is left alone (exit 2) unless `--force`. JSON: `current`, `version`, `update_available`, `installed`, `path`. Never looks for updates on its own |
| `keys create\|list\|revoke --root STORE` | API keys of a store, for `serve`: `create --name N [--permissions read,write,admin] [--scope full_access\|project:ID[/FOLDER]]... [--expires-in-days N] [--rate-limit N]` prints the key once; see [Projects and API keys](#projects-and-api-keys) |
| `projects create\|list\|delete --root STORE` | projects of a store: `create ID [--name] [--description]`; `delete` refuses a project with models |
| `describe` | machine-readable description of everything above |

## The cache

Saved indexes (`index/*.idx`), tables of the objects of a file and their properties, for `elements`,
`count` and `group` (`index/*.tab`), the objects of a file whose line cannot be read (`index/*.lines`), and the
models a server unpacked or fetched (`ID.ifc`) are kept in one folder: `%LOCALAPPDATA%\ifcnext\cache`, or
`$XDG_CACHE_HOME/ifcnext` / `~/.cache/ifcnext`. All of it can be made again. ifcnext cleans it when it adds something, and at most once an hour when it uses
something. The first query of a file of 8 MB to 2 GB gives its answer and then starts a process
(`make-table`, half of the cores, low priority) that makes the table for the next ones and ends; in `serve`,
`mcp` and the SDKs it is a thread. It reads the file into memory (about twice its size in all) and does
not keep it open, so the file can be replaced meanwhile. Nothing else runs in the background.
The first list or export of a file reads the line of every object to warn of those that cannot be read, and
keeps what it found (for files of 8 MB or more) until the file changes.

- **How much it may hold:** the least of 10 GB (or `IFCNEXT_CACHE_MAX_MB`; `0` = no limit of its own),
  a tenth of the free space (only without `IFCNEXT_CACHE_MAX_MB`), and what leaves 2 % of the disk
  (at most 5 GB) free. What the cache holds counts as free. On a nearly full disk that is nothing: the
  cache empties itself and nothing is saved.
- **What goes first:** indexes whose file is gone or changed, those of another version, files left behind
  by a program that was stopped, and what nobody used for 90 days; then the longest unused.
- **By hand:** `doctor --cache` lists it, `doctor --clean` does the above now and also finds damaged
  indexes, `doctor --clean-all` removes everything; `--dry-run` only says what would go. Only files
  with the cache's own names are ever removed.
- **A changed file is never answered from what was saved of the one before.** Besides size, modification time
  and samples of the contents, an entry holds when the file system last recorded a change of the file and which
  file it is (NTFS, ext4, APFS, ...): a file of the same name, size and date is told apart too. A file written
  within the last 20 ms (2 s where times are whole seconds), or changed while it is read, is not relied on. On
  file systems without such records (FAT, some network drives) size, time and samples are all there is.
- `IFCNEXT_CACHE_DIR` is another folder. Indexes there are trusted (their header is checked, not every
  slot), so only people you trust should be able to write to it. An index next to a model is checked
  in full each time. `IFCNEXT_INDEX=off` saves and reads no index in the cache.

## convert

```
ifcnext convert INPUT OUTPUT [--to FORMAT] [-n] [-t TYPES] [-w FILTER]
                [--tables T,..] [--wide | --narrow] [-s COLUMNS] [--no-properties]
                [--activities tasks|elements] [--duckdb PROGRAM]
                [--exclude T,..] [--no-openings] [--segments N] [--y-up | --z-up] [--center]
                [--glb-split-mb N] [--embed] [--instances N] [--for-excel]
ifcnext convert --formats
```

- The format comes from the output's extension, or `--to`. `--formats` lists them all (`-f json`: as JSON).
- An existing output is replaced. `-n` / `--no-clobber` keeps it and exits 2.
- The output appears only when it is complete: it is written next to its target and renamed.
- Data formats write the tables `elements`, `properties`, `tree` and `model`: `elements` alone for the
  one-table formats (CSV, TSV, JSON, NDJSON, Parquet), all four for Excel, SQLite and DuckDB.
  `--tables` picks them. `--wide` adds one column per property to `elements` (the default for CSV,
  TSV, Excel and Parquet), and `--narrow` keeps the built-in columns only (the default for SQLite and
  DuckDB). `-s` picks the columns and their order, and `--no-properties` leaves property values out.
- `OUT` may be `-` for standard output, with the format in `--to`: `ifcnext convert model.ifc - --to csv | head`.
  Not for formats of several files (obj) or made by another program (duckdb).
- A flag that changes nothing in the format written (`--center` for a table, `--for-excel` for xlsx) is named in a warning.
- `--for-excel` is for a `.csv` or `.tsv` that people open in Excel: the file starts with a byte order
  mark, so accented letters show right, and text that Excel would run as a formula (`=1+2`) gets a `'`
  in front. Leave it out for a file that another program reads.
- `.xer` writes the model's work schedule (`IfcTask`). A model without tasks exits 2, unless
  `--activities elements` asks for one activity per element.
- `.duckdb` needs the `duckdb` program (`--duckdb`, else `IFCNEXT_DUCKDB`, else the `PATH`). If it is
  missing, the exit code is 3.
- 3D formats: `IfcOpeningElement`, `IfcSpace` and `IfcSpatialZone` are left out (`--exclude` replaces that list),
  openings are cut (`--no-openings`), GLB and glTF are Y-up, OBJ, STL and USD Z-up, and coordinates
  are in metres. A GLB is split into `.partN.glb` files past `--glb-split-mb` (1536).
- GLB and glTF: `--instances N` writes the geometry that at least N products share
  (`IfcRepresentationMap`) once and places it with node transforms, instead of a copy per product.
  The file is smaller (often half) and draws the same geometry. 0 (the default) writes a copy per product.

Text output (stderr) is one line per table (`elements: 7 rows, 12 columns`), or the geometry counts,
then `BYTES bytes in FILES | parse S, convert S`. With `-f json` the report goes to stdout:
`{"format","files","bytes","tables","geometry"?,"warnings","seconds","parse_seconds"}`.
`-vv` also logs the per-product geometry warnings.

## validate

```
ifcnext validate FILE                                  # syntax, duplicate ids, dangling references
ifcnext validate FILE --rules RULES.json [--rules ..]  # rule sets (JSON, an IDS file, a check table in CSV or .xlsx, or one formula per line; - is stdin)
ifcnext validate --rules RULES [--rules ..]            # no model: check rule files, list their rules (exit 2 on a mistake, with its row and column)
ifcnext validate FILE --rule "IfcDoor: exists([Identity Data].[Mark])" [--rule ..]
                 [--only ID,..] [--severity error|warning|info] [--no-values] [--max N]
ifcnext validate FILE --schema                         # the IFC schema: attributes, types, WHERE rules (also with --rules)
ifcnext validate FILE --quality                        # stated volumes against shapes, elements far away, units, types, unused and heavy geometry
ifcnext validate FILE --eval FORMULA [-t TYPES] [-w FILTER] [--max N]
ifcnext validate --check FORMULA
```

- Each rule runs on the elements it names; the text output shows one line per rule (`PASS`, `FAIL`,
  `ERR`, `NONE` for no element in scope, `N/A` when its `if` never holds) and its first failures
  with the values the check read. `-f json` is the report of the `validate` operation (several
  rule sets: `{"ok","reports":[..]}`), `-f csv` one row per failure
  (`rule,severity,id,guid,type,name,result,message`), `-f ndjson` one failure per line.
- Exit code 1 when a rule of severity `error` did not pass (warnings and info do not count), 2 for
  a rule that does not compile: the message shows the line and column with a caret, before the
  model is read. Also 2 when no rule has any of the ids in `--only`; one unknown id among others is a warning.
- `--schema` checks the file against IFC2X3 TC1, IFC4 ADD2 TC1 or IFC4X3 ADD2, whichever its header
  names. For IFC2X3 the WHERE rules, inverse attributes and list sizes are not checked; the report
  lists the first two as `N/A`. The report has one line for each group that holds (`schema.entities`, `schema.attributes`,
  `schema.inverses`, `schema.unique`, `schema.where`, `schema.psets`) and one for each rule that does not, by its name
  in the standard (`IFCWALL.CorrectPredefinedType`). Exit code 2 for a file of another schema.
  `schema.psets` holds the `Pset_` and `Qto_` names against the sets buildingSMART defines; its rules
  (`Pset_WallCommon.FireRating`) are warnings, left out with `--severity error`.
- `--quality` runs `quality.volume`, `quality.shape`, `quality.far`, `quality.units`, `quality.type`, `quality.unused` (warnings) and
  `quality.heavy` (info): the exit code stays 0. It meshes the model for the shapes; `--only quality.units,quality.type,quality.unused` does not.
- `--eval` prints a formula's value on each element, to try a formula before writing a rule;
  `--check` compiles a formula without a model and lists the fields it reads.
- Sample rule sets: `crates/ifcnext-validate/rules/`.

## Logging

Nothing is logged by default, and standard output never changes. `-v`, `-vv`,
`-vvv` print log records at info, debug or trace to stderr; `--log-level LEVEL`
(`IFCNEXT_LOG`: `off`, `error`, `warn`, `info`, `debug`, `trace`) sets the level;
`--log-file PATH` (`IFCNEXT_LOG_FILE`) appends the records to a file instead, at
`info` unless a level is given (a file that cannot be opened: exit 2). These are
global options, so `convert -v` is the same `-v`. `serve -v` logs one line per
request (`GET /api/v1/count 200 1.2 ms 345 bytes`: no query, no headers, no token).
The log never contains model contents, environment values, tokens or URL queries;
see `ifcnext.org/docs/logging.html`.

## Element records

Every object (IfcRoot with a GlobalId, not a relationship or property definition)
is a record with these fields:

`id`, `type`, `guid`, `name`, `description`, `object_type`, `tag`, `storey`,
`container`, `type_name`, `material`, `classification`, `props`, and any property or quantity as
`PsetName.PropName` (case-insensitive fallback).

Only what a query touches is computed: `--count` and `-g type` without filters are
answered from the index alone; property sets, spatial structure, types and
materials are indexed only when a field or filter needs them.

### Filters (`-w`, repeatable, all must match)

| Syntax | Meaning |
|---|---|
| `FIELD=VALUE` | equal: numbers numerically, text case-insensitively, `*` / `?` wildcards |
| `FIELD!=VALUE` | not equal |
| `classification=CODE` | equal to one of the codes of an element with several |
| `FIELD~TEXT` | contains (case-insensitive) |
| `FIELD>N`, `>=`, `<`, `<=` | ordered comparison; with a number only values that are numbers match, otherwise in text order |
| `FIELD?` / `!FIELD?` | present / absent |

### Examples

```sh
# how many doors per storey?
ifcnext -f json elements model.ifc -t IfcDoor -g storey

# external walls with their fire rating, as CSV
ifcnext -f csv elements model.ifc -t "IfcWall*" -w Pset_WallCommon.IsExternal=true -s id,guid,name,storey,Pset_WallCommon.FireRating

# total net volume of concrete elements by type
ifcnext -f json elements model.ifc -w material~concrete -g type --sum Qto_WallBaseQuantities.NetVolume

# doors that lack a fire rating
ifcnext -f ndjson elements model.ifc -t IfcDoor -w "!Pset_DoorCommon.FireRating?" -s id,name,storey

# the first command on a huge file saves its index, the next ones are instant
ifcnext -f json elements huge.ifc -t IfcWall --count
```

The read commands run the same operations as every language binding, the HTTP
API and MCP (`info`, `count`, `group`, `get`, `elements` stream; see `docs/ABI.md`),
so the machine formats have the same shapes:

- `--count` with `-f json`: `{"count": n}`, always of all elements that match (`-l` does not change it).
- `-g KEYS [--sum FIELDS]`: the rows of the `group` operation, each printed as a
  flat record `{"<key>": ..., "count": n, "sum(<field>)": ...}` (a JSON array with
  `-f json`, one record per line with `ndjson`, columns with `csv`/`text`). `--sum` without
  `-g` is one row, of all elements.
- `query FILE SEL... -f json|ndjson`: the entity records of the `get` operation.

## Editing

`ifcnext edit FILE SPEC` runs a JSON list of operations (or `{"ops": [...]}`; `-`
reads stdin) on an existing file and saves it in place, atomically, or to `-o OUT`
(an existing `OUT` needs `--overwrite`). Untouched entities are copied byte for
byte and the file is never loaded into memory. Nothing is written when an
operation fails; the error names it (`ops[2] (delete_element): ...`).

```sh
# ids and GlobalIds from `elements`
ifcnext elements flat.ifc -t IfcWall -s id,guid,name
ifcnext edit flat.ifc crates/ifcnext-edit/examples/renovate.json -o flat-v2.ifc
ifcnext validate flat-v2.ifc
echo '[{"op":"set_property","element":51,"pset":"Pset_WallCommon","name":"FireRating","value":"REI90"}]' | ifcnext edit flat-v2.ifc -
```

Operations: `set_attribute`, `set_property`, `set_quantity`, `set_material`, `set_map_position`,
`remove_unused`, `delete_element`, and the
`create` operations (`wall`, `slab`, `column`, ...) with `storey` naming an existing
storey; see docs/ABI.md, Editor. A GlobalId that another object of the file already
has is refused (`duplicate GlobalId`).

## Merging

`ifcnext merge FILE FILE ... -o OUT` puts files into one: the first with all objects of the others, in its units. Sites,
buildings and storeys of the same name become one (`--separate`: not), models that say where they are on the map are
moved to their places (`--coordinates model`: not). See docs/ABI.md, Merging files.

```sh
ifcnext merge architecture.ifc structure.ifc mep.ifc -o building.ifc
```

## HTTP API (`ifcnext serve`)

`ifcnext serve --root DIR [--bind 127.0.0.1:8080]` answers the operations at
`/api/v1/<op>` (GET with query parameters, or POST with a JSON body) and MCP at
`POST /mcp`. `DIR` may also be `s3://bucket/prefix`, `gs://bucket/prefix`, `az://account/container/prefix`
(read and written) or `https://host/folder` (read-only): files the server stored in a bucket are fetched once into a disk
cache (`--cache-dir`, trimmed past `--cache-max-mb`, 10240), other models are read into memory, and the listing is read again at most every 30 s; paths under a remote root cannot reach other paths on
the host, other buckets or other containers (see below). Off the loopback a token is required (`--token` / `IFCNEXT_TOKEN`,
sent as `Authorization: Bearer ...`, scheme in any case), or an admin login (`--admin-user` / `IFCNEXT_ADMIN_USER` and
`IFCNEXT_ADMIN_PASSWORD`, at least 12 characters: `POST /api/v1/auth/login` gives an access token for 12 hours), unless `--no-auth`. Writes need
`--allow-write` (`create`, `edit`) and `--allow-upload` (`PUT /api/v1/files/PATH`).
`--no-index` (before `serve` or `mcp`) makes the server ignore saved indexes and save none.
The options also read environment variables (for Docker): `IFCNEXT_ALLOW_UPLOAD`,
`IFCNEXT_ALLOW_WRITE` (`true` / `false`), `IFCNEXT_MAX_UPLOAD_MB`, `IFCNEXT_MAX_MODEL_MB`,
`IFCNEXT_MAX_MODELS`, `IFCNEXT_CORS`, `IFCNEXT_ROOT`, `IFCNEXT_BIND`, `IFCNEXT_CACHE_DIR`,
`IFCNEXT_CACHE_MAX_MB` and `IFCNEXT_RATE_LIMIT`; without `--bind`, `PORT` (set by PaaS hosts) means `0.0.0.0:$PORT`. `create` answers 201.

`--config ifcnext.toml` (`IFCNEXT_CONFIG`) serves the environments of a file instead, each with its
own bind, store, token and storage credentials (see `ifcnext.example.toml`); `--env a,b`
(`IFCNEXT_ENV`) serves some of them. In a file every environment needs a token or
`no_auth = true`. `--check` opens every store, checks the settings, prints them and exits.

### Projects and API keys

A project (`POST /api/v1/projects` `{"project_id","project_name"?,"description"?}`, or
`ifcnext projects create`) groups the models whose path starts with its id: `hospital/Block A/ARC.ifc`
is in `hospital`. Its routes are `GET|PATCH|DELETE /api/v1/projects/P` (delete: only without models,
else `409`; `?cascade=true` deletes its models first),
`GET /api/v1/projects/P/models[/FOLDER]`, `PUT|GET|DELETE /api/v1/projects/P/models/PATH` (`?version=N`),
`GET .../PATH/versions`, `GET .../PATH/content` and `GET|POST .../PATH/OP` (any operation on the
model). Every list (projects, models, versions, keys) takes `limit` (100, at most 1000),
`offset`, `search`, `sort_by`, `order` (`asc`, `desc`) and `fields`, and answers
`{"data","pagination":{"total","limit","offset","returned","has_more","next_offset"},"filters_applied"}`.
Models also take `under`, `created_after` and `created_before`; `GET /api/v1/models` keeps `models`
for the items (up to 1000 by default).

An API key (`POST /api/v1/auth/api-keys`
`{"name","permissions"?:["read"],"scopes"?:["full_access"],"expires_in_days"?,"rate_limit"?}`, or
`ifcnext keys create`) is `ifk_ID_SECRET`, sent as `X-API-Key: ...` or `Authorization: Bearer ...`;
the store keeps its SHA-256 in `.ifcnext/keys/ID.json`, so it is shown once. Permissions are `read`
(list, download, query, convert to a download, clash), `write` (and upload, create, edit, delete)
and `admin` (everything, projects and keys too); scopes are `full_access`, `project:ID` or
`project:ID/FOLDER`, checked on every model a request names, by path or id, over REST and MCP:
`403` outside them, `404` for a project the key has none on. `GET /api/v1/auth/status` shows the
caller. `DELETE /api/v1/auth/api-keys/ID` revokes a key (other servers on the store see it within 2 s,
or 30 s for a bucket).

`--rate-limit N` (1000; `IFCNEXT_RATE_LIMIT`, `rate_limit` in `ifcnext.toml`; `0` = off): requests
a minute per key (or its own `rate_limit`). `--rate-limit-anonymous N` (100;
`IFCNEXT_RATE_LIMIT_ANONYMOUS`, `rate_limit_anonymous`): per client address without a key, and for
wrong credentials (not for clients on the machine itself of a server without a token). The
server's token is not counted. Replies carry `RateLimit-Limit`,
`RateLimit-Remaining` and `RateLimit-Reset`; over it, `429 rate_limited` with `Retry-After`.
Behind a proxy on the same machine the address is the last one in `X-Forwarded-For`. A proxy on another
machine or in another container is believed when `--trusted-proxies` (`IFCNEXT_TRUSTED_PROXIES`,
`trusted_proxies`) names its address or network, e.g. `10.0.0.5,172.30.80.0/24`; otherwise all its
clients share one limit, login attempts included.

### Files

Uploads (`PUT /api/v1/files/PATH`), `create` and `edit` store each file under a UUIDv7 id in
`.ifcnext/files` of the store (`ID.ifc` and its record `ID.json`, written last):
`{"id","path","version","bytes","sha256","created"}`. `PATH` is a name, compared without case;
writing it again adds a version. `model=` takes a path (latest version) or an id (that version);
plain files in a local folder are still found by path. `GET /api/v1/files/X` is the record of an id,
or every version of a path; `GET /api/v1/files/X/content` downloads; `DELETE /api/v1/files/X` (needs
`--allow-upload`) deletes a version or every version of a path. `If-None-Match: *` on a `PUT`
refuses a path that is taken (`412 precondition_failed`). An upload must be an IFC file, plain or gzip
(`400` otherwise); its `Content-Type` is not checked. Files are stored compressed
(`<id>.ifc.gz`, `"encoding": "gzip"` and `stored_bytes` in the record), unpacked to the cache
folder to be opened, and downloaded compressed (`Content-Encoding: gzip`) by clients that accept it.

| Limit | Default | |
|---|---|---|
| `--max-upload-mb N` (`serve`) | 1024 | Largest upload in MB; `0` = no limit |
| `--memory-mb N` (`serve`, `mcp`) | 40% of the machine's or container's memory | Memory the open models may take in MB, shared by the environments (an environment's own `memory_mb` is its own); the least recently used close to make room; `0` = no limit. `GET /health` shows what they take |
| `--max-model-mb N` (`serve`, `mcp`) | 4096 | Largest model unpacked in MB: a `.ifc.gz`, a stored file, or a model from `s3://`, `az://`, `https://` (written to the cache folder and memory-mapped); `0` = no limit. Plain local files are mapped as they are and not limited. Over it: `too_large` |
| `--max-models N` (`serve`, `mcp`) | 16 | Models kept open; the least recently used closes first |

Model paths are relative to `--root` and `/`-separated (`\` is accepted and read as `/`).
Empty, `.` and `..` parts are refused with `forbidden`, so `./x.ifc` is refused: write `x.ifc`.

`-j N` limits how many requests work on models at once; the others wait their
turn. A client that stalls while sending a body or reading a reply takes none
of these turns, so it never blocks `/health` or other requests (past
`--max-connections`, 512 by default, a new connection gets `503 busy`).

`GET /api/v1/openapi.json` describes the API as OpenAPI 3.1, and
`GET /api/v1/docs` is a page to try it on (it loads Swagger UI from a CDN).

To expose the server beyond localhost, put it behind a reverse proxy (nginx,
Caddy) that terminates TLS and limits header size, body size and timeouts,
let only the proxy reach ifcnext's port, and always set a token. `serve` prints
a warning when `--bind` is not a loopback address. The server has bounds of its
own (request and header lines of 8 KiB, 100 headers, 30 seconds to send them),
but no TLS.
See `ifcnext.org/docs/self-hosting.html`.

Uploads are atomic: a version is recorded only for a complete body. A body
shorter than its `Content-Length` (or a broken chunked body; without a length
the body must end with `END-ISO-10303-21;`) gets `400 bad_request` and stores
nothing; a `Content-Length` over `--max-upload-mb` gets `413` before any
byte is read. Paths are percent-decoded (`+` stays a plus) and must not
contain `:` `<` `>` `"` `|` `?` `*`, Windows device names (`CON`, `PRN`, `AUX`,
`NUL`, `COM1`-`COM9`, `LPT1`-`LPT9`, with any extension, in any folder) or names
ending in `.` or a space (`400`), so the same names work in every store.

A local server needs no token, so it refuses what a web page could send it:

| Check | Refused with |
|---|---|
| on a loopback bind without a token (not an environment of `--config`), the `Host` header must be `localhost`, `127.0.0.1` or `[::1]` with the server's port (defeats DNS rebinding) | `403 forbidden` |
| an `Origin` header must be the server's own origin (`http://localhost:PORT`, ...) or one given with `--cors` | `403 forbidden` |
| POST bodies (`/api/v1/*`, `/mcp`) must be `Content-Type: application/json` (`; charset=...` allowed); uploads `application/octet-stream` or `application/json` — types no HTML form can send | `415 unsupported_media_type` |
| `create` and `edit` only by POST | `405 method_not_allowed` |

`--cors ORIGINS` (comma separated, e.g. `--cors https://app.example.com`) lets those
browser apps call the server: their `Origin` is echoed in
`Access-Control-Allow-Origin` (with `Vary: Origin`), and preflights from other
origins get no CORS headers. `--cors '*'` is refused unless a token is set.
Requests without `Origin` (scripts, `curl`, SDKs) are not affected beyond the
`Content-Type` rule.
