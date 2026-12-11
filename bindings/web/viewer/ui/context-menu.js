// The right-click menu.

import { el, icon } from "../core/dom.js";

/**
 * The right-click menu. Providers return items for a context `{product,
 * point}`: `{id, label, icon, shortcut, onClick, disabled, danger}` or
 * `{separator: true}`; falsy items are skipped. `show(x, y, {items})` opens
 * any list of items at a point (toolbar menus use it).
 */
export class ContextMenu {
  constructor(viewer) {
    this.viewer = viewer;
    this.providers = [];
    this.element = el("div.ifc-menu.ifc-surface", { hidden: true, role: "menu" });
    viewer.root.append(this.element);
    this._close = (e) => {
      if (!this.element.contains(e.target)) this.hide();
    };
    this.element.addEventListener("keydown", (e) => {
      const items = [...this.element.querySelectorAll(".ifc-menu-item:not([disabled])")];
      const i = items.indexOf(document.activeElement);
      if (e.key === "Escape") this.hide();
      else if (e.key === "ArrowDown") items[(i + 1) % items.length]?.focus();
      else if (e.key === "ArrowUp") items[(i - 1 + items.length) % items.length]?.focus();
      else return;
      e.preventDefault();
      e.stopPropagation();
    });
  }
  /** `fn(context)` returns menu items; returns a function that removes the provider. */
  addProvider(fn) {
    this.providers.push(fn);
    return () => (this.providers = this.providers.filter((f) => f !== fn));
  }
  show(x, y, context = {}) {
    let items = context.items ?? this.providers.flatMap((f) => f(context) ?? []);
    items = items.filter(Boolean).filter((it, i, a) => !(it.separator && (i === 0 || a[i - 1]?.separator || i === a.length - 1)));
    if (!items.length) return;
    const m = this.element;
    m.replaceChildren(...items.map((it) => it.separator ? el("div.ifc-menu-sep") : el(`button.ifc-menu-item${it.danger ? ".danger" : ""}`, {
      type: "button", role: "menuitem", disabled: !!it.disabled,
      on: { click: () => { this.hide(); it.onClick?.(context); } },
    }, it.icon ? icon(it.icon) : el("span", { style: { width: "16px" } }), el("span.ifc-menu-label", { text: it.label }), it.shortcut ? el("kbd", { text: it.shortcut }) : null)));
    m.hidden = false;
    const root = this.viewer.root.getBoundingClientRect(), w = m.offsetWidth, h = m.offsetHeight;
    const top = context.above ? y - h - 8 : y;
    const left = context.before ? x - w : x; // before: the menu ends at x
    m.style.left = `${Math.max(6, Math.min(left, root.width - w - 6))}px`;
    m.style.top = `${Math.max(6, Math.min(top, root.height - h - 6))}px`;
    m.querySelector(".ifc-menu-item:not([disabled])")?.focus({ preventScroll: true });
    setTimeout(() => document.addEventListener("pointerdown", this._close, true));
    this.viewer.emit("context-menu", { context, items });
  }
  hide() {
    // focus in the menu would fall to the page, and the viewer's shortcuts with it
    if (!this.element.hidden && this.element.contains(document.activeElement)) this.viewer.root.focus({ preventScroll: true });
    this.element.hidden = true;
    document.removeEventListener("pointerdown", this._close, true);
  }
}
