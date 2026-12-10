# Web viewer example

A complete IFC viewer in one HTML file. It opens an `.ifc` directly in the
browser: ifcnext runs as WebAssembly, so nothing is uploaded or converted.

- Drag and drop a file, use **Open .ifc**, or pass `?file=<url>`
- Element types with counts and colours; untick a type to hide it
- Click an element to see its GlobalId, attributes and property sets
- **Fit** (`F`), **Top** (`T`), **3D** (`I`); `Esc` clears the selection

## Run it

From the repository root:

```powershell
bindings/web/build.ps1                     # builds bindings/web/ifcnext.wasm (sh bindings/web/build.sh)
py -m http.server 8000                      # any static server works (npx serve, caddy, nginx, ...)
```

Open <http://localhost:8000/examples/web-viewer/> and click **Open the sample
apartment**, or drop your own file.

The page loads three.js from a CDN (jsDelivr). To run offline, install `three` and
change the import map at the top of `index.html`.

## In your own app

You need three files: copy `bindings/web/ifcnext.js`, `ifcnext-three.js` and
`ifcnext.wasm` next to your code, then:

```js
import * as THREE from "three";
import { load } from "./ifcnext.js";
import { IfcScene } from "./ifcnext-three.js";

const ifc = await load();
const model = ifc.open(await file.arrayBuffer());
const view = new IfcScene(THREE, model.meshes());
scene.add(view.group);
```

`index.html` shows the rest: framing the camera, picking with a raycaster, and
the properties panel. The API is documented in
[`bindings/web/README.md`](../../bindings/web/README.md).

`samples/apartment.ifc` is a one-bedroom apartment built with the ifcnext Python SDK.
