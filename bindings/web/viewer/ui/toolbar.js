// The toolbar: groups of buttons.

import { el, icon, readJSON, writeJSON } from "../core/dom.js";
import { Emitter } from "../core/emitter.js";

/**
 * A bar of buttons on one edge of the view. `position`: bottom, top, left or
 * right (`false` hides it); `size`: sm, md (default) or lg, the size of its
 * buttons (or set `--ifc-button-size` yourself); `collapsible` (default
 * true): a button at its end folds it down to that button; `collapsed`: start
 * folded (else as the user left it, when `remember` is on, the default).
 */
export class Toolbar {
  constructor(viewer, options = {}) {
    if (typeof options === "string" || options === false) options = { position: options };
    const { position = "bottom", size = "md", collapsible = true, collapsed, remember = true } = options;
    this.viewer = viewer;
    this.groups = new Map();
    this.remember = remember;
    this.element = el("div.ifc-toolbar.ifc-surface", { role: "toolbar", "aria-label": viewer.t?.("a11y.toolbar") ?? "Viewer tools" });
    this.body = el("div.ifc-toolbar-body");
    this.element.append(this.body);
    if (collapsible) {
      this.toggleButton = new Button({ id: "toolbar-toggle", icon: "chevron", className: "ifc-toolbar-toggle", onClick: () => this.setCollapsed(!this.collapsed) });
      this.element.append(this.toggleButton.element);
    }
    viewer.root.append(this.element);
    this.setPosition(position);
    this.setSize(size);
    this.setCollapsed(collapsed ?? (remember && readJSON("ifcnext-viewer:toolbar")?.collapsed) ?? false, { save: false });
    viewer.on("locale", () => this.refresh());
  }
  /** Fold the toolbar down to its toggle button (true) or open it (false). */
  setCollapsed(on, { save = true } = {}) {
    on = !!on && !!this.toggleButton;
    this.collapsed = on;
    this.element.dataset.collapsed = String(on);
    this.body.inert = on;
    if (this.toggleButton) {
      const label = () => this.viewer.t(on ? "toolbar.expand" : "toolbar.collapse");
      this.toggleButton.setTooltip(label);
      this.toggleButton.element.setAttribute("aria-expanded", String(!on));
    }
    if (save && this.remember) writeJSON("ifcnext-viewer:toolbar", { collapsed: on });
    this.viewer.tooltip?.hide();
    this.viewer.emit("toolbar", { collapsed: on });
  }
  /** bottom, top, left or right; `false` hides the toolbar. */
  setPosition(position) {
    this.position = position;
    this.element.hidden = position === false;
    if (position) {
      this.element.dataset.position = position;
      this.element.setAttribute("aria-orientation", position === "left" || position === "right" ? "vertical" : "horizontal");
    }
  }
  /** sm, md or lg. */
  setSize(size) {
    this.size = size;
    this.element.dataset.size = size;
  }
  /** A group of buttons; `index` places it among the others. */
  addGroup(id, { index } = {}) {
    if (this.groups.has(id)) return this.groups.get(id);
    const g = new ToolbarGroup(this, id);
    const list = [...this.groups.values()];
    this.groups.set(id, g);
    const before = index != null ? list[index] : null;
    this.body.insertBefore(g.element, before?.element ?? null);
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
    this.toggleButton?.refresh();
  }
}

export class ToolbarGroup {
  constructor(toolbar, id) {
    this.toolbar = toolbar;
    this.id = id;
    this.buttons = new Map();
    this.element = el("div.ifc-toolbar-group", { "data-group": id, role: "group" });
  }
  /**
   * Add a button (see `Button` for the spec). With `command` and no
   * `onClick`, a click runs that command and the tooltip shows its shortcut.
   */
  addButton(spec) {
    const v = this.toolbar.viewer;
    if (spec.command) {
      spec = { ...spec };
      spec.onClick ??= () => v.run(spec.command);
      spec.shortcut ??= () => Object.entries(v.options.shortcuts).find(([, id]) => id === spec.command)?.[0];
    }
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

/**
 * A button. Spec:
 * - `id`; `icon`: a name from `Viewer.icons`, SVG markup (`<path …/>` in a
 *   24 × 24 box, or a whole `<svg>`), or an element
 * - `tooltip`, `description` (a second line), `label` (text beside the icon):
 *   strings or functions, called again when the language changes
 * - `shortcut` (e.g. "shift+b"; shown in the tooltip), `command`
 * - `toggle`, `active`, `disabled`, `badge` (a number or short text)
 * - `variant`: "default", "primary" (filled) or "danger"; `color`: this
 *   button's own accent: its pressed state, badge and primary fill (any CSS
 *   colour; for the icon at rest set `--ifc-btn-color` in `style`)
 * - `className`, `style` (an object of CSS properties or `--ifc-btn-*`
 *   tokens), `onClick(event, button)`
 *
 * Its element is `button.ifc-btn[data-id=…]`; style it with that selector, or
 * with the tokens `--ifc-btn-size`, `--ifc-btn-radius`, `--ifc-btn-color`,
 * `--ifc-btn-hover`, `--ifc-btn-active-bg`, `--ifc-btn-active-color`.
 */
export class Button extends Emitter {
  constructor({ id, icon: ic, tooltip, description, label, shortcut, onClick, toggle = false, active = false, disabled = false, badge, variant, color, className = "", style }) {
    super();
    this.id = id;
    this.spec = { tooltip, description, label, shortcut };
    this.toggle = toggle;
    this.element = el(`button.ifc-btn${className ? "." + className.split(/\s+/).join(".") : ""}`, { type: "button", "data-id": id });
    this.element._ifcButton = this; // the tooltip refreshes it first (a command's shortcut may come later)
    if (variant && variant !== "default") this.element.dataset.variant = variant;
    if (color) this.element.style.setProperty("--ifc-btn-accent", color);
    if (style) for (const [k, val] of Object.entries(style)) k.startsWith("--") ? this.element.style.setProperty(k, val) : (this.element.style[k] = val);
    this.setIcon(ic);
    this.element.addEventListener("click", (e) => {
      onClick?.(e, this);
      this.emit("click", e);
    });
    this.refresh();
    this.setActive(active);
    this.setDisabled(disabled);
    this.setBadge(badge);
  }
  refresh() {
    const val = (v) => (typeof v === "function" ? v() : v);
    const tip = val(this.spec.tooltip), desc = val(this.spec.description), label = val(this.spec.label), key = val(this.spec.shortcut);
    const e = this.element;
    if (tip) {
      e.dataset.tip = tip;
      e.setAttribute("aria-label", tip);
    } else {
      delete e.dataset.tip;
      if (label) e.removeAttribute("aria-label");
      else e.setAttribute("aria-label", this.id); // an icon alone still needs a name
    }
    desc ? (e.dataset.tipDesc = desc) : delete e.dataset.tipDesc;
    if (key) {
      e.dataset.tipKey = key;
      e.setAttribute("aria-keyshortcuts", key);
    } else delete e.dataset.tipKey;
    let span = e.querySelector(".ifc-btn-label");
    if (label && !span) e.append((span = el("span.ifc-btn-label")));
    if (span) span.textContent = label ?? "";
    if (span && !label) span.remove();
    e.classList.toggle("icon", !label);
  }
  setIcon(ic) {
    this.element.querySelector(":scope > .ifc-icon")?.remove();
    if (ic) this.element.prepend(ic instanceof Node ? ic : icon(ic));
  }
  setTooltip(tooltip, description) {
    this.spec.tooltip = tooltip;
    if (description !== undefined) this.spec.description = description;
    this.refresh();
  }
  setLabel(label) {
    this.spec.label = label;
    this.refresh();
  }
  setShortcut(shortcut) {
    this.spec.shortcut = shortcut;
    this.refresh();
  }
  /** A small count or text on the corner, `true` for a dot; null removes it. */
  setBadge(badge) {
    this.badge = badge;
    let b = this.element.querySelector(".ifc-btn-badge");
    if (badge == null || badge === "" || badge === false) return b?.remove();
    if (!b) this.element.append((b = el("span.ifc-btn-badge")));
    b.textContent = badge === true ? "" : typeof badge === "number" && badge > 99 ? "99+" : String(badge); // true: a dot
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
