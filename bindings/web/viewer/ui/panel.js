// Floating panels.

import { el, icon, readJSON, writeJSON } from "../core/dom.js";
import { Emitter } from "../core/emitter.js";

/**
 * A floating window over the view: drag it by its title, resize it from its
 * corner, fold it down to its title (the arrow in its head, or a double click
 * on the title). `content` is the element to fill. `dock`: where it opens
 * first (right, left); `remember`: keep its place, size and fold between visits.
 */
export class Panel extends Emitter {
  constructor(viewer, { id, title, icon: ic, width, height, dock = "right", x, y, resizable = true, closable = true, collapsible = true, remember = true, className = "", flush = false } = {}) {
    super();
    this.viewer = viewer;
    this.id = id;
    this.dock = dock;
    this.remember = remember;
    this._title = title;
    const head = el("div.ifc-panel-head");
    if (ic) head.append(el("span.ifc-panel-icon", {}, icon(ic)));
    this.titleElement = el("div.ifc-panel-title");
    this.subtitleElement = el("div.ifc-panel-subtitle", { hidden: true });
    this.actions = el("div.ifc-panel-actions");
    head.append(el("div.ifc-panel-heading", {}, this.titleElement, this.subtitleElement), this.actions);
    if (collapsible) {
      this.collapseButton = el("button.ifc-btn.small.icon.ifc-panel-collapse", { type: "button", on: { click: () => this.collapse() } }, icon("chevron"));
      this.actions.append(this.collapseButton);
      head.addEventListener("dblclick", (e) => !e.target.closest("button,input,select") && this.collapse());
    }
    if (closable) {
      this.closeButton = el("button.ifc-btn.small.icon.ifc-panel-close", { type: "button", on: { click: () => this.hide() } }, icon("close"));
      this.actions.append(this.closeButton);
    }
    this.content = el(`div.ifc-panel-body${flush ? ".flush" : ""}`);
    this.element = el(`section.ifc-panel.ifc-surface${className ? "." + className : ""}`, { hidden: true, "data-panel": id, role: "dialog", "aria-label": "" }, head, this.content);
    if (resizable) {
      const grip = el("div.ifc-panel-resize");
      this.element.append(grip);
      this._dragger(grip, "resize");
    }
    this._dragger(head, "move");
    this.element.addEventListener("pointerdown", () => this.bringToFront());
    viewer.layers.panels.append(this.element);
    viewer.panels.set(id, this);
    this._offLocale = viewer.on("locale", () => this.setTitle(this._title));
    this._offResize = viewer.on("resize", () => this.visible && this._apply()); // stay on screen when the view shrinks
    // along the bottom and not moved by the user: make room again when a side panel opens or closes
    this._offPanels = viewer.on("panel", ({ id }) => {
      const p = viewer.panels.get(id);
      if (this.dock === "bottom" && !this._placed && this.visible && id !== this.id && p && p.dock !== "bottom") this._place();
    });
    this.setTitle(title);
    const saved = remember ? readJSON(`ifcnext-viewer:panel:${id}`) : null;
    this.rect = saved ?? { x, y, w: width, h: height };
    this._placed = !!saved || x != null;
    this.collapsed = false;
    if (collapsible && saved?.collapsed) this.collapse(true, { save: false });
    else this._collapseLabel();
  }

  get visible() {
    return !this.element.hidden;
  }
  /** `title` may be a function (called again when the language changes). */
  setTitle(title) {
    this._title = title;
    const t = typeof title === "function" ? title() : title;
    this.titleElement.textContent = t ?? "";
    this.element.setAttribute("aria-label", t ?? "");
    this._collapseLabel?.();
    if (this.closeButton) {
      const close = this.viewer.t("panel.close");
      this.closeButton.dataset.tip = close;
      this.closeButton.setAttribute("aria-label", close);
    }
  }
  /** Fold the panel down to its head (true), open it (false), or switch (no argument). */
  collapse(on = !this.collapsed, { save = true } = {}) {
    if (!this.collapseButton) return;
    this.collapsed = !!on;
    this.element.dataset.collapsed = String(this.collapsed);
    this.content.inert = this.collapsed;
    this.rect.collapsed = this.collapsed;
    this._collapseLabel();
    if (this.visible) this._apply();
    if (save && this.remember) writeJSON(`ifcnext-viewer:panel:${this.id}`, this.rect);
    this.emit("collapse", { collapsed: this.collapsed });
    this.viewer.emit("panel", { id: this.id, visible: this.visible, collapsed: this.collapsed });
  }
  _collapseLabel() {
    if (!this.collapseButton) return;
    const t = this.viewer.t(this.collapsed ? "panel.expand" : "panel.collapse");
    this.collapseButton.dataset.tip = t;
    this.collapseButton.setAttribute("aria-label", t);
    this.collapseButton.setAttribute("aria-expanded", String(!this.collapsed));
  }

  /** A short second line under the title (a count, a name); null removes it. */
  setSubtitle(text) {
    this.subtitleElement.textContent = text ?? "";
    this.subtitleElement.hidden = text == null || text === "";
  }
  /**
   * A small button in the head, before the close button: `{id, icon, tooltip,
   * onClick}`. Returns the element.
   */
  addAction({ id, icon: ic, tooltip, onClick }) {
    const b = el("button.ifc-btn.small.icon", { type: "button", "data-id": id, on: { click: (e) => onClick?.(e) } }, icon(ic));
    const label = () => {
      const t = typeof tooltip === "function" ? tooltip() : tooltip;
      if (t) b.dataset.tip = t;
      if (t) b.setAttribute("aria-label", t);
    };
    label();
    if (typeof tooltip === "function") {
      const off = this.viewer.on("locale", label);
      const dispose = this.dispose.bind(this);
      this.dispose = () => (off(), dispose());
    }
    this.actions.insertBefore(b, this.collapseButton ?? this.closeButton ?? null);
    return b;
  }
  show() {
    if (this.visible) return this.bringToFront();
    this.element.hidden = false;
    this._place();
    this.bringToFront();
    this.emit("show");
    this.viewer.emit("panel", { id: this.id, visible: true, collapsed: this.collapsed });
  }
  hide() {
    if (!this.visible) return;
    // focus inside would fall to the page, and the viewer's shortcuts with it
    const hadFocus = this.element.contains(document.activeElement);
    this.element.hidden = true;
    if (hadFocus) this.viewer.root.focus({ preventScroll: true });
    this.emit("hide");
    this.viewer.emit("panel", { id: this.id, visible: false, collapsed: this.collapsed });
  }
  toggle(on = !this.visible) {
    on ? this.show() : this.hide();
  }
  bringToFront() {
    Panel._z = (Panel._z ?? 1) + 1;
    this.element.style.zIndex = Panel._z;
  }
  dispose() {
    this._offLocale();
    this._offResize();
    this._offPanels();
    this.element.remove();
    this.viewer.panels.delete(this.id);
  }

  _place() {
    const root = this.viewer.root.getBoundingClientRect(), g = 12, css = getComputedStyle(this.viewer.root);
    const r = this.rect;
    r.w ??= parseFloat(css.getPropertyValue("--ifc-panel-width")) || 320;
    r.h ??= Math.min(parseFloat(css.getPropertyValue("--ifc-panel-height")) || 440, root.height - 2 * g - 60);
    if (!this._placed) {
      // the first free spot on its side: down a column, then the next column inward
      const others = [...this.viewer.panels.values()].filter((p) => p !== this && p.visible).map((p) => p.rect);
      const top = this.dock === "right" && this.viewer.getExtension("ifc.navCube")?.visible ? 150 : g;
      const h = (o) => (o.collapsed ? 56 : o.h); // a folded panel is its head
      const overlaps = (x, y) => others.some((o) => x < o.x + o.w && x + r.w > o.x && y < o.y + h(o) && y + h(r) > o.y);
      let spot = null;
      for (let col = 0; !spot && this.dock !== "bottom" && col < 4; col++) {
        const x = this.dock === "left" ? g + col * (r.w + g) : root.width - (col + 1) * (r.w + g);
        for (let y = col ? g : top; y + r.h <= root.height - g; y += 8) {
          if (!overlaps(x, y)) {
            spot = { x, y };
            break;
          }
        }
      }
      // along the bottom: centred, above the toolbar
      // along the bottom: between the panels open at the sides (over them when too narrow), above the toolbar
      if (this.dock === "bottom") {
        const side = [...this.viewer.panels.values()].filter((p) => p !== this && p.visible && p.dock !== "bottom");
        let x0 = g, x1 = root.width - g;
        // its own width, not the one it took last time between other panels
        r.w = this._width ??= r.w;
        for (const p of side) p.dock === "left" ? (x0 = Math.max(x0, p.rect.x + p.rect.w + g)) : (x1 = Math.min(x1, p.rect.x - g));
        if (x1 - x0 < Math.min(r.w, 480)) [x0, x1] = [g, root.width - g];
        r.w = Math.min(r.w, x1 - x0);
        spot = { x: x0 + (x1 - x0 - r.w) / 2, y: Math.max(g, root.height - r.h - 88) };
      }
      spot ??= { x: this.dock === "left" ? g : root.width - r.w - g, y: top + others.length * 28 };
      Object.assign(r, spot);
    }
    this._apply();
  }

  _apply() {
    const root = this.viewer.root.getBoundingClientRect(), r = this.rect;
    r.w = Math.max(220, Math.min(r.w, root.width - 16));
    r.h = Math.max(120, Math.min(r.h, root.height - 16));
    r.x = Math.max(8, Math.min(r.x, root.width - r.w - 8));
    r.y = Math.max(8, Math.min(r.y, root.height - 40));
    Object.assign(this.element.style, { left: `${r.x}px`, top: `${r.y}px`, width: `${r.w}px`, height: this.collapsed ? "" : `${r.h}px` });
  }

  _dragger(handle, kind) {
    handle.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || e.target.closest("button,input,select")) return;
      e.preventDefault();
      handle.setPointerCapture(e.pointerId);
      const start = { px: e.clientX, py: e.clientY, ...this.rect };
      const move = (ev) => {
        const dx = ev.clientX - start.px, dy = ev.clientY - start.py;
        if (kind === "move") {
          this.rect.x = start.x + dx;
          this.rect.y = start.y + dy;
        } else {
          this.rect.w = start.w + dx;
          this.rect.h = start.h + dy;
        }
        this._placed = true;
        this._apply();
      };
      const up = () => {
        handle.removeEventListener("pointermove", move);
        handle.removeEventListener("pointerup", up);
        if (this.remember) writeJSON(`ifcnext-viewer:panel:${this.id}`, this.rect);
        this.emit(kind === "move" ? "move" : "resize", { ...this.rect });
      };
      handle.addEventListener("pointermove", move);
      handle.addEventListener("pointerup", up);
    });
  }
}
