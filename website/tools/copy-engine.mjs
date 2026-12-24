// Copies what the live 3D demos (<View3D>) need into public/ (both folders are in .gitignore):
//
//   public/engine/    the browser engine and viewer from bindings/web, and three.js
//   public/samples/   the sample models the pages show
//
//   bun tools/copy-engine.mjs            (run by `bun run dev` and `bun run build`)
//   bun tools/copy-engine.mjs --strict   fail when the engine is not built (Cloudflare Pages)
//
// bindings/web/ifcnext.wasm is not in git: build it first with `sh bindings/web/build.sh` (or
// bindings/web/build.ps1). Without it the site still builds; the demos then show an error.
import { cpSync, existsSync, mkdirSync, rmSync, statSync, readdirSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const web = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repo = resolve(web, "..");
const engineSrc = join(repo, "bindings/web");
const engineOut = join(web, "public/engine");
const samplesOut = join(web, "public/samples");
const strict = process.argv.includes("--strict");

// single-threaded engine only: the docs pages are not cross-origin isolated, so the threaded
// build (ifcnext-mt.wasm) would never be used
const ENGINE_FILES = ["ifcnext.js", "ifcnext.wasm", "ifcnext-three.js", "ifcnext-worker.js", "ifcnext-viewer.js",
  "ifcnext-viewer.css", "wasi.js", "thread-worker.js", "viewer"];
const THREE_FILES = ["three.module.js", "three.core.js"];
const SAMPLES = { "apartment.ifc": "examples/web-viewer/samples/apartment.ifc", "wall_opening.ifc": "crates/ifcnext-core/tests/data/wall_opening.ifc" };

function copyEngine() {
  rmSync(engineOut, { recursive: true, force: true });
  mkdirSync(engineOut, { recursive: true });
  const missing = ENGINE_FILES.filter((f) => !existsSync(join(engineSrc, f)));
  for (const f of ENGINE_FILES.filter((f) => !missing.includes(f))) cpSync(join(engineSrc, f), join(engineOut, f), { recursive: true });
  const three = join(web, "node_modules/three/build");
  for (const f of THREE_FILES) cpSync(join(three, f), join(engineOut, f));
  return missing;
}

function copySamples() {
  mkdirSync(samplesOut, { recursive: true });
  for (const [name, from] of Object.entries(SAMPLES)) cpSync(join(repo, from), join(samplesOut, name));
}

const size = (dir) => readdirSync(dir, { recursive: true }).map((f) => join(dir, f))
  .filter((f) => statSync(f).isFile()).reduce((s, f) => s + statSync(f).size, 0);

const missing = copyEngine();
copySamples();
if (missing.length) {
  const msg = `copy-engine: missing in bindings/web: ${missing.join(", ")}. Build it: sh bindings/web/build.sh`;
  if (strict) { console.error(msg); process.exit(1); }
  console.warn(`${msg}\n  (the site builds, but the 3D demos will show an error)`);
}
console.log(`copy-engine: public/engine ${(size(engineOut) / 2 ** 20).toFixed(1)} MB, ${Object.keys(SAMPLES).length} samples`);
