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
  /** Frees the native object. */
  close(): void;
}

/** Instantiates ifcnext.wasm from a path (Node) or its bytes. */
export declare function load(wasmPathOrBytes: string | BufferSource, options?: LoadOptions): Promise<Runtime>;
