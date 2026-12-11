// ifc.sectionBox

import { el, icon } from "../core/dom.js";
import { PanelExtension } from "./extension.js";

const AXES = ["x", "y", "z"];

/**
 * A section box (crop box): only what is inside an axis-aligned box is drawn.
 * Each side is moved with a slider, as a share of the model's extent; "Around
 * the selection" fits the box to the selected elements (to the parts of the
 * model that hold them). It works with the section plane: both cut the view.
 *
 * Options: `open`, `outline` (draw the box edges, default true), `panel`.
 * Methods: `set({enabled, min: [x, y, z], max: [x, y, z], outline})` (0..1),
 * `setBox(box3)` (world coordinates), `box()` (the world box), `reset()`, `state`.
 */
export class SectionBoxExtension extends PanelExtension {
  load() {
    const v = this.viewer, THREE = v.THREE;
    this.state = { enabled: false, min: [0, 0, 0], max: [1, 1, 1], outline: this.options.outline !== false };
    this.planes = AXES.flatMap(() => [new THREE.Plane(), new THREE.Plane()]);
    this._panelButton("tools", { id: "sectionBox", icon: "cropBox", tooltip: () => this.t("toolbar.box"), title: () => this.t("box.title"), height: 330, shortcut: "b" });
    // the edges, drawn just inside the box so its own planes do not cut them
    this.edges = new THREE.LineSegments(new THREE.EdgesGeometry(new THREE.BoxGeometry(1, 1, 1)),
      new THREE.LineBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.9, depthTest: false }));
    this.edges.renderOrder = 10;
    this.edges.visible = false;
    v.scene.add(this.edges);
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

  /** The box in world coordinates (null without a model). */
  box() {
    const THREE = this.viewer.THREE, m = this.viewer.model?.box();
    if (!m || m.isEmpty()) return null;
    const size = m.getSize(new THREE.Vector3()), s = this.state;
    const at = (f) => new THREE.Vector3(...AXES.map((a, i) => m.min.getComponent(i) + size.getComponent(i) * f[i]));
    return new THREE.Box3(at(s.min), at(s.max));
  }

  /** Fit the box to a world box (it is clamped to the model). */
  setBox(box) {
    const m = this.viewer.model?.box();
    if (!m || m.isEmpty() || !box || box.isEmpty()) return;
    const THREE = this.viewer.THREE, size = m.getSize(new THREE.Vector3());
    const f = (p, i) => (size.getComponent(i) > 0 ? (p.getComponent(i) - m.min.getComponent(i)) / size.getComponent(i) : 0);
    this.set({ enabled: true, min: [0, 1, 2].map((i) => f(box.min, i)), max: [0, 1, 2].map((i) => f(box.max, i)) });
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
    const v = this.viewer, s = this.state, box = this.box();
    const on = s.enabled && !!box;
    if (on) {
      AXES.forEach((a, i) => {
        const n = new v.THREE.Vector3().setComponent(i, 1);
        this.planes[2 * i].set(n, -box.min.getComponent(i)); // keeps >= min
        this.planes[2 * i + 1].set(n.clone().negate(), box.max.getComponent(i)); // keeps <= max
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
    v.invalidate();
    if (v.model) v.model.dirty = true;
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
