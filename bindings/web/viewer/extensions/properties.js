// ifc.properties

import { el, icon, prettyType } from "../core/dom.js";
import { PanelExtension } from "./extension.js";

/** Attributes and property sets of the selected element. Options: `open`, `autoOpen` (on selection, default true). */
export class PropertiesExtension extends PanelExtension {
  load() {
    const v = this.viewer;
    this._panelButton("settings", { id: "properties", icon: "info", tooltip: () => this.t("toolbar.properties"), title: () => this.t("props.title"), flush: true });
    this.filter = el("input.ifc-input", { type: "search", on: { input: () => this._filter() } });
    this.body = el("div.ifc-props");
    this.panel.content.append(el("div.ifc-panel-toolbar", {}, el("div.ifc-search", {}, icon("search"), this.filter)), this.body);
    this.listen("selection", ({ product, selection }) => {
      this.product = product;
      this.selection = selection;
      // opens by itself on a selection, unless the user closed it (until they open it again)
      if (product && this.options.autoOpen !== false && !this.dismissed) this.panel.show();
      this.render();
    });
    this.listen("locale", () => this.render());
    this.listen("units", () => this.render());
    this.panel.on("show", () => {
      this.dismissed = false;
      this.render();
    });
    this.panel.on("hide", () => (this.dismissed = true));
    this.addMenuItems(({ product }) => [product && { id: "properties", label: this.t("menu.properties"), icon: "info", onClick: () => this.panel.show() }]);
    this.render();
  }
  async render() {
    if (!this.panel.visible) return;
    const p = this.product, body = this.body;
    this.filter.placeholder = this.t("props.search");
    if (!p) return body.replaceChildren(el("div.ifc-empty", {}, icon("select"), this.t("props.empty")));
    if (this.selection?.length > 1) return this._many(this.selection);
    body.replaceChildren(el("div.ifc-empty", {}, el("div.ifc-spinner.small", { style: { margin: "0 auto 8px" } }), this.t("props.reading", { id: p.id })));
    let r;
    try {
      r = await this.viewer.properties(p);
    } catch (e) {
      if (this.product === p) body.replaceChildren(el("div.ifc-empty", { text: e.message }));
      return;
    }
    if (this.product !== p || this.selection?.length > 1) return; // the selection changed while reading
    const { entity, properties, units = {} } = r;
    const [guid, , name] = entity?.args ?? [];
    const sets = Object.entries(properties ?? {});
    const v = this.viewer;
    const table = (obj, unitOf = {}) => el("table.ifc-kv", {}, ...Object.entries(obj).map(([k, val]) => {
      const unit = v.showUnits ? unitOf[k] : null;
      const text = v.formatValue(val, { unit: unitOf[k], plain: true });
      const td = el("td", { title: text, on: { click: () => this._copy(td, text) } });
      // yes / no as chips, numbers with their unit (muted), the rest as text
      const yes = val === true || /^(true|\.T\.)$/i.test(String(val)), no = val === false || /^(false|\.F\.)$/i.test(String(val));
      if (yes || no) td.append(el(`span.ifc-chip.${yes ? "yes" : "no"}`, { text: this.t(yes ? "props.yes" : "props.no") }));
      else if (unit && (typeof val === "number" || (val && typeof val === "object"))) td.append(v.formatValue(val, { unit: null }), " ", el("span.ifc-unit", { text: unit }));
      else td.textContent = v.formatValue(val);
      return el("tr", {}, el("td", { text: k }), td);
    }));
    const group = (title, obj, open = true, unitOf) => el("details.ifc-group", { open }, el("summary", {}, el("span", { text: title }), el("span.ifc-badge", { text: Object.keys(obj).length })), table(obj, unitOf));
    body.replaceChildren(
      el("div.ifc-props-head", {},
        el("div.ifc-props-name", { text: name || this.t("props.noName") }),
        el("div.ifc-props-sub", {}, el("span.ifc-chip.accent", { text: prettyType(p.type) }), el("span.ifc-chip.mono", { text: `#${p.id}` }))),
      group(this.t("props.identity"), { GlobalId: guid, "STEP id": `#${p.id}`, Type: p.type, Name: name }),
      ...sets.map(([n, props]) => group(n, props, true, units[n])),
      sets.length ? null : el("div.ifc-empty", { text: this.t("props.noSets") }));
    this._filter();
    this.viewer.emit("properties", { product: p, entity, properties, units });
  }
  // several selected (a rectangle, a tree branch): how many of each type, and the elements to pick one
  _many(list) {
    const types = new Map();
    for (const h of list) types.set(h.type, (types.get(h.type) ?? 0) + 1);
    const rows = list.slice(0, 500).map((h) => {
      const tr = el("tr.ifc-pick", { title: this.t("props.pick"), on: { click: () => this.viewer.select(h) } },
        el("td", { text: prettyType(h.type) }), el("td.ifc-mono", { text: `#${h.id}` }));
      return tr;
    });
    const group = (title, n, table, open = true) => el("details.ifc-group", { open }, el("summary", {}, el("span", { text: title }), el("span.ifc-badge", { text: n })), table);
    this.body.replaceChildren(
      el("div.ifc-props-head", {},
        el("div.ifc-props-name", { text: this.t("props.many", { n: list.length }) }),
        el("div.ifc-props-sub", {}, el("span", { text: this.t("props.pick") }))),
      group(this.t("props.byType"), types.size, el("table.ifc-kv", {}, ...[...types].sort((a, b) => b[1] - a[1]).map(([t, n]) => el("tr", {}, el("td", { text: prettyType(t) }), el("td", { text: n }))))),
      group(this.t("props.items"), list.length, el("table.ifc-kv", {}, ...rows), list.length <= 50));
    this._filter();
  }

  _filter() {
    const q = this.filter.value.trim().toLowerCase();
    for (const g of this.body.querySelectorAll(".ifc-group")) {
      let any = false;
      for (const tr of g.querySelectorAll("tr")) {
        const hit = !q || tr.textContent.toLowerCase().includes(q) || g.querySelector("summary").textContent.toLowerCase().includes(q);
        tr.hidden = !hit;
        any ||= hit;
      }
      g.hidden = !any;
      if (q && any) g.open = true;
    }
  }
  _copy(td, text) {
    navigator.clipboard?.writeText(text).then(() => {
      td.classList.add("copied");
      this.viewer.toast(this.t("props.copied"), { ms: 1200 });
      setTimeout(() => td.classList.remove("copied"), 900);
    }).catch(() => {});
  }
}
