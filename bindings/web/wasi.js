// What the threaded module (ifcnext-mt.wasm, target wasm32-wasip1-threads)
// imports: a few WASI calls and `wasi.thread-spawn`, which starts a thread
// on one of the helper workers started by `startThreads`.
//
// A thread blocks while it waits for work, which browsers forbid on the page's
// main thread: in a browser, use the threaded module inside a Worker (see
// ifcnext-worker.js). Node allows it anywhere.

const isNode = typeof process !== "undefined" && !!process.versions?.node;

/**
 * A module worker for the script at `url`. Browsers only start workers from the page's own origin,
 * so when the package is served from a CDN the worker is a same-origin blob that imports the script
 * (the CDN must allow CORS, as jsDelivr and unpkg do). Inside, `import.meta.url` is still `url`.
 */
export function moduleWorker(url) {
  const here = typeof location !== "undefined" ? location.origin : url.origin;
  if (url.origin === here) return new Worker(url, { type: "module" });
  const blob = new Blob([`import ${JSON.stringify(url.href)};`], { type: "text/javascript" });
  return new Worker(URL.createObjectURL(blob), { type: "module" });
}

/** WASI preview1 calls the module needs, over `memory()` (a WebAssembly.Memory getter). */
export function wasiImports(memory) {
  const dv = () => new DataView(memory().buffer);
  const bytes = (ptr, len) => new Uint8Array(memory().buffer, ptr, len);
  const decoders = {}; // fd -> TextDecoder
  return {
    random_get(ptr, len) {
      // getRandomValues refuses shared memory: fill a copy
      for (let at = 0; at < len; at += 65536) {
        const n = Math.min(65536, len - at), tmp = new Uint8Array(n);
        crypto.getRandomValues(tmp);
        bytes(ptr + at, n).set(tmp);
      }
      return 0;
    },
    environ_sizes_get(count, size) {
      dv().setUint32(count, 0, true);
      dv().setUint32(size, 0, true);
      return 0;
    },
    environ_get() { return 0; },
    clock_time_get(id, _precision, out) {
      const ms = id === 0 ? performance.timeOrigin + performance.now() : performance.now();
      dv().setBigUint64(out, BigInt(Math.round(ms * 1e6)), true);
      return 0;
    },
    fd_write(fd, iovs, n, written) {
      const v = dv();
      // one streaming decoder per stream: a character split between two
      // buffers (or two writes) is decoded whole
      const dec = (decoders[fd] ??= new TextDecoder());
      let total = 0, text = "";
      for (let i = 0; i < n; i++) {
        const ptr = v.getUint32(iovs + i * 8, true), len = v.getUint32(iovs + i * 8 + 4, true);
        text += dec.decode(bytes(ptr, len).slice(), { stream: true });
        total += len;
      }
      if (text) (fd === 2 ? console.error : console.log)(text.replace(/\n$/, ""));
      v.setUint32(written, total, true);
      return 0;
    },
    proc_exit(code) { throw new Error(`ifcnext exited with code ${code}`); },
    sched_yield() { return 0; },
    // No file system: the module never opens files here (the operations that
    // write files, such as convert to a path, are not offered in the browser),
    // but it links them. No preopened directory (EBADF ends the scan) and
    // every other file call is ENOSYS, which Rust's std reports as an error.
    fd_prestat_get() { return EBADF; },
    ...Object.fromEntries(FILE_CALLS.map((name) => [name, () => ENOSYS])),
  };
}

const EBADF = 8, ENOSYS = 52;
/** WASI file calls of the threaded module that the shim refuses (see `wasiImports`). */
const FILE_CALLS = ["fd_close", "fd_fdstat_get", "fd_prestat_dir_name", "fd_seek", "fd_sync", "path_filestat_get", "path_link", "path_open", "path_readlink", "path_rename", "path_unlink_file", "fd_read", "fd_filestat_get", "fd_readdir", "path_create_directory", "path_remove_directory"];

/** Imports for one instance of the threaded module. */
export function threadImports(memory, spawn) {
  return {
    env: { memory },
    wasi_snapshot_preview1: wasiImports(() => memory),
    wasi: { "thread-spawn": spawn },
  };
}

// helper mailbox, per worker: [state, tid, arg]; state 0 idle, 1 start, 2 running
const SLOT = 4;

async function newWorker() {
  const url = new URL("./thread-worker.js", import.meta.url);
  if (isNode) {
    const { Worker } = await import("node:worker_threads");
    const w = new Worker(url);
    w.unref();
    return { post: (m) => w.postMessage(m), once: (f) => w.once("message", f), terminate: () => w.terminate() };
  }
  const w = moduleWorker(url);
  return { post: (m) => w.postMessage(m), once: (f) => w.addEventListener("message", (e) => f(e.data), { once: true }), terminate: () => w.terminate() };
}

/**
 * Start `n` helper workers able to run threads of `module` over the shared
 * `memory`. Returns the `thread-spawn` import for the main instance.
 * `failures`: the name of a BroadcastChannel for the error of a thread that dies.
 */
export async function startThreads(module, memory, n, failures) {
  const ctl = new Int32Array(new SharedArrayBuffer(n * SLOT * 4));
  const workers = await Promise.all(Array.from({ length: n }, () => newWorker()));
  await Promise.all(workers.map((w, slot) => new Promise((ready, fail) => {
    w.once((m) => (m === "ready" ? ready() : fail(new Error(`ifcnext thread: ${m}`))));
    w.post({ module, memory, ctl, slot, failures });
  })));
  let nextTid = 1;
  const spawn = (arg) => {
    for (let slot = 0; slot < n; slot++) {
      if (Atomics.compareExchange(ctl, slot * SLOT, 0, 3) !== 0) continue; // 3: being filled
      const tid = nextTid++;
      ctl[slot * SLOT + 1] = tid;
      ctl[slot * SLOT + 2] = arg;
      Atomics.store(ctl, slot * SLOT, 1);
      Atomics.notify(ctl, slot * SLOT);
      return tid;
    }
    return -6; // EAGAIN: every helper is busy
  };
  spawn.terminate = () => workers.forEach((w) => w.terminate());
  return spawn;
}

/** The helper side: wait for a thread to start, run it, wait again. */
export function runThreadWorker(instance, ctl, slot) {
  for (;;) {
    Atomics.wait(ctl, slot * SLOT, 0);
    if (Atomics.load(ctl, slot * SLOT) !== 1) continue;
    const tid = ctl[slot * SLOT + 1], arg = ctl[slot * SLOT + 2];
    Atomics.store(ctl, slot * SLOT, 2);
    instance.exports.wasi_thread_start(tid, arg);
    Atomics.store(ctl, slot * SLOT, 0);
  }
}
