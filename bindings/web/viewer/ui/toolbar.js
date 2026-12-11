// The toolbar: groups of buttons.

import { el, icon } from "../core/dom.js";
import { Emitter } from "../core/emitter.js";

export class Toolbar {
  constructor(viewer, { position = "bottom" } = {}) {
    this.viewer = viewer;
    this.groups = new Map();
    this.element = el("div.ifc-toolbar.ifc-surface", { role: "toolbar", "aria-label": "Viewer tools" });
    viewer.root.append(this.element);
    this.setPosition(position);
    viewer.on("locale", () => this.refresh());
  }
  /** bottom, top, left or right; `false` hides the toolbar. */
  setPosition(position) {
    this.position = position;
    this.element.hidden = position === false;
    if (position) this.element.dataset.position = position;
  }
  /** A group of buttons; `index` places it among the others. */
  addGroup(id, { index } = {}) {
    if (this.groups.has(id)) return this.groups.get(id);
    const g = new ToolbarGroup(this, id);
    const list = [...this.groups.values()];
    this.groups.set(id, g);
    const before = index != null ? list[index] : null;
    this.element.insertBefore(g.element, before?.element ?? null);
    return g;
  }
  getGroup(id) {
    return this.groups.get(id) ?? null;
  }
  removeGroup(id) {
    this.groups.get(id)?.element.remove();
    this.groups.delete(id);
  }
  /** A button anywhere on the toolbar, by id. */
  getButton(id) {
    for (const g of this.groups.values()) if (g.buttons.has(id)) return g.buttons.get(id);
    return null;
  }
  refresh() {
    for (const g of this.groups.values()) for (const b of g.buttons.values()) b.refresh();
  }
}

export class ToolbarGroup {
  constructor(toolbar, id) {
    this.toolbar = toolbar;
    this.id = id;
    this.buttons = new Map();
    this.element = el("div.ifc-toolbar-group", { "data-group": id });
  }
  /**
   * `{id, icon, tooltip, label, onClick, toggle, active, index}`: `icon` is a
   * name from `Viewer.icons` or SVG markup; `tooltip` and `label` may be
   * functions (called again when the language changes).
   */
  addButton(spec) {
    const b = new Button(spec);
    if (this.buttons.has(spec.id)) this.removeButton(spec.id);
    this.buttons.set(spec.id, b);
    const before = spec.index != null ? [...this.element.children][spec.index] : null;
    this.element.insertBefore(b.element, before ?? null);
    return b;
  }
  getButton(id) {
    return this.buttons.get(id) ?? null;
  }
  removeButton(id) {
    this.buttons.get(id)?.element.remove();
    this.buttons.delete(id);
  }
}

export class Button extends Emitter {
  constructor({ id, icon: ic, tooltip, label, onClick, toggle = false, active = false, className = "" }) {
    super();
    this.id = id;
    this.spec = { tooltip, label };
    this.toggle = toggle;
    this.element = el(`button.ifc-btn${label ? "" : ".icon"}${className ? "." + className : ""}`, { type: "button", "data-id": id });
    if (ic) this.element.append(ic instanceof Node ? ic : icon(ic));
    if (label) this.element.append(el("span.ifc-btn-label"));
    this.element.addEventListener("click", (e) => {
      onClick?.(e, this);
      this.emit("click", e);
    });
    this.refresh();
    this.setActive(active);
  }
  refresh() {
    const val = (v) => (typeof v === "function" ? v() : v);
    const tip = val(this.spec.tooltip), label = val(this.spec.label);
    if (tip) {
      this.element.dataset.tip = tip;
      this.element.setAttribute("aria-label", tip);
    }
    if (label) this.element.querySelector(".ifc-btn-label").textContent = label;
  }
  setActive(on) {
    this.active = !!on;
    if (this.toggle) this.element.setAttribute("aria-pressed", String(this.active));
  }
  setDisabled(on) {
    this.element.disabled = !!on;
  }
  setVisible(on) {
    this.element.hidden = !on;
  }
}
