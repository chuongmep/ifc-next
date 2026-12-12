// ifc.modelBrowser

import { el, fmt, icon, prettyType } from "../core/dom.js";
import { PanelExtension } from "./extension.js";

/** The element types of the model: colour, count; show, hide or isolate each. Option `open`. */
export class ModelBrowserExtension extends PanelExtension {
  load() {
    const v = this.viewer;
    this._panelButton("model", { id: "model", icon: "layers", tooltip: () => this.t("toolbar.model"), title: () => this.t("model.title"), dock: "left", flush: true });
    this.search = el("input.ifc-input", { type: "search", on: { input: () => this.render() } });
    this.list = el("ul.ifc-list", { role: "listbox" });
    this.showAllBtn = el("button.ifc-btn.small.icon", { type: "button", on: { click: () => v.showAll() } }, icon("showAll"));
    this.panel.actions.prepend(this.showAllBtn);
    this.panel.content.append(el("div.ifc-panel-toolbar", {}, el("div.ifc-search", {}, icon("search"), this.search)), this.list);
    let pending = 0;
    const later = () => {
      if (pending) return;
      pending = setTimeout(() => {
        pending = 0;
        this.render();
      }, 400);
    };
    this.onCleanup(() => clearTimeout(pending));
    for (const e of ["manifest", "model-loaded", "model-unloaded", "visibility", "locale"]) this.listen(e, () => this.render());
    this.listen("tile", later);
    this.panel.on("show", () => this.render());
    this.render();
  }
  render() {
    const v = this.viewer;
    if (!this.panel.visible) return;
    this.search.placeholder = this.t("model.search");
    this.showAllBtn.dataset.tip = this.t("model.showAll");
    this.showAllBtn.setAttribute("aria-label", this.t("model.showAll"));
    const q = this.search.value.trim().toLowerCase();
    const all = v.types();
    this.panel.setSubtitle(v.model && all.length ? this.t("model.count", { types: fmt(all.length), n: fmt(all.reduce((a, [, n]) => a + n, 0)) }) : null);
    const rows = all.filter(([t]) => !q || prettyType(t).toLowerCase().includes(q) || t.toLowerCase().includes(q));
    if (!v.model) return this.list.replaceChildren(el("li.ifc-empty", {}, icon("layers"), this.t("model.empty")));
    if (!rows.length) return this.list.replaceChildren(el("li.ifc-empty", { text: this.t("model.none") }));
    this.list.replaceChildren(...rows.map(([type, n]) => {
      const on = v.isTypeVisible(type), c = v.model.typeColor(type) ?? [200, 200, 200];
      const eye = el("button.ifc-btn.small.icon", { type: "button", "aria-label": this.t(on ? "model.hide" : "model.show"), "data-tip": this.t(on ? "model.hide" : "model.show"),
        on: { click: (e) => { e.stopPropagation(); v.setTypeVisible(type, !on); } } }, icon(on ? "eye" : "eyeOff"));
      const iso = el("button.ifc-btn.small.icon", { type: "button", "aria-label": this.t("model.isolate"), "data-tip": this.t("model.isolate"),
        on: { click: (e) => { e.stopPropagation(); this.isolateType(type); } } }, icon("isolate"));
      return el(`li.ifc-row${on ? "" : ".off"}`, { role: "option", title: type, on: { click: () => v.setTypeVisible(type, !on) } },
        el("i.ifc-dot", { style: { background: `rgb(${c[0]},${c[1]},${c[2]})` } }),
        el("span.ifc-row-label", { text: prettyType(type) }),
        el("span.ifc-row-actions", {}, iso, eye),
        el("span.ifc-badge", { text: fmt(n) }));
    }));
  }
  /** Show only one type. */
  isolateType(type) {
    const v = this.viewer;
    for (const [t] of v.types()) v.model.setTypeVisible(t, t === type);
    v.emit("visibility", { type, isolated: true });
  }
}
