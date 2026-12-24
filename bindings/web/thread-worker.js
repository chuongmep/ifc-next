// A helper worker of the threaded module: instantiates it over the shared
// memory, says "ready", then runs the threads it is handed (see wasi.js).
import { threadImports, runThreadWorker } from "./wasi.js";

async function start({ module, memory, ctl, slot, failures }, reply) {
  try {
    // a helper never spawns threads itself
    const instance = await WebAssembly.instantiate(module, threadImports(memory, () => -6));
    reply("ready");
    runThreadWorker(instance, ctl, slot);
  } catch (e) {
    reply(String(e?.message ?? e));
    // the thread that waits for this one is blocked and reads no message: tell
    // whoever can stop it (see `load`)
    if (failures) new BroadcastChannel(failures).postMessage(String(e?.message ?? e));
  }
}

if (typeof WorkerGlobalScope !== "undefined" && typeof self !== "undefined") {
  self.addEventListener("message", (e) => start(e.data, (m) => self.postMessage(m)), { once: true });
} else {
  const { parentPort } = await import("node:worker_threads");
  parentPort.once("message", (m) => start(m, (r) => parentPort.postMessage(r)));
}
