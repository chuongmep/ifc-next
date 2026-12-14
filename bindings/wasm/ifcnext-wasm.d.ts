// Types for ifcnext-wasm.mjs. Replies have the same shapes as the Node binding's (bindings/node/ifcnext.d.ts).
import type {
  ClashModel, ClashReport, ClashTest, ElementRecord, ElementsQuery, EntityRecord, GroupQuery, GroupResult, ModelInfo,
  Query, VersionInfo,
} from "../node/ifcnext";
export type * from "../node/ifcnext";

/** Thrown by every operation that fails. */
export declare class IfcError extends Error {
  /** Machine-readable code: `bad_request`, `unknown_op`, `ifc`, `io`, `panic`, ... */
  code: string;
  /** Human-readable detail. */
  detail: string;
}

/** Options of {@link load}. */
export interface LoadOptions {
  /** Node: directories the module may read, e.g. `{ "/data": "./models" }`. */
  preopens?: Record<string, string>;
  /** Browsers: a WASI implementation (e.g. from `@bjorn3/browser_wasi_shim`). Default: `node:wasi`. */
  wasi?: { wasiImport: object; initialize?(instance: WebAssembly.Instance): void };
}

/** A loaded ifcnext.wasm module. */
export interface Runtime {
  /** Opens an IFC file by its WASI path (inside a preopened directory). */
  open(path: string): Model;
  /** Library version and the operations it supports. */
  version(): VersionInfo;
  /**
   * Clash detection across files (WASI paths inside a preopened directory, or `{ path, name }`): opens `models` and
   * runs `tests` on them together. Give names when the same file is passed twice.
   */
  clash(models: Iterable<ClashModel>, tests: ClashTest[]): ClashReport;
  /** Converts the IFC file `path` to `output` (WASI paths); `options` as in `Model.convert`. */
  convert(path: string, output: string, options?: ConvertOptions): ConvertReport;
  /** The formats `convert` writes. */
  convertFormats(): ConvertFormat[];
  /** Runs `rules` on the IFC file `path` (a WASI path). */
  validate(path: string, rules: ValidationRules, options?: ValidateOptions): ValidationReport;
  /** Compiles a validation formula without a model; with none, the function names. */
  checkFormula(formula?: string): FormulaCheck;
}

/**
 * Options of a conversion (the fields of the `convert` operation, see docs/ABI.md): `format` (else the output's
 * extension), `overwrite`, `types`, `where`, `tables`, `wide`, `select`, `properties`, `activities`, `exclude`,
 * `openings`, `y_up`, `center`, ...
 */
export interface ConvertOptions {
  format?: string;
  overwrite?: boolean;
  types?: string[];
  where?: string[];
  tables?: ("elements" | "properties" | "tree" | "model")[];
  wide?: boolean;
  select?: string[];
  activities?: "tasks" | "elements";
  y_up?: boolean;
  center?: boolean;
  [field: string]: unknown;
}

/** Reply of a conversion. */
export interface ConvertReport {
  format: string;
  /** Files written, main file first (empty in memory). */
  files: string[];
  bytes: number;
  tables: { name: string; rows: number; columns: number }[];
  /** 3D formats: what was written; null for the others. */
  /** 3D formats only (absent for the others). */
  geometry?: { products: number; triangles: number; failed: number; warnings: number; errors: { id: number; error: string }[] };
  warnings: string[];
  seconds: number;
}

/** A format `convert` writes. */
export interface ConvertFormat {
  name: string;
  extensions: string[];
  kind: "data" | "schedule" | "geometry";
  multi_table: boolean;
  /** Whether `Model.convertBytes` can make it. */
  bytes: boolean;
  description: string;
}

/** A read-only IFC model. */
export interface Model {
  /** The object's description, as returned when it was opened. */
  readonly description: any;
  /** Any operation by name (see docs/ABI.md); returns the JSON reply. */
  call(op: string, args?: object, data?: Uint8Array): any;
  /** A streaming operation by name; returns a lazy generator of JSON records. */
  stream(op: string, args?: object): Generator<any, void, undefined>;
  /** Schema, entity count, file size and the number of entities of each IFC type. */
  info(): ModelInfo;
  /** Counts elements; answered from the index when there are no filters. */
  count(q?: Query): number;
  /** Raw entities by STEP id; a missing id gives null. */
  get(ids: number[]): (EntityRecord | null)[];
  /** One entity by STEP id (`#12` is 12), or null when there is none. */
  getEntity(id: number): EntityRecord | null;
  /** Elements (products with a GlobalId) as a lazy generator. */
  elements(q?: ElementsQuery): Generator<ElementRecord, void, undefined>;
  /** Every entity of one IFC type (or all) as a lazy generator. */
  entities(type?: string): Generator<EntityRecord, void, undefined>;
  /** Counts (and sums) elements grouped by fields, like SQL `GROUP BY`. */
  group(q: GroupQuery): GroupResult;
  /** The spatial structure: one root per IfcProject, each node `{id, type, name, guid, children}`. */
  tree(): { id: number; type: string; name: string; guid: string; children: unknown[] }[];
  /** Clash detection in this model; `name` is its name in the report (default: the file name without `.ifc`). */
  clash(tests: ClashTest[], name?: string | null): ClashReport;
  /** Checks the data against rules (formulas over attributes, properties and relations). */
  validate(rules: ValidationRules, options?: ValidateOptions): ValidationReport;
  /** The value of a formula on each element of `q` (or once, for a model formula). */
  evaluate(formula: string, q?: { types?: string[] | string; where?: string[] | string; limit?: number }): { formula: string; values: FormulaValue[] };
  /** Converts to `output` (a WASI path; its extension gives the format unless `options.format` is set). */
  convert(output: string, options?: ConvertOptions): ConvertReport;
  /** Converts in memory (every format but obj and duckdb). */
  convertBytes(format: string, options?: ConvertOptions): { data: Uint8Array; report: ConvertReport };
  /** Frees the native object. */
  close(): void;
}

/** Instantiates ifcnext.wasm from a path (Node) or its bytes. */
export declare function load(wasmPathOrBytes: string | BufferSource, options?: LoadOptions): Promise<Runtime>;

/** One validation rule: `"IfcDoor, IfcWindow: FORMULA"` or an object. */
export type ValidationRule =
  | string
  | {
      id?: string;
      name?: string;
      description?: string;
      severity?: "error" | "warning" | "info";
      /** "elements" (default) or "model" (runs once). */
      scope?: "elements" | "model";
      types?: string[] | string;
      where?: string[] | string;
      /** The rule applies only where this formula is true. */
      if?: string;
      check: string;
      /** Text with `{FORMULA}` parts, e.g. `"{[Name]} has no mark"`. */
      message?: string;
      tags?: string[];
      enabled?: boolean;
    };

/** Rules: a list, a rule set `{name, rules}`, or text (JSON, an IDS file, a CSV check table, or one formula per line). */
export type ValidationRules = ValidationRule[] | { schema_version?: 1; name?: string; description?: string; severity?: string; rules: ValidationRule[] } | string;

export interface ValidateOptions {
  /** Failures listed per rule (all are counted). */
  max_failures?: number;
  /** `false`: leave out the values each failing check read. */
  values?: boolean;
  /** Only these STEP ids. */
  ids?: (number | string)[];
  /** Only these rule ids. */
  only?: string[];
  /** The least severe rules to run. */
  severity?: "error" | "warning" | "info";
  /** "json" (default), or "csv" / "text": `{ok, text}`. */
  format?: "json" | "csv" | "text";
}

export interface ValidationFailure {
  id: number;
  guid?: string;
  type: string;
  name?: string;
  result: "fail" | "missing" | "error";
  message: string;
  values?: Record<string, unknown>;
}

export interface RuleResult {
  id: string;
  name: string;
  severity: "error" | "warning" | "info";
  status: "passed" | "failed" | "error" | "empty" | "not_applicable";
  scope: number;
  applicable: number;
  passed: number;
  failed: number;
  missing: number;
  errors: number;
  failures: ValidationFailure[];
  truncated: boolean;
  fields_without_value: string[];
  [key: string]: unknown;
}

export interface ValidationReport {
  name: string;
  schema: string;
  ok: boolean;
  elements: number;
  ms: number;
  summary: Record<string, unknown>;
  rules: RuleResult[];
}

export interface FormulaValue {
  id: number;
  type: string;
  name: string | null;
  value?: unknown;
  error?: string;
}

export type FormulaCheck =
  | { ok: true; fields: string[] }
  | { ok: false; problem: { message: string; line?: number; column?: number; snippet?: string } }
  | { functions: string[] };
