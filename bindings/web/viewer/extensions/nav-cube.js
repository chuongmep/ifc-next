// ifc.navCube

import { el, icon } from "../core/dom.js";
import { Extension } from "./extension.js";

/**
 * A cube that turns with the camera; click a face for that view. A toolbar
 * button (and the command `view.navCube`) shows or hides it. Options:
 * `position` (top-right, top-left, bottom-right, bottom-left), `home` (a home
 * button under the cube, default false: the toolbar has one), `button`
 * (false: no toolbar button).
 */
export class NavCubeExtension extends Extension {
  load() {
    const v = this.viewer, THREE = v.THREE;
    const faces = [
      ["top", [0, 1, 0], [0, 0, -1]], ["bottom", [0, -1, 0], [0, 0, 1]],
      ["front", [0, 0, 1], [0, 1, 0]], ["back", [0, 0, -1], [0, 1, 0]],
      ["right", [1, 0, 0], [0, 1, 0]], ["left", [-1, 0, 0], [0, 1, 0]],
    ];
    this.cube = el("div.ifc-navcube-cube");
    this.stage = el("div.ifc-navcube-stage", {}, el("div.ifc-navcube-ring"), this.cube);
    this.root = this.addOverlay(el("div.ifc-navcube", { "data-position": this.options.position ?? "top-right" }, this.stage));
    if (this.options.home === true) {
      const home = el("button.ifc-btn.small.icon.ifc-navcube-home", {
        type: "button", "data-tip-side": "left", on: { click: () => v.run("view.home") },
      }, icon("home"));
      const tip = () => {
        home.dataset.tip = this.t("toolbar.home");
        home.setAttribute("aria-label", home.dataset.tip);
      };
      tip();
      this.listen("locale", tip);
      this.root.append(home);
    }
    const size = () => parseFloat(getComputedStyle(v.root).getPropertyValue("--ifc-navcube-size")) || 78;
    const S = (x, y, z) => [x, -y, z]; // world -> CSS (y down)
    this.faces = faces.map(([name, n, u]) => {
      const f = el("div.ifc-navcube-face", { role: "button", tabindex: "0", "data-face": name, on: {
        click: () => v.setView(name),
        keydown: (e) => (e.key === "Enter" || e.key === " ") && v.setView(name),
      } });
      const N = new THREE.Vector3(...n), U = new THREE.Vector3(...u), R = new THREE.Vector3().crossVectors(U, N);
      f._basis = { R, U, N };
      this.cube.append(f);
      return f;
    });
    const place = () => {
      const h = size() * 0.31;
      for (const f of this.faces) {
        const { R, U, N } = f._basis, r = S(R.x, R.y, R.z), d = S(-U.x, -U.y, -U.z), n = S(N.x, N.y, N.z);
        f.style.transform = `matrix3d(${r.join(",")},0,${d.join(",")},0,${n.join(",")},0,${n.map((c) => c * h).join(",")},1)`;
      }
    };
    const label = () => this.faces.forEach((f) => (f.textContent = this.t(`cube.${f.dataset.face}`)));
    place();
    label();
    this.listen("locale", label);
    this.listen("resize", place);
    const m = new THREE.Matrix4();
    const turn = () => {
      m.extractRotation(v.camera.matrixWorldInverse);
      const e = m.elements;
      // S R S, column-major, without translation
      const c = [e[0], -e[1], e[2], 0, -e[4], e[5], -e[6], 0, e[8], -e[9], e[10], 0, 0, 0, 0, 1];
      this.cube.style.transform = `matrix3d(${c.join(",")})`;
    };
    turn();
    this.listen("camera", turn);
    this.visible = true;
    // shown or hidden from the toolbar; through Settings when it is loaded, so the choice is kept
    const toggle = () => {
      const s = v.getExtension("ifc.settings");
      if (s?.set) s.set({ navCube: !this.visible });
      else this.setVisible(!this.visible);
    };
    this.addCommand("view.navCube", toggle);
    if (this.options.button !== false) {
      this.button = this.addButton("navigation", {
        id: "navCube", icon: "navcube", toggle: true, active: true, command: "view.navCube",
        tooltip: () => this.t("toolbar.navCube"), description: () => this.t("toolbar.navCubeHint"),
      });
    }
  }
  setVisible(on) {
    on = !!on;
    this.visible = on;
    this.root.hidden = !on;
    this.button?.setActive(on);
    this.viewer.emit("navcube", { visible: on });
  }
}
