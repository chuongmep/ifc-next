// ifcnext for Node.js (and Bun) via koffi: no native addon to compile.
//
//   npm install @chuongmep/ifcnext           (the native library for your platform is inside)
//   const ifcnext = require("@chuongmep/ifcnext");
//   const m = ifcnext.open("model.ifc");
//   console.log(m.info().schema, m.count({ types: ["IfcWall"] }));
//   for (const rec of m.elements({ types: ["IfcWall"], select: ["id", "name"] })) console.log(rec);
//   m.close();
//
// Library: IFCNEXT_LIB, else native/<rid>/ in this package (rid: win-x64, linux-arm64,
// linux-musl-x64, osx-arm64, ...), else next to this file; never the current directory.
// Every feature is a JSON op: m.call(op, args) / m.stream(op, args).
// Forgotten close() calls are cleaned up when objects are garbage-collected (Node only; under Bun, close() what you open).
"use strict";

const fs = require("fs");
const path = require("path");
const koffi = require("koffi");

const ABI_VERSION = 1;
const OK = 0, END = 1, PANIC = -2;

class IfcError extends Error {
  constructor(code, message) {
    super(`${code}: ${message}`);
    this.name = "IfcError";
    this.code = code;
    this.detail = message;
  }
}

// True on a musl-based Linux (Alpine, ...), where a glibc build cannot be loaded.
function isMusl() {
  if (process.platform !== "linux") return false;
  try {
    // a glibc process reports its glibc version (musl may also be installed next to glibc)
    if (process.report) {
      const prev = process.report.excludeNetwork;
      process.report.excludeNetwork = true; // skip slow network lookups (Node >= 20)
      let header;
      try { header = process.report.getReport().header; } finally { process.report.excludeNetwork = prev; }
      if (header && header.glibcVersionRuntime) return false;
    }
  } catch { /* fall through to the loader check */ }
  try {
    // musl's dynamic loader is /lib/ld-musl-<arch>.so.1
    return fs.readdirSync("/lib").some((f) => f.startsWith("ld-musl-"));
  } catch {
    return false;
  }
}

// IFCNEXT_LIB, else the packaged native/<rid>/ or a library next to this file. Never a bare
// name: the loader would search the current directory and PATH (DLL planting).
function libPath() {
  if (process.env.IFCNEXT_LIB) return process.env.IFCNEXT_LIB;
  const name = process.platform === "win32" ? "ifcnext.dll" : process.platform === "darwin" ? "libifcnext.dylib" : "libifcnext.so";
  const musl = isMusl();
  const os = process.platform === "win32" ? "win" : process.platform === "darwin" ? "osx" : musl ? "linux-musl" : "linux";
  const rid = `${os}-${process.arch === "arm64" ? "arm64" : "x64"}`;
  const packaged = path.join(__dirname, "native", rid, name);
  if (fs.existsSync(packaged)) return packaged;
  if (musl) {
    // never fall back to a glibc build on musl: it fails with obscure symbol errors
    throw new Error(`ifcnext: no native library for ${rid} (musl Linux, e.g. Alpine) is packaged; build libifcnext.so for musl and set IFCNEXT_LIB to its path`);
  }
  const local = path.join(__dirname, name);
  if (fs.existsSync(local)) return local;
  throw new Error(`ifcnext: native library not found (looked for ${packaged} and ${local}); set IFCNEXT_LIB to its path`);
}

const lib = koffi.load(libPath());
const Bytes = koffi.struct("ifcnext_bytes", { ptr: "uint8_t *", len: "size_t" });
const HandleT = koffi.opaque("ifcnext_handle");
const StreamT = koffi.opaque("ifcnext_stream");
const f = {
  abi: lib.func("uint32_t ifcnext_abi_version()"),
  new_: lib.func("int32_t ifcnext_new(const char *req, _Out_ ifcnext_handle **out, _Out_ ifcnext_bytes *json)"),
  call: lib.func("int32_t ifcnext_call(ifcnext_handle *h, const char *req, const uint8_t *inp, size_t len, _Out_ ifcnext_bytes *json, _Out_ ifcnext_bytes *bin)"),
  stream: lib.func("int32_t ifcnext_stream(ifcnext_handle *h, const char *req, const uint8_t *inp, size_t len, _Out_ ifcnext_stream **out, _Out_ ifcnext_bytes *json)"),
  next: lib.func("int32_t ifcnext_next(ifcnext_stream *s, _Out_ ifcnext_bytes *json, _Out_ ifcnext_bytes *bin)"),
  streamClose: lib.func("void ifcnext_stream_close(ifcnext_stream *s)"),
  close: lib.func("void ifcnext_close(ifcnext_handle *h)"),
  free: lib.func("void ifcnext_free(ifcnext_bytes b)"),
};
if (f.abi() !== ABI_VERSION) throw new Error(`ifcnext ABI ${f.abi()} loaded, binding expects ${ABI_VERSION}`);

// Copy a returned buffer into a Node Buffer and free it.
function take(b) {
  const n = Number(b.len);
  const out = b.ptr && n ? Buffer.from(koffi.decode(b.ptr, "uint8_t", n)) : Buffer.alloc(0);
  f.free(b);
  return out;
}

function check(status, json) {
  const doc = json.length ? JSON.parse(json.toString("utf8")) : null;
  if (status < 0) {
    const e = (doc && doc.error) || {};
    throw new IfcError(e.code || (status === PANIC ? "panic" : "error"), e.message || `status ${status}`);
  }
  return doc;
}

function request(op, args) {
  const r = { op };
  for (const [k, v] of Object.entries(args || {})) if (v !== undefined && v !== null) r[k] = v;
  return JSON.stringify(r);
}

// Binary input: the bytes of a Buffer, any TypedArray, a DataView or an (Shared)ArrayBuffer.
// byteLength, not length: a Float32Array of n floats is 4n bytes.
function input(data) {
  if (data === undefined || data === null) return [null, 0];
  let u8;
  if (ArrayBuffer.isView(data)) u8 = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  else if (data instanceof ArrayBuffer || (typeof SharedArrayBuffer !== "undefined" && data instanceof SharedArrayBuffer)) u8 = new Uint8Array(data);
  else throw new TypeError("ifcnext: binary input must be a Buffer, TypedArray, DataView or ArrayBuffer");
  return u8.byteLength ? [u8, u8.byteLength] : [null, 0];
}

// Safety nets for objects the caller forgot to close: when a Handle or stream iterator is
// garbage-collected while still open, its native object is released here. close() / return()
// unregister first, so a native pointer is never freed twice.
// The native release is deferred to a later macrotask: some runtimes (Bun) run these callbacks
// inside the garbage collector, where calling into native code is not allowed.
const pending = [];
const flush = () => {
  while (pending.length) {
    const [fn, p] = pending.pop();
    try { fn(p); } catch { /* a safety net must never throw */ }
  }
};
const later = (fn) => (p) => {
  if (pending.push([fn, p]) === 1) setTimeout(flush, 0).unref?.();
};
// Bun aborts when koffi pointers are tracked by a FinalizationRegistry ("non-GC-safe function
// inside a NAPI finalizer"), so under Bun there is no safety net: close() what you open.
const registry = (fn) =>
  typeof Bun === "undefined" ? new FinalizationRegistry(later(fn)) : { register() {}, unregister() {} };
const handleRegistry = registry((h) => f.close(h));
const streamRegistry = registry((s) => f.streamClose(s));

/** Any ABI object (model, writer, ...): generic call / stream. */
class Handle {
  constructor(req) {
    const h = [null], j = {};
    const st = f.new_(req, h, j);
    this.description = check(st, take(j));
    this._h = h[0];
    handleRegistry.register(this, this._h, this);
  }
  /** One operation: { json, bin }. `data` is optional binary input (Buffer, any TypedArray, DataView, ArrayBuffer). */
  callRaw(op, args, data) {
    const j = {}, b = {};
    const [p, n] = input(data);
    const st = f.call(this._live(), request(op, args), p, n, j, b);
    const json = take(j), bin = take(b);
    return { json: check(st, json), bin };
  }
  call(op, args, data) { return this.callRaw(op, args, data).json; }
  /** A streaming operation: an iterator of JSON records (closes itself when done). */
  stream(op, args, data) {
    const it = this.streamRaw(op, args, data);
    it._map = (r) => r.json;
    return it;
  }
  streamRaw(op, args, data) {
    const s = [null], j = {};
    const [p, n] = input(data);
    const st = f.stream(this._live(), request(op, args), p, n, s, j);
    check(st, take(j)); // request errors are thrown here, eagerly
    return records(s[0]);
  }
  close() {
    if (this._h) {
      const h = this._h;
      this._h = null;
      handleRegistry.unregister(this);
      f.close(h);
    }
  }
  [Symbol.dispose]() { this.close(); }
  _live() {
    if (!this._h) throw new IfcError("closed", "handle is closed");
    return this._h;
  }
}

// Iterator over a stream; frees it when exhausted, on error, on break/return() (for...of
// calls return() on break, return and throw), on dispose, or when garbage-collected.
class Records {
  constructor(s) {
    this._s = s;
    this._map = (r) => r;
    streamRegistry.register(this, s, this);
  }
  [Symbol.iterator]() { return this; }
  next() {
    if (!this._s) return { done: true, value: undefined };
    const j = {}, b = {};
    const st = f.next(this._s, j, b);
    const json = take(j), bin = take(b);
    if (st === END) { this.return(); return { done: true, value: undefined }; }
    try {
      return { done: false, value: this._map({ json: check(st, json), bin }) };
    } catch (e) { this.return(); throw e; }
  }
  return() {
    if (this._s) {
      const s = this._s;
      this._s = null;
      streamRegistry.unregister(this);
      f.streamClose(s);
    }
    return { done: true, value: undefined };
  }
  [Symbol.dispose]() { this.return(); }
}
const records = (s) => new Records(s);

/** A read-only IFC model. */
class Model extends Handle {
  constructor(file, _req) { super(_req ?? request("open", { path: String(file) })); }
  /** A model that is still loading (`open.stream`): append pieces, then finish(). */
  static _loading(size, name) { return new Model(null, request("open.stream", { size, name })); }
  _append(piece) { if (piece && piece.byteLength !== 0) this.call("append", undefined, typeof piece === "string" ? Buffer.from(piece) : piece); }
  _finish() { this.description = this.call("finish"); return this; }
  info() { return this.call("info"); }
  /** [east, north, height] of each point [x, y, z] of the model, in metres. */
  toMap(points) { return this.call("info", { top: 1, points }).map_position.points; }
  count({ types, where } = {}) { return this.call("count", { types, where }).count; }
  get(ids) { return this.call("get", { ids: Array.from(ids) }); }
  elements({ types, where, select, limit } = {}) { return this.stream("elements", { types, where, select, limit }); }
  entities(type) { return this.stream("entities", { type }); }
  /** One entity by STEP id, or null. */
  getEntity(id) { return this.get([id])[0]; }
  /** Count (and sum) elements grouped by fields, like SQL GROUP BY. */
  group({ by, types, where, sum } = {}) { return this.call("group", { by, types, where, sum }); }
  /** The spatial structure: one root per IfcProject, each node {id, type, name, guid, children}. */
  tree() { return this.call("tree"); }
  /** The project's units ({project: {LENGTHUNIT: "mm", ...}}) and the unit of each asked
   *  "Pset.Property" field that has one ({fields: {...}}). */
  units(fields = []) { return this.call("units", { fields: Array.from(fields) }); }
  /** Clash detection in this model: `tests` = [{ kind: "hard" | "clearance" | "duplicate", ... }];
   *  `name` is the model's name in the report (default: the file name without .ifc). */
  clash(tests, name = null) { return this.call("clash", { tests, name }); }
  /** Convert this model to `output` (.csv .xlsx .sqlite .parquet .duckdb .xer .obj .stl .glb .gltf .usda ...;
   *  the extension gives the format unless `options.format`); the report. */
  convert(output, options = {}) { return this.call("convert", { ...options, output: outputPath(output) }); }
  /** Convert this model to bytes in memory (every format but obj and duckdb): { data: Buffer, report }. */
  convertBytes(format, options = {}) {
    const r = this.callRaw("convert", { ...options, format, output: undefined });
    return { data: r.bin, report: r.json };
  }
  /** Check this model's data against `rules`: a list (strings "TYPES: FORMULA" or { types, where, if,
   *  check, message, severity, id, name }), a rule set { name, rules }, or text (JSON, or one formula
   *  per line). Options: max_failures, values, ids, only, severity, format ("json" | "csv" | "text").
   *  A rule that does not compile throws IfcError("bad_request"). */
  validate(rules, options = {}) { return this.call("validate", { ...options, rules }); }
  /** The value of `formula` on each element of `types` / `where` (or once, for a model formula):
   *  [{ id, type, name, value | error }]. */
  evaluate(formula, { types, where, limit } = {}) { return this.call("evaluate", { formula, types, where, limit }).values; }
}

/** Building operations shared by Writer and Editor (storey, wall, slab, ...). */
class Building extends Handle {
  storey(name, elevation = 0, opts = {}) { return this.call("storey", { name, elevation, ...opts }).id; }
  material(name, color, opts = {}) { return this.call("material", { name, color, ...opts }).id; }
  type(ifcClass, name, opts = {}) { return this.call("type", { class: ifcClass, name, ...opts }).id; }
  /** Flat x,y,z positions and 0-based triangle indices; returns the geometry item. */
  mesh(positions, indices, color) { return this.call("mesh", { positions: Array.from(positions), indices: Array.from(indices), color }).item; }
  extrusion(profile, depth, opts = {}) { return this.call("extrusion", { profile, depth, ...opts }).item; }
  /** Any element in world coordinates (items, extrusions, meshes, placement, openings, ...): { id, guid }. */
  element(ifcClass, opts = {}) { return this.call("element", { class: ifcClass, ...opts }); }
  /** Cut an opening into `host`; `fill` is an element id or an element request. */
  opening(host, opts = {}) { return this.call("opening", { host, ...opts }); }
  pset(element, name, { properties, quantities } = {}) { return this.call("pset", { element, name, properties, quantities }).id; }
  /** A straight wall; opts.openings = [{ offset, width, height, sill?, kind?, name?, fill? }]. */
  wall(start, end, thickness, height, opts = {}) { return this.call("wall", { start, end, thickness, height, ...opts }); }
  /** opts.rect = [x0,y0,x1,y1] or opts.outline = [[x,y],...]; opts.class = "IfcRoof", ... */
  slab(thickness, opts = {}) { return this.call("slab", { thickness, ...opts }); }
  space(height, opts = {}) { return this.call("space", { height, ...opts }); }
  /** opts.width / opts.depth, or opts.diameter; opts.rotation in degrees. */
  column(at, height, opts = {}) { return this.call("column", { at, height, ...opts }); }
  beam(start, end, width, height, opts = {}) { return this.call("beam", { start, end, width, height, ...opts }); }
  box(ifcClass, min, max, opts = {}) { return this.call("box", { class: ifcClass, min, max, ...opts }); }
}

/**
 * Create an IFC file ({"op":"writer.new"}). Every method writes at once;
 * finish() (or close()) completes the file. Lengths are in `units`; heights
 * (base, elevation, sill, z of beam/box) are relative to the storey; building
 * operations use the last storey unless `storey` names another. `opts` are
 * request fields: name, material, type, color, psets, quantities, key, ...
 *
 *   const w = new Writer("flat.ifc", { units: "mm" });
 *   w.storey("Level 1", 0);
 *   w.wall([0, 0], [6000, 0], 200, 3000, { openings: [{ offset: 1000, width: 900, height: 2100 }] });
 *   w.close();
 */
class Writer extends Building {
  constructor(file, { schema = "IFC4", units = "m", ...options } = {}) {
    super(request("writer.new", { path: String(file), schema, units, ...options }));
    this.summary = null;
  }
  /** Complete the file; returns the summary (counts and warnings). */
  finish() {
    if (this.summary === null) {
      const r = this.call("finish");
      if (r && typeof r === "object" && r.error && typeof r.error === "object") {
        throw new IfcError(r.error.code || "error", r.error.message || "finish failed");
      }
      this.summary = r;
    }
    return this.summary;
  }
  /** Finishes the file (if not done yet) and frees the writer; a failure to finish throws
   *  (the native writer is freed either way). */
  close() {
    if (this._h && this.summary === null) {
      try { this.finish(); } finally { super.close(); }
    } else {
      super.close();
    }
  }
}

/**
 * Edit an existing IFC file ({"op":"editor.open"}). Edits stay in an overlay on the
 * memory-mapped original until save(); untouched entities are copied byte for byte.
 * Elements are ids or GlobalIds; building operations (wall, slab, ...) add to the
 * file's storeys, in storey-local coordinates. close() without save() discards edits.
 *
 *   const e = new Editor("model.ifc");
 *   e.setProperty(wallId, "Pset_WallCommon", "FireRating", "REI60");
 *   e.delete([doorId]);
 *   e.save("edited.ifc");   // or e.save() to replace model.ifc atomically
 *   e.close();
 */
class Editor extends Building {
  constructor(file) { super(request("editor.open", { path: String(file) })); }
  /** `attribute`: Name, Description, ObjectType, Tag, LongName, PredefinedType, ... or an index. */
  // single-value setters use the map form: request() drops null fields, but null (clear/remove)
  // must reach the library
  setAttribute(id, attribute, value) { return this.call("set_attribute", { id, attributes: { [String(attribute)]: value === undefined ? null : value } }); }
  setAttributes(id, attributes) { return this.call("set_attribute", { id, attributes }); }
  /** Change or add a property (the set is created when missing); null removes it. */
  setProperty(element, pset, name, value) { return this.call("set_property", { element, pset, properties: { [name]: value === undefined ? null : value } }); }
  setProperties(element, pset, properties) { return this.call("set_property", { element, pset, properties }); }
  /** Change or add a quantity; null removes it. `kind`: length, area, volume, count, weight, time. */
  setQuantity(element, qto, name, value, kind) {
    const v = value === undefined || value === null ? null : kind ? { type: kind, value } : value;
    return this.call("set_quantity", { element, qto, quantities: { [name]: v } });
  }
  setQuantities(element, qto, quantities) { return this.call("set_quantity", { element, qto, quantities }); }
  /** Give elements or types a material: a name (added when new), the id of a material or layer set, or null to take it off. */
  setMaterial(elements, material, category) {
    // null fields are left out of a request: say it with `remove`
    return this.call("set_material", { elements: Array.isArray(elements) ? elements : [elements], material, category, remove: material === null ? true : undefined });
  }
  /** Say where the model is on the map: metres, and the angle from east to its x axis in degrees. */
  setMapPosition(crs, { east, north, height, rotation }) { return this.call("set_map_position", { crs, east, north, height, rotation }); }
  /** Remove shapes, profiles, placements and styles that nothing uses, such as those of deleted elements. */
  removeUnused() { return this.call("remove_unused"); }
  /** Delete elements with their openings, fillings and parts. */
  delete(ids) { return this.call("delete_element", { ids: Array.isArray(ids) ? ids : [ids] }); }
  get(ids) { return this.call("get", { ids: Array.from(ids) }); }
  /** One entity by STEP id, or null. */
  getEntity(id) { return this.get([id])[0]; }
  status() { return this.call("status"); }
  /** Write to `file`, or atomically over the opened file when omitted. */
  save(file, { overwrite = false } = {}) {
    return file === undefined || file === null ? this.call("save") : this.call("save", { path: String(file), overwrite });
  }
}

/** Put several files into one: the first with all objects of the others, in its units. */
function merge(files, output, { join = true, coordinates = "map", overwrite = false } = {}) {
  return call("merge", { models: files.map(String), output: String(output), join, coordinates, overwrite });
}

/** Edit a file in one call: open, run `ops`, save to options.output (default: in place). */
function edit(file, ops, { output, overwrite = false } = {}) {
  return call("edit", { path: String(file), ops, output: output === undefined ? undefined : String(output), overwrite });
}

/** Write a whole IFC file in one call: options plus a list of operations ({ op: "wall", ... }). */
function create(file, ops, options = {}) {
  return call("create", { path: String(file), ops, ...options });
}

/** Clash detection across files: `models` = paths or { path, name }, `tests` as in Model.clash. */
function clash(models, tests, options = {}) {
  return call("clash", { models: Array.from(models, (m) => (typeof m === "object" && m !== null ? m : String(m))), tests, coordinates: options.coordinates });
}

/** Convert the IFC file `file` to `output` without keeping it open (options as in Model.convert). */
function convert(file, output, options = {}) {
  return call("convert", { ...options, path: String(file), output: outputPath(output) });
}

/** The output path of a conversion: a string or a path-like object, never a missing value
 *  (String(undefined) would write a file named "undefined"). */
function outputPath(output) {
  if (output == null || output === "") throw new TypeError("convert needs an output path (convertBytes converts in memory)");
  return String(output);
}

/** Check the IFC file `file` against `rules` without keeping it open (options as in Model.validate). */
function validate(file, rules, options = {}) {
  return call("validate", { ...options, path: String(file), rules });
}

/** Compile a validation formula without a model: { ok: true, fields } or { ok: false, problem:
 *  { message, line, column, snippet } }; with no formula, { functions }: every function name. */
function checkFormula(formula) {
  return call("validate_check", { formula });
}

/** The formats convert writes: [{ name, extensions, kind, multi_table, bytes, description }]. */
function convertFormats() {
  return call("convert", { formats: true }).formats;
}

/** A stateless operation, e.g. call("version"). */
function call(op, args, data) {
  return callStatic(request(op, args), data);
}

function callStatic(req, data) {
  const j = {}, b = {};
  const [p, n] = input(data);
  const st = f.call(null, req, p, n, j, b);
  const json = take(j);
  take(b);
  return check(st, json);
}

/**
 * Change where the library's log records go, for the whole process; with no option it only
 * reports. `level`: off, error, warn, info, debug or trace. `file`: a file to append to, `null`
 * to stop writing to a file, left out (undefined) to keep it. `stderr`: print on stderr.
 */
function setLog({ level, file, stderr } = {}) {
  const r = { op: "log" };
  if (level !== undefined) r.level = level;
  if (file !== undefined) r.file = file === null ? null : String(file);
  if (stderr !== undefined) r.stderr = stderr;
  return callStatic(JSON.stringify(r));
}

/** The log records after sequence number `since` (0: all kept), oldest first: pass the last `seq` seen to follow the log. */
function logRecords(since = 0) {
  return call("log", { since }).records;
}

/**
 * The diagnostics report (version, platform, log configuration, last log records, last error).
 * Attach it to bug reports: it contains no model contents or secrets.
 */
function diagnostics(recent) {
  return call("diagnostics", { recent });
}

/**
 * Open an IFC model held in memory (plain or gzip), with no file on disk: a Buffer, any
 * TypedArray, a DataView or an ArrayBuffer. `name` is what `description.path` shows.
 */
function openBytes(data, { name } = {}) {
  const m = Model._loading(data?.byteLength, name);
  try {
    m._append(data);
    return m._finish();
  } catch (e) {
    m.close();
    throw e;
  }
}

/**
 * Open an IFC model from a stream, piece by piece (plain or gzip): a Node Readable (fs, http,
 * the S3 SDK's `Body`, Azure's `readableStreamBody`, ...), a web ReadableStream (`fetch`'s
 * `res.body`), or any (async) iterable of Buffers / Uint8Arrays. Only one piece is held in
 * JavaScript at a time. `size`: bytes expected when known (Content-Length), reserved once.
 */
async function openStream(source, { size, name } = {}) {
  const m = Model._loading(size, name);
  try {
    for await (const piece of source) m._append(piece);
    return m._finish();
  } catch (e) {
    m.close();
    throw e;
  }
}

module.exports = {
  ABI_VERSION, IfcError, Handle, Model, Writer, Editor, call, create, edit, merge, clash, convert, convertFormats, validate, checkFormula, openBytes, openStream,
  open: (file) => new Model(file),
  version: () => call("version"),
  setLog, logRecords, diagnostics,
};
