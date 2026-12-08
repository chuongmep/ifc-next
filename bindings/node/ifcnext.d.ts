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

export declare function open(path: string): Model;
export declare function call(op: string, args?: object, data?: Uint8Array): any;
export declare function version(): { abi: number; version: string; objects: string[]; [k: string]: unknown };
