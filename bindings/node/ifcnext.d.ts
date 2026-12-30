// Types for ifcnext.js (Node/Bun). Replies are plain JSON objects; these types describe them so editors
// can complete fields and show docs. Wire protocol: docs/ABI.md.
/** Version of the C ABI this module was written for. */
export declare const ABI_VERSION: 1;

/** Thrown by every operation that fails. */
export declare class IfcError extends Error {
  /** Machine-readable code: `bad_request`, `unknown_op`, `not_implemented`, `ifc`, `io`, `panic`, `closed`. */
  code: string;
  /** Human-readable detail. */
  detail: string;
}

// ---------------------------------------------------------------- replies

/** A raw STEP entity: `#12 = IFCWALL(...)` is `{ id: 12, type: "IFCWALL", args: [...] }`. */
export interface EntityRecord {
  /** STEP id (`#12` is 12). */
  id: number;
  /** IFC type, upper-case (e.g. `"IFCWALL"`). */
  type: string;
  /** The entity's attributes in schema order, as JSON (references are `{ ref: id }`). */
  args: unknown[];
}

/**
 * One element from {@link Model.elements}. Only the selected fields are present; a selected property such as
 * `"Pset_WallCommon.IsExternal"` appears under that name.
 */
export interface ElementRecord {
  /** STEP id. */
  id?: number;
  /** IFC GlobalId (22 characters). */
  guid?: string;
  /** IFC type, upper-case (e.g. `"IFCWALL"`). */
  type?: string;
  /** The element's Name. */
  name?: string | null;
  /** The storey the element is on. */
  storey?: string | null;
  /** The spatial element that directly contains it (storey, space, ...). */
  container?: string | null;
  /** Property and quantity sets: set name → property name → value (when `props` was selected). */
  props?: Record<string, Record<string, unknown>>;
  /** Any other selected field, e.g. `"Pset_WallCommon.IsExternal"`. */
  [field: string]: unknown;
}

/** Reply of {@link Model.info}. */
export interface ModelInfo {
  /** Schema of the file, e.g. `"IFC4"` or `"IFC2X3"`. */
  schema: string;
  /** Number of entities. */
  entities: number;
  /** File size in bytes. */
  bytes: number;
  /** Entities with an id that appears more than once (the last one wins). */
  duplicates: number;
  /** Number of entities of each IFC type (upper-case names). */
  types: Record<string, number>;
  /** Where the model's origin is on the map, when the file says so. */
  map_position?: MapPosition;
  /** What to know before using the model. */
  warnings?: string[];
}
/** The place of a model's origin on the map, in metres (null: the file gives latitude and longitude). */
export interface MapPosition {
  /** Name of the coordinate reference system, e.g. `"EPSG:25832"`. */
  crs: string | null;
  east: number | null;
  north: number | null;
  height: number | null;
  /** Angle from east to the model's x axis, counter-clockwise, in degrees. */
  rotation: number | null;
  /** Map metres per model metre, when not 1. */
  scale?: number;
  /** What gives it, e.g. `"IFCMAPCONVERSION"`, and its id. */
  source: string;
  id: number;
}
/** @deprecated Use {@link ModelInfo}. */
export type Info = ModelInfo;

/** Filters shared by {@link Model.count}, {@link Model.elements} and {@link Model.group}. */
export interface Query {
  /** IFC classes, e.g. `["IfcWall", "IfcDoor"]` (case-insensitive, subtypes not included). All elements when omitted. */
  types?: string[];
  /**
   * Filters, all must match: `"Pset_WallCommon.IsExternal=true"`, `"Qto_WallBaseQuantities.NetVolume>2.5"`,
   * `"storey=Level 1"`, `"Pset_DoorCommon.FireRating?"` (exists).
   */
  where?: string[];
}

/** Options of {@link Model.elements}. */
export interface ElementsQuery extends Query {
  /**
   * Fields to return: `id`, `guid`, `type`, `name`, `storey`, `container`, `props`, or one property as
   * `"Pset.Name"`. Default: id, guid, type, name.
   */
  select?: string[];
  /** Stop after this many records. */
  limit?: number;
}

/** Options of {@link Model.group}. */
export interface GroupQuery extends Query {
  /** Grouping fields: `storey`, `type`, `name`, or a property `"Pset.Name"`. */
  by: string[];
  /** Numeric properties to add up per group, e.g. `"Qto_WallBaseQuantities.NetVolume"`. */
  sum?: string[];
}

/** One group of a {@link GroupResult}. */
export interface GroupRow {
  /** The group's values of the `by` fields (`""` when an element has none). */
  keys: (string | number | boolean | null)[];
  /** Number of elements in the group. */
  count: number;
  /** Sums of the `sum` properties, in that order. */
  sums: number[];
}

/** One node of {@link Model.tree}: a project, site, building, storey, space or element. */
export interface TreeNode {
  /** STEP id (`#12` is 12). */
  id: number;
  /** IFC type, upper-case (e.g. `"IFCBUILDINGSTOREY"`). */
  type: string;
  /** The Name attribute (`""` when unset). */
  name: string;
  /** IFC GlobalId (`""` when absent). */
  guid: string;
  /** What the node aggregates, nests or contains, sorted by id (empty for a leaf). */
  children: TreeNode[];
  /** Only on the first root: the elements that are in no storey or other place. */
  unplaced?: { id: number; type: string; name: string; guid: string }[];
}

/** Reply of {@link Model.units}. */
export interface UnitsResult {
  /** Unit type to symbol, e.g. `{"LENGTHUNIT": "mm", "PLANEANGLEUNIT": "rad"}`. */
  project: Record<string, string>;
  /** Each asked field that has a unit, to its symbol (fields without one are left out). */
  fields: Record<string, string>;
}

/** Reply of {@link Model.group}. */
export interface GroupResult {
  /** The grouping fields. */
  by: string[];
  /** The summed properties. */
  sum: string[];
  /** One row per group. */
  rows: GroupRow[];
}

/** Elements a clash test checks (side `a` or `b`). */
export interface ClashSet {
  /** Model names to take elements from. All models when omitted. */
  models?: string[];
  /** IFC classes, e.g. `["IfcWall"]`. All elements when omitted. */
  types?: string[];
  /** Filters, all must match (same syntax as {@link Query.where}). */
  where?: string[];
}

/** One test of {@link Model.clash} / {@link clash}. */
export interface ClashTest {
  /** Test name, echoed in the report. */
  name?: string;
  /** `"hard"` (overlap), `"clearance"` (closer than `tolerance`) or `"duplicate"` (same element twice). */
  kind: "hard" | "clearance" | "duplicate";
  /** Tolerance in metres. */
  tolerance?: number;
  /** First set of elements. */
  a?: ClashSet;
  /** Second set of elements (defaults to `a`). */
  b?: ClashSet;
  /** Pairs to skip: same values of `same` fields, related elements, or elements of the same model. */
  ignore?: { same?: string[]; related?: boolean; same_model?: boolean };
  /** At most this many clashes are listed (all are counted). */
  limit?: number;
  [field: string]: unknown;
}

/** A model of the static {@link clash}: a path, or a path with the name used in the report. */
export type ClashModel = string | { path: string; name?: string };

/** One element of a {@link Clash}. */
export interface ClashItem {
  /** Name of the model the element is in. */
  model: string;
  /** STEP id. */
  id: number;
  /** IFC GlobalId. */
  guid: string;
  /** IFC type, upper-case (e.g. `"IFCWALL"`). */
  type: string;
  /** The element's Name. */
  name: string | null;
  /** The storey the element is on. */
  storey: string | null;
}

/** One clash found by a test. */
export interface Clash {
  /** `"guidA|guidB"`: stable across runs. */
  key: string;
  /** First element. */
  a: ClashItem;
  /** Second element. */
  b: ClashItem;
  /** In metres: negative = overlap depth, positive = gap (clearance). */
  distance: number;
  /** A point of the clash. */
  point: [number, number, number];
  /** Bounding box of the clash: `[min, max]`. */
  box: [[number, number, number], [number, number, number]];
}

/** The result of one test of a {@link ClashReport}. */
export interface ClashTestResult {
  /** The test, normalized. */
  test: Record<string, unknown>;
  /** Number of clashes found. */
  count: number;
  /** Number of clashes in `clashes` (capped by the test's `limit`). */
  listed: number;
  /** Pairs whose boxes overlap. */
  candidates: number;
  /** Pairs checked exactly. */
  checked: number;
  /** Time taken, in milliseconds. */
  ms: number;
  /** The clashes listed. */
  clashes: Clash[];
}

/** An element whose geometry could not be meshed. */
export interface ClashError {
  /** Model name. */
  model: string;
  /** STEP id. */
  id: number;
  /** What went wrong. */
  error: string;
}

/** Reply of {@link Model.clash} and {@link clash}. */
export interface ClashReport {
  /** Length unit of the report (`"m"`). */
  units: string;
  /** Names of the models checked. */
  models: string[];
  /** Number of elements meshed. */
  elements: number;
  /** Number of triangles meshed. */
  triangles: number;
  /** Time spent meshing, in milliseconds. */
  mesh_ms: number;
  /** Elements that could not be meshed. */
  errors: ClashError[];
  /** One result per test, in order. */
  tests: ClashTestResult[];
  /** What to know about the result, e.g. that a model was moved to its place on the map. */
  warnings?: string[];
}

/** Options of {@link Model.convert}, {@link Model.convertBytes} and {@link convert} (docs/ABI.md, "convert"). */
export interface ConvertOptions {
  /** csv, tsv, json, ndjson, xlsx, sqlite, parquet, duckdb, xer, obj, stl, glb, gltf, usd; default: from the output's extension. */
  format?: "csv" | "tsv" | "json" | "ndjson" | "xlsx" | "sqlite" | "parquet" | "duckdb" | "xer" | "obj" | "stl" | "glb" | "gltf" | "usd" | (string & {});
  /** Replace an existing output (default false: an existing file throws `IfcError("exists")`). */
  overwrite?: boolean;
  /** Only these IFC classes (globs allowed, e.g. `"IfcWall*"`). */
  types?: string[];
  /** Filters, all must match, as for {@link Model.elements} (e.g. `"storey=Level 1"`). */
  where?: string[];
  /** Data formats: the tables (default `["elements"]`; all four for xlsx, sqlite, duckdb). */
  tables?: ("elements" | "properties" | "tree" | "model")[];
  /** Data formats: one column per property in `elements` (default true for csv, tsv, xlsx, parquet). */
  wide?: boolean;
  /** Data formats: the columns of `elements`, in order. */
  select?: string[];
  /** Data formats: include property and quantity values (default true). */
  properties?: boolean;
  /** Data formats: the source file named in the `model` table (default: the model's file name). */
  source?: string;
  /** XER: from the model's IfcTasks (default) or one activity per element, grouped by storey. */
  activities?: "tasks" | "elements";
  /** DuckDB: the duckdb program (default `IFCNEXT_DUCKDB`, else `duckdb` on the PATH). */
  duckdb?: string;
  /** Geometry: IFC classes to skip (default IfcOpeningElement, IfcSpace, IfcSpatialZone). */
  exclude?: string[];
  /** Geometry: subtract openings (default true). */
  openings?: boolean;
  /** Geometry: fewest segments per full circle, 3 to 1024 (default 24). Large radii get more, to stay within 1 mm. */
  segments?: number;
  /** Geometry: Y-up coordinates (default true for glb and gltf). */
  y_up?: boolean;
  /** Geometry: move the model's centre to the origin. */
  center?: boolean;
  /** GLB: a new file (`out.part1.glb`, ...) past this many MB of binary buffer (default 1536). */
  split_mb?: number;
  /** glTF: the buffer inside the .gltf (base64) instead of a .bin next to it. */
  embed?: boolean;
  /** CSV / TSV: for a file to open in Excel. Adds a byte order mark, and a `'` before text that would run as a formula. */
  for_excel?: boolean;
}

/** A table written by a conversion (a sheet in Excel, a record type in XER). */
export interface ConvertTable {
  /** `elements`, `properties`, `tree`, `model` (Excel continuation sheets: `"elements 2"`). */
  name: string;
  /** Rows written (header not counted). */
  rows: number;
  /** Columns. */
  columns: number;
}

/** Reply of {@link Model.convert}, {@link Model.convertBytes} and {@link convert}. */
export interface ConvertReport {
  /** The format written. */
  format: string;
  /** Files written, main file first (empty for {@link Model.convertBytes}). */
  files: string[];
  /** Bytes written, all files together. */
  bytes: number;
  /** Data and schedule formats: each table written. */
  tables: ConvertTable[];
  /** 3D formats only. */
  geometry?: {
    /** Products written. */
    products: number;
    /** Triangles written. */
    triangles: number;
    /** Products whose geometry failed. */
    failed: number;
    /** Those products, with the reason. */
    errors: { id: number; error: string }[];
    /** Geometry warnings (parts skipped, fallbacks used). */
    warnings: number;
  };
  /** Things worth knowing that did not stop the conversion. */
  warnings: string[];
  /** Wall-clock seconds. */
  seconds: number;
}

/** A rule of {@link Model.validate}: `"TYPES: FORMULA"`, or an object. */
export type ValidationRule = string | {
  /** Rule id in the report (default: R1, R2, ...). */
  id?: string;
  name?: string;
  /** IFC types the rule checks, e.g. `"IfcDoor, IfcWindow"` or `["IfcDoor"]`. */
  types?: string | string[];
  /** Filters (FIELD OP VALUE), all must match. */
  where?: string | string[];
  /** A formula: the rule applies only where it holds. */
  if?: string;
  /** The formula that must hold. */
  check: string;
  /** Failure message; `{formula}` parts are filled in per element. */
  message?: string;
  severity?: "error" | "warning" | "info";
};

/** Rules of {@link Model.validate}: a list, a named rule set, or text (JSON, an IDS file, a CSV check table, or one formula per line). */
export type ValidationRules = ValidationRule[] | { name?: string; rules: ValidationRule[] } | string;

/** Options of {@link Model.validate} and {@link validate}. */
export interface ValidateOptions {
  /** Failures listed per rule (all are counted). */
  max_failures?: number;
  /** `false`: leave out the values each failing check read. */
  values?: boolean;
  /** Only these STEP ids. */
  ids?: number[];
  /** Only these rule ids. */
  only?: string[];
  /** The least severe rules to run. */
  severity?: "error" | "warning" | "info";
  /** `"json"` (default), or `"csv"` / `"text"`: then the reply is {@link ValidationText}. */
  format?: "json" | "csv" | "text";
}

/** An element that did not pass a rule. */
export interface ValidationFailure {
  /** STEP id. */
  id: number;
  guid: string | null;
  /** Entity type, upper case (`IFCDOOR`). */
  type: string;
  name: string | null;
  /** `"fail"` (the check is false), `"missing"` (it read no value) or `"error"`. */
  result: "fail" | "missing" | "error";
  message: string;
  /** The fields the check read, and their values on this element. */
  values?: Record<string, unknown>;
}

/** The outcome of one rule of a {@link ValidationReport}. */
export interface RuleResult {
  id: string;
  name: string;
  severity: "error" | "warning" | "info";
  /** `"empty"`: no element in scope. */
  status: "passed" | "failed" | "error" | "empty" | "not_applicable";
  /** Elements of the rule's types and where. */
  scope: number;
  /** Elements where its `if` holds. */
  applicable: number;
  passed: number;
  failed: number;
  missing: number;
  errors: number;
  /** The first failures (all are counted). */
  failures: ValidationFailure[];
  truncated: boolean;
  /** Fields no element in scope has: often a misspelt property (left out when there are none). */
  fields_without_value?: string[];
  /** The rule's check formula. */
  check: string;
  [key: string]: unknown;
}

/** Reply of {@link Model.validate} and {@link validate}. */
export interface ValidationReport {
  name: string;
  schema: string;
  /** No rule of severity "error" failed. */
  ok: boolean;
  elements: number;
  ms: number;
  summary: Record<string, unknown>;
  rules: RuleResult[];
  /** What no rule says: a file that is cut off, options that are not known. */
  warnings?: string[];
}

/** Reply of {@link Model.validate} with `format` `"csv"` or `"text"`. */
export interface ValidationText {
  ok: boolean;
  text: string;
}

/** One value of {@link Model.evaluate}: `id` 0 for a model formula. */
export interface EvaluatedValue {
  id: number;
  /** Entity type, upper case; `""` for a model formula. */
  type: string;
  name: string | null;
  value?: unknown;
  /** Why the formula has no value on this element. */
  error?: string;
}

/** Reply of {@link checkFormula}. */
export type FormulaCheck =
  | { ok: true; fields: string[] }
  | { ok: false; problem: { message: string; line: number; column: number; snippet: string } };

/** A format of {@link convertFormats}. */
export interface ConvertFormat {
  name: string;
  /** File extensions, without the dot. */
  extensions: string[];
  kind: "data" | "schedule" | "geometry";
  /** Whether one file holds several tables. */
  multi_table: boolean;
  /** Whether {@link Model.convertBytes} can make it. */
  bytes: boolean;
  description: string;
}

/** An element (or opening, door, window) that was written: its id and GlobalId. */
export interface ElementRef {
  /** STEP id. */
  id: number;
  /** IFC GlobalId. */
  guid: string;
}

/** An opening that was cut, and the door or window that fills it. */
export interface OpeningRef {
  /** STEP id of the IfcOpeningElement. */
  id: number;
  /** The door or window that fills the opening, when one was made. */
  fill?: ElementRef;
}

/** Reply of the element operations (wall, slab, column, ...). */
export interface ElementResult extends ElementRef {
  /** The openings cut into the element (e.g. a wall's doors and windows), in request order. */
  openings?: OpeningRef[];
}
/** @deprecated Use {@link ElementResult}. */
export type Written = ElementResult;

/** Counts and warnings of a finished file. */
export interface WriteSummary {
  /** Entities written. */
  entities: number;
  /** Building elements (walls, slabs, ...). */
  elements: number;
  /** Spaces. */
  spaces: number;
  /** Storeys. */
  storeys: number;
  /** Element types. */
  types: number;
  /** Materials. */
  materials: number;
  /** Geometry items. */
  items: number;
  /** Triangles in meshes. */
  triangles: number;
  /** Property and quantity sets. */
  psets: number;
  /** Openings. */
  openings: number;
  /** Things that were written but look wrong (e.g. an opening outside its wall). */
  warnings: string[];
}

/** Reply of {@link create}. */
export interface CreateResult {
  /** The file written. */
  path: string;
  /** Counts and warnings. */
  summary: WriteSummary;
  /** One reply per operation, in order. */
  results: unknown[];
}

/** Reply of {@link Editor.setAttribute} / {@link Editor.setAttributes}. */
export interface AttributeResult {
  /** The entity changed. */
  id: number;
  /** Attribute name → index of the attribute that was set. */
  set: Record<string, number>;
}

/** Reply of {@link Editor.setProperty} / {@link Editor.setProperties}. */
export interface PsetResult {
  /** The element. */
  element: number;
  /** The property set's id (null when the last property was removed and the set deleted). */
  pset: number | null;
  /** Whether the set was created. */
  created: boolean;
}

/** Reply of {@link Editor.setQuantity} / {@link Editor.setQuantities}. */
export interface QtoResult {
  /** The element. */
  element: number;
  /** The quantity set's id (null when it was deleted). */
  qto: number | null;
  /** Whether the set was created. */
  created: boolean;
}

/** Reply of {@link Editor.setMaterial}. */
export interface MaterialResult {
  /** The elements. */
  elements: number[];
  /** The material they have now (null when it was taken off). */
  material: number | null;
  /** Whether the material was added to the file. */
  created: boolean;
}

/** Reply of {@link Editor.delete}. */
export interface DeleteResult {
  /** Every entity deleted: the elements and their openings, fillings and parts. */
  deleted: number[];
  /** Relationships that were removed or shortened. */
  relationships: number;
  /** Property sets removed with the elements. */
  property_sets: number;
  /** Other entities that were updated to drop references. */
  updated: number;
}

/** Reply of {@link Editor.status}. */
export interface EditorStatus {
  /** The file being edited. */
  path: string;
  /** Its schema. */
  schema: string;
  /** Entities after the edits. */
  entities: number;
  /** Entities added. */
  added: number;
  /** Entities changed. */
  changed: number;
  /** Entities deleted. */
  deleted: number;
  /** Id the next new entity gets. */
  next_id: number;
  /** Warnings so far. */
  warnings: string[];
}

/** Reply of {@link Editor.save}. */
export interface SaveResult {
  /** The file written. */
  path: string;
  /** Its size in bytes. */
  bytes: number;
  /** Entities written. */
  entities: number;
  /** Entities added. */
  added: number;
  /** Entities changed. */
  changed: number;
  /** Entities deleted. */
  deleted: number;
  /** Warnings (present in {@link EditResult.saved}). */
  warnings?: string[];
}

/** Reply of {@link edit}. */
export interface EditResult {
  /** The file written. */
  path: string;
  /** One reply per operation, in order. */
  results: unknown[];
  /** What was saved: counts and warnings. */
  saved: Omit<SaveResult, "path">;
}

/** Reply of {@link version}. */
export interface VersionInfo {
  /** ABI version (1). */
  abi: number;
  /** Library version. */
  version: string;
  /** Objects that can be created: `open`, `open.stream`, `writer.new`, `editor.open`. */
  objects: string[];
  /** Operations of a {@link Model}. */
  model_ops: string[];
  /** Operations of a {@link Writer}. */
  writer_ops: string[];
  /** Operations of an {@link Editor}. */
  editor_ops: string[];
  /** Stateless operations ({@link call}): `version`, `create`, `edit`, `log`, `diagnostics`. */
  static_ops: string[];
  [k: string]: unknown;
}

/** A log level: records of this level and above are kept (`"off"`: none). */
export type LogLevel = "off" | "error" | "warn" | "info" | "debug" | "trace";

/** One record of the library's log ({@link logRecords}, {@link diagnostics}). */
export interface LogRecord {
  /** Sequence number: 1 for the first record of the process, then +1. */
  seq: number;
  /** UTC time, e.g. `"2026-12-11T09:30:00.123Z"` (null: no clock). */
  time: string | null;
  /** `"error"`, `"warn"`, `"info"`, `"debug"` or `"trace"`. */
  level: Exclude<LogLevel, "off">;
  /** The module that logged it (`"ifcnext::op"`, `"ifcnext::model"`, ...). */
  target: string;
  /** The operation running when it was logged, e.g. `"open"`. */
  op?: string;
  /** The message (never file contents, credentials or URL query strings). */
  message: string;
}

/** Options of {@link setLog}; an option left out keeps its value. */
export interface LogOptions {
  /** Records of this level and above are output. */
  level?: LogLevel;
  /** A file to append the records to; `null` stops writing to a file. */
  file?: string | null;
  /** Print the records on stderr. */
  stderr?: boolean;
}

/** Reply of {@link setLog}: where log records go. */
export interface LogConfig {
  /** The level. */
  level: LogLevel;
  /** The file records are appended to (null: none). */
  file: string | null;
  /** Whether records are printed on stderr. */
  stderr: boolean;
  /** Records kept in memory (the last 500). */
  capacity: number;
  /** Sequence number of the last record (0: none yet); pass it to {@link logRecords} to follow the log. */
  seq: number;
}

/** Reply of {@link diagnostics}: the report to attach to a bug report. */
export interface DiagnosticsReport {
  /** Library version. */
  version: string;
  /** ABI version (1). */
  abi: number;
  /** The front end the library runs in (`"c-abi"` here). */
  host: string;
  /** The platform the library was built for. */
  target: {
    /** `"windows"`, `"linux"`, `"macos"`, ... */
    os: string;
    /** `"x86_64"`, `"aarch64"`, ... */
    arch: string;
    /** `"windows"` or `"unix"`. */
    family: string;
    /** 64 or 32. */
    pointer_width: number;
  };
  /** `"debug"` or `"release"`. */
  build: string;
  /** Worker threads. */
  threads: number;
  /** The log configuration; `installed`: false when the host application's logger was installed first. */
  log: { level: LogLevel; file: string | null; stderr: boolean; installed: boolean };
  /** Names (never values) of the set `IFCNEXT_*`, `AWS_*` and `AZURE_*` environment variables. */
  env: string[];
  /** The last log records, oldest first. */
  recent: LogRecord[];
  /** The last error logged, or null. */
  last_error: LogRecord | null;
}

// ---------------------------------------------------------------- requests

/** 2D point [x, y], in the file's length unit. */
export type Point2 = [number, number];
/** 3D point [x, y, z], in the file's length unit. */
export type Point3 = [number, number, number];
/** `"#RRGGBB"`, `"#RRGGBBAA"` or `[r, g, b(, a)]` in 0..1. */
export type Color = string | number[];
/** A 2D profile to extrude. */
export type Profile =
  | { type: "rectangle"; x: number; y: number }
  | { type: "circle"; radius: number }
  | { type: "polygon"; points: Point2[]; holes?: Point2[][] };
/** A local coordinate system; omitted axes default to the parent's. */
export interface Placement {
  /** Origin. */
  origin?: Point3;
  /** X axis direction. */
  x_axis?: Point3;
  /** Z axis direction. */
  z_axis?: Point3;
}
/** A profile extruded along a direction. */
export interface ExtrusionSpec {
  /** The profile. */
  profile: Profile;
  /** Extrusion length. */
  depth: number;
  /** Where the profile sits. */
  position?: Placement;
  /** Extrusion direction (default +Z). */
  direction?: Point3;
  /** Surface color. */
  color?: Color;
}
/** Property or quantity sets: set name → property name → value. */
export type PropertySets = Record<string, Record<string, unknown>>;

/** Fields every element request accepts (see docs/ABI.md, Writer). */
export interface ElementFields {
  /** Name attribute. */
  name?: string;
  /** Description attribute. */
  description?: string;
  /** ObjectType attribute. */
  object_type?: string;
  /** Tag attribute. */
  tag?: string;
  /** PredefinedType, e.g. `"FLOOR"`, `"ROOF"`, `"STANDARD"`. */
  predefined_type?: string;
  /** LongName (spaces). */
  long_name?: string;
  /** GlobalId to use instead of a generated one. */
  guid?: string;
  /** A name other operations can refer to this element by (in {@link create}). */
  key?: string;
  /** The storey: name or id. Default: the last storey added. */
  storey?: string | number;
  /** Element type: name or id (from {@link Building.type}). */
  type?: string | number;
  /** Material: name or id (from {@link Building.material}). */
  material?: string | number;
  /** Surface color. */
  color?: Color;
  /** Placement (for {@link Building.element}). */
  placement?: Placement;
  /** Geometry items made with {@link Building.mesh} or {@link Building.extrusion}. */
  items?: number[];
  /** One extrusion as the element's geometry. */
  extrusion?: ExtrusionSpec;
  /** Several extrusions as the element's geometry. */
  extrusions?: ExtrusionSpec[];
  /** Property sets, e.g. `{ Pset_WallCommon: { FireRating: "REI60" } }`. */
  psets?: PropertySets;
  /** Quantity sets, e.g. `{ Qto_WallBaseQuantities: { Length: 6 } }`. */
  quantities?: PropertySets;
  /** OverallWidth (doors, windows). */
  overall_width?: number;
  /** OverallHeight (doors, windows). */
  overall_height?: number;
  /** Attributes only this class has, by name, e.g. `{ NominalDiameter: 0.016, SteelGrade: "B500B" }`. */
  attributes?: { [name: string]: unknown };
  /** Openings to cut (for {@link Building.element}; walls take {@link WallOpening}). */
  openings?: OpeningSpec[] | WallOpening[];
  /** Any other request field. */
  [field: string]: unknown;
}

/** An opening for {@link Building.opening} or {@link ElementFields.openings}. */
export interface OpeningSpec {
  /** The opening's shape. */
  extrusion?: ExtrusionSpec;
  /** The opening's shape, several solids. */
  extrusions?: ExtrusionSpec[];
  /** Where the opening sits. */
  placement?: Placement;
  /** Name of the opening. */
  name?: string;
  /** What fills it: an element id or an element request with its `class` (e.g. `IfcDoor`). */
  fill?: number | ({ class: string } & ElementFields);
}

/** A door, window or plain opening in a wall. */
export interface WallOpening {
  /** From the wall start to the near edge of the opening. */
  offset: number;
  /** Width along the wall. */
  width: number;
  /** Height. */
  height: number;
  /** Height above the wall base; 0 (default) makes a door, more makes a window. */
  sill?: number;
  /** What to make; default from `sill`. */
  kind?: "door" | "window" | "opening";
  /** Name of the door or window. */
  name?: string;
  /** `false` for an empty opening, or fields of the door/window. */
  fill?: false | ElementFields;
  /** Material of the door/window. */
  material?: string;
  /** Color of the door/window. */
  color?: Color;
  /** Thickness of the door/window panel. */
  panel?: number;
}

/** Options of {@link Building.wall}. */
export interface WallOptions extends ElementFields {
  /** Height of the wall base above the storey. */
  base?: number;
  /** Sets Pset_WallCommon.IsExternal. */
  external?: boolean;
  /** Sets Pset_WallCommon.LoadBearing. */
  load_bearing?: boolean;
  /** Extend the wall past its start point (to meet a corner). */
  extend_start?: number;
  /** Extend the wall past its end point. */
  extend_end?: number;
  /** Doors, windows and openings. */
  openings?: WallOpening[];
}

/** Options of {@link Building.slab}: give `rect` or `outline`. */
export interface SlabOptions extends ElementFields {
  /** Rectangle [x0, y0, x1, y1]. */
  rect?: [number, number, number, number];
  /** Polygon outline. */
  outline?: Point2[];
  /** Holes in the outline. */
  holes?: Point2[][];
  /** Height of the slab top above the storey. */
  elevation?: number;
  /** IFC class instead of IfcSlab, e.g. `"IfcRoof"`, `"IfcCovering"`. */
  class?: string;
}

/** Options of {@link Building.space}: give `rect` or `outline`. */
export interface SpaceOptions extends ElementFields {
  /** Rectangle [x0, y0, x1, y1]. */
  rect?: [number, number, number, number];
  /** Polygon outline. */
  outline?: Point2[];
  /** Height of the floor above the storey. */
  base?: number;
}

/** Options of {@link Building.column}: `width`/`depth` for a rectangle or `diameter` for a circle. */
export interface ColumnOptions extends ElementFields {
  /** Width (x). */
  width?: number;
  /** Depth (y). */
  depth?: number;
  /** Diameter of a round column. */
  diameter?: number;
  /** Height of the base above the storey. */
  base?: number;
  /** Rotation about Z, in degrees. */
  rotation?: number;
}

/** Options of {@link Building.beam}. */
export interface BeamOptions extends ElementFields {
  /** Where the axis sits in the section: center (default), top or bottom. */
  justify?: "center" | "top" | "bottom";
}

/** Options of {@link Writer} and {@link create}. */
export interface WriterOptions {
  /** IFC schema. Default IFC4. */
  schema?: "IFC4" | "IFC2X3" | "IFC4X3";
  /** Length unit of every coordinate and size. Default m. */
  units?: "m" | "cm" | "mm" | "ft" | "in";
  /** Project name. */
  project?: string;
  /** Site name. */
  site?: string;
  /** Building name. */
  building?: string;
  /** Author in the file header and owner history. */
  author?: string;
  /** Organization. */
  organization?: string;
  /** Application name. */
  application?: string;
  /** Application version. */
  application_version?: string;
  /** Timestamp (Unix seconds); fixes the output for reproducible files. */
  timestamp?: number;
  /** Seed for generated GlobalIds; the same seed gives the same ids. */
  seed?: string | number;
  /** Key for GlobalIds derived from element keys. */
  project_key?: string;
  /** Any other option. */
  [k: string]: unknown;
}

/** One operation of {@link create} (`{ op: "wall", ... }`). */
export type WriterOp =
  | ({ op: "storey"; name: string; elevation?: number } & ElementFields)
  | ({ op: "material"; name: string; color?: Color } & Record<string, unknown>)
  | ({ op: "type"; class: string; name?: string } & ElementFields)
  | ({ op: "element"; class: string } & ElementFields)
  | ({ op: "wall"; start: Point2; end: Point2; thickness: number; height: number } & WallOptions)
  | ({ op: "slab"; thickness: number } & SlabOptions)
  | ({ op: "space"; height: number } & SpaceOptions)
  | ({ op: "column"; at: Point2; height: number } & ColumnOptions)
  | ({ op: "beam"; start: Point3; end: Point3; width: number; height: number } & BeamOptions)
  | ({ op: "box"; class: string; min: Point3; max: Point3 } & ElementFields)
  | ({ op: "opening"; host: number | string } & OpeningSpec)
  | { op: "pset"; element: number | string; name: string; properties?: Record<string, unknown>; quantities?: Record<string, unknown> };

/** One operation of {@link edit}: a {@link WriterOp} or an editor operation. */
export type EditOp =
  | WriterOp
  | { op: "set_attribute"; id: number | string; attribute?: string | number; value?: unknown; attributes?: Record<string, unknown> }
  | { op: "set_property"; element: number | string; pset: string; name?: string; value?: unknown; properties?: Record<string, unknown> }
  | { op: "set_quantity"; element: number | string; qto: string; name?: string; value?: number | null; kind?: QuantityKind; quantities?: Record<string, unknown> }
  | { op: "set_material"; element?: number | string; elements?: (number | string)[]; material?: string | number | null; category?: string; remove?: boolean }
  | { op: "set_map_position"; crs: string; east: number; north: number; height?: number; rotation?: number }
  | { op: "remove_unused" }
  | { op: "delete_element"; id?: number | string; ids?: (number | string)[] };

/** Kind of an IFC quantity. */
export type QuantityKind = "length" | "area" | "volume" | "count" | "weight" | "time";

// ---------------------------------------------------------------- objects

/** An iterator over a native stream; it is freed at the end, when breaking out of a loop (or `return()`),
 *  on dispose (`using`), or when it is garbage-collected. */
export interface RecordIterator<T> extends IterableIterator<T>, Disposable { return(): IteratorResult<T> }

/** A native object (model, writer or editor). Close it, or use `using` (it is Disposable); an object
 *  that is never closed is freed when it is garbage-collected (on Node; not under Bun). */
export declare class Handle implements Disposable {
  /** The object's description, as returned when it was opened. */
  readonly description: any;
  /** Any operation by name; returns the JSON reply and binary output. */
  callRaw(op: string, args?: object, data?: ArrayBufferView | ArrayBuffer): { json: any; bin: Buffer };
  /** Any operation by name (see docs/ABI.md); returns the JSON reply. */
  call(op: string, args?: object, data?: ArrayBufferView | ArrayBuffer): any;
  /** A streaming operation by name; returns a lazy iterator of JSON records. */
  stream(op: string, args?: object, data?: ArrayBufferView | ArrayBuffer): RecordIterator<any>;
  /** A streaming operation with binary output per record. */
  streamRaw(op: string, args?: object, data?: ArrayBufferView | ArrayBuffer): RecordIterator<{ json: any; bin: Buffer }>;
  /** Frees the native object; later calls throw `IfcError("closed")`. */
  close(): void;
  [Symbol.dispose](): void;
}

/** A read-only IFC model, memory-mapped. */
export declare class Model extends Handle {
  /** Opens an IFC file (STEP, `.ifc`); throws {@link IfcError} when it cannot be read. */
  constructor(path: string);
  /** Schema, entity count, file size and the number of entities of each IFC type. */
  info(): ModelInfo;
  /**
   * `[east, north, height]` of each point `[x, y, z]` of the model, in metres; throws when the file does not say where
   * it is on the map.
   */
  toMap(points: Point3[]): Point3[];
  /** Counts elements; answered from the index when there are no filters. */
  count(q?: Query): number;
  /** Raw entities by STEP id; a missing id gives null. */
  get(ids: Iterable<number>): (EntityRecord | null)[];
  /** One entity by STEP id (`#12` is 12), or null when there is none. */
  getEntity(id: number): EntityRecord | null;
  /** Elements (products with a GlobalId) as a lazy iterator; nothing is held in memory. */
  elements(q?: ElementsQuery): RecordIterator<ElementRecord>;
  /** Every entity of one IFC type (e.g. `"IfcCartesianPoint"`), or all, as a lazy iterator. */
  entities(type?: string): RecordIterator<EntityRecord>;
  /** Counts (and sums) elements grouped by fields, like SQL `GROUP BY`. */
  group(q: GroupQuery): GroupResult;
  /** The spatial structure: project, site, building, storeys, spaces and the elements in them; one root per IfcProject. */
  tree(): TreeNode[];
  /** The project's units, and the unit of each property field that has one: the unit named on the
   *  property, else the project's unit of the value's kind. `fields` are `"Pset.Property"` names. */
  units(fields?: Iterable<string>): UnitsResult;
  /** Clash detection in this model; `name` is its name in the report (default: the file name without `.ifc`). */
  clash(tests: ClashTest[], name?: string | null): ClashReport;
  /**
   * Converts this model to another format, written to `output` (its extension gives the format unless
   * `options.format`): tables (.csv .tsv .json .ndjson .xlsx .sqlite .parquet .duckdb), a Primavera P6
   * schedule (.xer) or 3D (.obj .stl .glb .gltf .usda). The file appears only when complete.
   */
  convert(output: string, options?: ConvertOptions): ConvertReport;
  /** Converts this model to bytes in memory (every format but obj and duckdb). */
  convertBytes(format: string, options?: ConvertOptions): { data: Buffer; report: ConvertReport };
  /**
   * Checks this model's data against rules: formulas over attributes, properties and relations.
   * A rule that does not compile throws `IfcError("bad_request")`.
   */
  validate(rules: ValidationRules, options?: ValidateOptions & { format?: "json" }): ValidationReport;
  validate(rules: ValidationRules, options: ValidateOptions & { format: "csv" | "text" }): ValidationText;
  /** The value of a formula on each element of `types` / `where` (or once, for a model formula). */
  evaluate(formula: string, options?: { types?: string | string[]; where?: string | string[]; limit?: number }): EvaluatedValue[];
}

/**
 * Building operations shared by {@link Writer} and {@link Editor}. Lengths are in the file's units; heights (base,
 * elevation, sill, the z of beam/box) are relative to the storey; an operation goes to the last storey added unless
 * its options name another.
 */
export declare class Building extends Handle {
  /** Adds a storey; returns its id. Later operations go to it. */
  storey(name: string, elevation?: number, opts?: ElementFields): number;
  /** Adds a material; returns its id (refer to it by name or id in `material`). */
  material(name: string, color?: Color, opts?: Record<string, unknown>): number;
  /** Adds an element type, e.g. `type("IfcWallType", "W200")`; returns its id. */
  type(ifcClass: string, name?: string, opts?: ElementFields): number;
  /** A triangle mesh from flat x,y,z positions and 0-based indices; returns the geometry item for `items`. */
  mesh(positions: Iterable<number>, indices: Iterable<number>, color?: Color): number;
  /** An extruded profile; returns the geometry item for `items`. */
  extrusion(profile: Profile, depth: number, opts?: { position?: Placement; direction?: Point3; color?: Color }): number;
  /** Any element in world coordinates (items, extrusions, placement, openings, ...). */
  element(ifcClass: string, opts?: ElementFields): ElementResult;
  /** Cuts an opening into `host`; `fill` is an element id or an element request. */
  opening(host: number, opts: OpeningSpec): OpeningRef;
  /** Adds a property set and/or quantity set to an element (id or GlobalId); returns the set's id. */
  pset(element: number | string, name: string, sets: { properties?: Record<string, unknown>; quantities?: Record<string, unknown> }): number | null;
  /** A straight wall from `start` to `end`, with doors and windows in `opts.openings`. */
  wall(start: Point2, end: Point2, thickness: number, height: number, opts?: WallOptions): ElementResult;
  /** A slab (or roof, covering, ...) from `opts.rect` or `opts.outline`. */
  slab(thickness: number, opts: SlabOptions): ElementResult;
  /** A space (room) from `opts.rect` or `opts.outline`. */
  space(height: number, opts: SpaceOptions): ElementResult;
  /** A column at `at`: rectangular (`width`, `depth`) or round (`diameter`). */
  column(at: Point2, height: number, opts: ColumnOptions): ElementResult;
  /** A beam along `start` → `end` with a `width` × `height` section. */
  beam(start: Point3, end: Point3, width: number, height: number, opts?: BeamOptions): ElementResult;
  /** Any element as an axis-aligned box from `min` to `max`. */
  box(ifcClass: string, min: Point3, max: Point3, opts?: ElementFields): ElementResult;
}

/**
 * Creates an IFC file. Every method writes at once; {@link finish} (or close) completes the file.
 *
 * ```js
 * const w = new Writer("flat.ifc", { units: "mm" });
 * w.storey("Level 1", 0);
 * w.wall([0, 0], [6000, 0], 200, 3000, { openings: [{ offset: 1000, width: 900, height: 2100 }] });
 * w.close();
 * ```
 */
export declare class Writer extends Building {
  /** Starts a new file at `path`. */
  constructor(path: string, options?: WriterOptions);
  /** The summary once the file is finished, else null. */
  summary: WriteSummary | null;
  /** Completes the file; returns counts and warnings. Calling it again returns the same summary. */
  finish(): WriteSummary;
  /** Finishes the file if needed and frees the writer; throws `IfcError` when finishing fails
   *  (the writer is freed either way). */
  close(): void;
}

/**
 * Edits an existing IFC file. Edits stay in an overlay on the memory-mapped original until {@link save};
 * untouched entities are copied byte for byte. Elements are ids or GlobalIds. close() without save() discards edits.
 */
export declare class Editor extends Building {
  /** Opens `path` for editing. */
  constructor(path: string);
  /** Sets one attribute: `Name`, `Description`, `ObjectType`, `Tag`, `LongName`, `PredefinedType`, ... or an index. */
  setAttribute(id: number | string, attribute: string | number, value: unknown): AttributeResult;
  /** Sets several attributes by name. */
  setAttributes(id: number | string, attributes: Record<string, unknown>): AttributeResult;
  /** Changes or adds a property (the set is created when missing); null removes it. */
  setProperty(element: number | string, pset: string, name: string, value: unknown): PsetResult;
  /** Changes or adds several properties of one set. */
  setProperties(element: number | string, pset: string, properties: Record<string, unknown>): PsetResult;
  /** Changes or adds a quantity; `kind` is needed when the quantity is new and its name is not a known one. */
  setQuantity(element: number | string, qto: string, name: string, value: number | null, kind?: QuantityKind): QtoResult;
  /** Changes or adds several quantities of one set. */
  setQuantities(element: number | string, qto: string, quantities: Record<string, unknown>): QtoResult;
  /**
   * Gives elements or types a material, in place of the one they had: a name (added when the file has
   * none of that name), the id of a material or layer set, or null to take it off.
   */
  setMaterial(elements: number | string | (number | string)[], material: string | number | null, category?: string): MaterialResult;
  /**
   * Says where the model is on the map, in place of what the file said: the origin in metres, and the angle from
   * east to the model's x axis, counter-clockwise, in degrees. No coordinate of the model changes.
   */
  setMapPosition(crs: string, place: { east: number; north: number; height?: number; rotation?: number }): { ids: number[]; crs: string };
  /** Removes shapes, profiles, placements and styles that nothing uses, such as those of deleted elements. */
  removeUnused(): { removed: number; types: Record<string, number> };
  /** Deletes elements with their openings, fillings and parts. */
  delete(ids: number | string | (number | string)[]): DeleteResult;
  /** Raw entities by STEP id, edits included; a missing id gives null. */
  get(ids: Iterable<number>): (EntityRecord | null)[];
  /** One entity by STEP id, edits included, or null. */
  getEntity(id: number): EntityRecord | null;
  /** What has changed so far. */
  status(): EditorStatus;
  /** Writes to `path`, or atomically over the opened file when omitted. */
  save(path?: string | null, options?: { overwrite?: boolean }): SaveResult;
}

/** Opens an IFC file; same as `new Model(path)`. */
export declare function open(path: string): Model;

/** Binary data an IFC model can be read from. */
export type BinaryInput = ArrayBufferView | ArrayBuffer;

/** Options of {@link openBytes} and {@link openStream}. */
export interface OpenStreamOptions {
  /** Bytes expected, when known (e.g. Content-Length): memory is reserved once. */
  size?: number;
  /** What `description.path` shows, e.g. the object's URL. */
  name?: string;
}

/**
 * Opens an IFC model held in memory (plain or gzip), with no file on disk.
 * @throws {IfcError} code "ifc" when the bytes are not an IFC file.
 */
export declare function openBytes(data: BinaryInput, options?: Omit<OpenStreamOptions, "size">): Model;

/**
 * Opens an IFC model from a stream, piece by piece (plain or gzip): a Node Readable, a web
 * ReadableStream (`fetch(url).then(r => r.body)`), the S3 SDK's `Body`, Azure's
 * `readableStreamBody`, or any (async) iterable of Buffers / Uint8Arrays. Only one piece is
 * held in JavaScript at a time.
 * @throws {IfcError} code "ifc" when the data is not an IFC file or the gzip data is cut short.
 */
export declare function openStream(
  source: AsyncIterable<BinaryInput> | Iterable<BinaryInput> | ReadableStream<Uint8Array>,
  options?: OpenStreamOptions,
): Promise<Model>;
/** Edits a file in one call; nothing is written when an operation fails. Saves in place unless `options.output`. */
export declare function edit(path: string, ops: EditOp[], options?: { output?: string; overwrite?: boolean }): EditResult;
/** Reply of {@link merge}. */
export interface MergeResult {
  path: string;
  bytes: number;
  entities: number;
  /** Per file: its entities, the places it shares with an earlier file, and what was changed. */
  models: { path: string; entities: number; joined: { type: string; name: string }[]; new_guids: number; converted: boolean; moved: boolean }[];
  warnings: string[];
}
/**
 * Puts several IFC files of one schema into one: the first with all objects of the others, in its units. Sites, buildings
 * and storeys of the same name are one unless `join` is false; models that all say where they are on the map are moved to
 * their places unless `coordinates` is `"model"`.
 */
export declare function merge(files: string[], output: string, options?: { join?: boolean; coordinates?: "map" | "model"; overwrite?: boolean }): MergeResult;
/** Writes a whole IFC file in one call. The file appears only when every operation succeeded. */
export declare function create(path: string, ops: WriterOp[], options?: WriterOptions): CreateResult;
/**
 * Clash detection across files: opens `models` and runs `tests` on them together. Give names when the same file
 * is passed twice (two models with the same name throw `IfcError("bad_request")`).
 */
export declare function clash(models: Iterable<ClashModel>, tests: ClashTest[], options?: {
  /** `"map"` (default): by the places of the files on the map, when all have one; `"model"`: in their own coordinates. */
  coordinates?: "map" | "model";
}): ClashReport;
/** Converts the IFC file `path` to `output` without keeping it open (see {@link Model.convert}). */
export declare function convert(path: string, output: string, options?: ConvertOptions): ConvertReport;
/** The formats {@link convert} writes. */
export declare function convertFormats(): ConvertFormat[];
/** Checks the IFC file `path` against rules without keeping it open (see {@link Model.validate}). */
export declare function validate(path: string, rules: ValidationRules, options?: ValidateOptions & { format?: "json" }): ValidationReport;
export declare function validate(path: string, rules: ValidationRules, options: ValidateOptions & { format: "csv" | "text" }): ValidationText;
/** Compiles a validation formula without a model; with no formula, every function name. */
export declare function checkFormula(formula: string): FormulaCheck;
export declare function checkFormula(): { functions: string[] };
/** A stateless operation by name, e.g. `call("version")`. */
export declare function call(op: string, args?: object, data?: ArrayBufferView | ArrayBuffer): any;
/** Library version and the operations it supports. */
export declare function version(): VersionInfo;
/**
 * Changes where the library's log records go, for the whole process; with no option it only reports.
 * `file: null` stops writing to a file; an option left out keeps its value. The environment
 * variables `IFCNEXT_LOG` and `IFCNEXT_LOG_FILE` set the same at start-up.
 * @throws {IfcError} code "bad_request" for a bad level, "io" when the file cannot be opened (nothing changes).
 */
export declare function setLog(options?: LogOptions): LogConfig;
/**
 * The log records after sequence number `since` (default 0: every record kept, the last 500), oldest first.
 * To follow the log, pass the `seq` of the last record seen (or of {@link setLog}).
 */
export declare function logRecords(since?: number): LogRecord[];
/**
 * The diagnostics report: version, platform, build, log configuration, names of the environment variables
 * set, the last `recent` log records (default 200, at most 500) and the last error.
 * Attach it to bug reports: it contains no model contents or secrets.
 */
export declare function diagnostics(recent?: number): DiagnosticsReport;
