// The base class of extensions.

import { icon } from "../core/dom.js";
import { Panel } from "../ui/panel.js";

/**
 * The base of every extension. Override `load()` (return false or throw to
 * fail) and `unload()`. Buttons, panels, listeners and menu providers made
 * through the helpers below are removed for you on unload.
 *
 *   class Hello extends Extension {
 *     load() {
 *       this.addButton("tools", { id: "hello", icon: "info", tooltip: "Hello", onClick: () => this.viewer.toast("Hello") });
 *       this.listen("selection", ({ product }) => console.log(product));
 *     }
 *   }
 *   Viewer.registerExtension("my.hello", Hello);
 *   await viewer.loadExtension("my.hello");
 */
export class Extension {
  constructor(viewer, options = {}) {
    this.viewer = viewer;
    this.options = options;
    this._owned = [];
  }
  load() {
    return true;
  }
  unload() {
    return true;
  }
  /** A toolbar button in group `group` (made if missing). */
  addButton(group, spec) {
    const g = this.viewer.toolbar.addGroup(group);
    const b = g.addButton(spec);
    this._owned.push(() => g.removeButton(spec.id));
    return b;
  }
  /** A panel (see Panel). */
  createPanel(spec) {
    const p = new Panel(this.viewer, spec);
    this._owned.push(() => p.dispose());
    return p;
  }
  /** A viewer event listener. */
  listen(event, fn) {
    this._owned.push(this.viewer.on(event, fn));
  }
  /** A context menu provider. */
  addMenuItems(fn) {
    this._owned.push(this.viewer.contextMenu.addProvider(fn));
  }
  /** A command (and optionally its shortcut, e.g. "shift+s"). */
  addCommand(id, run, shortcut) {
    this.viewer.addCommand(id, run);
    if (shortcut) this.viewer.options.shortcuts[shortcut] = id;
    this._owned.push(() => {
      this.viewer.commands.delete(id);
      if (shortcut) delete this.viewer.options.shortcuts[shortcut];
    });
  }
  /** An element over the view (removed on unload). */
  addOverlay(element) {
    this.viewer.root.append(element);
    this._owned.push(() => element.remove());
    return element;
  }
  /** Anything else to undo on unload. */
  onCleanup(fn) {
    this._owned.push(fn);
  }
  t(key, vars) {
    return this.viewer.t(key, vars);
  }
  /**
   * Replace an element's children, keeping the keyboard focus on the control
   * with the same `data-key` (a panel drawn again after a click stays usable
   * from the keyboard).
   */
  replaceKeepingFocus(parent, ...kids) {
    const key = parent.contains(document.activeElement) ? document.activeElement.dataset?.key : null;
    parent.replaceChildren(...kids.flat().filter((k) => k != null && k !== false));
    if (key) parent.querySelector(`[data-key="${CSS.escape(key)}"]`)?.focus({ preventScroll: true });
  }
  _cleanup() {
    for (const f of this._owned.splice(0).reverse()) {
      try {
        f();
      } catch (e) {
        console.error(e);
      }
    }
  }
}

/** A toolbar button that shows and hides a panel. */
export class PanelExtension extends Extension {
  _panelButton(group, { id, icon: ic, tooltip, title, shortcut, description, ...panel }) {
    this.panel = this.createPanel({ id, icon: ic, title, ...panel, ...this.options.panel });
    this.button = this.addButton(group, { id, icon: ic, tooltip, shortcut, description, toggle: true, onClick: () => this.panel.toggle(), ...this.options.button });
    this.panel.on("show", () => this.button.setActive(true));
    this.panel.on("hide", () => this.button.setActive(false));
    if (this.options.open) this.panel.show();
  }
}
