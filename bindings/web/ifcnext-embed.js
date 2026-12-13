// The ifcnext viewer from one classic <script> tag, like jQuery: no import map,
// no type="module", no build step.
//
//   <script src="https://cdn.jsdelivr.net/npm/@chuongmep/ifcnext-web@0.3.0/ifcnext-embed.js"></script>
//
//   <div data-ifcnext="model.ifc" style="height: 480px"></div>          (opened on its own)
//
//   <div id="app" style="height: 100vh"></div>
//   <script>
//     IfcNext.create("#app", { src: "model.ifc" }).then((viewer) => { ... });
//   </script>
//
// It loads ifcnext-viewer.js from where this script lives (a CDN, node_modules
// or your own server) and three.js from jsDelivr. Attributes of the script tag:
//   data-three="URL"   another three.js module (three.module.js, 0.160 or later)
//   data-auto="false"  do not open the elements that have data-ifcnext
(function () {
  "use strict";
  if (typeof window === "undefined" || window.IfcNext) return;

  var script = document.currentScript;
  // The package folder. The bare package URL (cdn.jsdelivr.net/npm/@chuongmep/ifcnext-web@0.3.0,
  // served as this file through package.json "jsdelivr" / "unpkg") is a folder too.
  var here = new URL((script && script.src) || location.href);
  if (script && script.src && !/\.js$/.test(here.pathname)) here.pathname += "/";
  var base = new URL(".", here).href;
  var threeUrl = (script && script.getAttribute("data-three")) || "https://cdn.jsdelivr.net/npm/three@0.160.0/build/three.module.js";
  var modules = null;

  // The viewer module (every export) and three.js, loaded once.
  function load() {
    if (!modules) {
      modules = Promise.all([import(base + "ifcnext-viewer.js"), import(threeUrl)]).then(function (m) {
        api.Viewer = m[0].Viewer;
        api.module = m[0];
        api.THREE = m[1];
        return m[0];
      });
      modules.catch(function () { modules = null; }); // a failed load can be tried again
    }
    return modules;
  }

  // Create a viewer in `container` (an element or a selector). The options are
  // Viewer.create's, plus `src`: a model to open (URL, File, Blob or ArrayBuffer).
  function create(container, options) {
    var opts = Object.assign({}, options);
    var src = opts.src;
    delete opts.src;
    return load().then(function (mod) {
      if (!opts.three) opts.three = api.THREE;
      return mod.Viewer.create(container, opts);
    }).then(function (viewer) {
      if (src == null) return viewer;
      return viewer.load(src).then(function () { return viewer; });
    });
  }

  // Open every element with data-ifcnext="model.ifc" not opened yet; returns their viewers.
  function scan(root) {
    var els = (root || document).querySelectorAll("[data-ifcnext]:not([data-ifcnext-ready])");
    return Promise.all(Array.prototype.map.call(els, function (el) {
      el.setAttribute("data-ifcnext-ready", "");
      return create(el, { src: el.getAttribute("data-ifcnext") || undefined }).then(function (viewer) {
        el.ifcnextViewer = viewer;
        el.dispatchEvent(new CustomEvent("ifcnext:ready", { detail: viewer, bubbles: true }));
        return viewer;
      }, function (err) {
        el.dispatchEvent(new CustomEvent("ifcnext:error", { detail: err, bubbles: true }));
        console.error("ifcnext:", err);
        return null;
      });
    }));
  }

  var api = { version: "0.3.0", base: base, load: load, create: create, scan: scan, Viewer: null, module: null, THREE: null };
  window.IfcNext = api;

  if (!script || script.getAttribute("data-auto") !== "false") {
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", function () { scan(); });
    else scan();
  }
})();
