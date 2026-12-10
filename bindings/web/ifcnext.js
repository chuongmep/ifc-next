// ifcnext for the browser: open an .ifc and get render-ready geometry,
// properties and queries, straight from the file. No server, no conversion.
//
//   import { load } from "./ifcnext.js";
//   const ifc = await load();                       // fetches ./ifcnext.wasm
//   const model = ifc.open(await file.arrayBuffer());
//   const geo = model.meshes();                     // typed arrays for WebGL
//   model.properties(geo.products[0].id);           // attributes + property sets
//   model.count({ types: ["IfcWall"] });
//   model.close();
//
// Build ifcnext.wasm with ./build.ps1 or ./build.sh. Works in browsers, Deno,
// Bun and Node 18+ (pass the bytes: load(fs.readFileSync("ifcnext.wasm"))).

const utf8 = new TextDecoder();
const encode = (s) => new TextEncoder().encode(s);

export class IfcError extends Error {
  constructor(code, message) {
    super(message);
    this.name = "IfcError";
    this.code = code;
  }
}

/** Load the module. `source`: URL, Response, ArrayBuffer/Uint8Array, or WebAssembly.Module. */
export async function load(source = new URL("./ifcnext.wasm", import.meta.url)) {
  let instance;
  if (source instanceof WebAssembly.Module) {
    instance = await WebAssembly.instantiate(source, {});
  } else if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) {
    ({ instance } = await WebAssembly.instantiate(source, {}));
  } else {
    const res = source instanceof Response ? source : await fetch(source);
    if (!res.ok) throw new Error(`cannot load ifcnext.wasm: HTTP ${res.status} ${res.url}`);
    if (WebAssembly.instantiateStreaming && res.headers.get("content-type")?.startsWith("application/wasm")) {
      ({ instance } = await WebAssembly.instantiateStreaming(res, {}));
    } else {
      ({ instance } = await WebAssembly.instantiate(await res.arrayBuffer(), {}));
    }
  }
  return new Ifcnext(instance.exports);
}

export class Ifcnext {
  constructor(exports) {
    this.x = exports;
  }
  /** Copy bytes into module memory; the call that receives them frees them. */
  _put(bytes) {
    // wasm returns usize as a signed i32: `>>> 0` keeps addresses above 2 GB positive
    const ptr = this.x.ifc_alloc(bytes.length) >>> 0;
    new Uint8Array(this.x.memory.buffer, ptr, bytes.length).set(bytes);
    return [ptr, bytes.length];
  }
  /** The result of the last call, copied out of module memory. */
  _result() {
    const ptr = this.x.ifc_result_ptr() >>> 0, len = this.x.ifc_result_len() >>> 0;
    return new Uint8Array(this.x.memory.buffer, ptr, len).slice();
  }
  _check(ok) {
    const out = this._result();
    if (!ok) {
      const e = JSON.parse(utf8.decode(out)).error;
      throw new IfcError(e.code, e.message);
    }
    return out;
  }
  /** Open an .ifc from its bytes (ArrayBuffer or Uint8Array). */
  open(bytes) {
    const b = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    const h = this.x.ifc_open(...this._put(b));
    this._check(h !== 0);
    return new IfcModel(this, h);
  }
}

export class IfcModel {
  constructor(lib, handle) {
    this.lib = lib;
    this.h = handle;
  }
  _json(ok) {
    return JSON.parse(utf8.decode(this.lib._check(ok)));
  }
  _call(op, args = {}) {
    const lib = this.lib;
    return this._json(lib.x.ifc_call(this.h, ...lib._put(encode(JSON.stringify({ ...args, op })))));
  }
  /** Schema, header and entity counts by type. */
  info() { return this._call("info"); }
  /** `{count}` of elements: `{types?, where?}` as in the HTTP API. */
  count(q = {}) { return this._call("count", q); }
  /** Counts (and sums) grouped by attributes or properties: `{types?, where?, by, sum?}`. */
  group(q) { return this._call("group", q); }
  /** Raw entities by STEP id. */
  get(ids) { return this._call("get", { ids: [].concat(ids) }); }
  /** `{entity, properties}` of one product: its attributes and its property sets. */
  properties(id) {
    return this._json(this.lib.x.ifc_properties(this.h, id));
  }
  /**
   * Tessellate the model. `opts`: `{types?, exclude?, center?: true}`.
   * Returns `{offset, products, errors, batches}`; `batches[0]` is opaque,
   * `batches[1]` transparent, each `{positions: Float32Array (x,y,z metres, Y up),
   * colors: Uint8Array (r,g,b,a), indices: Uint32Array}`. A product's
   * `ranges` are `[batch, firstVertex, vertexCount, firstTriangle, triangleCount]`.
   */
  meshes(opts = {}) {
    const lib = this.lib;
    const buf = lib._check(lib.x.ifc_meshes(this.h, ...lib._put(encode(JSON.stringify(opts)))));
    const n = new DataView(buf.buffer).getUint32(0, true);
    const head = JSON.parse(utf8.decode(buf.subarray(4, 4 + n)));
    const data = (4 + n + 3) & ~3;
    const batches = head.batches.map((b) => ({
      positions: new Float32Array(buf.buffer, data + b.position, b.vertices * 3),
      colors: new Uint8Array(buf.buffer, data + b.color, b.vertices * 4),
      indices: new Uint32Array(buf.buffer, data + b.index, b.triangles * 3),
    }));
    return { offset: head.offset, products: head.products, errors: head.errors, batches };
  }
  /** Free the model (its file bytes and caches). */
  close() {
    if (this.h) this.lib.x.ifc_close(this.h);
    this.h = 0;
  }
}
