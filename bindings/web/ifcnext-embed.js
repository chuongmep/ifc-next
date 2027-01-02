// The ifcnext viewer from one classic <script> tag, like jQuery: no import map,
// no type="module", no build step.
//
//   <script src="https://cdn.jsdelivr.net/npm/@chuongmep/ifcnext-web@0.10"></script>
//
//   <div data-ifcnext="model.ifc" style="height: 480px"></div>          (opened on its own)
//   <div data-ifcnext='["arch.ifc", "mep.ifc"]' style="height: 480px"></div>   (several, in one view)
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
//   data-console="bim" the console commands of the first viewer in window.bim
//                      instead of window.ifc ("false": none); ifc.help() lists them
(function () {
  "use strict";
  if (typeof window === "undefined" || window.IfcNext) return;

  var script = document.currentScript;
  // The package folder. The bare package URL (cdn.jsdelivr.net/npm/@chuongmep/ifcnext-web@0.10,
  // served as this file through package.json "jsdelivr" / "unpkg") is a folder too.
  var VERSION = "0.10.1";
  var here = new URL((script && script.src) || location.href);
  if (script && script.src && !/\.js$/.test(here.pathname)) here.pathname += "/";
  // A range (@0.10) or no version at all is resolved by the CDN file by file, so the
  // other files could come from another release than this one: pin them to this one.
  here.pathname = here.pathname.replace(/(\/@chuongmep\/ifcnext-web)(@[^/]*)?\//, "$1@" + VERSION + "/");
  var base = new URL(".", here).href;
  var threeUrl = (script && script.getAttribute("data-three")) || "https://cdn.jsdelivr.net/npm/three@0.160.0/build/three.module.js";
  var modules = null;
  var consoleAttr = script && script.getAttribute("data-console");
  var consoleName = consoleAttr === "false" ? null : consoleAttr || "ifc";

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
  // Viewer.create's, plus `src`: a model to open (URL, File, Blob or ArrayBuffer),
  // or a list of them: the first is opened, the others are added to the same view.
  function create(container, options) {
    var opts = Object.assign({}, options);
    var src = opts.src;
    delete opts.src;
    // the first viewer gets the console commands, unless the options say otherwise
    // (or a viewer that asked for them itself: later ones do not take window.ifc from it)
    if (opts.console === undefined && consoleName) opts.console = consoleName;
    if (opts.console) consoleName = null;
    return load().then(function (mod) {
      if (!opts.three) opts.three = api.THREE;
      return mod.Viewer.create(container, opts);
    }).then(function (viewer) {
      var list = src == null ? [] : Array.isArray(src) ? src : [src];
      if (!list.length) return viewer;
      return list.slice(1).reduce(function (p, s) {
        return p.then(function () { return viewer.add(s); });
      }, viewer.load(list[0])).then(function () { return viewer; });
    });
  }

  // data-ifcnext: a URL, or a JSON list of URLs (several models in one view)
  function sources(attr) {
    var a = (attr || "").trim();
    if (!a) return undefined;
    if (a.charAt(0) === "[") {
      try {
        return JSON.parse(a);
      } catch (e) {
        throw new Error('data-ifcnext: not a JSON list of URLs: ' + a);
      }
    }
    return a;
  }

  // Open every element with data-ifcnext="model.ifc" not opened yet; returns their viewers.
  function scan(root) {
    var els = (root || document).querySelectorAll("[data-ifcnext]:not([data-ifcnext-ready])");
    return Promise.all(Array.prototype.map.call(els, function (el) {
      el.setAttribute("data-ifcnext-ready", "");
      // (a bad list is this element's error, not every element's)
      return Promise.resolve().then(function () { return create(el, { src: sources(el.getAttribute("data-ifcnext")) }); }).then(function (viewer) {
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

  var api = { version: VERSION, base: base, load: load, create: create, scan: scan, Viewer: null, module: null, THREE: null };
  window.IfcNext = api;

  if (!script || script.getAttribute("data-auto") !== "false") {
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", function () { scan(); });
    else scan();
  }
})();
