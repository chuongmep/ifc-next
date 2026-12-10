# ifcnext for the web (WebAssembly)

Open an `.ifc` file **in the browser** and render it. The ifcnext engine runs as
WebAssembly on the user's machine: no server, no upload, no conversion to glTF or
any other format. It parses the STEP file, tessellates the geometry and hands
WebGL typed arrays it can draw directly.

| File | What it is |
|---|---|
| `ifcnext.js` | Loader and API: `load()`, `open(bytes)`, `openBlob(file)`, `meshes()`, `streamBegin()` / `streamNext()`, `properties(id)`, `info()`, `count()`, `group()`, `get()` |
| `ifcnext-worker.js` | `IfcEngine`: the engine in a Web Worker, geometry streamed chunk by chunk, chunks cached in the browser (OPFS) |
| `ifcnext-three.js` | Optional three.js helpers: `IfcScene` (a whole model in two draw calls) and `IfcStreamScene` (chunks and instances as they arrive), both with `pick`, `highlight` and `setVisible` per element |
| `ifcnext.wasm` | The engine, one thread (about 1 MB, no imports). Built by `build.ps1` / `build.sh`, not committed |
| `ifcnext-mt.wasm` | The engine with threads (`wasm32-wasip1-threads`), used when the page is cross-origin isolated |
| `wasi.js`, `thread-worker.js` | What the threaded module needs: its few WASI imports and the worker threads it runs on |

## Build

```powershell
bindings/web/build.ps1      # or: sh bindings/web/build.sh
```

This needs Rust and adds the `wasm32-unknown-unknown` and `wasm32-wasip1-threads`
targets. It does not need wasm-bindgen, wasm-pack, Emscripten or a WASI SDK.

## Use

```js
import { load } from "./ifcnext.js";

const ifc = await load();                          // fetches ./ifcnext.wasm
const model = ifc.open(await file.arrayBuffer());  // a File from <input type=file> or a drop
const geo = model.meshes();                        // { offset, products, errors, batches }

for (const b of geo.batches) {
  b.positions; // Float32Array  x, y, z per vertex (metres, Y up, centred)
  b.colors;    // Uint8Array    r, g, b, a per vertex (the IFC style colours)
  b.indices;   // Uint32Array   3 per triangle
}
model.properties(geo.products[0].id); // { entity, properties: { Pset_WallCommon: {...}, ... } }
model.count({ types: ["IfcWall"], where: ["IsExternal=true"] });
model.close();
```

With three.js:

```js
import * as THREE from "three";
import { IfcScene } from "./ifcnext-three.js";

const view = new IfcScene(THREE, model.meshes());
scene.add(view.group);

const product = view.pick(raycaster.intersectObject(view.group)[0]); // { id, guid, type, name }
view.highlight(product, [245, 158, 11, 255]);
view.setVisible(view.byType("IFCSPACE"), false);
```

Other engines (Babylon.js, PlayCanvas, raw WebGL or WebGPU) take the same arrays.
`batches[0]` is opaque and `batches[1]` transparent. Each product's
`ranges: [[batch, firstVertex, vertexCount, firstTriangle, triangleCount], ...]`
says where its geometry lies in those arrays.

### `meshes(options)`

| Option | Default | Meaning |
|---|---|---|
| `types` | all products | Only these entity types, e.g. `["IfcWall", "IfcSlab"]` |
| `exclude` | `["IfcOpeningElement", "IfcSpace"]` | Types to leave out; replaces the default list |
| `center` | `true` | Move the model's centre to the origin. Georeferenced models lose precision in float32 far from it; `offset` says what was subtracted |

Failures are thrown as `IfcError` with a `code` (`ifc`, `bad_request`, `bad_handle`),
the same codes as the C ABI and the HTTP API.

## Large models: workers, streaming, threads, cache

For anything bigger than a few MB use `IfcEngine` and `IfcStreamScene`. The page
never blocks, the first geometry shows long before the last, and a model opened
before comes from a cache:

```js
import * as THREE from "three";
import { IfcEngine } from "./ifcnext-worker.js";
import { IfcStreamScene } from "./ifcnext-three.js";

const engine = await IfcEngine.create();          // threads: every core when cross-origin isolated
const view = new IfcStreamScene(THREE);
scene.add(view.group);
await engine.open(file, {                         // File, Blob, ArrayBuffer or URL; .ifc.gz is unpacked
  onChunk: (chunk) => view.add(chunk),            // about 1M triangles each
});
const p = view.pick(raycaster.intersectObject(view.group, true)[0]);   // {id, type, chunk, row}
const { entity, properties } = await engine.properties(p.id);
```

What makes it fast:

- **Streaming.** `streamBegin()` orders the products (building structure first,
  small items last, and by position within each group) and `streamNext()` returns
  chunks of about a million triangles. Each chunk is one compact region of the model.
- **Instancing.** A representation placed by 4 or more `IfcMappedItem`s (option
  `instancing`) is sent once, then as one 4x4 matrix per use. `IfcStreamScene`
  draws each one with an `InstancedMesh`.
- **Threads.** `ifcnext-mt.wasm` tessellates on every core (rayon over Web
  Workers). It needs `SharedArrayBuffer`, so the page must be served with
  `Cross-Origin-Opener-Policy: same-origin` and
  `Cross-Origin-Embedder-Policy: require-corp`
  (`node examples/web-viewer/serve.mjs` does). Without them the engine uses one thread.
- **Cache.** The worker writes every chunk to the browser's private file system
  (OPFS), keyed by file name, size and date. A second open reads chunks from disk
  without parsing the IFC, and reads the model for properties in the background.
  `engine.clearCache()` empties it.
- **Compact data.** Positions become normalised `int16` where a chunk is small enough
  for 0.5 mm steps (option `quantize`); product tables are binary.

The chunk format is documented at the top of `crates/ifcnext-wasm/src/stream.rs`;
`decodeChunk(raw)` turns a raw chunk into typed-array views.

## Performance

A generated 1.08 GB IFC4 model (1,456,000 products, 26.2 million triangles plus
364,000 instanced columns), Chrome, 20-core laptop, Intel Iris Xe graphics:

| | First geometry on screen | Everything loaded |
|---|---|---|
| Before this engine version (one thread, one buffer) | out of memory | out of memory |
| Threaded, first open (includes reading 1 GB over HTTP) | 5.1 s | 11.0 s |
| Threaded, second open (OPFS cache) | 1.9 s | 2.8 s |

In Node on the same machine (no download, no rendering): open 3.0 s, prepare
1.1 s, first chunk 0.4 s, all chunks 4.4 s, total 8.5 s; 2.3 GB of WebAssembly
memory. One thread: a 56 MB model streams in 1.9 s, 20 threads 0.7 s.

Drawing the whole 1 GB model takes about 70 ms per frame on that integrated GPU
(77 million triangles with the instances). Chunks outside the view are culled.

On a 5.4 MB model with 8,000 elements and 604,000 triangles, `meshes()` takes
about 20 ms to open and 350 ms for geometry, on one thread.

## Notes

- The model's bytes live in WebAssembly memory, which is limited to 4 GB: about
  1.5 GB of IFC with geometry.
- A panic inside the engine (a bug) aborts the module. Load a new one with
  `load()` and report the file.
- `elements` and `entities` (the streaming operations) are not available here.
  Use `count`, `group` and `get`, or the HTTP API.
