# ifcnext for the web (WebAssembly)

Open an `.ifc` file **in the browser** and render it. The ifcnext engine runs as
WebAssembly on the user's machine: no server, no upload, no conversion to glTF or
any other format. It parses the STEP file, tessellates the geometry and hands
WebGL typed arrays it can draw directly.

| File | What it is |
|---|---|
| `ifcnext.js` | Loader and API: `load()`, `open(bytes)`, `openBlob(file)`, `meshes()`, `streamBegin()` / `streamNext()`, `properties(id)`, `info()`, `count()`, `group()`, `get()` |
| `ifcnext-worker.js` | `IfcEngine`: the engine in Web Workers, a model converted once into tiles kept in the browser (OPFS), read back without the IFC |
| `ifcnext-three.js` | Optional three.js helpers: `IfcScene` (a whole model in two draw calls), `IfcStreamScene` (chunks as they arrive) and `IfcTileScene` (tiles loaded, drawn and dropped within time and memory budgets) |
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

## Large models: tiles, budgets, cache

For anything bigger than a few MB use `IfcEngine` and `IfcTileScene`. The page
never blocks, the first tiles show long before the last, a model opened before
shows at once, and no model takes more GPU memory than its budget:

```js
import * as THREE from "three";
import { IfcEngine } from "./ifcnext-worker.js";
import { IfcTileScene } from "./ifcnext-three.js";

const engine = await IfcEngine.create();          // threads: every core when cross-origin isolated
const view = new IfcTileScene(THREE, {
  memory: 1536 * 2 ** 20,                         // GPU bytes kept; tiles unused longest go first
  onNeed: (i) => engine.tile(i).then((c) => view.addTile(i, c)),   // a dropped tile, from the cache
});
scene.add(view.group);
renderer.setAnimationLoop(() => view.render(renderer, scene, camera));
await engine.open(fileOrUrl, {                    // File, Blob, ArrayBuffer or URL; .ifc.gz is unpacked
  onManifest: (m) => view.setManifest(m),         // every tile's box and size, before any geometry
  onTile: (i, chunk, meta) => view.addTile(i, chunk, meta),
});
const p = view.pickAt(renderer, camera, x, y);    // {id, type, tile, row} or null
const { entity, properties } = await engine.properties(p.id);
```

How it stays fast at any size:

- **Tiles, converted once.** `streamBegin()` orders the products (structure
  first, small items last, by position within each group); `streamNext()` cuts
  them into tiles of about 300,000 triangles, each with its world `bounds` and
  `rank`. A conversion worker writes them to the browser's private file system
  (OPFS) together with a `manifest.json` that lists them. Opening the model again
  reads the manifest (a few ms) and then only the tiles in view: the IFC is not
  read again.
- **Nothing downloaded twice.** A URL's cache key comes from a `HEAD` request
  (ETag or Last-Modified, and length), so a cached model is not downloaded. A
  conversion cut off (tab closed, page reloaded) resumes where it stopped
  (stream option `skip`): the manifest is written after every tile.
- **Memory given back.** The conversion runs in a worker of its own with every
  thread; when it ends the worker is terminated and all of its WebAssembly memory
  goes with it. A light worker reads tiles and answers `properties()` (it opens
  the IFC on first use, or ahead with `engine.warm()`). The scene drops vertex
  positions once they are on the GPU and evicts tiles over `memory`, those in
  view last; they come back from OPFS when needed.
- **Never a long frame.** `IfcTileScene.render()` draws the tiles in view
  nearest and most important first, within a triangle budget per frame that it
  adapts to the time frames take, and a 48 MB upload budget. Frames add up in an
  off-screen target until the picture is complete; then nothing is drawn until
  the camera moves. Hiding a type rebuilds a few tiles per frame.
- **GPU picking.** `pickAt` draws the tiles under the mouse into a 1x1 float
  target (object and vertex index) and reads it back: no CPU raycast over
  millions of triangles.
- **Instancing and threads.** A representation placed by 4 or more
  `IfcMappedItem`s is sent once, then as one matrix per use. `ifcnext-mt.wasm`
  tessellates on every core; it needs `SharedArrayBuffer`, so the page must be
  served with `Cross-Origin-Opener-Policy: same-origin` and
  `Cross-Origin-Embedder-Policy: require-corp` (`node examples/web-viewer/serve.mjs`
  does). Without them the engine uses one thread.

`engine.clearCache()` empties the cache. The chunk format is documented at the
top of `crates/ifcnext-wasm/src/stream.rs`; `decodeChunk(raw)` turns a raw chunk
into typed-array views.

Limits: the first conversion holds the model in WebAssembly memory, which is at
most 4 GB (about a 1.5 GB IFC). Larger models need tiles made ahead of time, by
the CLI or a server. There are no simplified levels of detail yet: a model far
bigger than the GPU can draw at once is shown nearest-first and refined over a
few frames.

## Performance

A generated 1.08 GB IFC4 model (1,456,000 products, 26.2 million triangles plus
364,000 instanced columns), Chrome, 20-core laptop, Intel Iris Xe graphics,
served over local HTTP:

| | First tile on screen | Everything loaded | Longest main-thread task |
|---|---|---|---|
| Before this engine version (one thread, one buffer) | out of memory | out of memory | - |
| Streamed chunks, first open | 5.1 s | 11.0 s | 234 ms |
| Tiles, first open (reads 1 GB over HTTP) | 4.6 s | 9.3 s | none over 50 ms |
| Tiles, opened again (OPFS, no download) | 0.02 s framed, 0.35 s drawn | 0.6-1.0 s | 31-80 ms (once 278 ms) |
| Tiles, conversion cut off after 60 of 88 tiles, opened again | 0.04 s | 6.3 s | none over 50 ms |

Picking an element takes 12-32 ms (a CPU raycast took 419 ms). Hiding the
364,000 walls takes 14 ms on the main thread and finishes over the next
frames. With `memory` at 150 MB the scene keeps 132-152 MB on the GPU, instead
of 575 MB, and turning the camera brings tiles back from the cache.

In Node on the same machine (no download, no rendering): open 3.0 s, prepare
1.0 s, first tile 0.1 s, all tiles 4.3 s; 2.1 GB of WebAssembly memory. One
thread: a 56 MB model streams in 1.9 s, 20 threads 0.7 s.

On a 5.4 MB model with 8,000 elements and 604,000 triangles, `meshes()` takes
about 20 ms to open and 350 ms for geometry, on one thread.

## Notes

- The model's bytes live in WebAssembly memory, which is limited to 4 GB: about
  1.5 GB of IFC with geometry.
- A panic inside the engine (a bug) aborts the module. Load a new one with
  `load()` and report the file.
- `elements` and `entities` (the streaming operations) are not available here.
  Use `count`, `group` and `get`, or the HTTP API.
