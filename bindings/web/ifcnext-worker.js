// ifcnext in a Web Worker: the page stays responsive while a model is read,
// geometry arrives chunk by chunk, and a model seen before loads from a cache
// in the browser's private file system (OPFS).
//
//   import { IfcEngine } from "./ifcnext-worker.js";
//   const engine = await IfcEngine.create();               // threads: all cores when cross-origin isolated
//   const info = await engine.open(file, {
//     onBegin: ({ products, offset, cached }) => ...,      // before the first chunk
//     onChunk: (chunk) => view.add(chunk),                 // decodeChunk() result
//   });                                                    // {products, chunks, triangles, cached, ms}
//   const { entity, properties } = await engine.properties(id);
//
// The same file is the worker script: `new Worker(this file, {type: "module"})`.
// With threads the page must be cross-origin isolated (COOP: same-origin,
// COEP: require-corp); otherwise the single-threaded module is used.
import { load, decodeChunk } from "./ifcnext.js";

/** Bump when the chunk format changes: older cache entries are ignored. */
const CACHE_FORMAT = 1;
const CACHE_DIR = "ifcnext-chunks";
/** Triangles per chunk. */
const CHUNK_TRIANGLES = 1_000_000;

// ------------------------------------------------------------------ page side

export class IfcEngine {
  /**
   * Start the worker and load the module. `threads`: worker threads for
   * tessellation (default: the machine's cores, 1 without cross-origin isolation).
   * `cache`: keep chunks of opened files in OPFS (default true).
   */
  static async create({ threads = globalThis.navigator?.hardwareConcurrency ?? 4, cache = true, wasm } = {}) {
    const worker = new Worker(new URL(import.meta.url), { type: "module" });
    const engine = new IfcEngine(worker);
    engine.threads = (await engine._call("init", { threads, cache, wasm: wasm && String(wasm) })).threads;
    return engine;
  }

  constructor(worker) {
    this.worker = worker;
    this.pending = new Map();
    this.next = 1;
    worker.onmessage = (e) => {
      const { rid, event, error, ...rest } = e.data;
      const p = this.pending.get(rid);
      if (!p) return;
      if (event) return p.on?.(event, rest);
      this.pending.delete(rid);
      error ? p.reject(Object.assign(new Error(error.message), { code: error.code })) : p.resolve(rest.result);
    };
    worker.onerror = (e) => {
      for (const p of this.pending.values()) p.reject(new Error(e.message || "worker failed"));
      this.pending.clear();
    };
  }

  _call(op, args = {}, on = null, transfer = []) {
    // `rid`: the request; `id` is free for arguments (a product id)
    const rid = this.next++;
    return new Promise((resolve, reject) => {
      this.pending.set(rid, { resolve, reject, on });
      this.worker.postMessage({ ...args, rid, op }, transfer);
    });
  }

  /**
   * Open a model: a File/Blob (gzip is detected), ArrayBuffer or URL, and
   * stream its geometry. `opts`: `onBegin({products, offset, cached})`,
   * `onChunk(chunk)` (decoded, see decodeChunk), `onProgress({phase})`, and
   * stream options (`types`, `exclude`, `instancing`, `quantize`). Resolves when
   * every chunk was delivered; the model stays open for `properties`.
   */
  open(source, { onBegin, onChunk, onProgress, ...stream } = {}) {
    const on = (event, data) => {
      if (event === "begin") onBegin?.(data);
      else if (event === "chunk") onChunk?.(decodeChunk(new Uint8Array(data.chunk)));
      else if (event === "progress") onProgress?.(data);
    };
    const src = source instanceof URL ? String(source) : source;
    return this._call("open", { source: src, stream }, on);
  }

  /** `{entity, properties}` of a product of the open model. */
  properties(id) {
    return this._call("properties", { id });
  }

  /** Schema, header and entity counts of the open model. */
  info() {
    return this._call("info");
  }

  /** Delete every cached model. */
  clearCache() {
    return this._call("clearCache");
  }

  terminate() {
    this.worker.terminate();
  }
}

// ------------------------------------------------------------------ worker side

const inWorker = typeof WorkerGlobalScope !== "undefined" && self instanceof WorkerGlobalScope;
if (inWorker) {
  let ifc = null, model = null, useCache = true, opened = 0;
  // the model of a cached open is read after its chunks went out: calls wait for it
  let modelReady = Promise.resolve();

  const ops = {
    async init({ threads, cache, wasm }) {
      useCache = cache && !!navigator.storage?.getDirectory;
      ifc = await load(wasm, { threads });
      return { threads: ifc.threads };
    },

    async open({ source, stream }, emit) {
      const t0 = performance.now(), mine = ++opened;
      await modelReady.catch(() => {});
      model?.close();
      model = null;
      const blob = await toBlob(source);
      const key = useCache && (await cacheKey(blob, stream));
      const hit = key && (await cacheRead(key));
      if (hit) {
        emit("begin", { ...hit.info, cached: true });
        let triangles = 0;
        for (const c of hit.chunks) {
          const buf = await c.arrayBuffer();
          triangles += chunkTriangles(buf);
          emit("chunk", { chunk: buf }, [buf]);
        }
        const ms = performance.now() - t0;
        // properties need the model: read it now, without holding up the view
        modelReady = ifc.openBlob(blob).then((m) => {
          if (mine === opened) model = m;
          else m.close();
        });
        return { products: hit.info.products, chunks: hit.chunks.length, triangles, cached: true, ms };
      }
      emit("progress", { phase: "read" });
      model = await ifc.openBlob(blob);
      modelReady = Promise.resolve();
      emit("progress", { phase: "prepare" });
      const info = model.streamBegin(stream);
      emit("begin", { ...info, cached: false });
      const writer = key ? await cacheWriter(key) : null;
      let chunks = 0, triangles = 0;
      for (let c; (c = model.streamNext(CHUNK_TRIANGLES)); chunks++) {
        triangles += chunkTriangles(c.buffer);
        await writer?.add(c);
        emit("chunk", { chunk: c.buffer }, [c.buffer]);
      }
      await writer?.finish(info);
      return { products: info.products, chunks, triangles, cached: false, ms: performance.now() - t0 };
    },

    async properties({ id }) {
      await modelReady;
      if (!model) throw new Error("no model is open");
      return model.properties(id);
    },

    async info() {
      await modelReady;
      if (!model) throw new Error("no model is open");
      return model.info();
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
    try {
      const fn = ops[op];
      if (!fn) throw new Error(`unknown op ${op}`);
      self.postMessage({ rid, result: await fn(args, emit) });
    } catch (err) {
      self.postMessage({ rid, error: { message: String(err?.message ?? err), code: err?.code } });
    }
  };
}

async function toBlob(source) {
  if (source instanceof Blob) return source;
  if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) return new Blob([source]);
  const res = await fetch(source);
  if (!res.ok) throw new Error(`cannot download ${source}: HTTP ${res.status}`);
  return res.blob();
}

/** Triangles in a raw chunk (its batches; instances are not counted). */
function chunkTriangles(buf) {
  const n = new DataView(buf, 0, 4).getUint32(0, true);
  const head = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 4, n)));
  return head.batches.reduce((a, b) => a + b.triangles, 0);
}

// ------------------------------------------------------------------ OPFS cache
//
// One folder per model: chunk files 0, 1, ... and `info.json`, written last,
// which marks the entry complete. The key is the file's name, size and date
// (a File) or a hash of its first and last MB (other blobs), plus the stream
// options and the cache format.

async function cacheKey(blob, stream) {
  try {
    let id;
    if (typeof File !== "undefined" && blob instanceof File) id = `${blob.name}|${blob.size}|${blob.lastModified}`;
    else {
      const MB = 1 << 20;
      const parts = [blob.slice(0, MB), blob.slice(Math.max(0, blob.size - MB))];
      const bytes = new Uint8Array(await new Blob(parts).arrayBuffer());
      id = `${blob.size}|${hex(await crypto.subtle.digest("SHA-256", bytes))}`;
    }
    const text = `${CACHE_FORMAT}|${id}|${JSON.stringify(stream ?? {})}`;
    return hex(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text))).slice(0, 32);
  } catch {
    return null;
  }
}

const hex = (buf) => [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");

async function cacheFolder(key, create) {
  const root = await navigator.storage.getDirectory();
  const dir = await root.getDirectoryHandle(CACHE_DIR, { create });
  return dir.getDirectoryHandle(key, { create });
}

async function cacheRead(key) {
  try {
    const dir = await cacheFolder(key, false);
    const info = JSON.parse(await (await (await dir.getFileHandle("info.json")).getFile()).text());
    const chunks = [];
    for (let i = 0; i < info.chunks; i++) chunks.push(await (await dir.getFileHandle(String(i))).getFile());
    return { info: info.info, chunks };
  } catch {
    return null;
  }
}

async function write(dir, name, bytes) {
  const fh = await dir.getFileHandle(name, { create: true });
  if (fh.createSyncAccessHandle) {
    // workers: synchronous handles are the fast path (and Safari's only one)
    const h = await fh.createSyncAccessHandle();
    try {
      h.truncate(0);
      h.write(bytes, { at: 0 });
      h.flush();
    } finally {
      h.close();
    }
  } else {
    const w = await fh.createWritable();
    await w.write(bytes);
    await w.close();
  }
}

/** Writes chunks as they come; gives up quietly (and removes the entry) when storage runs out. */
async function cacheWriter(key) {
  let dir;
  try {
    const { quota = 0, usage = 0 } = (await navigator.storage.estimate?.()) ?? {};
    if (quota && quota - usage < 64 << 20) return null;
    dir = await cacheFolder(key, true);
  } catch {
    return null;
  }
  let n = 0, failed = false;
  const drop = async () => {
    failed = true;
    const root = await navigator.storage.getDirectory();
    const parent = await root.getDirectoryHandle(CACHE_DIR).catch(() => null);
    await parent?.removeEntry(key, { recursive: true }).catch(() => {});
  };
  return {
    async add(bytes) {
      if (failed) return;
      try {
        await write(dir, String(n++), bytes);
      } catch {
        await drop();
      }
    },
    async finish(info) {
      if (failed) return;
      try {
        await write(dir, "info.json", new TextEncoder().encode(JSON.stringify({ chunks: n, info })));
      } catch {
        await drop();
      }
    },
  };
}
