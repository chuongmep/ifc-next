// ifc.section

import { el, icon } from "../core/dom.js";
import { PanelExtension } from "./extension.js";
import { boxFromScene, fromScene, toScene } from "../core/axes.js";

const SVG = "http://www.w3.org/2000/svg";
const svg = (tag, attrs = {}, ...kids) => {
  const n = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v);
  n.append(...kids);
  return n;
};
const AXES = ["x", "y", "z"];
const clamp01 = (x) => Math.max(0, Math.min(1, x));

/**
 * One section plane across the model's X, Y or Z (Z up: a plan cut), moved
 * with a slider. Opening the tool turns the plane on; closing the panel
 * keeps the cut (the switch turns it off).
 *
 * In the view, while the panel is open: a double arrow at the plane slides
 * it back and forth; two rings turn it about its own two axes (Shift: in
 * steps of 15°). Options: `open`, `grips` (the arrow and rings, default true).
 * State: `{enabled, axis, t: 0..1, flip, rotation: [x, y, z, w]}` (a
 * quaternion turning the axis, in the model's axes; the axis buttons and
 * Reset straighten it). `t` is the plane's place along its normal, across
 * the model.
 */
export class SectionExtension extends PanelExtension {
  load() {
    const v = this.viewer, THREE = v.THREE;
    this.plane = new THREE.Plane(new THREE.Vector3(0, -1, 0), 0);
    this.state = { enabled: false, axis: "z", t: 0.5, flip: false, rotation: [0, 0, 0, 1] };
    this._panelButton("tools", { id: "section", icon: "section", tooltip: () => this.t("toolbar.section"), title: () => this.t("section.title"), height: 276 });
    this.layer = el("div.ifc-section-grips", { hidden: true });
    this.layer.append((this.handles = this._handles()));
    v.root.append(this.layer);
    this.onCleanup(() => this.layer.remove());
    this.render();
    this.listen("locale", () => this.render());
    this.listen("model-loaded", () => this.apply());
    this.listen("manifest", () => this.apply());
    this.listen("camera", () => this._place());
    this.listen("resize", () => this._place());
    this.panel.on("show", () => this.set({ enabled: true }));
    // closing the panel keeps the cut; only the arrow and rings go until it opens again
    this.panel.on("hide", () => this._place());
    this.onCleanup(() => {
      v.setClipPlanes("section", null);
      v.invalidate();
    });
  }

  /** Change `{enabled, axis: "x"|"y"|"z" (the model's, Z up), t: 0..1, flip, rotation}`. `render: false` leaves the panel as it is (while a slider moves). */
  set(patch, { render = true } = {}) {
    Object.assign(this.state, patch);
    this.state.t = clamp01(this.state.t);
    this.apply();
    if (render) this.render();
    else {
      const r = this.panel.content.querySelector('input[data-key="t"]');
      if (r && document.activeElement !== r) r.value = this.state.t;
    }
    this.viewer.emit("section", { ...this.state });
  }

  /** Back to a straight plane through the middle. */
  reset() {
    this.set({ t: 0.5, rotation: [0, 0, 0, 1] });
  }

  // the plane in the model's axes: its axis `a` (the normal, unflipped), the
  // two axes `u`, `w` lying in it, the model's centre `c`, its half extent
  // `R` along `a`, and the point `P` where the plane crosses `a` through `c`
  _frame(state = this.state) {
    const v = this.viewer, THREE = v.THREE, m = v.model?.box();
    if (!m || m.isEmpty()) return null;
    const box = boxFromScene(THREE, m), i = AXES.indexOf(state.axis), q = new THREE.Quaternion(...state.rotation);
    const e = (k) => new THREE.Vector3().setComponent(k, 1).applyQuaternion(q);
    const a = e(i), u = e((i + 1) % 3), w = e((i + 2) % 3);
    const c = box.getCenter(new THREE.Vector3()), size = box.getSize(new THREE.Vector3());
    const ext = (d) => (Math.abs(d.x) * size.x + Math.abs(d.y) * size.y + Math.abs(d.z) * size.z) / 2;
    const R = Math.max(ext(a), 1e-6), d = -R + 2 * R * state.t;
    return { q, a, u, w, c, R, hu: ext(u), hw: ext(w), P: c.clone().addScaledVector(a, d) };
  }

  apply() {
    const v = this.viewer, s = this.state, f = this._frame();
    // at 100 % (0 % flipped) the plane would only shave the model's own faces at its edge
    const whole = s.flip ? s.t <= 0 : s.t >= 1;
    if (!s.enabled || !f || whole) {
      v.setClipPlanes("section", null);
    } else {
      // at the far end everything is cut: just past the model, or faces lying on the plane stay
      const eps = f.R * 2e-4 + 1e-6, d = s.t <= 0 ? -f.R - eps : s.t >= 1 ? f.R + eps : -f.R + 2 * f.R * s.t;
      const P = f.c.clone().addScaledVector(f.a, d), N = f.a.clone().multiplyScalar(s.flip ? 1 : -1);
      // keeps what is below the plane along `a` (above it, flipped); the turn to the scene keeps N·P
      this.plane.normal.copy(toScene(N.clone()));
      this.plane.constant = -N.dot(P);
      v.setClipPlanes("section", [this.plane]);
    }
    this._place();
    v.invalidate();
  }

  // ------------------------------------------------------------ handles
  //
  // SVG over the view (the plane would cut anything drawn in 3D on its far
  // side): the plane's outline, a double arrow along its normal, and a ring
  // about each of its two own axes.

  _handles() {
    const g = svg("svg", { class: "ifc-section-gizmo" });
    g.append((this.outline = svg("polygon", { class: "outline" })));
    this.rings = ["u", "w"].map((key) => {
      const ring = svg("g", { class: "ring", "data-ring": key }, svg("polyline", { class: "hit" }), svg("polyline", { class: "line" }));
      this._draggable(ring, (ev) => this._turnDrag(key, ev));
      g.append(ring);
      return { key, el: ring };
    });
    this.slider = svg("g", { class: "arrow slide", "data-arrow": "slide" },
      svg("line", { class: "hit" }), svg("line", { class: "shaft" }), svg("polygon", { class: "head" }), svg("polygon", { class: "head" }));
    this._draggable(this.slider, () => this._slideDrag());
    g.append(this.slider, (this.dot = svg("circle", { class: "dot", r: 4.5 })));
    return g;
  }

  // a drag on `node`: `start(event)` gives the move for (dx, dy, event), from where the drag began
  _draggable(node, start) {
    node.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      e.stopPropagation();
      const move = start(e);
      if (!move) return;
      try {
        node.setPointerCapture(e.pointerId);
      } catch { /* not an active pointer */ }
      this.viewer.root.focus({ preventScroll: true });
      const x0 = e.clientX, y0 = e.clientY;
      node.classList.add("dragging");
      this.layer.classList.add("dragging");
      const onMove = (ev) => move(ev.clientX - x0, ev.clientY - y0, ev);
      const up = () => {
        node.removeEventListener("pointermove", onMove);
        node.removeEventListener("pointerup", up);
        node.removeEventListener("pointercancel", up);
        node.classList.remove("dragging");
        this.layer.classList.remove("dragging");
        this.render();
      };
      node.addEventListener("pointermove", onMove);
      node.addEventListener("pointerup", up);
      node.addEventListener("pointercancel", up);
    });
  }

  // sliding: the screen move along the arrow, as seen, becomes a move along the normal
  _slideDrag() {
    const f = this._frame();
    if (!f) return null;
    const step = f.R * 0.1, p = this._project(f.P), q = this._project(f.P.clone().addScaledVector(f.a, step));
    const sx = q.x - p.x, sy = q.y - p.y, len2 = sx * sx + sy * sy;
    if (len2 < 4) return null; // the arrow seen end on
    const t0 = this.state.t;
    return (dx, dy) => this.set({ t: t0 + (((dx * sx + dy * sy) / len2) * step) / (2 * f.R) }, { render: false });
  }

  // turning about the plane's own axis `key` ("u" or "w"), keeping the point under the dot on the plane
  _turnDrag(key, ev) {
    const THREE = this.viewer.THREE, f = this._frame();
    if (!f) return null;
    const axis = f[key].clone(), b1 = f.a.clone(), b2 = new THREE.Vector3().crossVectors(axis, b1);
    const angleAt = (e) => {
      const hit = this._onPlane(e, axis, f.P);
      if (!hit) return null;
      hit.sub(f.P);
      return Math.atan2(hit.dot(b2), hit.dot(b1));
    };
    const start = angleAt(ev), q0 = f.q.clone(), P0 = f.P.clone(), i = AXES.indexOf(this.state.axis);
    if (start == null) return null;
    return (dx, dy, e) => {
      const now = angleAt(e);
      if (now == null) return;
      let turn = now - start;
      if (e.shiftKey) turn = Math.round(turn / (Math.PI / 12)) * (Math.PI / 12);
      const q = new THREE.Quaternion().setFromAxisAngle(axis, turn).multiply(q0).normalize();
      const g = this._frame({ ...this.state, rotation: [q.x, q.y, q.z, q.w], t: 0.5 });
      const a = new THREE.Vector3().setComponent(i, 1).applyQuaternion(q);
      this.set({ rotation: [q.x, q.y, q.z, q.w], t: (P0.clone().sub(g.c).dot(a) + g.R) / (2 * g.R) }, { render: false });
    };
  }

  // where the pointer's ray meets the plane through `P` with normal `n` (model axes), or null edge on
  _onPlane(e, n, P) {
    const v = this.viewer, THREE = v.THREE, r = v.canvas.getBoundingClientRect();
    const ray = new THREE.Raycaster();
    ray.setFromCamera(new THREE.Vector2(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1), v.camera);
    const o = fromScene(ray.ray.origin.clone()), d = fromScene(ray.ray.direction.clone()), den = n.dot(d);
    if (Math.abs(den) < 1e-4) return null;
    return o.addScaledVector(d, n.dot(P.clone().sub(o)) / den);
  }

  // a point in the model's axes, on the canvas
  _project(p) {
    const v = this.viewer, q = toScene(p.clone()).project(v.camera), r = v.canvas.getBoundingClientRect();
    return { x: ((q.x + 1) / 2) * r.width, y: ((1 - q.y) / 2) * r.height, behind: q.z > 1 || q.z < -1 };
  }

  _place() {
    if (!this.layer) return;
    const v = this.viewer, s = this.state, f = s.enabled && this.panel.visible && this.options.grips !== false ? this._frame() : null;
    if (!f && this.layer.contains(document.activeElement)) v.root.focus({ preventScroll: true });
    this.layer.hidden = !f;
    if (!f) return;
    const THREE = v.THREE, cr = v.canvas.getBoundingClientRect(), rr = v.root.getBoundingClientRect();
    const ox = cr.left - rr.left, oy = cr.top - rr.top, P = f.P, p0 = this._project(P);
    this.handles.style.display = p0.behind ? "none" : "";
    if (p0.behind) return;
    const pt = (a) => `${ox + a.x},${oy + a.y}`;
    // pixels per metre at the plane, across the screen
    const right = fromScene(new THREE.Vector3().setFromMatrixColumn(v.camera.matrixWorld, 0));
    const pr = this._project(P.clone().add(right)), L = 72 / (Math.hypot(pr.x - p0.x, pr.y - p0.y) || 1);
    // the plane's outline, as large as the model across it
    const corners = [[1, 1], [-1, 1], [-1, -1], [1, -1]].map(([a, b]) => this._project(P.clone().addScaledVector(f.u, a * f.hu).addScaledVector(f.w, b * f.hw)));
    this.outline.style.display = corners.some((c) => c.behind) ? "none" : "";
    this.outline.setAttribute("points", corners.map(pt).join(" "));
    // the rings: about u (through a and w) and about w (through a and u)
    for (const ring of this.rings) {
      const other = ring.key === "u" ? f.w : f.u, pts = [];
      for (let k = 0; k <= 64; k++) {
        const th = (k / 64) * Math.PI * 2;
        pts.push(this._project(P.clone().addScaledVector(f.a, Math.cos(th) * L * 0.8).addScaledVector(other, Math.sin(th) * L * 0.8)));
      }
      // the ring's colour: the model axis it turns about, when straight
      const i = (AXES.indexOf(s.axis) + (ring.key === "u" ? 1 : 2)) % 3;
      ring.el.setAttribute("class", `ring axis-${AXES[i]}${ring.el.classList.contains("dragging") ? " dragging" : ""}`);
      // seen edge on, a ring is a line: it cannot be turned from here
      const xs = pts.map((p) => p.x - p0.x), ys = pts.map((p) => p.y - p0.y);
      let area = 0;
      for (let k = 0; k < 64; k++) area += xs[k] * ys[k + 1] - xs[k + 1] * ys[k];
      const flat = Math.abs(area) / 2 < 300 || pts.some((p) => p.behind);
      ring.el.style.display = flat ? "none" : "";
      if (flat) continue;
      for (const line of ring.el.querySelectorAll("polyline")) line.setAttribute("points", pts.map(pt).join(" "));
    }
    // the double arrow along the normal (hidden when seen end on: the slider still moves it)
    const e1 = this._project(P.clone().addScaledVector(f.a, L * 1.25)), dx = e1.x - p0.x, dy = e1.y - p0.y, len = Math.hypot(dx, dy);
    this.slider.style.display = len < 16 ? "none" : "";
    if (len >= 16) {
      const ux = dx / len, uy = dy / len, A = { x: p0.x + dx, y: p0.y + dy }, B = { x: p0.x - dx, y: p0.y - dy };
      const head = (tip, sx) => { const base = { x: tip.x - ux * 13 * sx, y: tip.y - uy * 13 * sx }; return [tip, { x: base.x - uy * 6, y: base.y + ux * 6 }, { x: base.x + uy * 6, y: base.y - ux * 6 }].map(pt).join(" "); };
      for (const line of this.slider.querySelectorAll("line")) {
        line.setAttribute("x1", ox + B.x + ux * 12);
        line.setAttribute("y1", oy + B.y + uy * 12);
        line.setAttribute("x2", ox + A.x - ux * 12);
        line.setAttribute("y2", oy + A.y - uy * 12);
      }
      const [h1, h2] = this.slider.querySelectorAll(".head");
      h1.setAttribute("points", head(A, 1));
      h2.setAttribute("points", head(B, -1));
    }
    this.dot.setAttribute("cx", ox + p0.x);
    this.dot.setAttribute("cy", oy + p0.y);
  }

  render() {
    const s = this.state, c = this.panel.content;
    const straight = s.rotation[3] >= 1 - 1e-9;
    const seg = el("div.ifc-segmented", {}, ...AXES.map((a) => el("button", { type: "button", "data-key": `axis-${a}`, "aria-pressed": String(s.axis === a && straight), text: a.toUpperCase(), on: { click: () => this.set({ axis: a, rotation: [0, 0, 0, 1] }) } })));
    const on = el("input.ifc-switch", { type: "checkbox", "data-key": "enabled", "aria-label": this.t("section.enable"), checked: s.enabled, on: { change: (e) => this.set({ enabled: e.target.checked }) } });
    const range = el("input.ifc-range", { type: "range", "data-key": "t", "aria-label": this.t("section.position"), min: 0, max: 1, step: 0.001, value: s.t, on: { input: (e) => this.set({ t: +e.target.value }, { render: false }) } });
    const flip = el("input.ifc-switch", { type: "checkbox", "data-key": "flip", "aria-label": this.t("section.flip"), checked: s.flip, on: { change: (e) => this.set({ flip: e.target.checked }) } });
    this.replaceKeepingFocus(c,
      el("div.ifc-field", {}, el("label", { text: this.t("section.enable") }), on),
      el("div.ifc-field", {}, el("label", { text: this.t("section.axis") }), seg),
      el("div.ifc-field", {}, el("label", { text: this.t("section.position") }), range),
      el("div.ifc-field", {}, el("label", { text: this.t("section.flip") }), flip),
      el("div.ifc-actions-row", {},
        el("button.ifc-btn.small.ghost", { type: "button", "data-key": "reset", on: { click: () => this.reset() } }, icon("reset"), this.t("section.reset"))),
    );
  }
}
