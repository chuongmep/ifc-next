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
// Big models: stream the geometry in chunks instead of one buffer, and use
// every core with the threaded module (in a browser: inside a Worker of a
// cross-origin isolated page, see ifcnext-worker.js):
//
//   const ifc = await load(undefined, { threads: navigator.hardwareConcurrency });
//   const model = await ifc.openBlob(file);         // read straight into the module
//   model.streamBegin();
//   for (let c; (c = model.streamNext(1_000_000)); ) draw(decodeChunk(c));
//
// Something wrong? The module keeps a log of what it did (warnings and errors;
// more with a level); attach its report to a bug report:
//
//   const ifc = await load(undefined, { log: "debug" }); // also print the log on the console
//   ifc.diagnostics();                              // version, platform, recent log records
//
// Build ifcnext.wasm and ifcnext-mt.wasm with ./build.ps1 or ./build.sh. Works
// in browsers, Deno, Bun and Node 18+ (pass the bytes: load(fs.readFileSync("ifcnext.wasm"))).
import { startThreads, threadImports } from "./wasi.js";

const utf8 = new TextDecoder();
const encode = (s) => new TextEncoder().encode(s);

export class IfcError extends Error {
  constructor(code, message) {
    super(message);
    this.name = "IfcError";
    this.code = code;
  }
}

/** Whether bytes start a gzip stream (1f 8b); an IFC file starts "ISO-10303-21". */
export function isGzip(bytes) {
  return bytes.length >= 2 && bytes[0] === 0x1f && bytes[1] === 0x8b;
}

/** Whether bytes start a zip archive (`PK`, 3, 4), such as an .ifczip. */
export function isZip(bytes) {
  return bytes.length >= 4 && bytes[0] === 0x50 && bytes[1] === 0x4b && bytes[2] === 3 && bytes[3] === 4;
}

const badZip = (what) => new IfcError("ifc", what);

/**
 * The first .ifc in the zip archive `blob`, found through the table at the
 * archive's end: its unpacked bytes as a stream, and their size as the table
 * says. Archives over 4 GB (zip64) are not read: such a model does not fit in
 * the memory of a WebAssembly module anyway.
 */
async function modelInZip(blob) {
  const read = async (from, n) => new DataView(await blob.slice(from, from + n).arrayBuffer());
  // the end record is 22 bytes long, and a comment of up to 64 KB may follow it
  const from = Math.max(0, blob.size - 22 - 0xffff);
  const tail = await read(from, blob.size - from);
  let end = tail.byteLength - 22;
  while (end >= 0 && tail.getUint32(end, true) !== 0x06054b50) end--;
  if (end < 0) throw badZip("the zip archive is damaged or cut short");
  const at = tail.getUint32(end + 16, true);
  if (at === 0xffffffff) throw badZip("the zip archive is larger than 4 GB: unpack it first");
  const table = await read(at, tail.getUint32(end + 12, true));
  const others = [];
  for (let i = 0; i + 46 <= table.byteLength && table.getUint32(i, true) === 0x02014b50; ) {
    const u16 = (k) => table.getUint16(i + k, true), u32 = (k) => table.getUint32(i + k, true);
    const name = utf8.decode(new Uint8Array(table.buffer, i + 46, Math.min(u16(28), table.byteLength - i - 46)));
    // not what macOS keeps beside a file (__MACOSX/._house.ifc)
    if (/(^|[\\/])(?!\._)[^\\/]*\.ifc$/i.test(name)) {
      if (u16(8) & 1) throw badZip(`${name} in the zip archive is encrypted: unpack the archive with its password first`);
      const method = u16(10), packed = u32(20);
      if (method !== 0 && method !== 8) throw badZip(`${name} in the zip archive is packed with method ${method}, only deflate is read: pack the archive again`);
      const head = await read(u32(42), 30);
      if (head.byteLength < 30 || head.getUint32(0, true) !== 0x04034b50) throw badZip("the zip archive is damaged");
      const start = u32(42) + 30 + head.getUint16(26, true) + head.getUint16(28, true);
      const data = blob.slice(start, start + packed);
      if (data.size !== packed) throw badZip("the zip archive is damaged or cut short");
      return { stream: method === 8 ? data.stream().pipeThrough(new DecompressionStream("deflate-raw")) : data.stream(), size: u32(24) };
    }
    if (others.length < 5) others.push(name);
    i += 46 + u16(28) + u16(30) + u16(32);
  }
  throw badZip(others.length ? `there is no .ifc file in the zip archive, only ${others.join(", ")}` : "the zip archive is empty");
}

/**
 * The unpacked size a gzip file records in its last 4 bytes (modulo 4 GB, and
 * only its last part's when it was made of several), read from a Blob, or
 * from a URL of `size` bytes with one small range request. 0 when unknown.
 */
export async function gzipSize(source, size) {
  try {
    if (!(size >= 20)) return 0;
    let tail;
    if (source instanceof Blob) tail = await source.slice(size - 4).arrayBuffer();
    else {
      // "bytes=N-" needs no CORS preflight; a server that ignores ranges is cut off
      const stop = new AbortController();
      const res = await fetch(source, { headers: { Range: `bytes=${size - 4}-` }, signal: stop.signal });
      if (res.status !== 206) {
        stop.abort();
        return 0;
      }
      tail = await res.arrayBuffer();
    }
    return tail.byteLength === 4 ? new DataView(tail).getUint32(0, true) : 0;
  } catch {
    return 0;
  }
}

/** Whether this environment can run the threaded module. */
export function canUseThreads() {
  return typeof SharedArrayBuffer !== "undefined" && globalThis.crossOriginIsolated !== false;
}

/** Bytes per WebAssembly page; wasm32 memory tops out at 65536 pages (4 GB). */
const PAGE = 65536, MAX_PAGES = 65536;
/** Largest block of module memory: one allocation stays under 2 GB on wasm32. */
const MAX_BLOCK = 2 ** 31 - PAGE;
/** Bytes gathered between two calls that index them (see `_gather`). */
const INDEX_FEED = 8 << 20;

const tooLarge = (maxBytes) => new IfcError("too_large", `the model is larger than maxBytes (${maxBytes} bytes)`);

async function compile(source) {
  if (source instanceof WebAssembly.Module) return source;
  if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) return WebAssembly.compile(source);
  const res = source instanceof Response ? source : await fetch(source);
  if (!res.ok) throw new Error(`cannot load ${res.url}: HTTP ${res.status}`);
  if (WebAssembly.compileStreaming && res.headers.get("content-type")?.startsWith("application/wasm")) return WebAssembly.compileStreaming(res);
  return WebAssembly.compile(await res.arrayBuffer());
}

/** Print a log record of the module on the console (the default of `followLog`). */
export function logToConsole(r) {
  const print = { error: console.error, warn: console.warn, info: console.info }[r.level] ?? console.debug;
  print(`[ifcnext] ${r.level.toUpperCase()} ${r.target}${r.op ? ` [${r.op}]` : ""} ${r.message}`);
}

/**
 * Load the module. `source`: URL, Response, ArrayBuffer/Uint8Array, or
 * WebAssembly.Module (default: ./ifcnext.wasm, or ./ifcnext-mt.wasm with
 * threads). `threads`: worker threads for the threaded module (default 1:
 * the plain one); ignored where shared memory is unavailable. `log`: a level
 * ("error", "warn", "info", "debug" or "trace") to follow the module's log
 * from: after each call its new records go to `onLog` (default: the console;
 * see `followLog`). `failures`: the name of a BroadcastChannel that gets the
 * error of a thread that dies (a trap): the call it worked for then never
 * returns, so another worker has to stop this one, as `IfcEngine` does.
 */
export async function load(source, { threads = 1, log, onLog, failures } = {}) {
  const lib = await instantiate(source, threads, failures);
  if (log) lib.followLog(log, onLog);
  return lib;
}

async function instantiate(source, threads, failures) {
  const mt = threads > 1 && canUseThreads();
  source ??= new URL(mt ? "./ifcnext-mt.wasm" : "./ifcnext.wasm", import.meta.url);
  const module = await compile(source);
  const threaded = WebAssembly.Module.imports(module).some((i) => i.module === "wasi");
  if (!threaded) return new Ifcnext((await WebAssembly.instantiate(module, {})).exports);
  // the threaded module imports a shared memory: the smallest size it accepts is not
  // exposed, so start small and grow the guess until it links
  const n = Math.max(1, threads | 0);
  for (let pages = 64; ; pages *= 2) {
    const memory = new WebAssembly.Memory({ initial: pages, maximum: MAX_PAGES, shared: true });
    // the main instance comes first: its start function lays out the shared
    // memory (data and the main thread's storage) before any worker attaches
    let spawn = () => -6;
    let instance;
    try {
      instance = await WebAssembly.instantiate(module, threadImports(memory, (arg) => spawn(arg)));
    } catch (e) {
      if (e instanceof WebAssembly.LinkError && pages < 4096) continue;
      throw e;
    }
    // sets up the main thread; thread workers start through wasi_thread_start
    instance.exports.ifc_init();
    spawn = await startThreads(module, memory, n, failures);
    const lib = new Ifcnext({ ...instance.exports, memory });
    lib.threads = lib.x.ifc_threads(n);
    return lib;
  }
}

export class Ifcnext {
  constructor(exports) {
    /**
     * The module's exports. A call that does not return (a trap: a panic,
     * memory exhausted, a stack overflow) leaves the module's state half
     * changed, so the instance is then broken: that call and every later one
     * throw IfcError "panic"; load() the module again.
     */
    this.x = {};
    for (const [k, v] of Object.entries(exports)) this.x[k] = typeof v === "function" ? (...a) => this._run(v, a) : v;
    /** The error that broke the instance, or null. */
    this.broken = null;
    /** Threads working on a call (1 with the plain module). */
    this.threads = 1;
    // the plain module has no clock: it is given the time before each call, for its log records
    this._now = typeof exports.ifc_now === "function" ? exports.ifc_now : null;
    this._onLog = null;
    this._logSeq = 0;
    this._following = false;
  }
  _run(f, args) {
    if (this.broken) throw this._brokenError();
    try {
      this._now?.(Date.now());
      return f(...args);
    } catch (e) {
      this.broken = e;
      throw this._brokenError();
    }
  }
  _brokenError() {
    const e = new IfcError("panic", `the WebAssembly module failed (${this.broken?.message ?? this.broken}) and cannot be used any more: load it again`);
    e.cause = this.broken;
    return e;
  }
  /** Memory for `n` bytes from ifc_alloc: its address, or IfcError "too_large". */
  _alloc(n) {
    // wasm returns usize as a signed i32: `>>> 0` keeps addresses above 2 GB positive
    const ptr = n > MAX_BLOCK ? 0 : this.x.ifc_alloc(n) >>> 0;
    if (!ptr) throw new IfcError("too_large", `out of WebAssembly memory for ${n} bytes`);
    return ptr;
  }
  /** Copy bytes into module memory; the call that receives them frees them. */
  _put(bytes) {
    const ptr = this._alloc(bytes.length);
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
    if (this._onLog && !this._following) this._followLog();
    if (!ok) {
      const e = JSON.parse(utf8.decode(out)).error;
      throw new IfcError(e.code, e.message);
    }
    return out;
  }
  /** Run an operation that needs no model: `version`, `log` or `diagnostics`. */
  _static(op, args = {}) {
    if (!this.x.ifc_static) throw new IfcError("unknown_op", `this ifcnext.wasm was built before "${op}": build it again`);
    return JSON.parse(utf8.decode(this._check(this.x.ifc_static(...this._put(encode(JSON.stringify({ ...args, op })))))));
  }
  /**
   * Clash tests between open models: `models` is `[{model: IfcModel, name}]`
   * (each test's `a.models` / `b.models` name them); the report as JSON.
   */
  clash(models, tests) {
    if (!this.x.ifc_clash) throw new IfcError("unknown_op", 'this ifcnext.wasm was built before "clash": build it again');
    const req = { models: models.map(({ model, name }) => ({ handle: model.h, name })), tests };
    return JSON.parse(utf8.decode(this._check(this.x.ifc_clash(...this._put(encode(JSON.stringify(req)))))));
  }
  /**
   * The formats `IfcModel.convert` makes: `[{name, extensions, kind ("data",
   * "schedule", "geometry"), multi_table, bytes, description}]`; those with
   * `bytes: false` (obj, duckdb) need files and are not available here.
   */
  convertFormats() {
    return this._static("convert", { formats: true }).formats;
  }
  /** Compile a validation formula: `{ok, fields}` or `{ok: false, problem}`; with none, `{functions}`. */
  checkFormula(formula) {
    return this._static("validate_check", formula === undefined ? {} : { formula });
  }
  /** `{abi, version, objects, static_ops, model_ops, ...}` of the module. */
  version() {
    return this._static("version");
  }
  /**
   * The report to attach to a bug report: `{version, abi, host, target, build,
   * threads, log, env, recent, last_error}`, where `recent` holds the last log
   * records (`{seq, time, level, target, op?, message}`; `opts.recent`: how
   * many, default 200, at most 500) and `last_error` the last error record.
   * It holds no model contents.
   */
  diagnostics(opts = {}) {
    return this._static("diagnostics", opts);
  }
  /**
   * What the module's log keeps: `{level}`, one of "off", "error", "warn"
   * (the default; warnings and errors are kept whatever the level), "info",
   * "debug", "trace". Returns `{level, file, stderr, capacity, seq}`.
   */
  setLog(opts = {}) {
    return this._static("log", opts);
  }
  /**
   * Hand the module's log records, from `level` on, to `onLog(record)`
   * (default: the console) after each call; `followLog(null)` stops.
   * Records already kept are handed over first.
   */
  followLog(level = "info", onLog = logToConsole) {
    if (!level) {
      this._onLog = null;
      return this.setLog({ level: "warn" });
    }
    const c = this.setLog({ level });
    this._onLog = onLog;
    this._followLog();
    return c;
  }
  /** Hand the records logged since the last time to `_onLog`. Never throws: logging must not break a call. */
  _followLog() {
    this._following = true;
    try {
      const ok = this.x.ifc_static(...this._put(encode(JSON.stringify({ op: "log", since: this._logSeq }))));
      if (!ok) return;
      const r = JSON.parse(utf8.decode(this._result()));
      this._logSeq = r.seq;
      for (const rec of r.records ?? []) this._onLog(rec);
    } catch {
      // a module built before the log, or a broken instance: nothing to follow
    } finally {
      this._following = false;
    }
  }
  /**
   * Open an .ifc from its bytes (ArrayBuffer or Uint8Array). `maxBytes`: as
   * in openStream.
   */
  open(bytes, { maxBytes = 0 } = {}) {
    const b = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    if (maxBytes > 0 && b.length > maxBytes) throw tooLarge(maxBytes);
    return this._open(...this._put(b));
  }
  /**
   * Open an .ifc Blob/File, read in pieces straight into module memory: no
   * second copy of the file in JavaScript. A gzip file (.ifc.gz) is unpacked on
   * the way; its unpacked size, kept in its last 4 bytes, reserves the memory.
   * Of a zip archive (.ifczip) the first .ifc in it is opened.
   * `maxBytes`: as in openStream.
   */
  async openBlob(blob, { maxBytes = 0 } = {}) {
    if (isZip(new Uint8Array(await blob.slice(0, 4).arrayBuffer()))) return this._openZip(blob, maxBytes);
    return this.openStream(blob.stream(), blob.size, null, { unpackedSize: () => gzipSize(blob, blob.size), maxBytes });
  }
  /**
   * Open an .ifc from a ReadableStream (e.g. a fetch body), copied into module
   * memory as it arrives. Gzip data is told by its first bytes, not by a name,
   * and unpacked as it arrives (DecompressionStream). A zip archive (.ifczip)
   * is told the same way, and unpacked once all of it is here: what is in it
   * is written at its end.
   *
   * - `size`: bytes the stream carries, if known (0: unknown); a stream that
   *   ends early or runs long is an error.
   * - `onChunk(bytes, n)`: each piece as it arrived (still packed, for gzip)
   *   with the bytes so far; it may transfer the piece.
   * - `unpackedSize()`: for gzip data, a guess of the unpacked size (or a
   *   promise of one), asked for when the data turns out to be gzip; memory
   *   then grows as needed when it is wrong or missing.
   * - `maxBytes`: the largest model to accept, in bytes (unpacked, for gzip;
   *   0: no limit). A larger one fails with IfcError "too_large" as soon as
   *   that many bytes are in, so a small gzip file that unpacks to gigabytes
   *   (or a stream that never ends) costs no more than `maxBytes` of memory.
   */
  async openStream(stream, size = 0, onChunk = null, { unpackedSize, maxBytes = 0 } = {}) {
    const input = stream.getReader();
    let got = 0;
    const next = async () => {
      const r = await input.read();
      if (r.done) {
        if (size && got !== size) throw new Error(`read ${got} of ${size} bytes`);
        return r;
      }
      got += r.value.length;
      if (size && got > size) throw new Error(`more than ${size} bytes`);
      return r;
    };
    try {
      // the first bytes tell plain, gzip and zip apart (pieces may be smaller)
      let first = await next();
      while (!first.done && first.value.length < 4) {
        const r = await next();
        if (r.done) break;
        const both = new Uint8Array(first.value.length + r.value.length);
        both.set(first.value);
        both.set(r.value, first.value.length);
        first = { done: false, value: both };
      }
      if (first.done) return this._open(...this._put(new Uint8Array(0)));
      if (isZip(first.value)) {
        const parts = [];
        for (let r = first; !r.done; r = await next()) {
          // (an archive larger than the model may be holds other things too: not kept for ever)
          if (maxBytes > 0 && got > maxBytes) throw tooLarge(maxBytes);
          parts.push(new Blob([r.value]));
          onChunk?.(r.value, got);
        }
        return await this._openZip(new Blob(parts), maxBytes);
      }
      if (!isGzip(first.value)) {
        const pieces = (async function* () {
          for (let r = first; !r.done; r = await next()) {
            yield r.value;
            onChunk?.(r.value, got);
          }
        })();
        return this._open(...(await this._gather(pieces, size, maxBytes)));
      }
      // gzip: packed pieces go into the decompressor (a copy: onChunk may take
      // the original away) while the unpacked ones are copied into the module
      const hint = Number(await unpackedSize?.()) || 0;
      const unpack = new DecompressionStream("gzip");
      const w = unpack.writable.getWriter();
      const feed = (async () => {
        for (let r = first; !r.done; r = await next()) {
          await w.write(r.value.slice());
          onChunk?.(r.value, got);
        }
        await w.close();
      })();
      feed.catch((e) => w.abort(e).catch(() => {}));
      const out = unpack.readable.getReader();
      const pieces = (async function* () {
        for (let r; !(r = await out.read()).done; ) yield r.value;
      })();
      // a hint below the packed size is wrong (IFC packs 5 to 10 times): grow from a guess instead
      const gather = this._gather(pieces, hint > got ? hint : 4 * Math.max(size, got), maxBytes).catch((e) => {
        out.cancel(e).catch(() => {});
        throw e;
      });
      const [, data] = await Promise.all([feed, gather]);
      return this._open(...data);
    } catch (e) {
      input.cancel(e).catch(() => {});
      throw e;
    }
  }
  /** Open the first .ifc in a zip archive. */
  async _openZip(blob, maxBytes) {
    const { stream, size } = await modelInZip(blob);
    const input = stream.getReader();
    const pieces = (async function* () {
      for (let r; !(r = await input.read()).done; ) yield r.value;
    })();
    try {
      return this._open(...(await this._gather(pieces, size, maxBytes)));
    } catch (e) {
      input.cancel(e).catch(() => {});
      throw e;
    }
  }
  /**
   * Copy pieces into one block of module memory: `[ptr, len, indexer]` for
   * `_open`. `expect`: the expected total (a guess: it reserves memory, never
   * more than one block holds, and less when that much is not free); the
   * block grows past it when needed (in place where the allocator can) and is
   * trimmed at the end. More than `maxBytes` (when > 0) fails with
   * "too_large". The module indexes the bytes as they come (modules built
   * before that: once all are in), so opening has little left to do after
   * the last piece.
   */
  async _gather(pieces, expect, maxBytes = 0) {
    const limit = maxBytes > 0 ? Math.min(maxBytes, MAX_BLOCK) : MAX_BLOCK;
    let cap = Math.min(Math.max(expect, 1 << 16), limit), at = 0, fed = 0;
    let ptr = cap > 1 << 16 ? this.x.ifc_alloc(cap) >>> 0 : 0;
    if (!ptr) ptr = this._alloc((cap = Math.min(cap, 1 << 16)));
    const ix = this.x.ifc_index_begin?.() ?? 0;
    try {
      for await (const p of pieces) {
        if (maxBytes > 0 && at + p.length > maxBytes) throw tooLarge(maxBytes);
        if (at + p.length > cap) {
          const n = Math.min(Math.max(cap * 2, at + p.length), MAX_BLOCK);
          if (at + p.length > n) throw new IfcError("too_large", "the model does not fit in one block of WebAssembly memory (2 GB)");
          ptr = this._resize(ptr, cap, n);
          cap = n;
        }
        new Uint8Array(this.x.memory.buffer, ptr + at, p.length).set(p);
        at += p.length;
        if (ix && at - fed >= INDEX_FEED) {
          this.x.ifc_index_push(ix, ptr + fed, at - fed);
          fed = at;
        }
      }
      if (ix && at > fed) this.x.ifc_index_push(ix, ptr + fed, at - fed);
      if (at < cap) {
        ptr = this._resize(ptr, cap, at);
        cap = at;
      }
    } catch (e) {
      if (!this.broken) {
        this.x.ifc_free(ptr, cap);
        if (ix) this.x.ifc_index_end(ix);
      }
      throw e;
    }
    return [ptr, at, ix];
  }
  /** Resize a block from ifc_alloc, keeping its bytes; modules built before ifc_realloc copy. */
  _resize(ptr, len, n) {
    if (this.x.ifc_realloc) {
      const p = this.x.ifc_realloc(ptr, len, n) >>> 0;
      if (!p) throw new IfcError("too_large", `out of WebAssembly memory for ${n} bytes`);
      return p;
    }
    const p = this._alloc(n);
    new Uint8Array(this.x.memory.buffer, p, Math.min(len, n)).set(new Uint8Array(this.x.memory.buffer, ptr, Math.min(len, n)));
    this.x.ifc_free(ptr, len);
    return p;
  }
  _open(ptr, len, ix = 0) {
    const h = ix ? this.x.ifc_index_open(ix, ptr, len) : this.x.ifc_open(ptr, len);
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
  /**
   * Units: `{project: {LENGTHUNIT: "mm", ..}, fields: {"Pset.Prop": "mm", ..}}`,
   * the project's and those of the `Pset.Property` fields asked for.
   */
  units(fields = []) { return this._call("units", { fields }); }
  /** Objects as flat records, one array: `{types?, where?, select?, limit?}`. */
  elements(q = {}) { return this._call("elements", q); }
  /**
   * Check the data against rules (see the `validate` operation): `rules` is a
   * list of rules (`"IfcDoor: exists([Tag])"` or `{types, if, check, message,
   * severity}`), `{name, rules}` or text (JSON, an IDS file, a CSV check table, or one formula per line). `options`:
   * `{max_failures, only, severity, values}`. The report: `{ok, summary, rules}`.
   */
  validate(rules, options = {}) { return this._call("validate", { ...options, rules }); }
  /** The value of a formula on each element of `{types?, where?, limit?}`: `{formula, values}`. */
  evaluate(formula, q = {}) { return this._call("evaluate", { ...q, formula }); }
  /** The spatial structure: `[{id, type, name, guid, children}]`, one root per IfcProject. */
  tree() { return this._call("tree"); }
  /**
   * Clash tests on this model: `tests` as in the `clash` operation
   * (`[{name, kind: "hard"|"clearance"|"duplicate", tolerance, a, b, ignore, limit}]`);
   * `name` names the model in the report. To check several models together, `Ifcnext.clash`.
   */
  clash(tests, { name } = {}) { return this._call("clash", { tests, name }); }
  /**
   * Mesh this model's elements for `clash` ahead of time (while the tests are
   * set up), as far as the model's geometry budget goes: `{meshed, kept}`.
   */
  prepareClash() { return this._call("clash_prepare"); }
  /**
   * Convert this model to another format in memory: `format` is csv, tsv,
   * json, ndjson, xlsx, sqlite, parquet, xer, stl, glb, gltf or usd; `options`
   * the fields of the `convert` operation (types, where, tables, wide, select,
   * properties (false: no property values), activities, exclude, openings, y_up, center, ...).
   * Returns `{data: Uint8Array, report}`; `report` is `{format, files: [],
   * bytes, tables: [{name, rows, columns}], geometry, warnings, seconds}`.
   *
   *   const { data } = model.convert("xlsx", { types: ["IfcWall"] });
   *   const url = URL.createObjectURL(new Blob([data]));  // a download link
   */
  convert(format, options = {}) {
    const lib = this.lib;
    if (!lib.x.ifc_convert) throw new IfcError("unknown_op", 'this ifcnext.wasm was built before "convert": build it again');
    const { output: _ignored, ...rest } = options;
    const buf = lib._check(lib.x.ifc_convert(this.h, ...lib._put(encode(JSON.stringify({ ...rest, format, op: "convert" })))));
    const n = new DataView(buf.buffer).getUint32(0, true);
    return { data: buf.subarray(4 + n), report: JSON.parse(utf8.decode(buf.subarray(4, 4 + n))) };
  }
  /** Raw entities by STEP id. */
  get(ids) { return this._call("get", { ids: [].concat(ids) }); }
  /** `{entity, properties, units}` of one product: its attributes, its property sets, the units of its values. */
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
  /**
   * Start streaming the geometry in chunks. `opts`: `{types?, exclude?,
   * center?: true, instancing?: 4, quantize?: true}`. Returns `{products, offset}`.
   */
  streamBegin(opts = {}) {
    const lib = this.lib;
    return this._json(lib.x.ifc_stream_begin(this.h, ...lib._put(encode(JSON.stringify(opts)))));
  }
  /** The next chunk (raw bytes, see decodeChunk) of about `maxTriangles` new triangles, or null at the end. */
  streamNext(maxTriangles = 1_000_000) {
    const buf = this.lib._check(this.lib.x.ifc_stream_next(this.h, maxTriangles));
    return buf.length ? buf : null;
  }
  /**
   * The model without its geometry, about a tenth of the size: `{ifc, info,
   * leftOut}`. `ifc` (an IFC file, a `Uint8Array`) answers `properties`,
   * `tree`, `elements`, `group`, `count` and `units` as this model does;
   * `info` is that of the whole model, `leftOut` the types that are missing.
   */
  light() {
    const buf = this.lib._check(this.lib.x.ifc_light(this.h));
    const n = new DataView(buf.buffer, buf.byteOffset, 4).getUint32(0, true);
    const { info, left_out: leftOut } = JSON.parse(utf8.decode(buf.subarray(4, 4 + n)));
    return { ifc: buf.slice(4 + n), info, leftOut };
  }
  /** Free the model (its file bytes and caches). */
  close() {
    if (this.h) this.lib.x.ifc_close(this.h);
    this.h = 0;
  }
}

/** u32 (low, high) pairs as numbers. */
function pairs(buf, at, n) {
  const u = new Uint32Array(buf, at, n * 2), out = new Float64Array(n);
  for (let i = 0; i < n; i++) out[i] = u[2 * i] + u[2 * i + 1] * 4294967296;
  return out;
}

/**
 * Views over a chunk from `IfcModel.streamNext` (no copy but the ids).
 * Positions are `Float32Array`, or `Int16Array` (normalised) when `quant` is
 * set: `center + q / 32767 * half`. Products are a table of `count` rows:
 * `ids[i]` (STEP id), `typeNames[type[i]]`, `ranges` (`u32 x8` per row:
 * `v0, vn, t0, tn` in batch 0 then 1) and `instances` (`u32 x2` per row: first
 * instance, count). Shared geometries are new in this chunk; each instance
 * draws one: `keys[i]`, `products[i]` (a product row), `colors` (RGBA x4 per
 * instance) and `matrices` (column-major 4x4 per instance).
 */
export function decodeChunk(raw) {
  const buf = raw.buffer, base = raw.byteOffset;
  const n = new DataView(buf, base, 4).getUint32(0, true);
  const head = JSON.parse(utf8.decode(raw.subarray(4, 4 + n)));
  const data = base + ((4 + n + 3) & ~3);
  const positions = (g) => g.quant
    ? new Int16Array(buf, data + g.position, g.vertices * 3)
    : new Float32Array(buf, data + g.position, g.vertices * 3);
  const it = head.instances, p = head.products;
  return {
    products: {
      count: p.count, typeNames: p.types,
      ids: pairs(buf, data + p.ids, p.count),
      type: new Uint32Array(buf, data + p.type, p.count),
      ranges: new Uint32Array(buf, data + p.ranges, p.count * 8),
      instances: new Uint32Array(buf, data + p.instances, p.count * 2),
    },
    errors: head.errors,
    progress: head.progress,
    bounds: head.bounds ?? null,
    rank: head.rank,
    batches: head.batches.map((b) => ({
      positions: positions(b), quant: b.quant,
      colors: new Uint8Array(buf, data + b.color, b.vertices * 4),
      indices: new Uint32Array(buf, data + b.index, b.triangles * 3),
    })),
    geometries: head.geometries.map((g) => ({
      key: g.key, positions: positions(g), quant: g.quant,
      indices: new Uint32Array(buf, data + g.index, g.triangles * 3),
    })),
    instances: {
      count: it.count,
      keys: pairs(buf, data + it.keys, it.count),
      products: new Uint32Array(buf, data + it.products, it.count),
      colors: new Uint8Array(buf, data + it.colors, it.count * 4),
      matrices: new Float32Array(buf, data + it.matrices, it.count * 16),
    },
  };
}
