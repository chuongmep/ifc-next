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
// Two kinds of worker run this file:
// * io: always there, light. Looks models up in the cache, reads tiles, and
//   answers property queries (it opens the IFC lazily, on one thread).
// * convert: started for a model that is not (fully) cached, with every core
//   when the page is cross-origin isolated (COOP same-origin, COEP
//   require-corp). It writes tiles as it goes, so an interrupted conversion
//   resumes where it stopped. It is terminated when done, which gives all of
//   its WebAssembly memory back at once (wasm memory never shrinks otherwise).
import { load, decodeChunk } from "./ifcnext.js";

/** Bump when the chunk format or layout changes: older cache entries are ignored. */
const CACHE_FORMAT = 2;
const CACHE_DIR = "ifcnext-tiles";
/** Triangles per tile: small enough to cull, upload and evict one at a time. */
const TILE_TRIANGLES = 300_000;

// ------------------------------------------------------------------ page side

export class IfcEngine {
  /**
   * `threads`: tessellation threads for conversions (default: every core; one
   * without cross-origin isolation). `cache`: keep tiles in OPFS (default true).
   */
  static async create({ threads = globalThis.navigator?.hardwareConcurrency ?? 4, cache = true } = {}) {
    const engine = new IfcEngine();
    engine.threadsWanted = threads;
    engine.io = new Port();
    const r = await engine.io.call("init", { role: "io", cache });
    engine.cache = r.cache;
    engine.threads = typeof SharedArrayBuffer !== "undefined" && globalThis.crossOriginIsolated !== false ? threads : 1;
    engine._spare();
    return engine;
  }

  /** A conversion worker started ahead of need: its threads take a moment to start. */
  _spare() {
    const port = new Port();
    this.spare = port.call("init", { role: "convert", threads: this.threadsWanted, cache: this.cache }).then(() => port, () => null);
    this.spare.port = port;
  }

  async _converter() {
    const port = await this.spare;
    if (port) return port;
    const p = new Port();
    await p.call("init", { role: "convert", threads: this.threadsWanted, cache: this.cache });
    return p;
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
    const t0 = performance.now();
    const src = source instanceof URL ? String(source) : source;
    const look = await this.io.call("lookup", { source: src, stream });
    const m = look.manifest;
    if (m?.complete) {
      onManifest?.({ ...m, key: look.key, cached: true });
      return { cached: true, tiles: m.tiles.length, products: m.info.products, ms: performance.now() - t0 };
    }
    if (m) onManifest?.({ ...m, key: look.key, cached: true });
    // convert (or resume) in a worker of its own; the next one starts warming up now
    const convert = (this.convert = await this._converter());
    this.spare = null;
    let done;
    const finished = new Promise((resolve) => (done = resolve));
    const ch = new MessageChannel();
    await this.io.call("sink", { port: ch.port1 }, null, [ch.port1]);
    const args = { source: look.blob ?? src, key: look.key, stream, resume: m, sink: ch.port2 };
    const call = convert.call("convert", args, (event, d) => {
      if (event === "progress") onProgress?.(d);
      else if (event === "manifest" && !m) onManifest?.({ ...d.manifest, key: look.key, cached: false });
      else if (event === "tile") onTile?.(d.i, decodeChunk(new Uint8Array(d.chunk)), d.meta);
      else if (event === "done") {
        // the IFC the conversion read: properties use it instead of reading it again
        if (d.blob) this.io.call("setSource", { blob: d.blob }).catch(() => {});
        done(d);
      }
    }, [ch.port2]);
    // the conversion's worker ends (and all of its memory with it) once it returns;
    // the io worker goes on writing what it was sent
    call.catch(() => {}).finally(() => {
      convert.terminate();
      if (this.convert === convert) this.convert = null;
      if (!this.spare) this._spare();
    });
    const r = await Promise.race([finished, call]);
    return { cached: false, resumed: !!m, tiles: r.tiles, products: r.products, ms: performance.now() - t0 };
  }

  /** Tile `i` of the open model, read back from the cache (decoded). */
  async tile(i) {
    const r = await this.io.call("tile", { i });
    return decodeChunk(new Uint8Array(r.chunk));
  }

  /** `{entity, properties}` of a product (the first call opens the IFC, on the io worker). */
  properties(id) {
    return this.io.call("properties", { id });
  }

  /** Schema, header and entity counts of the open model. */
  info() {
    return this.io.call("info");
  }

  /** Open the IFC for properties now (call when idle, so the first click is instant). */
  warm() {
    return this.io.call("warm");
  }

  /** Delete every cached model. */
  clearCache() {
    return this.io.call("clearCache");
  }

  terminate() {
    this.convert?.terminate();
    this.spare?.port?.terminate();
    this.io.terminate();
  }
}

/** A worker and its requests. */
class Port {
  constructor() {
    this.worker = new Worker(new URL(import.meta.url), { type: "module" });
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
  // io: the open model's cache key and where its IFC can be read from
  let key = null, source = null, model = null, opening = null;

  // writer: cache folders open for writing, and the writes still to do (in order)
  const stores = {};
  let queue = Promise.resolve();

  const module = async (n) => (ifc ??= await load(undefined, { threads: n }));

  /** The open model for property queries, read from the File, the cached copy or the URL. */
  const openModel = () => (opening ??= (async () => {
    let blob = source instanceof Blob ? source : null;
    if (!blob && key) blob = await cacheFile(key, "source");
    if (!blob && typeof source === "string") blob = await download(source);
    if (!blob) throw new Error("no model is open");
    await module(1);
    model = await ifc.openBlob(blob);
    return model;
  })());

  const ops = {
    async init({ role, cache, threads: n }) {
      useCache = cache !== false && !!navigator.storage?.getDirectory;
      if (role === "convert") {
        threads = n;
        await module(n);
      }
      return { cache: useCache };
    },

    /** The cache key of a source and what the cache holds for it (io). */
    async lookup({ source: src, stream }) {
      model?.close();
      model = null;
      opening = null;
      source = src;
      const found = useCache ? await keyOf(src, stream) : { key: null };
      key = found.key;
      // a URL whose validators are unknown had to be downloaded: keep the bytes
      if (found.blob) source = found.blob;
      const manifest = key ? await readManifest(key) : null;
      return { key, manifest, blob: found.blob };
    },

    async setSource({ blob }) {
      if (!model && !(source instanceof Blob)) source = blob;
      return true;
    },

    async tile({ i }, _emit, transfer) {
      await queue; // a tile of a conversion still running may not be written yet
      const f = key && (await cacheFile(key, `t${i}`));
      if (!f) throw new Error(`tile ${i} is not cached`);
      const chunk = await f.arrayBuffer();
      transfer.push(chunk);
      return { chunk };
    },

    async properties({ id }) {
      return (await openModel()).properties(id);
    },
    async info() {
      return (await openModel()).info();
    },
    async warm() {
      await openModel();
      return true;
    },

    /** Convert (or resume) a model into tiles (convert worker). */
    async convert({ source: src, key: k, stream, resume, sink: port }, emit) {
      const sink = k && useCache ? port : null;
      emit("progress", { phase: "read" });
      const blob = src instanceof Blob ? src : await download(src);
      const m = await ifc.openBlob(blob);
      emit("progress", { phase: "prepare" });
      const skip = resume?.done ?? 0;
      const info = m.streamBegin({ ...stream, skip });
      const manifest = resume ?? { format: CACHE_FORMAT, info, tiles: [], done: 0, complete: false };
      emit("manifest", { manifest });
      // disk writes go to the io worker, so they never hold up the next tile and
      // what was sent is still written if this worker is stopped
      const put = (name, data, transfer = []) => sink?.postMessage({ key: k, name, data }, transfer);
      for (let c; (c = m.streamNext(TILE_TRIANGLES)); ) {
        const i = manifest.tiles.length, meta = chunkMeta(c.buffer);
        manifest.tiles.push(meta);
        manifest.done = meta.progress[0];
        const copy = sink ? c.slice() : c;
        emit("tile", { i, meta, chunk: copy.buffer }, [copy.buffer]);
        put(`t${i}`, c, [c.buffer]);
        // after its tile: a manifest never names a tile that is not written
        put("manifest.json", JSON.stringify(manifest));
        emit("progress", { phase: "tiles", done: meta.progress[0], total: meta.progress[1] });
      }
      manifest.complete = true;
      put("manifest.json", JSON.stringify(manifest));
      m.close();
      emit("done", { tiles: manifest.tiles.length, products: info.products, blob: src instanceof File ? undefined : blob });
      // a copy of a downloaded IFC, for properties in later sessions without downloading it again
      if (!(src instanceof File)) put("source", blob);
      sink?.close();
      return { tiles: manifest.tiles.length, products: info.products };
    },

    /** Take the cache writes of a conversion, written in order (io worker). */
    async sink({ port }) {
      port.onmessage = ({ data: { key: k, name, data } }) => {
        stores[k] ??= tileStore(k);
        queue = queue
          .then(async () => {
            const s = await stores[k];
            if (!s || (name === "source" && (await s.has("source")))) return;
            await s.write(name, data);
          })
          .catch(() => {});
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
  return {
    bounds: head.bounds, rank: head.rank, bytes: buf.byteLength, products: p.count, types,
    triangles: head.batches.reduce((a, b) => a + b.triangles, 0),
    instances: head.instances.count, geometryTriangles: geomTris, progress: head.progress,
    // shared geometries this tile defines (tiles that use them need it first)
    defines: head.geometries.map((g) => g.key),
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
  try {
    let id, blob;
    if (typeof File !== "undefined" && source instanceof File) id = `file|${source.name}|${source.size}|${source.lastModified}`;
    else if (typeof source === "string") {
      const head = await fetch(source, { method: "HEAD" }).catch(() => null);
      const tag = head?.ok && (head.headers.get("etag") || head.headers.get("last-modified"));
      if (tag) id = `url|${new URL(source, location.href).href}|${tag}|${head.headers.get("content-length")}`;
      else blob = await download(source);
    } else blob = source instanceof Blob ? source : new Blob([source]);
    if (!id) {
      const MB = 1 << 20;
      const ends = new Uint8Array(await new Blob([blob.slice(0, MB), blob.slice(Math.max(0, blob.size - MB))]).arrayBuffer());
      id = `bytes|${blob.size}|${hex(await crypto.subtle.digest("SHA-256", ends))}`;
    }
    return { key: (await sha(`${CACHE_FORMAT}|${id}|${JSON.stringify(stream ?? {})}`)).slice(0, 32), blob };
  } catch {
    return { key: null, blob: source instanceof Blob ? source : undefined };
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
  return {
    async has(name) {
      return !!(await dir.getFileHandle(name).catch(() => null));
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
