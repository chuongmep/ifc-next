# Web viewer example

A complete IFC viewer in one HTML file. It opens an `.ifc` directly in the
browser: ifcnext runs as WebAssembly, so nothing is uploaded or converted.

Built on the viewer framework of `bindings/web` (`ifcnext-viewer.js`): the page
itself is a header and one call to `Viewer.create`.

- Drag and drop a file, use **Open .ifc**, or pass `?file=<url>`; `?group=level` (or `category`, `type_name`, `material`, `classification`, `Pset_WallCommon.FireRating`) groups the structure tree that way
- A loading card, a progress bar and a status pill while the geometry streams in
- Model structure (project, site, building, storeys, spaces, elements): select,
  hide, isolate or zoom to any branch; clicking in 3D opens the tree at the element
- Element types with counts and colours; properties of the selected element
- A data table of every element: choose the columns (attributes, any property or
  quantity), sort, filter by text, type or visibility, click a row to select it in 3D,
  export CSV or copy into a spreadsheet; with or without units (Settings → Show units,
  which also applies to the properties panel)
- Selecting an element greys out the rest, so it stands out even behind walls
- Section plane and section box (drag the coloured cones on its sides, or move it
  with the gizmo at its centre); navigation cube; light and dark themes, accent
  colours and a language switch in Settings (English, Vietnamese, Japanese and Simplified Chinese with the local build)
- Left drag orbits (around the selected element), right drag pans, the wheel zooms
  toward the surface under the mouse; **Fit** (`F`), **Home**, **Top** (`T`),
  **3D** (`I`), section box (`B`); `Esc` clears the selection
- Select by rectangle (Ctrl + drag, or the Select tool, `R`): left to right takes what
  is wholly inside, right to left also what it touches; then `Shift+B` puts a section
  box around it and `Shift+F` zooms to it
- Large models come in as tiles: converted once in a worker (on every core when the
  page is cross-origin isolated), kept in the browser's cache, then loaded, drawn
  and dropped within time and memory budgets, so the page never stalls. A 1 GB model
  is converted while it downloads; opened again it is framed at once and drawn in
  about 0.1-0.3 s, without downloading it. A conversion cut off resumes where it stopped.

## Run it

The page uses the published package `@chuongmep/ifcnext-web` from a CDN (the import
map at the top of `index.html`), so it runs with nothing to build. From the repository root:

```powershell
node examples/web-viewer/serve.mjs 8000    # serves the page with the headers threads need
```

Open <http://localhost:8000/> and click **Open the sample apartment**, or drop
your own file (`.ifc`, `.ifc.gz` or `.ifczip`).

Working on the viewer itself? Build the repository's `bindings/web` first
(`bindings/web/build.ps1`, or `sh bindings/web/build.sh`): `serve.mjs` then serves
that build instead of the CDN, so your changes show on reload. `--cdn` keeps the
published package.

Any static server works too (`py -m http.server`, caddy, nginx, ...). The engine
then runs on one thread. Threads need these two response headers on the page:

```
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

The page loads ifcnext and three.js from a CDN (jsDelivr). To run offline,
`npm install @chuongmep/ifcnext-web three` and point the import map at `node_modules`.

## In your own app

```powershell
npm install @chuongmep/ifcnext-web three
```

```js
import { Viewer } from "@chuongmep/ifcnext-web/viewer";
const viewer = await Viewer.create(document.getElementById("app"), { theme: "dark", locale: "vi" });
await viewer.load(file);
```

Themes, texts, the toolbar, panels, the context menu and your own extensions:
see the [web viewer guide](https://ifcnext.org/docs/web-viewer.html).

### A model of an `ifcnext serve` with a token

The viewer downloads a URL as it is, without headers. Ask the server for a
signed link of the model (`GET .../link` with your token or API key; the server
lists the viewer's origin in `--cors`) and open that: it works for 15 minutes,
streams, and the browser's cache keeps the model for the next link.

```js
const r = await fetch(`${server}/api/v1/projects/hospital/models/ARC.ifc/link`, { headers: { "X-API-Key": key } });
await viewer.load((await r.json()).url);
```

See [For a viewer](https://ifcnext.org/docs/http-api.html#links).

Or, with your own UI, use the engine and the tile scene directly:

```js
import * as THREE from "three";
import { IfcEngine } from "@chuongmep/ifcnext-web/worker";
import { IfcTileScene } from "@chuongmep/ifcnext-web/three";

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

`bindings/web/viewer/core/viewer.js` and `navigation.js` show the rest:
framing the camera, near and far planes that follow it (`fitClipPlanes`),
zooming toward the surface under the mouse (`view.hitAt`) and picking on the GPU
(`view.pickAt`). The API is documented in
[`bindings/web/README.md`](../../bindings/web/README.md).

`samples/apartment.ifc` is a one-bedroom apartment built with the ifcnext Python SDK.
