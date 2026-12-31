# ifcnext for the web (WebAssembly)

Open an `.ifc` file **in the browser** and render it. The ifcnext engine runs as
WebAssembly on the user's machine: no server, no upload, no conversion to glTF or
any other format. It parses the STEP file, tessellates the geometry and hands
WebGL typed arrays it can draw directly.

```sh
npm install @chuongmep/ifcnext-web three      # three.js only for the viewer and ifcnext-three.js
```

Without a bundler, one classic script tag is enough, like jQuery (`ifcnext-embed.js` loads the
viewer and three.js, then opens every element with `data-ifcnext`):

```html
<script src="https://cdn.jsdelivr.net/npm/@chuongmep/ifcnext-web@0.10"></script>
<div data-ifcnext="model.ifc" style="height: 480px"></div>
<script>
  // or: IfcNext.create("#app", { src: "model.ifc" }).then((viewer) => { ... });
</script>
```

With ES modules, use an import map instead:
`"@chuongmep/ifcnext-web/viewer": "https://cdn.jsdelivr.net/npm/@chuongmep/ifcnext-web@0.7.0/ifcnext-viewer.js"`
and `"three": "https://cdn.jsdelivr.net/npm/three@0.160.0/build/three.module.js"`.
The package entry points are `@chuongmep/ifcnext-web` (`ifcnext.js`), `/viewer`, `/viewer.css`,
`/worker`, `/three` and `/embed`.

| File | What it is |
|---|---|
| `ifcnext-viewer.js`, `ifcnext-viewer.css` | A complete viewer in one call (`Viewer.create(element)`): toolbar, panels, context menu, navigation cube, model structure tree, element types, properties, section plane, section box, settings, a loading UI, themes, languages and extensions. The parts are in `viewer/` (below). Guide: [web viewer guide](https://ifcnext.org/docs/web-viewer) |
| `ifcnext-embed.js` | The viewer from one classic `<script>` tag: `window.IfcNext` (`create(element, { src })`, `load()`), and every element with `data-ifcnext="model.ifc"` opened on its own |
| `ifcnext.js` | Loader and API: `load()`, `open(bytes, opts)`, `openBlob(file, opts)`, `openStream(stream, size, onChunk, opts)`, `meshes()`, `streamBegin()` / `streamNext()`, `properties(id)`, `tree()`, `info()`, `count()`, `group()`, `get()`, `elements()`, `units()`, `diagnostics()`, `followLog()` |
| `ifcnext-worker.js` | `IfcEngine`: the engine in Web Workers, a model converted once into tiles kept in the browser (OPFS), read back without the IFC |
| `ifcnext-three.js` | Optional three.js helpers: `IfcScene` (a whole model in two draw calls), `IfcStreamScene` (chunks as they arrive) and `IfcTileScene` (tiles loaded, drawn and dropped within time and memory budgets) |
| `ifcnext.wasm` | The engine, one thread (about 1 MB, no imports). Built by `build.ps1` / `build.sh`, not committed |
| `ifcnext-mt.wasm` | The engine with threads (`wasm32-wasip1-threads`), used when the page is cross-origin isolated |
| `wasi.js`, `thread-worker.js` | What the threaded module needs: its few WASI imports and the worker threads it runs on |

## The viewer

```js
import { Viewer } from "@chuongmep/ifcnext-web/viewer";   // and three.js ("three")
const viewer = await Viewer.create("#app");
await viewer.load("model.ifc");
```

Everything is replaceable: colours and sizes are CSS tokens (`--ifc-accent`,
`viewer.setTokens(...)`), texts are tables (`Viewer.strings`), and each feature
is an extension you can leave out, configure or write. The code is split into
one module per part:

```
ifcnext-viewer.js        re-exports viewer/index.js (the short import path)
ifcnext-viewer.css       @imports viewer/styles/*.css
viewer/
  index.js               registers the built-in extensions, exports everything
  core/                  viewer.js (Viewer), navigation.js, defaults.js, themes.js,
                         views.js, icons.js, dom.js, emitter.js, registry.js,
                         console.js (window.ifc), models.js (several models in one view)
  ui/                    toolbar.js, panel.js, context-menu.js, tooltip.js
  extensions/            extension.js (base class), nav-cube.js, model-tree.js,
                         model-browser.js, properties.js, section.js,
                         section-box.js, settings.js, stats.js, models.js
  i18n/                  en.js, vi.js, ja.js, zh.js
  styles/                tokens.css, base.css, controls.css, toolbar.css, panel.css,
                         forms.css, lists.css, tree.css, loading.css, navcube.css,
                         menu.css, hud.css, motion.css
```

Console commands, to explore a model or debug a page from the browser's developer tools:
`Viewer.create("#app", { console: true })` (on by default with `ifcnext-embed.js`) puts them in
`window.ifc`.

```js
ifc.find("IfcWall", "storey=Level 1")   // a table of the records
ifc.count("IfcDoor"); ifc.group("type"); ifc.tree(3)
ifc.select("IfcDoor"); ifc.isolate("IfcWall"); ifc.show()
ifc.props()                             // properties of the selection
ifc.help()                              // every command
```

Several models in one view (architecture, structure, MEP): `viewer.add(source)` opens another
model beside those open, placed by its own coordinates. Picking, selection, hiding, the tree, the
data table, the properties and clash detection work across them; `viewer.data` queries every
model at once. The **Models** panel adds, shows, hides and closes them.

```js
await viewer.load("architecture.ifc");
const mep = await viewer.add("mep.ifc");
viewer.setModelVisible(mep, false);
const walls = await viewer.data.elements({ types: ["IfcWall"], select: ["id", "name", "model"] });
```

The full guide (options, tokens, events, commands, console, several models, extension,
toolbar, panel and menu APIs): [web viewer guide](https://ifcnext.org/docs/web-viewer).

## Build (from the repository)

```powershell
bindings/web/build.ps1      # or: sh bindings/web/build.sh
```

This needs Rust and adds the `wasm32-unknown-unknown` and `wasm32-wasip1-threads`
targets. It does not need wasm-bindgen, wasm-pack, Emscripten or a WASI SDK.

## Use

```js
import { load } from "@chuongmep/ifcnext-web";

const ifc = await load();                          // fetches ./ifcnext.wasm
const model = ifc.open(await file.arrayBuffer());  // a File from <input type=file> or a drop
const geo = model.meshes();                        // { offset, products, errors, batches }

for (const b of geo.batches) {
  b.positions; // Float32Array  x, y, z per vertex (metres, Y up, centred)
  b.colors;    // Uint8Array    r, g, b, a per vertex (the IFC style colours)
  b.indices;   // Uint32Array   3 per triangle
}
model.properties(geo.products[0].id); // { entity, properties: { Pset_WallCommon: {...}, ... }, units: { Qto_WallBaseQuantities: { Length: "mm" } } }
model.units(["Qto_WallBaseQuantities.Length"]); // { project: { LENGTHUNIT: "mm", AREAUNIT: "m²", ... }, fields: { "Qto_WallBaseQuantities.Length": "mm" } }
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
view.setGhost(true, [245, 158, 11, 255]); // the rest in see-through grey (IfcTileScene)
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
| `exclude` | `["IfcOpeningElement", "IfcSpace", "IfcSpatialZone"]` | Types to leave out; replaces the default list |
| `center` | `true` | Move the model's centre to the origin. Georeferenced models lose precision in float32 far from it; `offset` says what was subtracted |

Failures are thrown as `IfcError` with a `code` (`ifc`, `bad_request`, `bad_handle`,
`too_large`, `panic`), the same codes as the C ABI and the HTTP API.

### Untrusted files: `maxBytes`

```js
const model = await ifc.openBlob(file, { maxBytes: 512 * 2 ** 20 }); // also open(bytes, opts), openStream(stream, size, onChunk, opts)
```

`maxBytes` is the largest model to accept, in bytes; for gzip it counts the
unpacked data. A larger model fails with `IfcError` `too_large` as soon as that
many bytes are in, so a small `.ifc.gz` that unpacks to gigabytes, or a stream
that never ends, costs no more memory than that. `0` (the default): no limit.
Set it for files users drop and URLs you do not control.

An allocation the module cannot satisfy (WebAssembly memory is full) also throws
`too_large`. A WebAssembly trap (a panic, a stack overflow) leaves the module half
changed, so the instance is then broken: that call and every later one throw
`IfcError` `panic` ("load it again"). Call `load()` for a new instance.

### Converting: `convert(format, options)`

```js
const { data, report } = model.convert("xlsx", { types: ["IfcWall*"] }); // data: Uint8Array
const url = URL.createObjectURL(new Blob([data]));                      // a download link
ifc.convertFormats();                                                    // [{ name, extensions, kind, bytes, ... }]
```

The same converter as `ifcnext convert`, run in the page: tables (`csv`, `tsv`,
`json`, `ndjson`, `xlsx`, `sqlite`, `parquet`), a Primavera P6 schedule (`xer`)
and 3D (`glb`, `gltf` with its buffer embedded, `stl`, `usd`). OBJ and DuckDB
write several files or need a program, so they are not offered here (`bad_request`).
`options` are the JSON options of the `convert` operation (`types`, `where`,
`tables`, `wide`, `select`, `properties`, `activities`, `y_up`, `center`, ...);
`report` is its report (`format`, `bytes`, `tables`, `geometry`, `warnings`).
`IfcEngine` does it in its worker with `engine.exportModel(format, options)`,
and the bytes are moved to the page, not copied. Details: `ifcnext.org/docs/convert.html`.

### Logging and diagnostics

```js
import { load, logToConsole } from "./ifcnext.js";

const ifc = await load(undefined, { log: "debug", onLog: (r) => console.debug(r.message) });
ifc.setLog({ level: "info" });          // change the level
ifc.followLog("warn", logToConsole);    // new records to a callback (default: the console); followLog(null) stops
ifc.version();
JSON.stringify(ifc.diagnostics({ recent: 50 })); // attach this to a bug report
```

The module keeps its last 500 log records in memory (warnings and errors, more
when the level asks). `load(src, { log, onLog })` forwards new records to `onLog`
(the console by default). `diagnostics()` returns the version, platform, log
settings, recent records and the last error, with no model contents and no
secrets. The log stays in memory: there is no file or stderr here. `IfcEngine`
(`ifcnext-worker.js`) has no diagnostics yet. Details: `ifcnext.org/docs/logging.html`.

## Large models: tiles, budgets, cache

For anything bigger than a few MB use `IfcEngine` and `IfcTileScene`. The page
never blocks, the first tiles show long before the last, a model opened before
shows at once, and no model takes more GPU memory than its budget:

```js
import * as THREE from "three";
import { IfcEngine } from "./ifcnext-worker.js";
import { IfcTileScene, fitClipPlanes } from "./ifcnext-three.js";

const engine = await IfcEngine.create();          // threads: every core when cross-origin isolated
IfcTileScene.warm(THREE, renderer, scene, camera); // compile the shaders now, before any model
const view = new IfcTileScene(THREE, {
  memory: 1536 * 2 ** 20,                         // GPU bytes kept; tiles unused longest go first
  load: (i) => engine.tile(i),                    // a tile from the cache (dropped tiles, edits)
});
scene.add(view.group);
renderer.setAnimationLoop(() => {
  fitClipPlanes(camera, view.box(), renderer);   // near and far follow the camera
  view.render(renderer, scene, camera);
});
await engine.open(fileOrUrl, {                    // File, Blob, ArrayBuffer or URL; .ifc.gz and .ifczip are unpacked
  onManifest: (m) => view.setManifest(m),         // every tile's box and size, before any geometry
  onTile: (i, chunk, meta) => view.addTile(i, chunk, meta),
});
const p = view.pickAt(renderer, camera, x, y);    // {id, type, tile, row} or null
const hit = view.hitAt(renderer, camera, x, y);   // {product, point}: the surface point too
const { entity, properties } = await engine.properties(p.id);
const roots = await engine.tree();                // [{id, type, name, guid, children}]
const rows = await engine.elements({ types: ["IfcDoor"], select: ["id", "storey", "Pset_DoorCommon.FireRating"] });
const counts = await engine.group({ by: ["storey"] }); // {rows: [{keys, count}]}
const units = await engine.units(["Pset_DoorCommon.FireRating", "Qto_DoorBaseQuantities.Width"]); // {project, fields}
engine.warm();                                    // when idle: the first click then answers at once
```

With `load`, the scene keeps no copy of any vertex in JavaScript: once a tile is
on the GPU its arrays are dropped, and a tile hidden or coloured again is read
back from the cache. Without it (no cache) the scene keeps each tile's colours and
indices, to rebuild them.

How it stays fast at any size:

- **Tiles, converted once.** `streamBegin()` orders the products (structure
  first, small items last, by position within each group); `streamNext()` cuts
  them into tiles of about 300,000 triangles, each with its world `bounds` and
  `rank`. A conversion worker writes them to the browser's private file system
  (OPFS) together with a `manifest.json` that lists them. Opening the model again
  reads the manifest (a few ms) and then only the tiles in view: the IFC is not
  read again.
- **Nothing downloaded twice.** A URL's cache key comes from a `HEAD` request
  (ETag, or Last-Modified and length), so a cached model is not downloaded.
  The `expires` and `sig` of a signed link of `ifcnext serve` are left out
  of the key: a new link to the same version finds the cache. A
  URL is converted while it downloads (`openStream`), and its bytes are
  written to the cache as they arrive, for properties later.
- **Never an old version.** Another version of a file has another key. The
  `HEAD` request is not answered by the browser's cache, nor is the download,
  which must still be the version asked for (else the model is looked up again). A
  date less than 2 s old does not count as a version: the bytes are hashed. The key of a
  `File` holds its name, size, date and samples of its contents; `engine.verify()`
  compares the whole file with what the tiles were made from, and the viewer
  calls it after showing a cached model: when it says `false`, the model is
  converted again.
- **Properties without the IFC.** A conversion also leaves the IFC without its
  geometry in the cache (`IfcModel.light()`: 1.4 MB of a 23 MB model), and
  `properties`, `tree`, `elements`, `group`, `units` and `info` are answered from
  it. What reads geometry (`validate`, `evaluate`, `exportModel`, `clash`) opens
  the IFC itself.
- **Gzip on the way.** A `.ifc.gz` (told by its first bytes, not by its name:
  a signed S3 or Azure URL works too) is unpacked by the browser's
  `DecompressionStream` while it downloads, straight into module memory. The
  unpacked size, read from the file's last 4 bytes (one small `Range` request
  for a URL), reserves that memory once. The cache keeps the packed bytes, so a
  gzip model also takes a tenth of the disk. Of a zip archive (`.ifczip`) the
  first `.ifc` is opened once the download is complete, since the list of what
  it holds is at its end.
- **Indexed on the way.** The module indexes the bytes as they arrive (every
  8 MB), so a 1 GB model is ready about 0.3 s after its last byte instead of
  5 to 6 s.
- **Resumed.** A conversion cut off (tab closed, page reloaded) resumes where
  it stopped (stream option `skip`): the manifest is written as tiles are made.
- **Memory given back.** The conversion runs in a worker of its own with every
  thread, started only when there is something to convert; when it ends the
  worker is terminated and all of its WebAssembly memory goes with it. A light
  worker reads and writes tiles, so a tile is never kept waiting. `properties()`
  has a worker of its own, which opens that small file (or the IFC, about its size in memory, when it is not cached) on first
  use or with `engine.warm()`, and is stopped after 10 minutes unused
  (`engine.idleMs`) or when another model opens. The scene drops every geometry
  array once it is on the GPU and evicts tiles over `memory`, those in view last;
  they come back from the cache when needed.
- **Never a long frame.** `IfcTileScene.render()` draws the tiles in view
  nearest and most important first. The triangles per frame follow the GPU time
  frames take (a timer query where the browser has one, `frameMs` = 10 ms; else
  the time between frames), and the bytes uploaded per frame follow the CPU time
  they take. Frames add up in an off-screen target until the picture is complete;
  then nothing is drawn until the camera moves. Hiding, showing or colouring
  elements marks the tiles concerned (a few ms) and rebuilds them a few at a
  time, those in view first, within 4 ms slices. Tiles needed by a tile in view
  (it draws their shared geometries) are loaded first.
- **Boxes and rectangles.** Each product's own box is kept from its tile (also
  after the tile is dropped): `boxOf(handles)` is the box of some products, and
  `productsInRect(renderer, camera, x0, y0, x1, y1, {crossing})` the products in a
  rectangle of the canvas: wholly inside it, or (`crossing`) also those drawn in
  it, read in one GPU pass.
- **Visibility by id.** `setVisibleIds(ids, visible)` and `isolateIds(ids)` hide or
  show products by STEP id, in tiles loaded or not (a tile applies it when it
  arrives); `handlesOf(ids)` gives the handles of the loaded ones and
  `tilesBox(handles)` the boxes of their tiles. A spatial tree uses these.
- **GPU picking.** `pickAt` draws the tiles under the mouse into a 1x1 float
  target (object, vertex index and depth) and reads it back: no CPU raycast over
  millions of triangles. `hitAt` gives the world point of the surface there as
  well: zoom toward it (the web viewer scales camera and orbit centre about it)
  and the camera comes ever closer to what is under the mouse but never passes
  through it.
- **Clip planes that follow the camera.** `fitClipPlanes(camera, box, renderer)`,
  called each frame, sets far just past the model's farthest corner and near as
  far out as nothing of the model can be nearer, down to a millionth of far with
  a logarithmic depth buffer (a ten-thousandth without). Planes fixed once from
  the model's size cut objects open when the camera comes close and lose them
  far out.
- **Instancing and threads.** A representation placed by 4 or more
  `IfcMappedItem`s is sent once, then as one matrix per use. `ifcnext-mt.wasm`
  tessellates on every core; it needs `SharedArrayBuffer`, so the page must be
  served with `Cross-Origin-Opener-Policy: same-origin` and
  `Cross-Origin-Embedder-Policy: require-corp` (`node examples/web-viewer/serve.mjs`
  does). Without them the engine uses one thread.

The cache cleans itself at every conversion: the older versions of a file, what was not opened
for 90 days, then the longest unused until it is within its limit (10 GB, or half of the storage
the browser has left). A model open in any tab stays. `engine.cacheInfo()` lists it,
`engine.trimCache()` cleans it now, `engine.clearCache()` empties it.

A thread of the module that dies (a trap, memory exhausted) cannot be waited for: `IfcEngine` then stops
the worker and the request fails with the code `panic`. With `load({ threads })` alone, pass `failures`, the
name of a `BroadcastChannel`, and end the worker that called `load` when a message comes. The chunk format is documented at the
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
served by `examples/web-viewer/serve.mjs` over local HTTP. These runs were made
with the CPU throttled by heat: the Node benchmark below, with the same engine,
took 24 s instead of 8.4 s, so the conversion figures are about three times what
the machine does cool.

| | First tile on screen | Everything loaded | Longest main-thread block |
|---|---|---|---|
| Before this engine version (one thread, one buffer) | out of memory | out of memory | - |
| Tiles, first open (downloads and converts 1 GB) | 13.6-14.1 s | 32-36 s | 48 ms |
| Tiles, opened again (from the cache, no download) | 0.03 s framed, 0.09-0.3 s drawn | 1.4-2.7 s | 10-20 ms (once 55 ms) |

Opened again, the page holds 122 MB of JavaScript heap (it held 650-720 MB when
the scene kept a copy of every vertex). Picking an element takes 1-32 ms; hiding
the 364,000 walls takes 6 ms on the main thread and is finished on screen within
about 2 s. With `memory` at 60 MB the scene keeps 51-82 MB on the GPU, instead of
575 MB, and moving the camera brings tiles back from the cache. Properties: about
0.5 s to open the IFC from the cache in the background, then 3-8 ms a query.

In Node on the same machine, cool (no download, no rendering): open 3.0 s,
prepare 1.0 s, first tile 0.1 s, all tiles 4.3 s; 2.1 GB of WebAssembly memory.
One thread: a 56 MB model streams in 1.9 s, 20 threads 0.7 s.

On a 5.4 MB model with 8,000 elements and 604,000 triangles, `meshes()` takes
about 20 ms to open and 350 ms for geometry, on one thread. The threaded module
builds the shapes on all its threads, as streaming does.

## Notes

- The model's bytes live in WebAssembly memory, which is limited to 4 GB: about
  1.5 GB of IFC with geometry.
- A panic inside the engine (a bug) breaks the instance: every later call
  throws `IfcError` `panic`. Load a new one with `load()` and report the file.
- `entities` (a streaming operation) is not available here; `elements` returns
  its records as one array. Use `count`, `group`, `get` and `elements`, or the HTTP API.
