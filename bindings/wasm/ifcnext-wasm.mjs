// ifcnext in WebAssembly: JS glue over the same 8-function ABI, compiled to wasm32-wasip1.
//
// STATUS: UNTESTED. The wasm32 target is not installed on the machine these bindings
// were written on, and the ABI has no exported allocator yet (see README.md: the host
// must write the request string into wasm memory, which needs `ifcnext_alloc`).
//
//   import { load } from "./ifcnext-wasm.mjs";
//   const ifc = await load("ifcnext.wasm", { preopens: { "/data": "./models" } });
//   const m = ifc.open("/data/model.ifc");
//   console.log(m.info(), [...m.elements({ types: ["IfcWall"] })]);
//   m.close();
//
// Node: uses node:wasi. Browsers: pass a WASI shim as options.wasi (e.g. @bjorn3/browser_wasi_shim).

const END = 1, PANIC = -2;
// scratch memory (allocated once): out-parameter slots [0, OUT_SLOTS), and the by-value
// ifcnext_bytes argument of ifcnext_free at FREE_ARG, so freeing never clobbers a slot
const SCRATCH = 64, OUT_SLOTS = 24, FREE_ARG = 32;

// The bytes of a Uint8Array / any TypedArray / DataView / ArrayBuffer.
function bytesOf(data) {
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  throw new TypeError("ifcnext: binary input must be a TypedArray, DataView or ArrayBuffer");
}

export class IfcError extends Error {
  constructor(code, message) {
    super(`${code}: ${message}`);
    this.code = code;
    this.detail = message;
  }
}

export async function load(wasmPathOrBytes, options = {}) {
  let bytes = wasmPathOrBytes;
  let wasi = options.wasi;
  if (typeof wasmPathOrBytes === "string") {
    const fs = await import("node:fs/promises");
    bytes = await fs.readFile(wasmPathOrBytes);
  }
  if (!wasi) {
    const { WASI } = await import("node:wasi");
    wasi = new WASI({ version: "preview1", args: [], env: {}, preopens: options.preopens || {} });
  }
  const { instance } = await WebAssembly.instantiate(bytes, { wasi_snapshot_preview1: wasi.wasiImport });
  if (wasi.initialize && instance.exports._initialize) wasi.initialize(instance);
  return new Runtime(instance.exports);
}

class Runtime {
  constructor(x) {
    this.x = x;
    if (x.ifcnext_abi_version() !== 1) throw new Error("ifcnext ABI mismatch");
    if (!x.ifcnext_alloc) {
      throw new Error("this ifcnext.wasm does not export ifcnext_alloc; the wasm glue needs it to pass requests (see bindings/wasm/README.md)");
    }
    this.enc = new TextEncoder();
    this.dec = new TextDecoder();
  }
  get mem() { return new DataView(this.x.memory.buffer); }

  // Copy bytes into wasm memory (NUL-terminated when `cstr`); returns [ptr, len].
  put(data, cstr = false) {
    const b = typeof data === "string" ? this.enc.encode(data) : bytesOf(data);
    const n = b.byteLength + (cstr ? 1 : 0);
    const p = this.x.ifcnext_alloc(n);
    const u8 = new Uint8Array(this.x.memory.buffer, p, n);
    u8.set(b);
    if (cstr) u8[b.byteLength] = 0;
    return [p, n];
  }
  release([p, n]) { this.freeBytes(p, n); }
  freeBytes(p, n) {
    // ifcnext_free takes an ifcnext_bytes by value: on wasm32 that is lowered to a pointer
    // to a stack copy, or to (ptr, len) scalars, depending on the C ABI used. Rust's
    // wasm32 C ABI passes small structs indirectly, so we build one in its own scratch slot
    // (FREE_ARG), apart from the out-parameter slots that take() is still reading.
    const s = this.scratchBase() + FREE_ARG;
    this.mem.setUint32(s, p, true);
    this.mem.setUint32(s + 4, n, true);
    this.x.ifcnext_free(s);
  }
  scratchBase() {
    if (!this._scratch) this._scratch = this.x.ifcnext_alloc(SCRATCH);
    return this._scratch;
  }
  // The out-parameter slots, zeroed for the next native call:
  // [0..4) out pointer, [8..16) json bytes, [16..24) bin bytes.
  outSlots() {
    const s = this.scratchBase();
    new Uint8Array(this.x.memory.buffer, s, OUT_SLOTS).fill(0);
    return s;
  }
  // Read an ifcnext_bytes at `at`, copy it out, free it.
  take(at) {
    const p = this.mem.getUint32(at, true), n = this.mem.getUint32(at + 4, true);
    const out = n ? new Uint8Array(this.x.memory.buffer, p, n).slice() : new Uint8Array();
    if (n) this.freeBytes(p, n);
    return out;
  }
  check(st, json) {
    const doc = json.length ? JSON.parse(this.dec.decode(json)) : null;
    if (st < 0) {
      const e = (doc && doc.error) || {};
      throw new IfcError(e.code || (st === PANIC ? "panic" : "error"), e.message || `status ${st}`);
    }
    return doc;
  }
  callRaw(h, op, args, data) {
    const req = this.put(JSON.stringify({ op, ...args }), true);
    let inp = [0, 0];
    try {
      const d = data === undefined || data === null ? null : bytesOf(data);
      if (d && d.byteLength) inp = this.put(d);
      const s = this.outSlots();
      const st = this.x.ifcnext_call(h, req[0], inp[0], inp[1], s + 8, s + 16);
      // read both slots before freeing anything (freeing uses its own scratch slot)
      const json = this.take(s + 8), bin = this.take(s + 16);
      return { json: this.check(st, json), bin };
    } finally {
      this.release(req);
      if (inp[1]) this.release(inp);
    }
  }
  open(path) {
    const req = this.put(JSON.stringify({ op: "open", path }), true);
    let st, h, json;
    try {
      const s = this.outSlots();
      st = this.x.ifcnext_new(req[0], s, s + 8);
      h = this.mem.getUint32(s, true);
      json = this.take(s + 8);
    } finally {
      this.release(req); // also when the open fails
    }
    const desc = this.check(st, json);
    return new Model(this, h, desc);
  }
  *streamOp(h, op, args) {
    const req = this.put(JSON.stringify({ op, ...args }), true);
    let st, sp, json;
    try {
      const s = this.outSlots();
      st = this.x.ifcnext_stream(h, req[0], 0, 0, s, s + 8);
      sp = this.mem.getUint32(s, true);
      json = this.take(s + 8);
    } finally {
      this.release(req);
    }
    this.check(st, json);
    try {
      for (;;) {
        // other calls may use the slots between two records: take them again each time
        const t = this.outSlots();
        const r = this.x.ifcnext_next(sp, t + 8, t + 16);
        const rec = this.take(t + 8);
        this.take(t + 16);
        if (r === END) return;
        yield this.check(r, rec);
      }
    } finally {
      this.x.ifcnext_stream_close(sp);
    }
  }
  version() { return this.callRaw(0, "version", {}).json; }
  /** Clash detection across files (WASI paths, or { path, name }); tests as in Model.clash. */
  clash(models, tests) { return this.callRaw(0, "clash", { models: Array.from(models), tests }).json; }
  /** Convert the IFC file `path` to `output` (WASI paths); `options` as in Model.convert. The report. */
  convert(path, output, options = {}) { return this.callRaw(0, "convert", { ...options, path, output }).json; }
  /** Run rules on the IFC file `path` (a WASI path); `rules` and `options` as in Model.validate. The report. */
  validate(path, rules, options = {}) { return this.callRaw(0, "validate", { ...options, path, rules }).json; }
  /** Compile a validation formula: {ok, fields} or {ok: false, problem}; with none, {functions}. */
  checkFormula(formula) { return this.callRaw(0, "validate_check", formula === undefined ? {} : { formula }).json; }
  /** The formats convert writes: [{name, extensions, kind, multi_table, bytes, description}]. */
  convertFormats() { return this.callRaw(0, "convert", { formats: true }).json.formats; }
}

class Model {
  constructor(rt, h, description) { this.rt = rt; this.h = h; this.description = description; }
  call(op, args = {}, data) { return this.rt.callRaw(this.h, op, args, data).json; }
  stream(op, args = {}) { return this.rt.streamOp(this.h, op, args); }
  info() { return this.call("info"); }
  count(q = {}) { return this.call("count", q).count; }
  get(ids) { return this.call("get", { ids }); }
  elements(q = {}) { return this.stream("elements", q); }
  entities(type) { return this.stream("entities", { type }); }
  getEntity(id) { return this.get([id])[0]; }
  group(q) { return this.call("group", q); }
  tree() { return this.call("tree"); }
  /** Clash detection in this model; `name` is its name in the report (default: the file name without .ifc). */
  clash(tests, name = null) { return this.call("clash", name === null || name === undefined ? { tests } : { tests, name }); }
  /** Check the data against rules: a list (strings "IfcDoor: FORMULA" or {types, if, check, message, severity}), {name, rules} or text; options {max_failures, only, severity, values}. */
  validate(rules, options = {}) { return this.call("validate", { ...options, rules }); }
  /** The value of a formula on each element of {types?, where?, limit?}. */
  evaluate(formula, q = {}) { return this.call("evaluate", { ...q, formula }); }
  /** Convert to `output` (a WASI path; its extension gives the format); the report. */
  convert(output, options = {}) { return this.call("convert", { ...options, output }); }
  /** Convert in memory (every format but obj and duckdb): `{data, report}`. */
  convertBytes(format, options = {}) {
    const { output: _ignored, ...rest } = options;
    const r = this.rt.callRaw(this.h, "convert", { ...rest, format });
    return { data: r.bin, report: r.json };
  }
  close() { if (this.h) { this.rt.x.ifcnext_close(this.h); this.h = 0; } }
}
