//! Model Context Protocol server: `ifcnext mcp` (stdio) and POST /mcp on `ifcnext serve`.
//!
//! JSON-RPC 2.0 with the methods an MCP client needs: initialize, ping,
//! tools/list and tools/call. Each tool is one of the shared operations, run on
//! a model in the served folder, so agents get the same answers as the CLI,
//! the HTTP API and the language SDKs.

use crate::workspace::{explain_write_error, Session};
use ifcnext_ops::{ErrorCode, OpError};
use serde_json::{json, Map, Value as Json};
use std::io::{self, BufRead, Write};

/// Protocol revisions this server speaks (newest first).
const PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// About how many characters the records or groups of one reply may have: more
/// would fill the context of an agent, or be cut off by its host.
const REPLY_CHARS: usize = 60_000;
/// Default and maximum number of records `ifc_elements` returns, and of groups `ifc_group` does.
const DEFAULT_LIMIT: u64 = 100;
const MAX_LIMIT: u64 = 5000;
/// Default number of clashes `ifc_clash` lists per test (all are counted).
const CLASH_LIMIT: u64 = 50;
/// Default number of failures `ifc_validate` lists per rule (all are counted).
const VALIDATE_LIMIT: u64 = 20;

const INSTRUCTIONS: &str = "ifcnext answers questions about IFC (BIM) models in a served folder. \
Start with ifc_list_models, then ifc_info for the schema and the entity types. \
Use ifc_count and ifc_group for totals (they are fast, even on huge models), \
and ifc_elements for records (a page at a time, with the total). \
Filters (`where`) are FIELD OP VALUE, e.g. `storey=Level 1`, `name~door`, \
`Pset_WallCommon.IsExternal=true`, `Qto_WallBaseQuantities.NetVolume>2.5`; all must match. \
Storey and container come from the model's containment relationships, not from geometry: an element the model does not place on a storey has none and matches no storey filter. \
So when a count or group filters or groups by storey / container, its reply carries `spatial` (candidates, unassigned) and `warnings`: \
report a count together with its unassigned remainder and the warnings, and do not present it as complete while `unassigned` or `host_mismatch` (doors, windows, ... on another storey than the wall whose opening they fill) is above 0. \
Any ifc_info, ifc_count or ifc_group reply can carry `warnings`, for example when the file is cut off (no END-ISO-10303-21; trailer): pass them on with the answer. When ifc_create is listed, it builds new IFC files (walls with doors and windows, slabs, spaces, columns, beams, furniture) from a list of operations; query the result with the other tools. When ifc_convert is listed, it writes a model as CSV, Excel, SQLite, Parquet, DuckDB, Primavera P6 XER, OBJ, STL, glTF/GLB or USD into the served folder. When ifc_edit is listed, it changes an existing model (attributes, properties, quantities, deleting elements, adding elements to its storeys) and saves the result as a new version of the model (or of `output`); every model has an id (in ifc_list_models), and a model can be named by its path (its latest version) or its id (one version); find ids and GlobalIds with ifc_elements first. The tools that write take dry_run=true: use it first, show the user what would change, and write only when they agree; a server without --allow-write only does dry runs. ifc_clash finds clashes in one model or between several (hard overlaps, clearance, duplicates); narrow each test with `a` / `b` selections (types, where, models) and read `count` for the totals. ifc_validate checks data against rules (formulas over attributes, properties and relations, with regex): try a formula on a few elements with ifc_evaluate first, and read each rule's counts and failures.";

/// What ifc_convert does (the tool description).
const CONVERT_HELP: &str = "Convert a model in the served folder to another format, written to `output` (relative to the served folder; the extension gives the format). Tables: .csv .tsv .json .ndjson .xlsx (Excel) .sqlite .parquet .duckdb hold the tables `elements` (one row per object: id, type, guid, name, storey, type_name, material, ...; with `wide` also one column per Pset.Property), `properties` (one row per property value: element_id, pset, name, value, number, unit), `tree` (spatial structure) and `model` (schema, units, project). Schedule: .xer (Primavera P6) from the model's IfcTasks, or with activities=\"elements\" one activity per element. 3D: .obj .stl .glb .gltf .usda. `types` and `where` choose the objects, as in ifc_elements. The reply lists the files, the rows of each table (or products and triangles) and any warnings. Existing files are kept unless overwrite=true.";

/// How to write `ops` for ifc_edit (the tool description).
const EDIT_HELP: &str = "Edit an existing IFC model in the served folder with a list of operations, run in order, then save the result as a new version of the model, or of `output` (the model edited stays as it was). Nothing is written if an operation fails. Objects are named by `id` (the #number from ifc_elements) or GlobalId. Ops: {op:\"set_attribute\",id,attribute:\"Name\"|\"Description\"|\"ObjectType\"|\"Tag\"|\"LongName\"|\"PredefinedType\"|\"Elevation\"|index,value} or {op:\"set_attribute\",id,attributes:{Name:..,Tag:..}} | {op:\"set_property\",element,pset,name,value} or {..,pset,properties:{Prop:value}} (updates the value, adds it to the set, or creates the set; null removes it; a set shared with other objects is copied so only this one changes) | {op:\"set_quantity\",element,qto,name,value,kind? length|area|volume|count|weight|time} or {..,qto,quantities:{Name:value}} | {op:\"delete_element\",ids:[..]} (also deletes its openings, the doors/windows in them, its parts and ports; relationships are cleaned; what a deleted storey or building holds moves up to its parent) | the ifc_create element ops (wall, slab, space, column, beam, box, element, storey, material, type, opening, pset) to add elements: `storey` names an existing storey, coordinates and heights are in the model's length unit and local to that storey; existing materials and types can be used by name. Example: [{op:\"set_property\",element:123,pset:\"Pset_WallCommon\",name:\"FireRating\",value:\"REI60\"},{op:\"delete_element\",ids:[456]},{op:\"wall\",storey:\"Level 1\",start:[0,0],end:[5,0],thickness:0.2,height:3}]";

/// How to write `tests` for ifc_clash (the tool description).
const CLASH_HELP: &str = "Clash detection in one model (`model`) or between several checked together (`models`: paths, or {path, name} to name them; a model's name is its file name without .ifc). Each test: {name?, kind: \"hard\" (solids overlap; tolerance = the overlap ignored, default 0.001 m) | \"clearance\" (closer than tolerance metres, overlaps included; default 0.05) | \"duplicate\" (same box and volume), a?: {models?, types?, where?} (default: every element), b?: {..} (default: same as a), ignore?: {same?: [fields, e.g. \"storey\", \"type\"], related?: bool (default true: a door and its wall...), same_model?: bool}, limit?}. Distances are metres: negative = overlap depth, positive = gap. Each clash has both elements (model, id, guid, type, name, storey), distance, point, box and a stable key. Every clash is counted (`count`), only the first `limit` per test are listed (`listed`). Example: tests=[{name:\"walls x beams\",kind:\"hard\",a:{types:[\"IfcWall*\"]},b:{types:[\"IfcBeam\"]}},{kind:\"clearance\",tolerance:0.05,a:{types:[\"IfcPipe*\",\"IfcDuct*\"]},b:{types:[\"IfcBeam\",\"IfcColumn\"]}}]";

/// How to write rules for ifc_validate (the tool description).
const VALIDATE_HELP: &str = "Check a model's data against rules. `rules` is a list (or {name, rules}); a rule is a string \"IfcDoor, IfcWindow: FORMULA\" or {id?, name?, types?: [globs], where?: [filters], if?: FORMULA (rule applies only where true), check: FORMULA, severity?: error|warning|info, message?: \"text with {FORMULA} parts\"}; {scope: \"model\", check} runs once. Without a formula, check and if also take conditions, one object or a list that must all hold: {property: \"OverallWidth\" | \"Pset_DoorCommon.FireRating\" | \"@host.Name\" | \"@materials.Name\", op: exists|not exists|equals|not equals|greater than|at least|less than|at most|between|in list|not in list|contains|starts with|ends with|matches|like|equals property|unique|formula, value?, unit?: \"mm\", tolerance?}; the failure message then says what was asked and what the element has. Formula: fields [Name] [Tag] [GlobalId] [Class] [OverallWidth]; properties [Pset_WallCommon.FireRating], [Identity Data].[Mark], or just [Mark]; relations [Type] [Host] [Openings] [Fillings] [Storey] [Space] [System] [Ports] [ConnectedTo] [Materials] [Classification] [Parent] [Parts] and their fields ([Host].[Name], [Type].[Type Mark]); operators + - * / % ^ & (join text) == != < <= > >= =~ !~ (regex, case-sensitive; use (?i)) and or not xor implies, x in (a, b), x between a and b, x is null / is empty; functions exists(x), len, upper, lower, trim, contains, startswith, replace, split, join, num, round, abs, min, max, if(c, a, b), ifs, switch, coalesce, matches(x, pattern, 'i'), capture(x, pattern, group), regex_replace, count(list, test), any, all, none, first, filter, map, sum, avg (test on `it` or the fields of each element; `outer` is the element checked), rank(x, 'EI30,EI60,EI90'), convert(x, 'm'), is_a('IfcWall'), has_pset('Pset_*'), elements('IfcSpace', test) in model rules; over the rule's elements count_of(x), is_unique(x), distinct_of, sum_of, min_of, max_of, avg_of. A missing value is null: a check that is null counts as `missing`, not passed. Each rule reports scope, applicable, passed, failed, missing, errors, the first failures (id, guid, name, message, the values read) and fields_without_value (often a misspelt property). Example: rules=[\"IfcDoor: exists([Identity Data].[Mark]) and is_unique([Identity Data].[Mark])\", {types:[\"IfcDoor\"], if:\"exists([Host])\", check:\"[Host].[Pset_WallCommon.FireRating] is null or exists([Pset_DoorCommon.FireRating])\", message:\"{[Name]} in {[Host].[Name]}\"}]";

/// How to write `ops` for ifc_create (the tool description).
const CREATE_HELP: &str = "Create a new IFC file in the served folder from a list of operations, run in order. Lengths are in `units` (default m); heights (base, elevation, sill, z of beam/box) are relative to the storey; operations go to the last storey unless `storey` names another. Every element op also accepts name, description, tag, material (name), type (name), color (\"#RRGGBB[AA]\"), psets {Pset:{Prop:value}}, quantities, attributes {Name:value} (of that class only, e.g. NominalDiameter of IfcReinforcingBar), key (stable GlobalId). Base quantities (Qto_*) and Pset_WallCommon are filled in automatically. Ops: {op:\"storey\",name,elevation} | {op:\"material\",name,color} | {op:\"type\",class:\"IfcWallType\",name,material,psets} | {op:\"wall\",start:[x,y],end:[x,y],thickness,height,base?,external?,load_bearing?,extend_start?,extend_end?,openings:[{offset (from start to the near edge),width,height,sill? (0 = door, else window),kind? door|window|opening,name?,fill? false|{element fields}}]} | {op:\"slab\",rect:[x0,y0,x1,y1] or outline:[[x,y],...],thickness,elevation? (top),holes?,class? (IfcSlab, IfcRoof, IfcCovering)} | {op:\"space\",rect or outline,height,name (number),long_name} | {op:\"column\",at:[x,y],width,depth? or diameter,height,rotation? (deg)} | {op:\"beam\",start:[x,y,z],end:[x,y,z],width,height,justify? center|top|bottom} | {op:\"box\",class (IfcFurniture, IfcSanitaryTerminal, ...),min:[x,y,z],max:[x,y,z]} | {op:\"element\",class,extrusions:[{profile:{type:rectangle,x,y}|{type:circle,radius}|{type:polygon,points,holes?},depth,position?:{origin,x_axis,z_axis}}],...} (world coordinates). Example: [{op:storey,name:\"Level 1\",elevation:0},{op:wall,start:[0,0],end:[6,0],thickness:0.2,height:3,external:true,openings:[{offset:1,width:0.9,height:2.1},{offset:3,width:1.5,height:1.2,sill:0.9}]},{op:slab,rect:[0,0,6,4],thickness:0.2}]";

/// Before the description of a tool that writes, on a server that does not.
const DRY_ONLY: &str = "DRY RUN ONLY: this server writes nothing. The call is checked and carried out in memory, and the reply says what would change; show that to the user. To save it, the user has to start the server with --allow-write (`ifcnext mcp --allow-write`). ";
/// …and on one that does.
const DRY_FIRST: &str = "Call it with dry_run=true first: the reply says what would change and nothing is written. Show that to the user, then call it again without dry_run. ";
/// In the reply of a dry run.
const NOT_WRITTEN: &str = "Nothing was written. This is what would change.";

/// What the tools may do with files.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Writes {
    /// The tools that write are not there.
    No,
    /// They say what they would do.
    DryRun,
    Yes,
}

impl Writes {
    fn of(ws: &Session) -> Writes {
        match (ws.is_writable(), ws.is_dry_run_only()) {
            (true, _) => Writes::Yes,
            (_, true) => Writes::DryRun,
            _ => Writes::No,
        }
    }
}

/// The tools; those that write files as `writes` says.
#[expect(clippy::too_many_lines, reason = "a list of tools, no logic")]
pub fn tools(writes: Writes) -> Json {
    let model = json!({"type": "string", "description": "Model path (its latest version) or id (one version), as listed by ifc_list_models"});
    let types = json!({"type": "array", "items": {"type": "string"}, "description": "IFC classes or globs, case-insensitive (e.g. [\"IfcWall*\", \"IfcDoor\"]); a class does not select its subtypes (IfcWall* also matches IfcWallStandardCase). In IFC2X3 models an IFC4 class such as IfcDuctSegment also selects the IfcFlowSegment elements typed IfcDuctSegmentType. Omit for all elements."});
    let filters = json!({"type": "array", "items": {"type": "string"}, "description": "Filters, all must match: FIELD OP VALUE with = != ~ (contains) > >= < <=, or FIELD? / !FIELD? for presence. FIELD is a record field or Pset.Property."});
    let side = json!({"type": "object", "additionalProperties": false, "properties": {"models": {"type": "array", "items": {"type": "string"}}, "types": types, "where": filters}});
    let fields = ifcnext::query::FIELDS.join(", ");
    let mut list = json!([
        {
            "name": "ifc_list_models",
            "title": "List IFC models",
            "description": "List the IFC models that can be queried: path, size, and for files written through the server (uploads, creates, edits) their id and version.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_info",
            "title": "Model summary",
            "description": "Schema, entity count, file size and the number of entities of each IFC type.",
            "inputSchema": {"type": "object", "properties": {"model": model, "top": {"type": "integer", "minimum": 0, "description": "Only the N most frequent types (default: all)"}}, "required": ["model"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_count",
            "title": "Count elements",
            "description": "Count the elements that match the types and filters. With a storey or container filter the reply also has `spatial` {fields, candidates (elements passing the other filters), unassigned (those without a storey / container, which no such filter can match), duplicate_storeys, and for storey filters host_mismatch / host_mismatches: elements filling an opening of a host on another storey} and `warnings`. `warnings` also says when the file looks cut off.",
            "inputSchema": {"type": "object", "properties": {"model": model, "types": types, "where": filters}, "required": ["model"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_group",
            "title": "Group and sum",
            "description": "Group matching elements by one or more fields and count them; optionally sum numeric properties or quantities per group (e.g. by=[\"storey\"], sum=[\"Qto_WallBaseQuantities.NetVolume\"]). Elements without a storey / container form the group with an empty key; grouping by those fields adds `warnings` about them and about storey names several storeys share. `groups` is the number of groups; when they do not all fit in the reply, it has the largest ones and `truncated` is true.",
            "inputSchema": {"type": "object", "properties": {
                "model": model, "types": types, "where": filters,
                "by": {"type": "array", "items": {"type": "string"}, "description": format!("Fields to group by: {fields}, or Pset.Property")},
                "sum": {"type": "array", "items": {"type": "string"}, "description": "Numeric fields to sum per group"},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "description": format!("Groups to return (default {DEFAULT_LIMIT})")},
            }, "required": ["model", "by"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_elements",
            "title": "Element records",
            "description": format!("Element records (one flat object per element) matching the types and filters. Record fields: {fields}, plus any Pset.Property / Qto.Quantity. Returns a page of at most `limit` records (default {DEFAULT_LIMIT}, max {MAX_LIMIT}, fewer when they are long); `total` is the number of all that match, and while `truncated` is true, `offset`=`next_offset` gets the next page. Use `select` to keep answers small."),
            "inputSchema": {"type": "object", "properties": {
                "model": model, "types": types, "where": filters,
                "select": {"type": "array", "items": {"type": "string"}, "description": "Fields to return, e.g. [\"id\", \"name\", \"Pset_WallCommon.FireRating\"]; \"props\" for all property and quantity sets (default: the record fields that have a value)"},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT},
                "offset": {"type": "integer", "minimum": 0, "description": "Records to skip (default 0)"},
            }, "required": ["model"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_clash",
            "title": "Clash detection",
            "description": CLASH_HELP,
            "inputSchema": {"type": "object", "properties": {
                "model": model,
                "models": {"type": "array", "description": "Several models checked together, instead of `model`: paths, or {path, name}", "items": {"anyOf": [
                    {"type": "string"},
                    {"type": "object", "properties": {"path": {"type": "string"}, "name": {"type": "string"}}, "required": ["path"]},
                ]}},
                "tests": {"type": "array", "minItems": 1, "description": "Clash tests, run in order", "items": {"type": "object", "additionalProperties": false, "properties": {
                    "name": {"type": "string"},
                    "kind": {"type": "string", "enum": ["hard", "clearance", "duplicate"]},
                    "tolerance": {"type": "number", "description": "Metres"},
                    "a": side, "b": side,
                    "ignore": {"type": "object", "additionalProperties": false, "properties": {"same": {"type": "array", "items": {"type": "string"}}, "related": {"type": "boolean"}, "same_model": {"type": "boolean"}}},
                    "limit": {"type": "integer", "minimum": 1},
                }}},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "description": format!("Clashes listed per test when a test sets no limit (default {CLASH_LIMIT}); all are counted")},
            }, "required": ["tests"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_validate",
            "title": "Check data against rules",
            "description": VALIDATE_HELP,
            "inputSchema": {"type": "object", "properties": {
                "model": model,
                "rules": {"description": "Rules: a list of rules (strings \"TYPES: FORMULA\" or objects), {name, rules}, text with one formula per line, a check table (CSV header Rule ID,Logic,Property,Predicate,Value,Unit; rows WHERE/AND/CHECK), or the XML of a buildingSMART IDS file; or \"schema\" to check the file against its IFC schema (attributes, types, WHERE rules)", "anyOf": [
                    {"type": "array", "items": {"anyOf": [{"type": "string"}, {"type": "object", "properties": {"check": {"type": "string"}}}]}},
                    {"type": "object", "properties": {"rules": {"type": "array"}}, "required": ["rules"]},
                    {"type": "string"},
                ]},
                "rules_file": {"type": "string", "description": "A rule set file in the served folder, instead of `rules`: JSON, IDS, a check table (CSV or an Excel .xlsx workbook) or formulas"},
                "max_failures": {"type": "integer", "minimum": 0, "maximum": MAX_LIMIT, "description": format!("Failures listed per rule (default {VALIDATE_LIMIT}); all are counted")},
                "only": {"type": "array", "items": {"type": "string"}, "description": "Run only these rule ids"},
                "severity": {"type": "string", "enum": ["error", "warning", "info"], "description": "Least severe rules to run"},
                "values": {"type": "boolean", "description": "List the values each failing check read (default true)"},
            }, "required": ["model"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_evaluate",
            "title": "Try a formula",
            "description": "The value of one formula (the syntax of ifc_validate) on each element of `types` / `where`, or once for a model formula such as count(elements('IfcDoor')). Use it to see what a field or relation holds before writing a rule: [Host].[Name], [Identity Data].[Mark], map([Materials], [Name]). Errors are per element.",
            "inputSchema": {"type": "object", "properties": {
                "model": model, "types": types, "where": filters,
                "formula": {"type": "string"},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "description": format!("Elements to evaluate (default {DEFAULT_LIMIT})")},
            }, "required": ["model", "formula"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_validate_check",
            "title": "Check a formula's syntax",
            "description": "Compile a formula without a model: ok and the fields it reads, or the problem with its line, column and a caret under the mistake (unknown functions get a suggestion). Without `formula`, the list of function names.",
            "inputSchema": {"type": "object", "properties": {"formula": {"type": "string"}}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_get",
            "title": "Raw entities",
            "description": "Raw STEP entities by id (#number): type and attribute values, for following references.",
            "inputSchema": {"type": "object", "properties": {"model": model, "ids": {"type": "array", "items": {"type": "integer"}, "maxItems": 1000}}, "required": ["model", "ids"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
    ]);
    if writes != Writes::No {
        let first = list.as_array().map_or(0, Vec::len);
        let op = json!({"type": "object", "properties": {"op": {"type": "string"}}, "required": ["op"]});
        list.as_array_mut().expect("array").push(json!({
            "name": "ifc_create",
            "title": "Create an IFC file",
            "description": CREATE_HELP,
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "New file, relative to the served folder, ending in .ifc (e.g. \"designs/house.ifc\")"},
                "ops": {"type": "array", "items": op, "description": "Operations, in order"},
                "schema": {"type": "string", "enum": ["IFC4", "IFC2X3", "IFC4X3"], "description": "Default IFC4"},
                "units": {"type": "string", "enum": ["m", "cm", "mm", "ft", "in"], "description": "Length unit of the numbers in ops (default m)"},
                "project": {"type": "string"}, "site": {"type": "string"}, "building": {"type": "string"},
                "author": {"type": "string"}, "organization": {"type": "string"},
                "overwrite": {"type": "boolean", "description": "When the path names a model already, add a new version of it (default false: refused)"},
            }, "required": ["path", "ops"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false},
        }));
        list.as_array_mut().expect("array").push(json!({
            "name": "ifc_edit",
            "title": "Edit an IFC file",
            "description": EDIT_HELP,
            "inputSchema": {"type": "object", "properties": {
                "model": model,
                "ops": {"type": "array", "items": op, "description": "Operations, in order"},
                "output": {"type": "string", "description": "Save as this model path (ending in .ifc) instead of a new version of the model edited"},
                "overwrite": {"type": "boolean", "description": "When `output` names a model already, add a new version of it (default false: refused)"},
            }, "required": ["model", "ops"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false},
        }));
        let strings = |d: &str| json!({"type": "array", "items": {"type": "string"}, "description": d});
        list.as_array_mut().expect("array").push(json!({
            "name": "ifc_convert",
            "title": "Convert a model",
            "description": CONVERT_HELP,
            "inputSchema": {"type": "object", "properties": {
                "model": model,
                "output": {"type": "string", "description": "New file, relative to the served folder; its extension gives the format (e.g. \"exports/house.xlsx\")"},
                "format": {"type": "string", "enum": ["csv", "tsv", "json", "ndjson", "xlsx", "sqlite", "parquet", "duckdb", "xer", "obj", "stl", "glb", "gltf", "usd"], "description": "Overrides the extension of `output`"},
                "types": types, "where": filters,
                "tables": {"type": "array", "items": {"type": "string", "enum": ["elements", "properties", "tree", "model"]}, "description": "Data formats: tables to write (default elements; all four for xlsx, sqlite, duckdb)"},
                "wide": {"type": "boolean", "description": "Data formats: one column per property in elements (default true for csv, tsv, xlsx, parquet)"},
                "select": strings("Data formats: the columns of elements, in order (fields and Pset.Property names)"),
                "properties": {"type": "boolean", "description": "Data formats: include property and quantity values (default true)"},
                "activities": {"type": "string", "enum": ["tasks", "elements"], "description": "XER: from the model's IfcTasks (default) or one per element, grouped by building and storey"},
                "exclude": strings("Geometry: IFC classes to skip (default IfcOpeningElement, IfcSpace)"),
                "openings": {"type": "boolean", "description": "Geometry: subtract openings (default true)"},
                "y_up": {"type": "boolean", "description": "Geometry: Y-up (default for glb and gltf)"},
                "center": {"type": "boolean", "description": "Geometry: move the model's centre to the origin"},
                "segments": {"type": "integer", "minimum": 3, "maximum": 1024, "description": "Geometry: fewest segments per full circle (default 24); large radii get more, to stay within 1 mm of the arc"},
                "split_mb": {"type": "integer", "minimum": 1, "maximum": 4095, "description": "GLB: start a new part file after this many MB of geometry"},
                "embed": {"type": "boolean", "description": "glTF: put the buffer in the .gltf file (default false: a .bin next to it)"},
                "for_excel": {"type": "boolean", "description": "CSV / TSV: for a file to open in Excel; adds a byte order mark and a ' before text that would run as a formula (default false)"},
                "instances": {"type": "integer", "minimum": 0, "description": "GLB / glTF: write geometry that at least this many products share (IfcRepresentationMap) once, placed by node transforms (default 0: a copy per product)"},
                "source": {"type": "string", "description": "Data formats: the source file name written in the model table"},
                "overwrite": {"type": "boolean", "description": "Replace an existing file (default false)"},
            }, "required": ["model", "output"], "additionalProperties": false},
            // overwrite=true replaces files; without it a second call fails on the file the first wrote
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false},
        }));
        for t in list.as_array_mut().into_iter().flatten().skip(first) {
            let help = if writes == Writes::Yes { DRY_FIRST } else { DRY_ONLY };
            t["description"] = json!(format!("{help}{}", t["description"].as_str().unwrap_or_default()));
            t["inputSchema"]["properties"]["dry_run"] = json!({"type": "boolean", "description": if writes == Writes::Yes { "Say what would change, write nothing (default false)" } else { "Always true on this server" }});
            if writes == Writes::DryRun {
                t["annotations"] = json!({"readOnlyHint": true, "openWorldHint": false});
            }
        }
    }
    list
}

/// Run a tool; Ok is the structured result, Err a tool error (reported with isError).
fn call_tool(ws: &Session, name: &str, args: &Map<String, Json>) -> Result<Json, OpError> {
    if let Some(tool) = tools(Writes::of(ws)).as_array().into_iter().flatten().find(|t| t["name"] == name) {
        crate::mcp_args::check(tool, args)?;
    }
    let req = |op: &str| {
        let mut m = args.clone();
        m.insert("op".into(), json!(op));
        Json::Object(m)
    };
    match name {
        "ifc_list_models" => ws.call("models", &req("models")),
        "ifc_info" => ws.call("info", &req("info")),
        "ifc_count" => ws.call("count", &req("count")),
        "ifc_group" => list_groups(ws, req("group")),
        "ifc_get" => Ok(json!({"entities": ws.call("get", &req("get"))?})),
        "ifc_clash" => {
            let limit = limit_arg(args, CLASH_LIMIT)?;
            let mut r = req("clash");
            r.as_object_mut().expect("object").remove("limit");
            // a test without its own limit lists `limit` clashes; the counts stay complete
            if let Some(tests) = r.get_mut("tests").and_then(Json::as_array_mut) {
                for t in tests.iter_mut().filter_map(Json::as_object_mut) {
                    t.entry("limit").or_insert(json!(limit));
                }
            }
            ws.call("clash", &r)
        }
        "ifc_validate" => {
            let mut r = req("validate");
            let o = r.as_object_mut().expect("object");
            let limit = number_arg(o, "max_failures", 0)?.unwrap_or(VALIDATE_LIMIT).min(MAX_LIMIT);
            o.insert("max_failures".into(), json!(limit));
            ws.call("validate", &r)
        }
        "ifc_evaluate" => {
            let limit = limit_arg(args, DEFAULT_LIMIT)?;
            let mut r = req("evaluate");
            r["limit"] = json!(limit);
            ws.call("evaluate", &r)
        }
        "ifc_validate_check" => ws.call("validate_check", &req("validate_check")),
        "ifc_create" if Writes::of(ws) != Writes::No => {
            let r = ws.call("create", &req("create")).map_err(explain_write_error)?;
            // the per-op replies are ids an agent does not need; keep the answer small
            let mut out = json!({"model": r["model"], "summary": r["summary"], "ops": r["results"].as_array().map(Vec::len)});
            note_dry_run(&r, &mut out);
            Ok(out)
        }
        "ifc_edit" if Writes::of(ws) != Writes::No => {
            let r = ws.call("edit", &req("edit")).map_err(explain_write_error)?;
            if r["dry_run"] == true {
                let mut out = json!({"model": r["model"], "would_save": r["would_save"], "changes": r["changes"], "changes_total": r["changes_total"], "results": r["results"]});
                note_dry_run(&r, &mut out);
                return Ok(out);
            }
            Ok(json!({"model": r["model"], "saved": r["saved"], "results": r["results"]}))
        }
        "ifc_convert" if Writes::of(ws) != Writes::No => {
            if args.get("output").and_then(Json::as_str).is_none() {
                return Err(OpError::new(ErrorCode::BadRequest, "missing \"output\": the file to write, relative to the served folder"));
            }
            let mut out = ws.call("convert", &req("convert"))?;
            note_dry_run(&out.clone(), &mut out);
            Ok(out)
        }
        "ifc_elements" => list_elements(ws, req("elements")),
        _ => Err(OpError::new(ErrorCode::UnknownTool, format!("unknown tool {name:?}"))),
    }
}

/// Say in the reply `out` that `r` was a dry run, if it was.
fn note_dry_run(r: &Json, out: &mut Json) {
    if r["dry_run"] == true {
        out["dry_run"] = json!(true);
        out["note"] = json!(NOT_WRITTEN);
    }
}

/// The whole number `name` of the arguments, at least `min`; None when it is not given.
fn number_arg(args: &Map<String, Json>, name: &str, min: u64) -> Result<Option<u64>, OpError> {
    match args.get(name) {
        None | Some(Json::Null) => Ok(None),
        Some(v) => v.as_u64().filter(|n| *n >= min).map(Some).ok_or_else(|| OpError::new(ErrorCode::BadRequest, format!("{name:?} must be a whole number of at least {min}, not {v}"))),
    }
}

/// How many results the tool may list: its argument `limit`, else `default`.
fn limit_arg(args: &Map<String, Json>, default: u64) -> Result<u64, OpError> {
    Ok(number_arg(args, "limit", 1)?.unwrap_or(default).min(MAX_LIMIT))
}

/// Collects the items of a reply until it is full: `limit` items, or about [`REPLY_CHARS`].
struct Page {
    items: Vec<Json>,
    limit: usize,
    chars: usize,
}

impl Page {
    fn new(limit: u64) -> Page {
        Page { items: Vec::new(), limit: limit as usize, chars: 0 }
    }

    /// Add an item written with `chars` characters; false when it no longer fits. The first always does.
    fn push(&mut self, item: Json, chars: usize) -> bool {
        self.chars += chars;
        let fits = self.items.len() < self.limit && (self.items.is_empty() || self.chars <= REPLY_CHARS);
        if fits {
            self.items.push(item);
        }
        fits
    }
}

/// `ifc_elements`: one page of the records of `req`, how many there are in all, and where the next page starts.
fn list_elements(ws: &Session, mut req: Json) -> Result<Json, OpError> {
    let o = req.as_object_mut().expect("object");
    let (limit, offset) = (limit_arg(o, DEFAULT_LIMIT)?, number_arg(o, "offset", 0)?.unwrap_or(0));
    o.remove("offset");
    o.insert("limit".into(), json!(offset.saturating_add(limit)));
    // without a selection only the record fields: the property sets make a record ten times as long
    let all_fields = o.get("select").is_none_or(Json::is_null);
    if all_fields {
        o.insert("select".into(), json!(ifcnext::query::FIELDS));
    }
    let mut page = Page::new(limit);
    for rec in ws.stream("elements", &req)?.skip(usize::try_from(offset).unwrap_or(usize::MAX)) {
        let text = rec?.json;
        let mut record: Json = serde_json::from_slice(&text).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
        if let Some(r) = record.as_object_mut().filter(|_| all_fields) {
            r.retain(|k, v| !v.is_null() || matches!(k.as_str(), "id" | "type" | "guid" | "name"));
        }
        let chars = if all_fields { record.to_string().len() } else { text.len() };
        if !page.push(record, chars) {
            break;
        }
    }
    let records = page.items;
    // `count` gives the total, and says which names the model does not have, given the columns without any value
    let o = req.as_object_mut().expect("object");
    o.remove("limit");
    if all_fields {
        o.remove("select");
    }
    if let Some(columns) = o.get_mut("select").and_then(Json::as_array_mut) {
        columns.retain(|c| c.as_str().is_some_and(|c| records.iter().all(|r| r.get(c).is_none_or(Json::is_null))));
    }
    let about = ws.call("count", &req)?;
    let total = about["count"].as_u64().unwrap_or(0);
    let next = offset + records.len() as u64;
    let truncated = !records.is_empty() && next < total;
    let mut out = json!({"count": records.len(), "total": total, "truncated": truncated, "records": records});
    if truncated {
        out["next_offset"] = json!(next);
    }
    if let Some(warnings) = about["warnings"].as_array().filter(|w| !w.is_empty()) {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// `ifc_group`: the rows of `req`, only the largest groups when there are more than fit.
fn list_groups(ws: &Session, mut req: Json) -> Result<Json, OpError> {
    let o = req.as_object_mut().expect("object");
    let limit = limit_arg(o, DEFAULT_LIMIT)?;
    o.remove("limit");
    let mut out = ws.call("group", &req)?;
    let Json::Array(rows) = out["rows"].take() else { return Err(OpError::new(ErrorCode::Internal, "group without rows")) };
    let total = rows.len();
    let sizes: Vec<usize> = rows.iter().map(|r| r.to_string().len()).collect();
    if total as u64 <= limit && sizes.iter().sum::<usize>() <= REPLY_CHARS {
        out["rows"] = Json::Array(rows);
    } else {
        let mut rows: Vec<(Json, usize)> = rows.into_iter().zip(sizes).collect();
        rows.sort_by_key(|(r, _)| std::cmp::Reverse(r["count"].as_u64())); // stable: equal counts stay in the order of their keys
        let mut page = Page::new(limit);
        for (row, chars) in rows {
            if !page.push(row, chars) {
                break;
            }
        }
        out["rows"] = Json::Array(page.items);
    }
    out["truncated"] = json!(out["rows"].as_array().map_or(0, Vec::len) < total);
    out["groups"] = json!(total);
    Ok(out)
}

fn reply(id: &Json, result: Json) -> Json {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: &Json, code: i64, message: impl Into<String>) -> Json {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

/// One JSON-RPC message; None for notifications and client responses (no reply).
pub fn handle(ws: &Session, msg: &Json) -> Option<Json> {
    let Some(obj) = msg.as_object() else {
        return Some(rpc_error(&Json::Null, -32600, "invalid request: a JSON-RPC message must be an object"));
    };
    let id = obj.get("id").cloned();
    if id.as_ref().is_some_and(|i| !matches!(i, Json::String(_) | Json::Number(_) | Json::Null)) {
        return Some(rpc_error(&Json::Null, -32600, "invalid request: id must be a string, a number or null"));
    }
    let Some(method) = obj.get("method") else {
        // a response from the client (we send no requests): nothing to answer
        if obj.contains_key("result") || obj.contains_key("error") {
            return None;
        }
        return Some(rpc_error(&id.unwrap_or(Json::Null), -32600, "invalid request: missing method"));
    };
    let Some(method) = method.as_str() else {
        return Some(rpc_error(&id.unwrap_or(Json::Null), -32600, "invalid request: method must be a string"));
    };
    let id = id?; // notifications (initialized, cancelled, ...) need no reply
    let params = msg.get("params").cloned().unwrap_or(json!({}));
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Json::as_str).unwrap_or(PROTOCOLS[0]);
            let version = if PROTOCOLS.contains(&asked) { asked } else { PROTOCOLS[0] };
            reply(&id, json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "ifcnext", "title": "ifcnext IFC query server", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => reply(&id, json!({})),
        "tools/list" => reply(&id, json!({"tools": tools(Writes::of(ws))})),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Json::as_str) else {
                return Some(rpc_error(&id, -32602, "tools/call needs a tool name"));
            };
            let empty = Map::new();
            let args = params.get("arguments").and_then(Json::as_object).unwrap_or(&empty);
            match call_tool(ws, name, args) {
                Ok(v) => reply(&id, json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v, "isError": false})),
                Err(e) if e.code == ErrorCode::UnknownTool => rpc_error(&id, -32602, e.message),
                Err(e) => reply(&id, json!({"content": [{"type": "text", "text": e.to_json().to_string()}], "isError": true})),
            }
        }
        "resources/list" => reply(&id, json!({"resources": []})),
        "prompts/list" => reply(&id, json!({"prompts": []})),
        _ => rpc_error(&id, -32601, format!("method not found: {method}")),
    })
}

/// A message or a batch, as bytes; returns the reply text (None: nothing to send).
pub fn handle_bytes(ws: &Session, body: &[u8]) -> Option<String> {
    let msg: Json = match serde_json::from_slice(body) {
        Ok(m) => m,
        Err(e) => return Some(rpc_error(&Json::Null, -32700, format!("parse error: {e}")).to_string()),
    };
    match msg {
        Json::Array(batch) if batch.is_empty() => Some(rpc_error(&Json::Null, -32600, "invalid request: empty batch").to_string()),
        Json::Array(batch) => {
            let out: Vec<Json> = batch.iter().filter_map(|m| handle(ws, m)).collect();
            (!out.is_empty()).then(|| Json::Array(out).to_string())
        }
        m => handle(ws, &m).map(|r| r.to_string()),
    }
}

/// stdio transport: one JSON-RPC message per line on stdin, replies on stdout.
pub fn run_stdio(ws: &Session) -> io::Result<()> {
    eprintln!("ifcnext {} MCP server on stdio, serving {}", env!("CARGO_PKG_VERSION"), ws.root_display());
    let mut stdin = io::stdin().lock();
    let mut out = io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        // bytes, not text: a line that is not UTF-8 is a parse error, not the end
        if stdin.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        if let Some(r) = handle_bytes(ws, &line) {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
}
