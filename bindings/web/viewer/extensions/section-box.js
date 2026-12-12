// ifc.sectionBox

import { el, icon } from "../core/dom.js";

const SVG = "http://www.w3.org/2000/svg";
const svg = (tag, attrs = {}, ...kids) => {
  const n = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v);
  n.append(...kids);
  return n;
};
import { PanelExtension } from "./extension.js";
import { boxFromScene, boxToScene, fromScene as fromSceneDir, toScene } from "../core/axes.js";

const AXES = ["x", "y", "z"];

/**
 * A section box (crop box): only what is inside an axis-aligned box is drawn.
 * Axes are the model's (Z up). The box is on while the tool is open. Each
 * side is moved with a slider, as a share of the model's extent; "Around
 * the selection" fits the box to the selected elements (to the parts of the
 * model that hold them). It works with the section plane: both cut the view.
 *
 * In the view: a cone on each of the six sides, coloured by its axis (X red,
 * Y green, Z blue): drag one to push or pull that side (along its
 * axis, whatever the camera), or focus it and use the arrow keys (Shift:
 * faster). At the centre a gizmo moves the whole box: an arrow along its
 * axis, a square in its plane.
 *
 * Options: `open`, `outline` (draw the box edges, default true), `grips`
 * (the grips in the view, default true), `panel`.
 * Methods: `set({enabled, min: [x, y, z], max: [x, y, z], outline})` (0..1, model axes),
 * `setBox(box3)` (world coordinates), `box()` (the world box), `reset()`, `state`.
 */
export class SectionBoxExtension extends PanelExtension {
  load() {
    const v = this.viewer, THREE = v.THREE;
    this.state = { enabled: false, min: [0, 0, 0], max: [1, 1, 1], outline: this.options.outline !== false };
    this.planes = AXES.flatMap(() => [new THREE.Plane(), new THREE.Plane()]);
    this._panelButton("tools", { id: "sectionBox", icon: "cropBox", tooltip: () => this.t("toolbar.box"), title: () => this.t("box.title"), height: 432, shortcut: "b" });
    // the edges, drawn just inside the box so its own planes do not cut them
    this.edges = new THREE.LineSegments(new THREE.EdgesGeometry(new THREE.BoxGeometry(1, 1, 1)),
      new THREE.LineBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.9, depthTest: false }));
    this.edges.renderOrder = 10;
    this.edges.visible = false;
    v.scene.add(this.edges);
    // the grips: HTML over the view (the box's own planes would cut anything drawn in 3D at its sides)
    this.gripLayer = el("div.ifc-box-grips", { hidden: true });
    this.grips = AXES.flatMap((a, i) => ["min", "max"].map((side) => this._grip(i, side)));
    this.gizmo = this._gizmo();
    // the gizmo over the cones: where a small box brings them together, its arrows stay usable
    this.gripLayer.append(...this.grips, this.gizmo);
    v.root.append(this.gripLayer);
    this.onCleanup(() => this.gripLayer.remove());
    this.listen("camera", () => this._placeGrips());
    this.listen("resize", () => this._placeGrips());
    this.onCleanup(() => {
      v.scene.remove(this.edges);
      this.edges.geometry.dispose();
      this.edges.material.dispose();
      v.setClipPlanes("sectionBox", null);
    });
    this.render();
    this.listen("locale", () => this.render());
    this.listen("theme", () => this.apply());
    this.listen("model-loaded", () => this.apply());
    this.listen("manifest", () => this.apply());
    this.listen("model-unloaded", () => this.reset());
    this.listen("selection", () => this.panel.visible && this.render());
    this.panel.on("show", () => this.set({ enabled: true }));
    // closing the panel keeps the cut (and its outline); only the grips go, until it opens again
    this.panel.on("hide", () => this._placeGrips());
    this.addCommand("view.sectionBox", () => this.panel.toggle(), "b");
    this.addCommand("selection.sectionBox", () => this.fitSelection(), "shift+b");
    this.addMenuItems(({ product }) => [product && { id: "sectionBox", label: this.t("box.selection"), icon: "cropBox", shortcut: this.viewer.shortcutLabel("selection.sectionBox"), onClick: () => this.fitSelection() }]);
  }

  /**
   * Change `{enabled, min, max, outline}`; min and max are shares (0..1) of
   * the model's extent. `render: false` only updates the sliders' values
   * (while one moves: drawing the panel again would drop the drag).
   */
  set(patch, { render = true } = {}) {
    Object.assign(this.state, patch);
    const s = this.state;
    for (let i = 0; i < 3; i++) {
      s.min[i] = Math.max(0, Math.min(1, s.min[i]));
      s.max[i] = Math.max(s.min[i], Math.min(1, s.max[i]));
    }
    this.apply();
    if (render) this.render();
    else for (const r of this.panel.content.querySelectorAll("input[data-side]")) r.value = s[r.dataset.side][+r.dataset.axis];
    this.viewer.emit("section-box", { ...s, box: this.box() });
  }

  // the model's box in its own axes (null without a model)
  _model() {
    const m = this.viewer.model?.box();
    return m && !m.isEmpty() ? boxFromScene(this.viewer.THREE, m) : null;
  }

  // the section box in the model's axes
  _frame() {
    const THREE = this.viewer.THREE, m = this._model();
    if (!m) return null;
    const size = m.getSize(new THREE.Vector3()), s = this.state;
    const at = (f) => new THREE.Vector3(...AXES.map((a, i) => m.min.getComponent(i) + size.getComponent(i) * f[i]));
    return new THREE.Box3(at(s.min), at(s.max));
  }

  /** The box in world (scene) coordinates (null without a model). */
  box() {
    const f = this._frame();
    return f && boxToScene(this.viewer.THREE, f);
  }

  /** Fit the box to a world (scene) box (it is clamped to the model). */
  setBox(box) {
    const m = this._model();
    if (!m || !box || box.isEmpty()) return;
    const THREE = this.viewer.THREE, size = m.getSize(new THREE.Vector3()), b = boxFromScene(THREE, box);
    const f = (p, i) => (size.getComponent(i) > 0 ? (p.getComponent(i) - m.min.getComponent(i)) / size.getComponent(i) : 0);
    this.set({ enabled: true, min: [0, 1, 2].map((i) => f(b.min, i)), max: [0, 1, 2].map((i) => f(b.max, i)) });
  }

  /** Fit the box around the selection (each element's own box), a little larger: Revit's "Selection Box". */
  fitSelection() {
    const v = this.viewer, box = v.selectionBox();
    if (!box) return;
    box.expandByScalar(Math.max(box.getSize(new v.THREE.Vector3()).length() * 0.02, 0.01));
    if (!this.panel.visible) this.panel.show();
    this.setBox(box);
  }

  reset() {
    this.set({ min: [0, 0, 0], max: [1, 1, 1] });
  }

  apply() {
    const v = this.viewer, s = this.state, frame = this._frame(), box = frame && boxToScene(v.THREE, frame);
    const on = s.enabled && !!box;
    if (on) {
      // in the model's axes, turned into the scene's (a turn keeps the planes' constants)
      AXES.forEach((a, i) => {
        const n = toScene(new v.THREE.Vector3().setComponent(i, 1));
        this.planes[2 * i].set(n, -frame.min.getComponent(i)); // keeps >= min
        this.planes[2 * i + 1].set(n.clone().negate(), frame.max.getComponent(i)); // keeps <= max
      });
      // a side at the model's edge cuts nothing: left out
      const full = (i, k) => (k ? s.max[i] >= 1 : s.min[i] <= 0);
      v.setClipPlanes("sectionBox", this.planes.filter((_, j) => !full(j >> 1, j & 1)));
      const size = box.getSize(new v.THREE.Vector3()), shrink = Math.max(size.length() * 1e-4, 1e-4);
      this.edges.position.copy(box.getCenter(new v.THREE.Vector3()));
      this.edges.scale.set(Math.max(size.x - shrink, 1e-6), Math.max(size.y - shrink, 1e-6), Math.max(size.z - shrink, 1e-6));
      this.edges.material.color.set(v.token("accent") || "#14967e");
    } else v.setClipPlanes("sectionBox", null);
    this.edges.visible = on && s.outline;
    this._placeGrips();
    v.invalidate();
    if (v.model) v.model.dirty = true;
  }

  // ------------------------------------------------------------ grips and gizmo
  //
  // HTML and SVG over the view (the box's own planes would cut anything drawn
  // in 3D at its sides): a cone on each side, coloured by its axis, stretches
  // that side; the gizmo at the centre moves the whole box along an axis
  // (arrows) or in a plane (squares). X is red, Y green, Z (up) blue; all in the model's axes.

  _grip(i, side) {
    const b = el(`button.ifc-box-grip.axis-${AXES[i]}`, { type: "button", "data-key": `grip-${AXES[i]}-${side}`, "data-axis": i, "data-side": side },
      svg("svg", { viewBox: "0 0 32 32", class: "ifc-box-cone" },
        svg("path", { d: "M5 7.5 L28 16 L5 24.5 Z", class: "body" }),
        svg("ellipse", { cx: 5, cy: 16, rx: 2.6, ry: 8.5, class: "base" })));
    const label = () => `${this.t(`box.${AXES[i]}`)} ${this.t(`box.${side}`)}`;
    b.addEventListener("pointerenter", () => b.setAttribute("aria-label", label()));
    b.addEventListener("focus", () => b.setAttribute("aria-label", label()));
    this._draggable(b, () => {
      const g = this._screenAxis(i);
      return g && ((dx, dy) => this._move(i, side, g.value(side) + ((dx * g.sx + dy * g.sy) / g.len2) * g.share));
    });
    b.addEventListener("keydown", (e) => {
      const step = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[e.key];
      if (!step) return;
      e.preventDefault();
      e.stopPropagation();
      this._move(i, side, this.state[side][i] + step * (e.shiftKey ? 0.05 : 0.01));
      this.render();
    });
    return b;
  }

  // the gizmo: three arrows and three squares around a dot
  _gizmo() {
    const g = svg("svg", { class: "ifc-box-gizmo" });
    this.gizmoParts = [];
    for (const [i, j] of [[0, 1], [1, 2], [0, 2]]) {
      const k = 3 - i - j, part = svg("polygon", { class: `plane axis-${AXES[k]}`, "data-plane": `${AXES[i]}${AXES[j]}` });
      this._draggable(part, () => this._planeDrag(i, j));
      g.append(part);
      this.gizmoParts.push({ kind: "plane", i, j, el: part });
    }
    for (let i = 0; i < 3; i++) {
      const part = svg("g", { class: `arrow axis-${AXES[i]}`, "data-arrow": AXES[i] },
        svg("line", { class: "hit" }), svg("line", { class: "shaft" }), svg("polygon", { class: "head" }));
      this._draggable(part, () => {
        const a = this._screenAxis(i);
        return a && ((dx, dy) => this._shift([[i, ((dx * a.sx + dy * a.sy) / a.len2) * a.share]]));
      });
      g.append(part);
      this.gizmoParts.push({ kind: "arrow", i, el: part });
    }
    g.append((this.gizmoDot = svg("circle", { class: "dot", r: 4.5 })));
    return g;
  }

  // a drag on `node`: `start()` gives the move for (dx, dy) in CSS pixels, from where the drag began
  _draggable(node, start) {
    node.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      e.stopPropagation();
      const move = start();
      if (!move) return;
      try {
        node.setPointerCapture(e.pointerId);
      } catch { /* not an active pointer */ }
      // a cone takes the focus (for its arrow keys); the gizmo leaves it with the view
      if (node instanceof HTMLElement) node.focus({ preventScroll: true });
      else this.viewer.root.focus({ preventScroll: true });
      this._from = { min: [...this.state.min], max: [...this.state.max] };
      const x0 = e.clientX, y0 = e.clientY;
      node.classList.add("dragging");
      this.gripLayer.classList.add("dragging");
      const onMove = (ev) => move(ev.clientX - x0, ev.clientY - y0);
      const up = () => {
        node.removeEventListener("pointermove", onMove);
        node.removeEventListener("pointerup", up);
        node.removeEventListener("pointercancel", up);
        node.classList.remove("dragging");
        this.gripLayer.classList.remove("dragging");
        this._from = null;
        this.render();
      };
      node.addEventListener("pointermove", onMove);
      node.addEventListener("pointerup", up);
      node.addEventListener("pointercancel", up);
    });
  }

  // a side to `value` (share of the model), kept from crossing the other side
  _move(i, side, value) {
    const s = this.state, gap = 0.002, arr = [...s[side]];
    arr[i] = side === "min" ? Math.max(0, Math.min(value, s.max[i] - gap)) : Math.min(1, Math.max(value, s.min[i] + gap));
    this.set({ [side]: arr }, { render: false });
  }

  // the whole box moved by shares `[[axis, delta]]` from where the drag began, kept inside the model
  _shift(moves) {
    const from = this._from ?? this.state, min = [...from.min], max = [...from.max];
    for (const [i, d0] of moves) {
      const d = Math.max(-from.min[i], Math.min(1 - from.max[i], d0));
      min[i] = from.min[i] + d;
      max[i] = from.max[i] + d;
    }
    this.set({ min, max }, { render: false });
  }

  // a drag in the plane of axes i and j: the screen move split along both axes as seen
  _planeDrag(i, j) {
    const a = this._screenAxis(i), b = this._screenAxis(j);
    if (!a || !b) return null;
    const det = a.sx * b.sy - a.sy * b.sx;
    if (Math.abs(det) < 1) return null; // the plane seen edge on
    return (dx, dy) => {
      const u = (dx * b.sy - dy * b.sx) / det, w = (a.sx * dy - a.sy * dx) / det;
      this._shift([[i, u * a.share], [j, w * b.share]]);
    };
  }

  // a point in the model's axes, on the canvas
  _project(p) {
    const v = this.viewer, q = toScene(p.clone()).project(v.camera), r = v.canvas.getBoundingClientRect();
    return { x: ((q.x + 1) / 2) * r.width, y: ((1 - q.y) / 2) * r.height, behind: q.z > 1 || q.z < -1 };
  }

  // which way axis i goes on screen at the box's centre, for a step of `share` of the model
  _screenAxis(i) {
    const v = this.viewer, box = this._frame(), m = this._model();
    if (!box || !m) return null;
    const share = 0.05, len = m.getSize(new v.THREE.Vector3()).getComponent(i) * share;
    const c = box.getCenter(new v.THREE.Vector3()), a = this._project(c), b = this._project(c.clone().setComponent(i, c.getComponent(i) + len));
    const sx = b.x - a.x, sy = b.y - a.y, len2 = sx * sx + sy * sy;
    const from = this._from ?? { min: [...this.state.min], max: [...this.state.max] };
    return len2 > 4 ? { sx, sy, len2, share, value: (side) => from[side][i] } : null;
  }

  _placeGrips() {
    const v = this.viewer, s = this.state, box = s.enabled && this.panel.visible && this.options.grips !== false ? this._frame() : null;
    if (!box && this.gripLayer.contains(document.activeElement)) this.viewer.root.focus({ preventScroll: true });
    this.gripLayer.hidden = !box;
    if (!box) return;
    const THREE = v.THREE, cr = v.canvas.getBoundingClientRect(), rr = v.root.getBoundingClientRect();
    const ox = cr.left - rr.left, oy = cr.top - rr.top, c = box.getCenter(new THREE.Vector3());
    const screen = (p) => this._project(p);
    // a cone on each side, pointing out of the box
    for (const g of this.grips) {
      const i = +g.dataset.axis, side = g.dataset.side, at = c.clone().setComponent(i, (side === "min" ? box.min : box.max).getComponent(i));
      const p = screen(at), out = screen(at.clone().setComponent(i, at.getComponent(i) + (side === "min" ? -1 : 1) * box.getSize(new THREE.Vector3()).getComponent(i) * 0.1 + (side === "min" ? -1e-6 : 1e-6)));
      const dx = out.x - p.x, dy = out.y - p.y, seen = dx * dx + dy * dy > 30;
      const show = !p.behind && seen && p.x > -20 && p.y > -20 && p.x < cr.width + 20 && p.y < cr.height + 20;
      // a focused cone that goes away gives the focus back to the view (its shortcuts keep working)
      if (!show && document.activeElement === g) this.viewer.root.focus({ preventScroll: true });
      g.hidden = !show;
      if (!show) continue;
      g.style.transform = `translate(${ox + p.x}px, ${oy + p.y}px) rotate(${Math.atan2(dy, dx)}rad)`;
    }
    // the gizmo: arrows of 72 px (as foreshortened), squares between them
    const p0 = screen(c);
    this.gizmo.style.display = p0.behind ? "none" : "";
    if (p0.behind) return;
    // pixels per metre at the centre, across the screen
    const right = fromSceneDir(new THREE.Vector3().setFromMatrixColumn(v.camera.matrixWorld, 0));
    const pr = screen(c.clone().add(right)), k = Math.hypot(pr.x - p0.x, pr.y - p0.y) || 1;
    const L = 72 / k, P = (a) => `${ox + a.x},${oy + a.y}`;
    const tip = (i, f) => screen(c.clone().setComponent(i, c.getComponent(i) + L * f));
    for (const part of this.gizmoParts) {
      if (part.kind === "arrow") {
        const i = part.i, e = tip(i, 1), dx = e.x - p0.x, dy = e.y - p0.y, len = Math.hypot(dx, dy);
        part.el.style.display = len < 14 ? "none" : "";
        if (len < 14) continue;
        const ux = dx / len, uy = dy / len, base = { x: e.x - ux * 13, y: e.y - uy * 13 };
        for (const line of part.el.querySelectorAll("line")) {
          line.setAttribute("x1", ox + p0.x + ux * 7);
          line.setAttribute("y1", oy + p0.y + uy * 7);
          line.setAttribute("x2", ox + base.x);
          line.setAttribute("y2", oy + base.y);
        }
        part.el.querySelector(".head").setAttribute("points", [e, { x: base.x - uy * 6, y: base.y + ux * 6 }, { x: base.x + uy * 6, y: base.y - ux * 6 }].map(P).join(" "));
      } else {
        const { i, j } = part, at = (a, b) => screen(c.clone().setComponent(i, c.getComponent(i) + L * a).setComponent(j, c.getComponent(j) + L * b));
        const pts = [at(0.22, 0.22), at(0.46, 0.22), at(0.46, 0.46), at(0.22, 0.46)];
        const area = Math.abs((pts[1].x - pts[0].x) * (pts[3].y - pts[0].y) - (pts[3].x - pts[0].x) * (pts[1].y - pts[0].y));
        part.el.style.display = area < 40 ? "none" : "";
        part.el.setAttribute("points", pts.map(P).join(" "));
      }
    }
    this.gizmoDot.setAttribute("cx", ox + p0.x);
    this.gizmoDot.setAttribute("cy", oy + p0.y);
  }

  render() {
    const s = this.state, t = (k) => this.t(k);
    const on = el("input.ifc-switch", { type: "checkbox", "data-key": "enabled", "aria-label": t("box.enable"), checked: s.enabled, on: { change: (e) => this.set({ enabled: e.target.checked }) } });
    const outline = el("input.ifc-switch", { type: "checkbox", "data-key": "outline", "aria-label": t("box.outline"), checked: s.outline, on: { change: (e) => this.set({ outline: e.target.checked }) } });
    const slider = (key, i) => el("input.ifc-range", { type: "range", min: 0, max: 1, step: 0.001, value: s[key][i], "aria-label": `${AXES[i]} ${t(`box.${key}`)}`,
      "data-key": `${key}-${i}`, "data-side": key, "data-axis": i,
      on: { input: (e) => { const arr = [...s[key]]; arr[i] = +e.target.value; this.set({ [key]: arr }, { render: false }); } } });
    this.replaceKeepingFocus(this.panel.content,
      el("div.ifc-field", {}, el("label", { text: t("box.enable") }), on),
      ...AXES.map((a, i) => el("div.ifc-box-axis", {},
        el("span.ifc-box-axis-name", { text: t(`box.${a}`) }),
        el("div.ifc-box-sliders", {}, el("small", { text: t("box.min") }), slider("min", i), el("small", { text: t("box.max") }), slider("max", i)))),
      el("div.ifc-field", {}, el("label", { text: t("box.outline") }), outline),
      el("div.ifc-actions-row", {},
        el("button.ifc-btn.small.outline", { type: "button", "data-key": "fit", disabled: !this.viewer.selection.length, on: { click: () => this.fitSelection() } }, icon("select"), t("box.selection")),
        el("button.ifc-btn.small.ghost", { type: "button", "data-key": "reset", on: { click: () => this.reset() } }, icon("reset"), t("box.reset"))),
    );
  }
}
