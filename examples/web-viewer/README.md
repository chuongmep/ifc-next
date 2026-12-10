# Web viewer example

A complete IFC viewer in one HTML file. It opens an `.ifc` directly in the
browser: ifcnext runs as WebAssembly, so nothing is uploaded or converted.

- Drag and drop a file, use **Open .ifc**, or pass `?file=<url>`
- Element types with counts and colours; untick a type to hide it
- Click an element to see its GlobalId, attributes and property sets
- **Fit** (`F`), **Top** (`T`), **3D** (`I`); `Esc` clears the selection
- Large models stream in: the engine runs in a worker, on every core when the page
  is cross-origin isolated, and a model opened before loads from the browser's cache.
  A 1 GB model shows its first geometry in about 5 s, and in under 2 s from the cache.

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
import { IfcStreamScene } from "./ifcnext-three.js";

const engine = await IfcEngine.create();
const view = new IfcStreamScene(THREE);
scene.add(view.group);
await engine.open(file, { onChunk: (c) => view.add(c) });
```

`index.html` shows the rest: framing the camera, picking with a raycaster, and
the properties panel. The API is documented in
[`bindings/web/README.md`](../../bindings/web/README.md).

`samples/apartment.ifc` is a one-bedroom apartment built with the ifcnext Python SDK.
