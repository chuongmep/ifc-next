// Tooltips: one floating label for every element with `data-tip`.

import { el } from "../core/dom.js";

/**
 * Shows a tooltip for any element of the viewer with `data-tip` (its text).
 * Optional: `data-tip-key` (a shortcut such as "shift+f", drawn as keys),
 * `data-tip-desc` (a second, quieter line) and `data-tip-side` (top, bottom,
 * left, right; by default away from the toolbar's edge, else above). It
 * waits a moment before the first one, then follows the pointer from button
 * to button at once.
 */
export class Tooltip {
  constructor(viewer, { delay = 450 } = {}) {
    this.viewer = viewer;
    this.delay = delay;
    this.element = el("div.ifc-tooltip", { role: "tooltip", hidden: true });
    viewer.root.append(this.element);
    const root = viewer.root;
    const on = (n, f, o) => {
      root.addEventListener(n, f, o);
      (this._off ??= []).push(() => root.removeEventListener(n, f, o));
    };
    on("pointerover", (e) => e.pointerType !== "touch" && this._enter(e.target.closest?.("[data-tip]")));
    on("pointerout", (e) => {
      const to = e.relatedTarget?.closest?.("[data-tip]");
      if (to !== this.target) this._leave();
    });
    on("focusin", (e) => e.target.matches?.(":focus-visible") && this._enter(e.target.closest?.("[data-tip]"), 0));
    on("focusout", () => this._leave());
    on("pointerdown", () => this.hide(), true);
    on("wheel", () => this.hide(), { passive: true });
  }

  _enter(target, wait) {
    if (!target || !this.viewer.root.contains(target) || target === this.target) return;
    this.target = target;
    clearTimeout(this._t);
    // warm: moving from one tooltip to the next shows the next at once
    const warm = performance.now() - (this._hiddenAt ?? -1e9) < 300 || !this.element.hidden;
    this._t = setTimeout(() => this.show(target), wait ?? (warm ? 0 : this.delay));
  }

  _leave() {
    clearTimeout(this._t);
    this.target = null;
    if (!this.element.hidden) this.hide();
  }

  /** Show the tooltip of `target` now. */
  show(target) {
    target._ifcButton?.refresh();
    const tip = target.dataset.tip;
    if (!tip || target.disabled || !target.isConnected) return;
    const key = target.dataset.tipKey, desc = target.dataset.tipDesc;
    const row = el("div.ifc-tooltip-row", {}, el("span", { text: tip }), key ? el("span.ifc-keys", {}, ...shortcutKeys(key).map((k) => el("kbd", { text: k }))) : null);
    this.element.replaceChildren(...[row, desc ? el("div.ifc-tooltip-desc", { text: desc }) : null].filter(Boolean));
    this.element.hidden = false;
    const root = this.viewer.root.getBoundingClientRect(), r = target.getBoundingClientRect(), t = this.element.getBoundingClientRect();
    const bar = target.closest(".ifc-toolbar")?.dataset.position;
    let side = target.dataset.tipSide ?? { bottom: "top", top: "bottom", left: "right", right: "left" }[bar] ?? "top";
    const gap = 10;
    const place = (s) => ({
      top: [r.left + r.width / 2 - t.width / 2, r.top - t.height - gap],
      bottom: [r.left + r.width / 2 - t.width / 2, r.bottom + gap],
      left: [r.left - t.width - gap, r.top + r.height / 2 - t.height / 2],
      right: [r.right + gap, r.top + r.height / 2 - t.height / 2],
    })[s];
    let [x, y] = place(side);
    // flip when it would leave the viewer
    const flip = { top: "bottom", bottom: "top", left: "right", right: "left" };
    if (y < root.top + 4 || y + t.height > root.bottom - 4 || x < root.left + 4 || x + t.width > root.right - 4) {
      const [fx, fy] = place(flip[side]);
      if (fy >= root.top + 4 && fy + t.height <= root.bottom - 4 && fx >= root.left + 4 && fx + t.width <= root.right - 4) [x, y, side] = [fx, fy, flip[side]];
    }
    x = Math.min(Math.max(x, root.left + 4), root.right - t.width - 4);
    y = Math.min(Math.max(y, root.top + 4), root.bottom - t.height - 4);
    this.element.dataset.side = side;
    this.element.style.transform = `translate(${Math.round(x - root.left)}px, ${Math.round(y - root.top)}px)`;
  }

  hide() {
    clearTimeout(this._t);
    if (this.element.hidden) return;
    this.element.hidden = true;
    this._hiddenAt = performance.now();
  }

  dispose() {
    for (const f of this._off ?? []) f();
    this.element.remove();
  }
}

/** "shift+f" → ["Shift", "F"]; "escape" → ["Esc"]. */
export function shortcutKeys(s) {
  const names = { ctrl: "Ctrl", alt: "Alt", shift: "Shift", meta: "⌘", escape: "Esc", home: "Home", delete: "Del", " ": "Space", arrowup: "↑", arrowdown: "↓", arrowleft: "←", arrowright: "→" };
  return String(s).split("+").map((k) => names[k.toLowerCase()] ?? (k.length === 1 ? k.toUpperCase() : k[0].toUpperCase() + k.slice(1)));
}
