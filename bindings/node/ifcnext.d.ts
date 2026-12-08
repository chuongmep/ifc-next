// Types for ifcnext.js (Node/Bun). Records are plain JSON; see docs/ABI.md and docs/CLI.md.
export declare const ABI_VERSION: 1;

export declare class IfcError extends Error {
  /** ABI error code: bad_request, unknown_op, not_implemented, ifc, io, panic, closed */
  code: string;
  detail: string;
}

export interface EntityRecord { id: number; type: string; args: unknown[] }
export interface ElementRecord { id: number; type?: string; guid?: string; name?: string; [field: string]: unknown }
export interface Info { schema: string; entities: number; bytes: number; duplicates: number; types: Record<string, number> }
export interface Query { types?: string[]; where?: string[] }

export interface RecordIterator<T> extends IterableIterator<T> { return(): IteratorResult<T> }

export declare class Handle implements Disposable {
  readonly description: any;
  callRaw(op: string, args?: object, data?: Uint8Array): { json: any; bin: Buffer };
  call(op: string, args?: object, data?: Uint8Array): any;
  stream(op: string, args?: object, data?: Uint8Array): RecordIterator<any>;
  streamRaw(op: string, args?: object, data?: Uint8Array): RecordIterator<{ json: any; bin: Buffer }>;
  close(): void;
  [Symbol.dispose](): void;
}

export declare class Model extends Handle {
  constructor(path: string);
  info(): Info;
  count(q?: Query): number;
  get(ids: Iterable<number>): (EntityRecord | null)[];
  elements(q?: Query & { select?: string[]; limit?: number }): RecordIterator<ElementRecord>;
  entities(type?: string): RecordIterator<EntityRecord>;
}

/** 2D point [x, y] or 3D point [x, y, z], in the writer's length unit. */
export type Point2 = [number, number];
export type Point3 = [number, number, number];
/** "#RRGGBB", "#RRGGBBAA" or [r, g, b(, a)] in 0..1. */
export type Color = string | number[];
export type Profile =
  | { type: "rectangle"; x: number; y: number }
  | { type: "circle"; radius: number }
  | { type: "polygon"; points: Point2[]; holes?: Point2[][] };
export interface Placement { origin?: Point3; x_axis?: Point3; z_axis?: Point3 }
export interface ExtrusionSpec { profile: Profile; depth: number; position?: Placement; direction?: Point3; color?: Color }
/** Fields every element request accepts (see docs/ABI.md, Writer). */
export interface ElementFields {
  name?: string; description?: string; object_type?: string; tag?: string; predefined_type?: string; long_name?: string;
  guid?: string; key?: string; storey?: string | number; type?: string | number; material?: string | number; color?: Color;
  placement?: Placement; items?: number[]; extrusion?: ExtrusionSpec; extrusions?: ExtrusionSpec[];
  psets?: Record<string, Record<string, unknown>>; quantities?: Record<string, Record<string, unknown>>;
  overall_width?: number; overall_height?: number; openings?: OpeningSpec[] | WallOpening[]; [field: string]: unknown;
}
export interface OpeningSpec { extrusion?: ExtrusionSpec; extrusions?: ExtrusionSpec[]; placement?: Placement; name?: string; fill?: number | ({ class: string } & ElementFields) }
export interface WallOpening {
  /** From the wall start to the near edge of the opening. */
  offset: number; width: number; height: number;
  /** 0 (default) makes a door, more makes a window. */
  sill?: number; kind?: "door" | "window" | "opening"; name?: string; fill?: false | ElementFields;
  material?: string; color?: Color; panel?: number;
}
export interface Written { id: number; guid: string; openings?: { id: number; fill?: Written }[] }
export interface WriteSummary {
  entities: number; elements: number; spaces: number; storeys: number; types: number; materials: number;
  items: number; triangles: number; psets: number; openings: number; warnings: string[];
}
export interface WriterOptions {
  schema?: "IFC4" | "IFC2X3"; units?: "m" | "cm" | "mm" | "ft" | "in"; project?: string; site?: string; building?: string;
  author?: string; organization?: string; application?: string; timestamp?: number; seed?: string; [k: string]: unknown;
}

/** Building operations shared by Writer and Editor. */
export declare class Building extends Handle {
  storey(name: string, elevation?: number, opts?: object): number;
  material(name: string, color?: Color, opts?: object): number;
  type(ifcClass: string, name?: string, opts?: object): number;
  mesh(positions: Iterable<number>, indices: Iterable<number>, color?: Color): number;
  extrusion(profile: Profile, depth: number, opts?: { position?: Placement; direction?: Point3; color?: Color }): number;
  element(ifcClass: string, opts?: ElementFields): Written;
  opening(host: number, opts: OpeningSpec): { id: number; fill?: Written };
  pset(element: number | string, name: string, sets: { properties?: object; quantities?: object }): number | null;
  wall(start: Point2, end: Point2, thickness: number, height: number,
       opts?: ElementFields & { base?: number; external?: boolean; load_bearing?: boolean; extend_start?: number; extend_end?: number; openings?: WallOpening[] }): Written;
  slab(thickness: number, opts: ElementFields & { rect?: [number, number, number, number]; outline?: Point2[]; holes?: Point2[][]; elevation?: number; class?: string }): Written;
  space(height: number, opts: ElementFields & { rect?: [number, number, number, number]; outline?: Point2[]; base?: number }): Written;
  column(at: Point2, height: number, opts: ElementFields & { width?: number; depth?: number; diameter?: number; base?: number; rotation?: number }): Written;
  beam(start: Point3, end: Point3, width: number, height: number, opts?: ElementFields & { justify?: "center" | "top" | "bottom" }): Written;
  box(ifcClass: string, min: Point3, max: Point3, opts?: ElementFields): Written;
}

export declare class Writer extends Building {
  constructor(path: string, options?: WriterOptions);
  summary: WriteSummary | null;
  finish(): WriteSummary;
}

/** Edit an existing IFC file; see docs/ABI.md, "Editor". */
export declare class Editor extends Building {
  constructor(path: string);
  setAttribute(id: number | string, attribute: string | number, value: unknown): { id: number; set: Record<string, number> };
  setAttributes(id: number | string, attributes: Record<string, unknown>): { id: number; set: Record<string, number> };
  setProperty(element: number | string, pset: string, name: string, value: unknown): { element: number; pset: number | null; created: boolean };
  setProperties(element: number | string, pset: string, properties: Record<string, unknown>): { element: number; pset: number | null; created: boolean };
  setQuantity(element: number | string, qto: string, name: string, value: number | null, kind?: "length" | "area" | "volume" | "count" | "weight" | "time"): { element: number; qto: number | null; created: boolean };
  setQuantities(element: number | string, qto: string, quantities: Record<string, unknown>): { element: number; qto: number | null; created: boolean };
  delete(ids: number | string | (number | string)[]): { deleted: number[]; relationships: number; property_sets: number; updated: number };
  get(ids: Iterable<number>): (EntityRecord | null)[];
  status(): { path: string; schema: string; entities: number; changed: number; added: number; deleted: number; next_id: number; warnings: string[] };
  save(path?: string | null, options?: { overwrite?: boolean }): { path: string; bytes: number; entities: number; changed: number; added: number; deleted: number };
}

/** Edit a file in one call; nothing is written when an operation fails. */
export declare function edit(path: string, ops: ({ op: string } & Record<string, unknown>)[], options?: { output?: string; overwrite?: boolean }):
  { path: string; saved: Record<string, unknown>; results: unknown[] };

/** Write a whole IFC file in one call. The file appears only when every operation succeeded. */
export declare function create(path: string, ops: ({ op: string } & Record<string, unknown>)[], options?: WriterOptions):
  { summary: WriteSummary; results: unknown[]; path: string };

export declare function open(path: string): Model;
export declare function call(op: string, args?: object, data?: Uint8Array): any;
export declare function version(): { abi: number; version: string; objects: string[]; [k: string]: unknown };
