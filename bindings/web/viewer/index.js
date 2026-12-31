// ifcnext viewer: a ready-made, themeable 3D viewer for IFC models in the
// browser, built from small parts you can replace, extend or restyle.
//
//   import { Viewer } from "./bindings/web/viewer/index.js";   // or ../ifcnext-viewer.js
//   const viewer = await Viewer.create(document.getElementById("app"));
//   await viewer.load("model.ifc");
//
// The files, one part each:
//
//   core/        viewer.js      the Viewer: canvas, camera, model, selection,
//                               visibility, clipping, commands, loading, events
//                navigation.js  orbit, pan, zoom to the cursor, fly to
//                defaults.js    default options      registry.js  extension ids
//                themes.js      themes and accents   views.js     standard views
//                icons.js       the icon set         dom.js       DOM helpers
//                emitter.js     events
//                console.js     the console commands (window.ifc)
//   ui/          toolbar.js, panel.js, context-menu.js, tooltip.js
//   extensions/  extension.js (the base class) and the built-ins, one file each:
//                nav-cube, model-tree, model-browser, properties, data-table,
//                section, section-box, clash, settings, stats
//   i18n/        en.js, vi.js, ja.js, zh.js: every text of the UI
//   styles/      the CSS, one file per part (../ifcnext-viewer.css imports them)
//
// three.js is imported as "three" (an import map or a bundler provides it), or
// passed in as `options.three`.

import { Viewer } from "./core/viewer.js";
import { NavCubeExtension } from "./extensions/nav-cube.js";
import { ModelTreeExtension } from "./extensions/model-tree.js";
import { ModelBrowserExtension } from "./extensions/model-browser.js";
import { PropertiesExtension } from "./extensions/properties.js";
import { SectionExtension } from "./extensions/section.js";
import { SectionBoxExtension } from "./extensions/section-box.js";
import { SettingsExtension } from "./extensions/settings.js";
import { StatsExtension } from "./extensions/stats.js";
import { DataTableExtension } from "./extensions/data-table.js";
import { ClashExtension } from "./extensions/clash.js";
import { ModelsExtension } from "./extensions/models.js";

Viewer.registerExtension("ifc.navCube", NavCubeExtension);
Viewer.registerExtension("ifc.modelTree", ModelTreeExtension);
Viewer.registerExtension("ifc.modelBrowser", ModelBrowserExtension);
Viewer.registerExtension("ifc.properties", PropertiesExtension);
Viewer.registerExtension("ifc.section", SectionExtension);
Viewer.registerExtension("ifc.sectionBox", SectionBoxExtension);
Viewer.registerExtension("ifc.settings", SettingsExtension);
Viewer.registerExtension("ifc.stats", StatsExtension);
Viewer.registerExtension("ifc.dataTable", DataTableExtension);
Viewer.registerExtension("ifc.clash", ClashExtension);
Viewer.registerExtension("ifc.models", ModelsExtension);

export { Viewer };
export { Emitter } from "./core/emitter.js";
export { consoleCommands, installConsole, parseQuery } from "./core/console.js";
export { Navigation } from "./core/navigation.js";
export { Toolbar, ToolbarGroup, Button } from "./ui/toolbar.js";
export { Panel } from "./ui/panel.js";
export { ContextMenu } from "./ui/context-menu.js";
export { Tooltip, shortcutKeys } from "./ui/tooltip.js";
export { Extension, PanelExtension } from "./extensions/extension.js";
export {
  NavCubeExtension, ModelTreeExtension, ModelBrowserExtension, PropertiesExtension,
  SectionExtension, SectionBoxExtension, SettingsExtension, StatsExtension, DataTableExtension, ClashExtension, ModelsExtension,
};
export { ID_SPACE, ModelData, globalId, localId, modelIndex } from "./core/models.js";
export { icon, el, prettyType, cssColor, formatValue } from "./core/dom.js";
