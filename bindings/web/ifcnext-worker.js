// ifcnext off the page: geometry is converted once into tiles kept in the
// browser's private file system (OPFS), and read back tile by tile as the view
// needs them. The page never parses, never blocks, and never holds what it
// does not draw.
//
//   import { IfcEngine } from "./ifcnext-worker.js";
//   const engine = await IfcEngine.create();
//   await engine.open(file, {                 // File, Blob, ArrayBuffer or URL (.ifc or .ifc.gz)
//     onManifest: (m) => view.setManifest(m), // tiles known so far: bounds, size, types
//     onTile: (i, chunk) => view.addTile(i, chunk), // tiles as they are converted
//   });
//   view.onNeed = (i) => engine.tile(i).then((c) => view.addTile(i, c)); // tiles read back on demand
//   const { entity, properties } = await engine.properties(id);
//
// Three kinds of worker run this file:
// * io: always there, light. Looks models up in the cache, reads tiles and
//   writes them. Never busy for long, so a tile is never kept waiting.
// * props: answers property queries. It opens the IFC (about its size in
//   memory), so it is started when first needed and stopped after a while
//   unused, which gives that memory back (wasm memory never shrinks otherwise).
// * convert: started for a model that is not (fully) cached, with every core
//   when the page is cross-origin isolated (COOP same-origin, COEP
//   require-corp). It writes tiles as it goes, so an interrupted conversion
//   resumes where it stopped. It is terminated when done, which gives all of
//   its WebAssembly memory back at once (wasm memory never shrinks otherwise).
import { load, decodeChunk, gzipSize } from "./ifcnext.js";
import { moduleWorker } from "./wasi.js";

/** Bump when the chunk format or layout changes: older cache entries are ignored. */
const CACHE_FORMAT = 3;
const CACHE_DIR = "ifcnext-tiles";
/** Triangles per tile: small enough to cull, upload and evict one at a time. */
const TILE_TRIANGLES = 300_000;
/** The first tile's size: small, so that something shows at once; each next one twice as big, up to TILE_TRIANGLES. */
const TILE_FIRST = 25_000;

// ------------------------------------------------------------------ page side

export class IfcEngine {
  /**
   * `threads`: tessellation threads for conversions (default: every core; one
   * without cross-origin isolation). `cache`: keep tiles in OPFS (default true).
   */
  static async create({ threads = globalThis.navigator?.hardwareConcurrency ?? 4, cache = true } = {}) {
    const engine = new IfcEngine();
    engine.threadsWanted = threads;
    engine.idleMs = 10 * 60_000;
    engine.io = new Port();
    const r = await engine.io.call("init", { role: "io", cache });
    engine.cache = r.cache;
    engine.threads = typeof SharedArrayBuffer !== "undefined" && globalThis.crossOriginIsolated !== false ? threads : 1;
    return engine;
  }

  /** A conversion worker and its threads, starting (a promise of it, and the port to stop it). */
  _startConverter() {
    const port = new Port();
    const ready = port.call("init", { role: "convert", threads: this.threadsWanted, cache: this.cache }).then(() => port);
    ready.catch(() => {});
    return { port, ready };
  }

  /**
   * Open a model. Resolves once every tile exists (at once when cached).
   * `onManifest(manifest)`: `{key, info: {products, offset}, tiles: [meta, ..],
   * complete, cached}` with the tiles known so far (a resumed conversion has
   * some). `onTile(i, chunk)`: a newly converted tile (decoded). `onProgress({phase, done, total})`.
   * Other options are stream options (`types`, `exclude`, `instancing`, `quantize`).
   */
  async open(source, { onManifest, onTile, onProgress, ...stream } = {}) {
    this.convert?.terminate();
    this.convert = null;
    // a newer open() makes this one stale: it stops (with "cancelled") at its next step
    const gen = (this._openGen = (this._openGen ?? 0) + 1);
    const stale = () => gen !== this._openGen;
    const cancelled = () => new Error("cancelled");
    const t0 = performance.now();
    // a URL relative to the page, not to this file (workers resolve against it);
    // bytes (an ArrayBuffer or a typed array) become a Blob, which every worker reads
    const src = source instanceof URL || typeof source === "string"
      ? new URL(source, globalThis.location?.href).href
      : source instanceof Blob ? source : new Blob([source]);
    this._stopProps(); // the last model's memory goes now
    this._stopClash();
    this._model = null; // nothing reads the last model while this one is looked up
    const look = await this.io.call("lookup", { source: src, stream });
    if (stale()) throw cancelled();
    // what the properties worker opens: a File, the bytes, the cached copy or the URL
    this._model = { source: look.blob ?? src, key: look.key };
    const m = look.manifest;
    if (m?.complete) {
      onManifest?.({ ...m, key: look.key, cached: true });
      return { cached: true, tiles: m.tiles.length, products: m.info.products, ms: performance.now() - t0 };
    }
    if (m) onManifest?.({ ...m, key: look.key, cached: true });
    // convert (or resume) in a worker of its own, with every thread; only now,
    // so a cached model never pays for starting them
    const conv = this._startConverter();
    this.convert = conv.port;
    const convert = await conv.ready.catch((e) => {
      throw stale() ? cancelled() : e;
    });
    // a newer open() stops this.convert, which is then no longer this one: stop it here
    if (stale()) {
      convert.terminate();
      throw cancelled();
    }
    let done;
    const finished = new Promise((resolve) => (done = resolve));
    const ch = new MessageChannel();
    await this.io.call("sink", { port: ch.port1 }, null, [ch.port1]);
    if (stale()) {
      convert.terminate();
      throw cancelled();
    }
    const args = { source: look.blob ?? src, key: look.key, stream, resume: m, sink: ch.port2 };
    const call = convert.call("convert", args, (event, d) => {
      if (event === "progress") onProgress?.(d);
      else if (event === "manifest" && !m) onManifest?.({ ...d.manifest, key: look.key, cached: false });
      else if (event === "tile") onTile?.(d.i, decodeChunk(new Uint8Array(d.chunk)), d.meta);
      else if (event === "done") {
        // the IFC the conversion read: properties use it instead of reading it again
        if (d.blob && !stale() && this._model?.key === look.key && !(this._model.source instanceof Blob)) this._model.source = d.blob;
        done(d);
      }
    }, [ch.port2]);
    // the conversion's worker ends (and all of its memory with it) once it returns;
    // the io worker goes on writing what it was sent
    call.catch(() => {}).finally(() => {
      convert.terminate();
      if (this.convert === convert) this.convert = null;
    });
    const r = await Promise.race([finished, call]).catch((e) => {
      throw stale() ? cancelled() : e;
    });
    if (stale()) throw cancelled();
    return { cached: false, resumed: !!m, tiles: r.tiles, products: r.products, ms: performance.now() - t0 };
  }

  /** Tile `i` of the open model, read back from the cache (decoded). */
  async tile(i) {
    const r = await this.io.call("tile", { i });
    return decodeChunk(new Uint8Array(r.chunk));
  }

  /** `op` on the worker `port()` gives; a rejected promise (never a throw) when no model is open. */
  _ask(port, op, args) {
    try {
      return port().call(op, args);
    } catch (e) {
      return Promise.reject(e);
    }
  }

  /** `{entity, properties, units}` of a product (the first call opens the IFC, in a worker of its own). */
  properties(id) {
    return this._ask(() => this._props(), "properties", { id });
  }

  /** The spatial structure of the open model: `[{id, type, name, guid, children}]`. */
  tree() {
    return this._ask(() => this._props(), "tree");
  }

  /** Schema, header and entity counts of the open model. */
  info() {
    return this._ask(() => this._props(), "info");
  }

  /**
   * Objects as flat records: `{types?, where?, select?, limit?}` as in the
   * `elements` operation (fields: id, type, name, storey, type_name, material,
   * `Pset.Prop`, ..). `select: ["id", "material"]` keeps it small.
   */
  elements(query = {}) {
    return this._ask(() => this._props(), "elements", { query });
  }

  /** The project's units and those of `Pset.Property` fields: `{project, fields}`. */
  units(fields = []) {
    return this._ask(() => this._props(), "units", { fields });
  }

  /** Counts (and sums) grouped by fields: `{types?, where?, by, sum?}`. */
  group(query) {
    return this._ask(() => this._props(), "group", { query });
  }

  /** Check the open model against rules (as `IfcModel.validate`): the report. */
  validate(rules, options = {}) {
    return this._ask(() => this._props(), "validate", { rules, options });
  }

  /** The value of a formula on each element of `{types?, where?, limit?}` (as `IfcModel.evaluate`). */
  evaluate(formula, query = {}) {
    return this._ask(() => this._props(), "evaluate", { formula, query });
  }

  /**
   * The open model in another format, made in the worker: `format` and
   * `options` as in `IfcModel.convert` (csv, xlsx, sqlite, parquet, xer, glb,
   * gltf, usd, ...). Resolves to `{data: Uint8Array, report}`.
   */
  exportModel(format, options = {}) {
    return this._ask(() => this._props(), "exportModel", { format, options });
  }

  /**
   * Clash tests on the open model, and against `others` (`[{name, source: File|Blob}]`,
   * opened for the tests only): `tests` as in the `clash` operation. `name`
   * names the open model in the report (and in a test's `a.models` / `b.models`).
   */
  clash(tests, { name = "model", others = [] } = {}) {
    return this._ask(() => this._clash(), "clash", { tests, name, others });
  }

  /**
   * The clash worker of the open model: its own copy of the IFC, with every
   * thread (when the page is cross-origin isolated), and the geometry of the
   * last run kept for the next; stopped after `idleMs` unused.
   */
  _clash() {
    if (!this._model) throw new Error("no model is open");
    if (!this.clashPort) {
      this.clashPort = new Port();
      this.clashPort.call("init", { role: "clash", cache: this.cache, threads: this.threads, ...this._model }).catch(() => {});
    }
    clearTimeout(this._clashIdle);
    this._clashIdle = setTimeout(() => this._stopClash(), this.idleMs);
    return this.clashPort;
  }

  /** Start the clash worker and open the model in it now (when the clash tools open). */
  warmClash() {
    if (!this._model || this.convert) return Promise.resolve(false);
    // opens the model there and meshes it: the first run then only checks
    if (this.clashReady) return Promise.resolve(true);
    const port = this._clash();
    return (this._clashWarm ??= port.call("clashPrepare").then(() => {
      if (this.clashPort === port) this.clashReady = true;
      return true;
    }).finally(() => (this._clashWarm = null)));
  }

  _stopClash() {
    clearTimeout(this._clashIdle);
    this.clashPort?.terminate();
    this.clashPort = null;
    this._clashWarm = null;
    /** Whether the clash worker has the open model meshed (see `warmClash`). */
    this.clashReady = false;
  }

  /** The properties worker of the open model, started if needed; stopped after `idleMs` unused. */
  _props() {
    if (!this._model) throw new Error("no model is open");
    if (!this.props) {
      this.props = new Port();
      this.props.call("init", { role: "props", cache: this.cache, ...this._model }).catch(() => {});
    }
    clearTimeout(this._idle);
    this._idle = setTimeout(() => this._stopProps(), this.idleMs);
    return this.props;
  }

  _stopProps() {
    clearTimeout(this._idle);
    this.props?.terminate();
    this.props = null;
  }

  /**
   * Open the IFC for properties now (call when idle, so the first click is
   * instant). It takes about the IFC's size in memory, given back when no
   * query came for `idleMs` (10 minutes).
   */
  warm() {
    // not while converting: it would read the IFC a second time, in parallel
    if (!this._model || this.convert) return Promise.resolve(false);
    return this._ask(() => this._props(), "warm");
  }

  /** Delete every cached model. */
  clearCache() {
    return this.io.call("clearCache");
  }

  terminate() {
    this.convert?.terminate();
    this._stopProps();
    this._stopClash();
    this.io.terminate();
  }
}

/** A worker and its requests. */
class Port {
  constructor() {
    this.worker = moduleWorker(new URL(import.meta.url));
    this.pending = new Map();
    this.next = 1;
    this.worker.onmessage = (e) => {
      const { rid, event, error, ...rest } = e.data;
      const p = this.pending.get(rid);
      if (!p) return;
      if (event) return p.on?.(event, rest);
      this.pending.delete(rid);
      error ? p.reject(Object.assign(new Error(error.message), { code: error.code })) : p.resolve(rest.result);
    };
    this.worker.onerror = (e) => this.fail(new Error(e.message || "worker failed"));
  }
  call(op, args = {}, on = null, transfer = []) {
    // `rid`: the request; `id` is free for arguments (a product id)
    const rid = this.next++;
    return new Promise((resolve, reject) => {
      this.pending.set(rid, { resolve, reject, on });
      this.worker.postMessage({ ...args, rid, op }, transfer);
    });
  }
  fail(err) {
    for (const p of this.pending.values()) p.reject(err);
    this.pending.clear();
  }
  terminate() {
    this.worker.terminate();
    this.fail(new Error("cancelled"));
  }
}

// ------------------------------------------------------------------ worker side

const inWorker = typeof WorkerGlobalScope !== "undefined" && self instanceof WorkerGlobalScope;
if (inWorker) {
  let useCache = true, threads = 1;
  let ifc = null; // the module, loaded when first needed
  // io: the open model's cache key. props: also where its IFC can be read from
  let key = null, source = null, model = null, opening = null;
  // clash: the other models of the tests, open between runs (by name, size, date)
  const extraModels = new Map();

  // writer: cache folders open for writing, the writes still to do (in order),
  // and when each file's latest write is done
  const stores = {};
  let queue = Promise.resolve();
  const written = new Map(); // "key/name" -> promise



  // the promise is kept, not only the module: a second caller while the first
  // still loads gets the same module (two would load, and a model opened in
  // one would be used with the other)
  let loadingModule = null;
  const module = (n) => (loadingModule ??= load(undefined, { threads: n }).then((m) => (ifc = m), (e) => {
    loadingModule = null;
    throw e;
  }));

  /** The open model for property queries, read from the File, the cached copy or the URL. */
  const openModel = () => (opening ??= (async () => {
    let blob = source instanceof Blob ? source : null;
    if (!blob && key && (await cacheFile(key, "source.done"))) blob = await cacheFile(key, "source");
    if (!blob && typeof source === "string") blob = await download(source);
    if (!blob) throw new Error("no model is open");
    await module(1);
    model = await ifc.openBlob(blob);
    return model;
  })().catch((e) => {
    opening = null;
    throw e;
  }));
  const withModel = async (f) => f(await openModel());

  const ops = {
    async init({ role, cache, threads: n, source: src, key: k }) {
      useCache = cache !== false && !!navigator.storage?.getDirectory;
      if (role === "props" || role === "clash") {
        source = src;
        key = k;
      }
      // the clash worker meshes with every thread
      if (role === "clash") await module(n);
      if (role === "convert") {
        threads = n;
        await module(n);
      }
      return { cache: useCache };
    },

    /** The cache key of a source and what the cache holds for it (io). */
    async lookup({ source: src, stream }) {
      // without the cache there is no key, but a File or the bytes are still what is read
      const found = useCache ? await keyOf(src, stream) : { key: null, blob: src instanceof Blob ? src : undefined };
      key = found.key;
      const manifest = key ? await readManifest(key) : null;
      // a URL whose validators are unknown had to be downloaded: the bytes go back
      return { key, manifest, blob: found.blob };
    },

    async tile({ i }, _emit, transfer) {
      // a tile of a conversion still running may not be written yet: wait for
      // that file only, not for everything queued after it
      await written.get(`${key}/t${i}`);
      const f = key && (await cacheFile(key, `t${i}`));
      if (!f) throw new Error(`tile ${i} is not cached`);
      const chunk = await f.arrayBuffer();
      transfer.push(chunk);
      return { chunk };
    },

    async properties({ id }) {
      return withModel((m) => m.properties(id));
    },
    async info() {
      return withModel((m) => m.info());
    },
    async tree() {
      return withModel((m) => m.tree());
    },
    async elements({ query }) {
      return withModel((m) => m.elements(query));
    },
    async group({ query }) {
      return withModel((m) => m.group(query));
    },
    async units({ fields }) {
      return withModel((m) => m.units(fields));
    },
    async validate({ rules, options }) {
      return withModel((m) => m.validate(rules, options));
    },
    async evaluate({ formula, query }) {
      return withModel((m) => m.evaluate(formula, query));
    },
    async exportModel({ format, options }, _emit, transfer) {
      const r = await withModel((m) => m.convert(format, options));
      // the bytes move to the page instead of being copied
      const data = r.data.byteOffset === 0 && r.data.byteLength === r.data.buffer.byteLength ? r.data : r.data.slice();
      transfer.push(data.buffer);
      return { data, report: r.report };
    },
    async clash({ tests, name, others }) {
      const m = await openModel();
      // other models stay open (with their geometry) while they are asked for
      const sig = (f) => `${f.name}|${f.size}|${f.lastModified ?? ""}`;
      const want = new Set((others ?? []).map((o) => sig(o.source)));
      for (const [k, x] of extraModels) if (!want.has(k)) {
        x.close();
        extraModels.delete(k);
      }
      if (!others?.length) return { ...m.clash(tests, { name }), threads: ifc.threads };
      const list = [{ model: m, name }];
      for (const o of others) {
        const k = sig(o.source);
        if (!extraModels.has(k)) extraModels.set(k, await ifc.openBlob(o.source));
        list.push({ model: extraModels.get(k), name: o.name });
      }
      return { ...ifc.clash(list, tests), threads: ifc.threads };
    },
    async warm() {
      return withModel(() => true);
    },
    async clashPrepare() {
      const m = await openModel();
      return m.prepareClash?.() ?? null;
    },

    /** Convert (or resume) a model into tiles (convert worker). */
    async convert({ source: src, key: k, stream, resume, sink: port }, emit) {
      const sink = k && useCache ? port : null;
      const put = (name, data, transfer = []) => sink?.postMessage({ key: k, name, data }, transfer);
      emit("progress", { phase: "read" });
      let blob = src instanceof Blob ? src : null, m, bytes = blob?.size ?? 0;
      if (!blob) {
        const res = await fetch(src);
        if (!res.ok) throw new Error(`cannot download ${src}: HTTP ${res.status}`);
        // with Content-Encoding the browser unpacks the body: its length is not Content-Length
        const coded = (res.headers.get("content-encoding") ?? "identity") !== "identity";
        const size = coded ? 0 : +res.headers.get("content-length") || 0;
        // straight into the module as it arrives (a gzip file unpacked on the way),
        // each piece as downloaded then onto disk (a copy for properties later):
        // never all of it in JavaScript
        let last = 0;
        m = await ifc.openStream(res.body, size, (piece, n) => {
          bytes = n;
          put("source", { part: piece }, [piece.buffer]);
          if (n - last < 16 << 20 && n !== size) return;
          last = n;
          emit("progress", { phase: "download", done: n, total: size });
        }, { unpackedSize: () => gzipSize(src, size) });
        put("source", { end: bytes });
      }
      m ??= await ifc.openBlob(blob);
      emit("progress", { phase: "prepare" });
      const skip = resume?.done ?? 0;
      const info = { ...m.streamBegin({ ...stream, skip }), schema: m.info().schema, bytes: blob?.size ?? bytes };
      const manifest = resume ?? { format: CACHE_FORMAT, info, tiles: [], done: 0, complete: false };
      emit("manifest", { manifest });
      // disk writes go to the io worker, so they never hold up the next tile and
      // what was sent is still written if this worker is stopped
      // the manifest names every tile so far: written after its tiles (never one
      // not written), at most a few times a second (it grows with the model)
      let saved = 0;
      let size = manifest.tiles.length ? TILE_TRIANGLES : TILE_FIRST;
      for (let c; (c = m.streamNext(size)); size = Math.min(TILE_TRIANGLES, size * 2)) {
        const i = manifest.tiles.length, meta = chunkMeta(c.buffer);
        manifest.tiles.push(meta);
        manifest.done = meta.progress[0];
        const copy = sink ? c.slice() : c;
        emit("tile", { i, meta, chunk: copy.buffer }, [copy.buffer]);
        put(`t${i}`, c, [c.buffer]);
        if (performance.now() - saved > 250) {
          put("manifest.json", JSON.stringify(manifest));
          saved = performance.now();
        }
        emit("progress", { phase: "tiles", done: meta.progress[0], total: meta.progress[1] });
      }
      manifest.complete = true;
      put("manifest.json", JSON.stringify(manifest));
      m.close();
      emit("done", { tiles: manifest.tiles.length, products: info.products, blob: src instanceof File || !blob ? undefined : blob });
      // a copy of a downloaded IFC, for properties in later sessions without downloading it again
      if (blob && !(src instanceof File)) put("source", blob);
      sink?.close();
      return { tiles: manifest.tiles.length, products: info.products };
    },

    /** Take the cache writes of a conversion, written in order (io worker). */
    async sink({ port }) {
      port.onmessage = ({ data: { key: k, name, data } }) => {
        stores[k] ??= tileStore(k);
        const file = `${k}/${name}`;
        const done = (queue = queue
          .then(async () => {
            const s = await stores[k];
            if (!s) return;
            if (data?.part || data?.end) return s.append(name, data);
            if (name === "source" && (await s.has("source.done"))) return;
            await s.write(name, data);
            if (name === "source") await s.write("source.done", "");
          })
          .catch(() => {}));
        written.set(file, done);
        done.then(() => written.get(file) === done && written.delete(file));
      };
      return true;
    },

    async clearCache() {
      const root = await navigator.storage.getDirectory();
      await root.removeEntry(CACHE_DIR, { recursive: true }).catch(() => {});
      return true;
    },
  };

  self.onmessage = async (e) => {
    const { rid, op, ...args } = e.data;
    const emit = (event, data, transfer = []) => self.postMessage({ ...data, rid, event }, transfer);
    const transfer = [];
    try {
      const fn = ops[op];
      if (!fn) throw new Error(`unknown op ${op}`);
      self.postMessage({ rid, result: await fn(args, emit, transfer) }, transfer);
    } catch (err) {
      self.postMessage({ rid, error: { message: String(err?.message ?? err), code: err?.code } });
    }
  };
}

async function download(url) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`cannot download ${url}: HTTP ${res.status}`);
  return res.blob();
}

/** What a renderer needs to know of a tile before (or without) loading it. */
export function chunkMeta(buf) {
  const n = new DataView(buf, 0, 4).getUint32(0, true);
  const head = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 4, n)));
  const data = (4 + n + 3) & ~3, p = head.products;
  const types = {};
  const ty = new Uint32Array(buf, data + p.type, p.count);
  for (let i = 0; i < p.count; i++) {
    const t = p.types[ty[i]];
    types[t] = (types[t] ?? 0) + 1;
  }
  const geomTris = head.geometries.reduce((a, g) => a + g.triangles, 0);
  // shared geometries drawn here but defined by an earlier tile (load that one first)
  const defined = new Set(head.geometries.map((g) => g.key)), uses = new Set();
  const it = head.instances, keys = new Uint32Array(buf, data + it.keys, it.count * 2);
  for (let i = 0; i < it.count; i++) {
    const k = keys[2 * i] + keys[2 * i + 1] * 4294967296;
    if (!defined.has(k)) uses.add(k);
  }
  return {
    bounds: head.bounds, rank: head.rank, bytes: buf.byteLength, products: p.count, types,
    triangles: head.batches.reduce((a, b) => a + b.triangles, 0),
    instances: head.instances.count, geometryTriangles: geomTris, progress: head.progress,
    // shared geometries this tile defines (tiles that use them need it first)
    defines: head.geometries.map((g) => g.key),
    uses: [...uses],
  };
}

// ------------------------------------------------------------------ OPFS cache
//
// One folder per model and options: tiles t0, t1, ..., `manifest.json` (rewritten
// after every tile: an interrupted conversion resumes from it) and `source`, a
// copy of a downloaded IFC. The key of a File is its name, size and date; of a
// URL its ETag / Last-Modified and length (a HEAD request: nothing is
// downloaded for a cached model); otherwise a hash of its first and last MB.

const hex = (buf) => [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
const sha = async (text) => hex(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));

async function keyOf(source, stream) {
  // what the model is read from, returned in every case (also without a key)
  let blob = source instanceof Blob ? source : typeof source === "string" ? undefined : new Blob([source]);
  try {
    let id;
    if (typeof File !== "undefined" && source instanceof File) id = `file|${source.name}|${source.size}|${source.lastModified}`;
    else if (typeof source === "string") {
      const head = await fetch(source, { method: "HEAD" }).catch(() => null);
      const tag = head?.ok && (head.headers.get("etag") || head.headers.get("last-modified"));
      // a signed download link changes with every link: the version is the tag, not the signature
      const u = new URL(source, location.href);
      u.searchParams.delete("sig");
      u.searchParams.delete("expires");
      if (tag) id = `url|${u.href}|${tag}|${head.headers.get("content-length")}`;
      else blob = await download(source);
    }
    if (!id) {
      const MB = 1 << 20;
      const ends = new Uint8Array(await new Blob([blob.slice(0, MB), blob.slice(Math.max(0, blob.size - MB))]).arrayBuffer());
      id = `bytes|${blob.size}|${hex(await crypto.subtle.digest("SHA-256", ends))}`;
    }
    return { key: (await sha(`${CACHE_FORMAT}|${id}|${JSON.stringify(stream ?? {})}`)).slice(0, 32), blob };
  } catch {
    return { key: null, blob };
  }
}

async function folder(key, create) {
  const root = await navigator.storage.getDirectory();
  const dir = await root.getDirectoryHandle(CACHE_DIR, { create });
  return dir.getDirectoryHandle(key, { create });
}

async function cacheFile(key, name) {
  try {
    return await (await (await folder(key, false)).getFileHandle(name)).getFile();
  } catch {
    return null;
  }
}

async function readManifest(key) {
  try {
    const m = JSON.parse(await (await cacheFile(key, "manifest.json")).text());
    return m.format === CACHE_FORMAT ? m : null;
  } catch {
    return null;
  }
}

/** Writes into a model's folder; stops quietly when storage runs out (the entry is then dropped). */
async function tileStore(key) {
  let dir;
  try {
    // ask the browser not to evict the cache under storage pressure
    await navigator.storage.persist?.().catch(() => {});
    const { quota = 0, usage = 0 } = (await navigator.storage.estimate?.()) ?? {};
    if (quota && quota - usage < 256 << 20) return null;
    dir = await folder(key, true);
  } catch {
    return null;
  }
  let failed = false;
  const open = new Map(); // name -> sync handle and length, for files written in parts
  return {
    async has(name) {
      return !!(await dir.getFileHandle(name).catch(() => null));
    },
    /** A file in parts (`{part}` ... then `{end: size}`); `<name>.done` marks it whole. */
    async append(name, { part, end }) {
      if (failed) return;
      try {
        let f = open.get(name);
        if (!f) {
          if (end != null || (await this.has(`${name}.done`))) return;
          const fh = await dir.getFileHandle(name, { create: true });
          f = { h: await fh.createSyncAccessHandle(), at: 0 };
          f.h.truncate(0);
          open.set(name, f);
        }
        if (part) f.at += f.h.write(part, { at: f.at });
        if (end != null) {
          f.h.flush();
          f.h.close();
          open.delete(name);
          if (f.at === end) await writeFile(dir, `${name}.done`, "");
        }
      } catch {
        failed = true;
      }
    },
    async write(name, data) {
      if (failed) return;
      try {
        await writeFile(dir, name, data);
      } catch {
        failed = true;
        const parent = await (await navigator.storage.getDirectory()).getDirectoryHandle(CACHE_DIR).catch(() => null);
        await parent?.removeEntry(key, { recursive: true }).catch(() => {});
      }
    },
  };
}

async function writeFile(dir, name, data) {
  const fh = await dir.getFileHandle(name, { create: true });
  if (!fh.createSyncAccessHandle) {
    const w = await fh.createWritable();
    await w.write(data);
    return w.close();
  }
  // workers: synchronous handles are the fast path (and Safari's only one)
  const h = await fh.createSyncAccessHandle();
  try {
    h.truncate(0);
    if (data instanceof Blob) {
      // a big file goes through in pieces, never whole in memory
      let at = 0;
      const reader = data.stream().getReader();
      for (let r; !(r = await reader.read()).done; at += r.value.length) h.write(r.value, { at });
    } else h.write(typeof data === "string" ? new TextEncoder().encode(data) : data, { at: 0 });
    h.flush();
  } finally {
    h.close();
  }
}
