// ifc.properties

import { el, icon, prettyType } from "../core/dom.js";
import { PanelExtension } from "./extension.js";

/**
 * Attributes and property sets of the selected element. The panel's title is
 * the element's name (its class and STEP id below it), then one fold per property set (values with their units), then its
 * identifiers (GlobalId, STEP id, class). Folds the user closes stay closed
 * from one element to the next. Click a value to copy it.
 * Options: `open`, `autoOpen` (on selection, default true).
 */
export class PropertiesExtension extends PanelExtension {
  load() {
    const v = this.viewer;
    this._panelButton("settings", { id: "properties", icon: "properties", tooltip: () => this.t("toolbar.properties"), title: () => this.t("props.title"), flush: true });
    this.filter = el("input.ifc-input", { type: "search", on: { input: () => this._filter() } });
    this.body = el("div.ifc-props");
    this.closed = new Set(); // folds the user closed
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
    this.addMenuItems(({ product }) => [product && { id: "properties", label: this.t("menu.properties"), icon: "properties", onClick: () => this.panel.show() }]);
    this.render();
  }
  async render() {
    if (!this.panel.visible) return;
    const p = this.product, body = this.body;
    this.filter.placeholder = this.t("props.search");
    if (!p) {
      this._head(() => this.t("props.title"));
      return body.replaceChildren(el("div.ifc-empty", {}, icon("select"), this.t("props.empty")));
    }
    if (this.selection?.length > 1) return this._many(this.selection);
    // ids as in their own file (the viewer offsets those of added models)
    const id = this.viewer.localId(p);
    this._head(`${prettyType(p.type)} [${id}]`);
    body.replaceChildren(el("div.ifc-empty", {}, el("div.ifc-spinner.small", { style: { margin: "0 auto 8px" } }), this.t("props.reading", { id })));
    let r;
    try {
      r = await this.viewer.properties(p);
    } catch (e) {
      if (this.product === p) body.replaceChildren(el("div.ifc-empty", { text: this.viewer.errorText(e) }));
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
      // a copy button at the right edge (shown on hover): it turns into a check once copied
      td.append(el("button.ifc-copy", {
        type: "button", "aria-label": this.t("props.copy"), "data-tip": this.t("props.copy"), "data-tip-side": "left",
        on: { click: (e) => { e.stopPropagation(); this._copy(td, text); } },
      }, icon("copy"), icon("check")));
      return el("tr", {}, el("td", { text: k, title: k }), td);
    }));
    // a fold per set; one the user closed stays closed for the next element
    const group = (key, title, obj, unitOf) => {
      const d = el("details.ifc-group", { open: !this.closed.has(key), "data-group": key }, el("summary", {}, el("span", { text: title }), el("span.ifc-badge", { text: Object.keys(obj).length })), table(obj, unitOf));
      d.addEventListener("toggle", () => (d.open ? this.closed.delete(key) : this.closed.add(key)));
      return d;
    };
    // the identifiers last: GlobalId, STEP id, class, and the attributes that are text
    const text = (x) => (typeof x === "string" && x && !/^#\d+$/.test(x) ? x : null);
    const ids = { GlobalId: guid, [this.t("props.stepId")]: `#${id}`, [this.t("props.class")]: p.type };
    if (r.model) ids[this.t("props.model")] = r.model; // several models open: which one
    const [, , , description, objectType, , , tag] = entity?.args ?? [];
    if (text(description)) ids[this.t("field.description")] = description;
    if (text(objectType)) ids[this.t("field.object_type")] = objectType;
    if (text(tag)) ids[this.t("field.tag")] = tag;
    // the panel's title names the element: no room taken in the panel
    this._head(name || this.t("props.noName"), `${prettyType(p.type)} · [${id}]${r.model ? ` · ${r.model}` : ""}`);
    // (no null among them: the DOM would write it as the text "null")
    body.replaceChildren(
      ...sets.map(([n, props]) => group(`set:${n}`, n, props, units[n])),
      ...(sets.length ? [] : [el("div.ifc-empty.small", { text: this.t("props.noSets") })]),
      group("identity", this.t("props.identity"), ids));
    this._filter();
    this.viewer.emit("properties", { product: p, entity, properties, units });
  }
  // several selected (a rectangle, a tree branch): how many of each type, and the elements to pick one
  _many(list) {
    const types = new Map();
    for (const h of list) types.set(h.type, (types.get(h.type) ?? 0) + 1);
    const several = this.viewer.models.length > 1;
    const rows = list.slice(0, 500).map((h) => {
      const tr = el("tr.ifc-pick", { title: this.t("props.pick"), on: { click: () => this.viewer.select(h) } },
        el("td", { text: prettyType(h.type) }), el("td.ifc-mono", { text: `#${this.viewer.localId(h)}${several ? ` · ${this.viewer.modelOf(h)?.name ?? ""}` : ""}` }));
      return tr;
    });
    const group = (title, n, table, open = true) => el("details.ifc-group", { open }, el("summary", {}, el("span", { text: title }), el("span.ifc-badge", { text: n })), table);
    this._head(this.t("props.many", { n: list.length }), this.t("props.pick"));
    this.body.replaceChildren(
      group(this.t("props.byType"), types.size, el("table.ifc-kv", {}, ...[...types].sort((a, b) => b[1] - a[1]).map(([t, n]) => el("tr", {}, el("td", { text: prettyType(t) }), el("td", { text: n }))))),
      group(this.t("props.items"), list.length, el("table.ifc-kv", {}, ...rows), list.length <= 50));
    this._filter();
  }

  // the panel's title and the line under it (the full title in a tooltip)
  _head(title, sub = null) {
    this.panel.setTitle(title);
    this.panel.setSubtitle(sub);
    this.panel.titleElement.title = typeof title === "function" ? "" : title;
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
      const b = td.querySelector(".ifc-copy");
      td.classList.add("copied");
      b?.setAttribute("aria-label", this.t("props.copied"));
      clearTimeout(td._copied);
      td._copied = setTimeout(() => {
        td.classList.remove("copied");
        b?.setAttribute("aria-label", this.t("props.copy"));
      }, 1400);
    }).catch(() => {});
  }
}
