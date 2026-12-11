# Web viewer example

A complete IFC viewer in one HTML file. It opens an `.ifc` directly in the
browser: ifcnext runs as WebAssembly, so nothing is uploaded or converted.

- Drag and drop a file, use **Open .ifc**, or pass `?file=<url>`
- Element types with counts and colours; untick a type to hide it
- Click an element to see its GlobalId, attributes and property sets
- **Fit** (`F`), **Top** (`T`), **3D** (`I`); `Esc` clears the selection
- Large models come in as tiles: converted once in a worker (on every core when the
  page is cross-origin isolated), kept in the browser's cache, then loaded, drawn
  and dropped within time and memory budgets, so the page never stalls. A 1 GB model
  is converted while it downloads; opened again it is framed at once and drawn in
  about 0.1-0.3 s, without downloading it. A conversion cut off resumes where it stopped.

## Run it

From the repository root:

```powershell
bindings/web/build.ps1                     # builds ifcnext.wasm and ifcnext-mt.wasm (sh bindings/web/build.sh)
node examples/web-viewer/serve.mjs 8000    # serves the repository with the headers threads need
```

Open <http://localhost:8000/> and click **Open the sample apartment**, or drop
your own file (`.ifc` or `.ifc.gz`).

Any static server works too (`py -m http.server`, caddy, nginx, ...). The engine
then runs on one thread. Threads need these two response headers on the page:

```
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

The page loads three.js from a CDN (jsDelivr). To run offline, install `three` and
change the import map at the top of `index.html`.

## In your own app

Copy the files of `bindings/web` (the `.js` files, `ifcnext.wasm` and
`ifcnext-mt.wasm`) next to your code, then:

```js
import * as THREE from "three";
import { IfcEngine } from "./ifcnext-worker.js";
import { IfcTileScene } from "./ifcnext-three.js";

const engine = await IfcEngine.create();
IfcTileScene.warm(THREE, renderer, scene, camera);
const view = new IfcTileScene(THREE, { load: (i) => engine.tile(i) });
scene.add(view.group);
renderer.setAnimationLoop(() => view.render(renderer, scene, camera));
await engine.open(file, {
  onManifest: (m) => view.setManifest(m),
  onTile: (i, chunk, meta) => view.addTile(i, chunk, meta),
});
```

`index.html` shows the rest: framing the camera, near and far planes that
follow it (`fitClipPlanes`), zooming toward the surface under the mouse
(`view.hitAt`), picking on the GPU with `view.pickAt`, the type list and the
properties panel. The API is documented in
[`bindings/web/README.md`](../../bindings/web/README.md).

`samples/apartment.ifc` is a one-bedroom apartment built with the ifcnext Python SDK.
