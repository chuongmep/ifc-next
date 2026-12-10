# ifcnext for the web (WebAssembly)

Open an `.ifc` file **in the browser** and render it. The ifcnext engine runs as
WebAssembly on the user's machine: no server, no upload, no conversion to glTF or
any other format. It parses the STEP file, tessellates the geometry and hands
WebGL typed arrays it can draw directly.

| File | What it is |
|---|---|
| `ifcnext.js` | Loader and API: `load()`, `open(bytes)`, `meshes()`, `properties(id)`, `info()`, `count()`, `group()`, `get()` |
| `ifcnext-three.js` | Optional three.js helper: the whole model in two draw calls, plus `pick`, `highlight` and `setVisible` per element |
| `ifcnext.wasm` | The engine (about 0.9 MB, no imports). Built by `build.ps1` / `build.sh`, not committed |

## Build

```powershell
bindings/web/build.ps1      # or: sh bindings/web/build.sh
```

This needs Rust and adds the `wasm32-unknown-unknown` target. It does not need
wasm-bindgen, wasm-pack, Emscripten or WASI.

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

## Performance

On a 5.4 MB model with 8,000 elements and 604,000 triangles, in Chrome on a laptop:

- open (parse and index): about 20 ms
- geometry: about 350 ms

The engine runs on one thread in the browser. To keep a page responsive with large
models, call it from a Web Worker and transfer the typed arrays to the page.

## Notes

- The model's bytes live in WebAssembly memory, which is limited to 4 GB.
- A panic inside the engine (a bug) aborts the module. Load a new one with
  `load()` and report the file.
- `elements` and `entities` (the streaming operations) are not available here.
  Use `count`, `group` and `get`, or the HTTP API.
