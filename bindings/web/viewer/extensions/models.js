// ifc.models

import { el, fmt, icon } from "../core/dom.js";
import { PanelExtension } from "./extension.js";

/**
 * The models open in the view: the first one (`viewer.load`) and those added
 * to it (`viewer.add`). Each can be shown or hidden, framed, or closed; "Add
 * model" opens more IFC files beside them. Options: `open`, `panel`, `accept`
 * (the file types offered, default ".ifc,.gz,.ifczip").
 */
export class ModelsExtension extends PanelExtension {
  load() {
    const v = this.viewer;
    this._panelButton("model", { id: "models", icon: "file", tooltip: () => this.t("toolbar.models"), description: () => this.t("toolbar.modelsHint"), title: () => this.t("models.title"), dock: "left", flush: true });
    this.input = el("input", { type: "file", accept: this.options.accept ?? ".ifc,.gz,.ifczip", multiple: true, hidden: true, on: { change: (e) => this.addFiles(e.target.files) } });
    this.addBtn = el("button.ifc-btn.small", { type: "button", "data-key": "add-model", on: { click: () => this.input.click() } }, icon("plus"), el("span"));
    this.list = el("ul.ifc-list", { role: "list" });
    this.panel.content.append(el("div.ifc-panel-toolbar", {}, this.addBtn, this.input), this.list);
    for (const e of ["model-loading", "model-loaded", "model-unloaded", "model-adding", "model-added", "model-removed", "visibility", "locale"]) this.listen(e, () => this.render());
    this.panel.on("show", () => this.render());
    this.render();
  }

  /** Add IFC files (a FileList or an array of File) to the view, one after the other. */
  async addFiles(files) {
    const list = [...(files ?? [])];
    this.input.value = "";
    for (const f of list) {
      try {
        await this.viewer.add(f);
      } catch (e) {
        this.viewer.toast(this.viewer.errorText(e), { kind: "error" });
      }
    }
  }

  render() {
    const v = this.viewer;
    if (!this.panel.visible) return;
    this.addBtn.lastChild.textContent = this.t("models.add");
    this.addBtn.dataset.tip = this.t("toolbar.modelsHint");
    const models = v.models;
    this.panel.setSubtitle(models.length > 1 ? this.t("models.count", { n: fmt(models.length) }) : null);
    if (!models.length) return this.list.replaceChildren(el("li.ifc-empty", {}, icon("file"), this.t("models.empty")));
    this.list.replaceChildren(...models.map((m, i) => {
      const btn = (ic, tip, f, key) => el("button.ifc-btn.small.icon", { type: "button", "aria-label": tip, "data-tip": tip, "data-key": key,
        on: { click: (e) => { e.stopPropagation(); f(); } } }, icon(ic));
      const eye = btn(m.visible ? "eye" : "eyeOff", this.t(m.visible ? "models.hide" : "models.show"), () => v.setModelVisible(m, !m.visible), "visible");
      const zoom = btn("target", this.t("models.zoom"), () => v.fitModel(m), "zoom");
      // the first model holds the view's origin: closing it closes them all, so it has no close button here
      const close = i > 0 ? btn("close", this.t("models.remove"), () => v.removeModel(m), "remove") : null;
      const count = m.ready ? el("span.ifc-badge", { text: fmt(m.products ?? 0), title: this.t("tree.count", { n: fmt(m.products ?? 0) }) }) : el("div.ifc-spinner.small");
      return el(`li.ifc-row${m.visible ? "" : ".off"}`, {
        "data-model": m.index, title: i === 0 ? `${m.name} · ${this.t("models.first")}` : m.name,
        on: { click: () => v.fitModel(m), dblclick: () => v.fitModel(m) },
      },
      icon(i === 0 ? "home" : "file"),
      el("span.ifc-row-label", { text: m.name }),
      el("span.ifc-row-actions", {}, zoom, eye, close),
      count);
    }));
  }
}
