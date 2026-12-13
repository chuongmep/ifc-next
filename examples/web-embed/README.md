# Embed example: a viewer from one script tag

An IFC viewer on any web page with one classic `<script>` tag, like jQuery: no build
step, no import map, no `type="module"`. The model is read in the browser by
WebAssembly; nothing is uploaded or converted.

![Two embedded viewers: one opened by an attribute, and one driven by the page: the six windows selected, the external walls found](screenshot-select.jpg)

![The walls and the slab isolated, and the elements counted by type](screenshot-isolate.jpg)

```html
<script src="https://cdn.jsdelivr.net/npm/@chuongmep/ifcnext-web@0.3"></script>

<!-- 1. opens on its own -->
<div data-ifcnext="apartment.ifc" style="height: 360px"></div>

<!-- 2. driven by your page -->
<div id="viewer" style="height: 520px"></div>
<script>
  IfcNext.create("#viewer", { src: "apartment.ifc", console: true }).then((viewer) => {
    const ifc = viewer.console;            // also window.ifc, for the browser console
    ifc.find("IfcDoor").then(console.log); // [{ id, type, name, storey, material, props }, ...]
    ifc.select("IfcWindow");
  });
</script>
```

[`index.html`](index.html) is the whole page: an auto-opened viewer, and a viewer with
buttons and a command box that run the console commands (`ifc.find`, `ifc.group`,
`ifc.select`, `ifc.isolate`, `ifc.show`, ...) and show the answers as a table; a row
click zooms to the element. Open the developer tools (F12) and type the same commands
in the console: `ifc.help()` lists them.

## Run it

Any static server, from this folder:

```sh
npx serve examples/web-embed          # or: py -m http.server -d examples/web-embed 8000
```

`file://` does not work: browsers do not let a page opened from disk fetch
`apartment.ifc` or start the engine's workers.

## Deploy it

Copy `index.html` and your `.ifc` files to any static host: GitHub Pages, Cloudflare
Pages, Netlify, S3, nginx, IIS. Nothing else is needed: the viewer, its stylesheet,
the engine (`.wasm`) and three.js come from jsDelivr.

- **Models on another domain**: the server of the `.ifc` must send
  `Access-Control-Allow-Origin` (CORS), as for any `fetch`. A `File` from an
  `<input type=file>` or a drop works too: `IfcNext.create("#viewer", { src: file })`.
- **Version**: `@0.3` takes every 0.3.x bug fix; the script then loads the rest of
  the package from that same release. Pin `@0.3.0` to never change.
- **Your own copy** instead of jsDelivr: `npm install @chuongmep/ifcnext-web` and serve
  `node_modules/@chuongmep/ifcnext-web/` (the whole folder: the script finds the
  viewer, the workers and the `.wasm` files next to itself), then
  `<script src="/ifcnext-web/ifcnext-embed.js" data-three="/three/three.module.js"></script>`.
- **Every core**: with the headers `Cross-Origin-Opener-Policy: same-origin` and
  `Cross-Origin-Embedder-Policy: require-corp` the engine uses threads (every
  resource then needs CORS or `Cross-Origin-Resource-Policy`, which jsDelivr sends).
- Script tag attributes: `data-three="URL"` (another three.js module),
  `data-auto="false"` (no auto-open), `data-console="false"` or `"bim"`.

Guide: [web viewer](https://ifc-next.pages.dev/docs/web-viewer.html#quick-start),
[console commands](https://ifc-next.pages.dev/docs/web-viewer.html#console).
