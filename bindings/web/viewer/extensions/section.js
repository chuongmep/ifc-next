// ifc.section

import { el, icon } from "../core/dom.js";
import { PanelExtension } from "./extension.js";

/** One section plane along X, Y or Z, moved with a slider. Options: `open`. */
export class SectionExtension extends PanelExtension {
  load() {
    const v = this.viewer, THREE = v.THREE;
    this.plane = new THREE.Plane(new THREE.Vector3(0, -1, 0), 0);
    this.state = { enabled: false, axis: "y", t: 0.5, flip: false };
    this._panelButton("tools", { id: "section", icon: "section", tooltip: () => this.t("toolbar.section"), title: () => this.t("section.title"), height: 230 });
    this.render();
    this.listen("locale", () => this.render());
    this.listen("model-loaded", () => this.apply());
    this.listen("manifest", () => this.apply());
    this.panel.on("show", () => this.set({ enabled: true }));
    this.onCleanup(() => {
      v.setClipPlanes("section", null);
      v.invalidate();
    });
  }
  /** Change `{enabled, axis: "x"|"y"|"z", t: 0..1, flip}`. `render: false` leaves the panel as it is (while a slider moves). */
  set(patch, { render = true } = {}) {
    Object.assign(this.state, patch);
    this.apply();
    if (render) this.render();
    this.viewer.emit("section", { ...this.state });
  }
  apply() {
    const v = this.viewer, s = this.state, box = v.model?.box();
    if (!s.enabled || !box || box.isEmpty()) {
      v.setClipPlanes("section", null);
    } else {
      const i = { x: 0, y: 1, z: 2 }[s.axis], lo = box.min.getComponent(i), hi = box.max.getComponent(i);
      const n = new v.THREE.Vector3().setComponent(i, s.flip ? 1 : -1);
      const at = lo + (hi - lo) * s.t;
      this.plane.normal.copy(n);
      this.plane.constant = s.flip ? -at : at;
      v.setClipPlanes("section", [this.plane]);
    }
    v.invalidate();
  }
  render() {
    const s = this.state, c = this.panel.content;
    const seg = el("div.ifc-segmented", {}, ...["x", "y", "z"].map((a) => el("button", { type: "button", "data-key": `axis-${a}`, "aria-pressed": String(s.axis === a), text: a.toUpperCase(), on: { click: () => this.set({ axis: a }) } })));
    const on = el("input.ifc-switch", { type: "checkbox", "data-key": "enabled", "aria-label": this.t("section.enable"), checked: s.enabled, on: { change: (e) => this.set({ enabled: e.target.checked }) } });
    const range = el("input.ifc-range", { type: "range", "data-key": "t", "aria-label": this.t("section.position"), min: 0, max: 1, step: 0.001, value: s.t, on: { input: (e) => this.set({ t: +e.target.value }, { render: false }) } });
    const flip = el("input.ifc-switch", { type: "checkbox", "data-key": "flip", "aria-label": this.t("section.flip"), checked: s.flip, on: { change: (e) => this.set({ flip: e.target.checked }) } });
    this.replaceKeepingFocus(c,
      el("div.ifc-field", {}, el("label", { text: this.t("section.enable") }), on),
      el("div.ifc-field", {}, el("label", { text: this.t("section.axis") }), seg),
      el("div.ifc-field", {}, el("label", { text: this.t("section.position") }), range),
      el("div.ifc-field", {}, el("label", { text: this.t("section.flip") }), flip),
    );
  }
}
