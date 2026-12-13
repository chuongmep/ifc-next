// The default options of a viewer (`Viewer.defaults`).

export const DEFAULTS = {
  theme: "light",
  locale: "en",
  strings: {},
  toolbar: "bottom",
  homeView: "iso",
  extensions: ["ifc.navCube", "ifc.modelTree", "ifc.modelBrowser", "ifc.models", "ifc.properties", "ifc.dataTable", "ifc.section", "ifc.sectionBox", "ifc.clash", "ifc.settings"],
  extensionOptions: {},
  shortcuts: {
    f: "view.fit", "shift+f": "view.fitSelection", home: "view.home", r: "tool.select", h: "selection.hide", "shift+h": "visibility.showAll", "shift+i": "selection.isolate",
    escape: "selection.clear", t: "view.top", i: "view.iso", "1": "view.front", "3": "view.right", "7": "view.top",
  },
  navigation: { zoomSpeed: 1, orbitSpeed: 1, invertZoom: false, pivot: true, orbitSelection: true, flySpeed: 1 },
  css: true,
  maxPixelRatio: 2,
  memory: 1536 * 2 ** 20,
  contextMenu: true,
  splash: false,
  status: true,
  units: true,
  ghost: false,
  console: false,
};
