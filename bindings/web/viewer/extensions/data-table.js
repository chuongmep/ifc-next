// ifc.dataTable

import { el, fmt, icon, prettyType, readJSON, writeJSON } from "../core/dom.js";
import { PanelExtension } from "./extension.js";

/** The built-in fields, in the order the column list shows them. */
export const TABLE_FIELDS = ["id", "guid", "name", "type", "type_name", "object_type", "storey", "container", "material", "tag", "description"];
/** The columns at first. */
export const TABLE_COLUMNS = ["id", "name", "type", "type_name", "storey", "material"];

const ROW = 30; // px, every row
const WIDTH = { id: 84, guid: 210, name: 230, type: 160, type_name: 220, storey: 130, material: 180 };
const SCOPE_ICONS = { all: "box", visible: "eye", selected: "select" };

/**
 * The model's elements as a table: one row per element, one column per field
 * (name, IFC class, type, level, material, .. or any `Pset.Property`). Choose
 * the columns, sort by a column, filter the rows (text, element type, all /
 * visible / selected), resize columns; click a row to select the element,
 * double click to zoom to it. Export what is shown as CSV, or copy it to paste
 * into a spreadsheet. Numbers carry their unit when the viewer shows units
 * (`viewer.setShowUnits`, the Settings switch), in the table and its exports.
 *
 * Options: `columns` (the first columns: fields as in the `elements`
 * operation; default `TABLE_COLUMNS`), `remember` (keep the user's columns and
 * widths, default true), `open`, `panel`.
 * Methods: `setColumns(fields)`, `columns`, `rows()` (shown, in order),
 * `toCSV()`, `toTSV()`, `download()`, `copy()`, `refresh()`.
 * Events: `table-columns` `{columns}`.
 */
export class DataTableExtension extends PanelExtension {
  load() {
    const v = this.viewer;
    this._panelButton("model", { id: "table", icon: "table", tooltip: () => this.t("toolbar.table"), description: () => this.t("toolbar.tableHint"),
      title: () => this.t("table.title"), dock: "bottom", flush: true, width: 960, height: 340 });
    this.key = "ifcnext-viewer:table";
    const saved = this.options.remember !== false ? readJSON(this.key) : null;
    this.columns = saved?.columns?.length ? saved.columns : [...(this.options.columns ?? TABLE_COLUMNS)];
    this.widths = { ...WIDTH, ...saved?.widths };
    this.sort = null; // {field, dir: 1 | -1}
    this.scope = "all";
    this.type = null; // one element type, or all
    this.data = null; // [{id, type, ..fields}]
    this.units = {}; // field -> unit
    this._selected = new Set();

    // head: filter, then menus (rows, element type), columns, export
    this.search = el("input.ifc-input", { type: "search", on: { input: () => this._later() } });
    const menuButton = (key, onClick) => el(`button.ifc-btn.small.icon.ifc-menu-button`, { type: "button", "aria-haspopup": "menu", "data-key": key, on: { click: onClick } });
    this.scopeButton = menuButton("scope", () => this._scopeMenu());
    this.typeButton = menuButton("type", () => this._typeMenu());
    this.columnsButton = el("button.ifc-btn.small.icon.ifc-menu-button", { type: "button", "data-key": "columns", "aria-pressed": "false", on: { click: () => this._showColumns() } });
    this.exportButton = menuButton("export", () => this._exportMenu());
    this.count = el("span.ifc-table-count");
    this.head = el("div.ifc-table-header", { role: "row" });
    this.spacer = el("div.ifc-table-spacer");
    this.bodyRows = el("div.ifc-table-rows", { role: "rowgroup" });
    this.scroller = el("div.ifc-table-scroll", { role: "grid", tabindex: "0", on: { scroll: () => this._frame() } }, this.head, el("div.ifc-table-body", {}, this.spacer, this.bodyRows));
    this.message = el("div.ifc-empty", { hidden: true });
    this.picker = el("aside.ifc-table-columns", { hidden: true });
    this.panel.content.classList.add("ifc-table-panel");
    this.panel.content.append(
      el("div.ifc-panel-toolbar.ifc-table-toolbar", {},
        el("div.ifc-search", {}, icon("search"), this.search), this.scopeButton, this.typeButton,
        el("span.ifc-toolbar-sep"), this.columnsButton, this.exportButton, this.count),
      el("div.ifc-table-main", {}, el("div.ifc-table-area", {}, this.scroller, this.message), this.picker));
    this.scroller.addEventListener("keydown", (e) => this._key(e));
    new ResizeObserver(() => this._frame()).observe(this.scroller);

    this.listen("model-loading", () => this._clear());
    this.listen("model-unloaded", () => this._clear());
    this.listen("model-loaded", () => this.panel.visible && this.refresh());
    this.listen("selection", ({ selection }) => {
      this._selected = new Set(selection.map((h) => h.id));
      this.scope === "selected" ? this._filter() : this._frame(true);
    });
    this.listen("visibility", () => this.scope === "visible" && this._filter());
    this.listen("units", () => this._render());
    this.listen("locale", () => (this._labels(), this._render()));
    this.panel.on("show", () => (this.data ? this._render() : this.refresh()));
    this._labels();
    this._render();
  }

  // ------------------------------------------------------------------ data

  /** Read the rows again from the engine (after `setColumns`, a new model). */
  async refresh() {
    const v = this.viewer;
    if (!v.model || v.info?.loadedMs == null) return this._render();
    const mine = (this._reading = {});
    this.data = null;
    this._render();
    const fields = [...new Set(["id", "type", ...this.columns])];
    try {
      const [rows, units] = await Promise.all([v.engine.elements({ select: fields }), v.engine.units(this.columns).catch(() => ({ fields: {} }))]);
      if (this._reading !== mine) return;
      this.data = rows;
      this.units = units?.fields ?? {};
    } catch (e) {
      if (this._reading !== mine) return;
      this.data = [];
      this._error = e.message;
    }
    this._reading = null;
    this._filter();
  }

  _clear() {
    this._reading = null;
    this.data = null;
    this.shown = [];
    this.type = null;
    this._fields = null;
    this._error = null;
    this._render();
  }

  /** Show these columns (fields of the `elements` operation, `Pset.Property` too), in this order. */
  setColumns(fields) {
    const next = [...new Set(fields.map(String).filter(Boolean))];
    if (!next.length || next.join("\n") === this.columns.join("\n")) return;
    const added = next.some((f) => !this.columns.includes(f));
    this.columns = next;
    if (this.sort && !next.includes(this.sort.field)) this.sort = null;
    this._save();
    this.viewer.emit("table-columns", { columns: [...next] });
    if (added && this.data) this.refresh();
    else this._filter();
    if (!this.picker.hidden) this._picker();
  }

  _save() {
    if (this.options.remember !== false) writeJSON(this.key, { columns: this.columns, widths: this.widths });
  }

  /** The rows shown, in their order (after the filters and the sort). */
  rows() {
    return this.shown ?? [];
  }

  // filter and sort the rows, then draw
  _filter() {
    const v = this.viewer, m = v.model;
    let rows = this.data ?? [];
    if (this.type) rows = rows.filter((r) => r.type === this.type);
    if (this.scope === "selected") rows = rows.filter((r) => this._selected.has(r.id));
    else if (this.scope === "visible" && m) rows = rows.filter((r) => !(m.hiddenIds.has(r.id) || (m.isolatedIds && !m.isolatedIds.has(r.id)) || !v.isTypeVisible(r.type)));
    const q = this.search.value.trim().toLowerCase();
    if (q) rows = rows.filter((r) => this.columns.some((f) => this._text(r, f).toLowerCase().includes(q)));
    if (this.sort) {
      const { field, dir } = this.sort;
      const coll = new Intl.Collator(v.locale, { numeric: true, sensitivity: "base" });
      rows = [...rows].sort((a, b) => {
        const x = a[field], y = b[field];
        if (x == null || x === "") return y == null || y === "" ? 0 : 1; // empty last, both ways
        if (y == null || y === "") return -1;
        return dir * (typeof x === "number" && typeof y === "number" ? x - y : coll.compare(String(x), String(y)));
      });
    }
    this.shown = rows;
    this._render();
  }

  _later() {
    clearTimeout(this._searchT);
    this._searchT = setTimeout(() => this._filter(), 150);
  }

  // a cell as text: units when shown, the IFC class readable, ids as #id
  _text(r, f, { plain = false } = {}) {
    const val = r[f];
    if (f === "id") return plain ? String(val) : `#${val}`;
    if (f === "type" && val) return plain ? val : prettyType(val);
    return this.viewer.formatValue(val, { unit: this.units[f], plain });
  }

  /** A column's title: the field's name, or the property's (its set in the tooltip). */
  label(f) {
    if (TABLE_FIELDS.includes(f)) return this.t(`field.${f}`);
    const i = f.indexOf(".");
    return i > 0 ? f.slice(i + 1) : f;
  }

  // ------------------------------------------------------------------ drawing

  _labels() {
    const tip = (b, text) => {
      b.dataset.tip = text;
      b.setAttribute("aria-label", text);
    };
    this.search.placeholder = this.t("table.search");
    this.scopeButton.replaceChildren(icon(SCOPE_ICONS[this.scope]), icon("caretDown"));
    this.scopeButton.classList.toggle("active", this.scope !== "all");
    tip(this.scopeButton, `${this.t("table.scope")}: ${this.t(`table.scope.${this.scope}`)}`);
    this.typeButton.replaceChildren(icon("category"), icon("caretDown"));
    this.typeButton.classList.toggle("active", !!this.type);
    tip(this.typeButton, `${this.t("table.types")}: ${this.type ? prettyType(this.type) : this.t("table.allTypes")}`);
    this.columnsButton.replaceChildren(icon("columns"));
    tip(this.columnsButton, this.t("table.columns"));
    this.exportButton.replaceChildren(icon("download"), icon("caretDown"));
    tip(this.exportButton, this.t("table.export"));
  }

  _template() {
    return this.columns.map((f) => `${this.widths[f] ?? (f.includes(".") ? 150 : 160)}px`).join(" ") + " minmax(24px, 1fr)";
  }

  _render() {
    if (!this.panel?.visible) return;
    const v = this.viewer;
    this._labels();
    const say = (text, spin = false) => {
      this.message.hidden = false;
      this.scroller.hidden = true;
      this.message.replaceChildren(spin ? el("div.ifc-spinner.small", { style: { margin: "0 auto 8px" } }) : icon("table"), text);
      this.count.textContent = "";
    };
    if (!v.model) return say(this.t("table.empty"));
    if (!this.data) return say(this.t("table.reading"), true);
    if (this._error) return say(this._error);
    this.message.hidden = true;
    this.scroller.hidden = false;
    const total = this.data.length, n = this.shown?.length ?? 0;
    this.count.textContent = n === total ? this.t("table.rows", { n: fmt(n) }) : this.t("table.some", { n: fmt(n), total: fmt(total) });
    this.scroller.style.setProperty("--ifc-table-columns", this._template());
    // the header: a title per column, sorted by a click, resized by its edge
    this.head.replaceChildren(...this.columns.map((f, i) => {
      const sorted = this.sort?.field === f ? this.sort.dir : 0;
      const grip = el("span.ifc-table-grip", { "aria-hidden": "true" });
      this._resizer(grip, f);
      const unit = v.showUnits && this.units[f];
      return el("div.ifc-table-th", {
        role: "columnheader", "aria-sort": sorted ? (sorted > 0 ? "ascending" : "descending") : "none", "data-field": f,
        title: f.includes(".") ? f.replace(".", " · ") : this.label(f), "data-numeric": String(this._numeric(f)),
        on: { click: (e) => !e.target.closest(".ifc-table-grip") && this._sortBy(f) },
      }, el("span.ifc-table-th-label", {}, this.label(f), unit ? el("span.ifc-unit", { text: ` (${unit})` }) : null),
      sorted ? el(`span.ifc-table-sort${sorted > 0 ? ".up" : ""}`, {}, icon("caretDown")) : null, grip);
    }), el("div.ifc-table-th.ifc-table-filler"));
    if (!n) {
      this.spacer.style.height = "0px";
      this.bodyRows.replaceChildren(el("div.ifc-table-none", { text: this._error ?? this.t("table.none") }));
      return;
    }
    this.spacer.style.height = `${n * ROW}px`;
    this._frame(true);
  }

  _numeric(f) {
    const r = this.data?.find((r) => r[f] != null && r[f] !== "");
    return typeof r?.[f] === "number" && f !== "id";
  }

  // draw the rows in view (and a few more): thousands of rows stay smooth
  _frame(force = false) {
    if (!this.shown?.length || this.scroller.hidden) return;
    const top = Math.max(0, this.scroller.scrollTop - this.head.offsetHeight);
    const first = Math.max(0, Math.floor(top / ROW) - 8), last = Math.min(this.shown.length, Math.ceil((top + this.scroller.clientHeight) / ROW) + 8);
    if (!force && this._range?.[0] === first && this._range?.[1] === last) return;
    this._range = [first, last];
    const numeric = new Set(this.columns.filter((f) => this._numeric(f)));
    const rows = [];
    for (let i = first; i < last; i++) {
      const r = this.shown[i];
      rows.push(el("div.ifc-table-tr", {
        role: "row", "data-id": r.id, "data-index": i, "aria-selected": String(this._selected.has(r.id)), "data-focus": r.id === this._focusRow ? "" : null,
        style: { transform: `translateY(${i * ROW}px)` },
        on: { click: (e) => this._pick(r, e), dblclick: () => this._zoom(r) },
      }, ...this.columns.map((f) => {
        const text = this._text(r, f);
        return el(`div.ifc-table-td${numeric.has(f) ? ".num" : ""}${f === "id" ? ".mono" : ""}`, { role: "gridcell", title: text.length > 24 ? text : null }, text);
      })));
    }
    this.bodyRows.replaceChildren(...rows);
  }

  _sortBy(f) {
    const s = this.sort;
    this.sort = s?.field !== f ? { field: f, dir: 1 } : s.dir > 0 ? { field: f, dir: -1 } : null;
    this._filter();
  }

  _resizer(grip, f) {
    grip.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      e.stopPropagation();
      grip.setPointerCapture(e.pointerId);
      const x0 = e.clientX, w0 = this.widths[f] ?? grip.parentElement.offsetWidth;
      const move = (ev) => {
        this.widths[f] = Math.max(56, Math.round(w0 + ev.clientX - x0));
        this.scroller.style.setProperty("--ifc-table-columns", this._template());
      };
      const up = () => {
        grip.removeEventListener("pointermove", move);
        grip.removeEventListener("pointerup", up);
        this._save();
      };
      grip.addEventListener("pointermove", move);
      grip.addEventListener("pointerup", up);
    });
    grip.addEventListener("dblclick", (e) => {
      e.stopPropagation();
      delete this.widths[f];
      this.widths[f] = WIDTH[f];
      this._save();
      this.scroller.style.setProperty("--ifc-table-columns", this._template());
    });
  }

  // ------------------------------------------------------------------ rows and the view

  // the row keeps the focus mark even when the element has no geometry (a project, a storey) to select
  _pick(r, e) {
    this._focusRow = r.id;
    this.viewer.select([r.id], { add: e.ctrlKey || e.metaKey || e.shiftKey });
    this._frame(true);
  }

  _zoom(r) {
    const v = this.viewer;
    v.select([r.id]);
    const box = v.selectionBox();
    if (box && !box.isEmpty()) v.fit({ box });
  }

  // up and down move the selection, Enter zooms to it
  _key(e) {
    if (!this.shown?.length) return;
    const at = this.shown.findIndex((r) => r.id === this._focusRow);
    let i = at;
    if (e.key === "ArrowDown") i = Math.min(this.shown.length - 1, at + 1);
    else if (e.key === "ArrowUp") i = Math.max(0, at - 1);
    else if (e.key === "Enter" && at >= 0) return void this._zoom(this.shown[at]);
    else return;
    e.preventDefault();
    e.stopPropagation();
    const r = this.shown[i];
    this._pick(r, {});
    const y = i * ROW, view = this.scroller.scrollTop, h = this.scroller.clientHeight - this.head.offsetHeight - ROW;
    if (y < view) this.scroller.scrollTop = y;
    else if (y > view + h) this.scroller.scrollTop = y - h;
  }

  // ------------------------------------------------------------------ menus

  _scopeMenu() {
    const item = (s) => ({ id: `scope-${s}`, label: this.t(`table.scope.${s}`), icon: SCOPE_ICONS[s], checked: this.scope === s, onClick: () => this.setScope(s) });
    this.viewer.contextMenu.show(0, 0, { below: this.scopeButton, items: [{ heading: this.t("table.scope") }, item("all"), item("visible"), item("selected")] });
  }

  /** Which rows: "all", "visible" or "selected". */
  setScope(scope) {
    this.scope = scope;
    this._filter();
  }

  _typeMenu() {
    const counts = new Map();
    for (const r of this.data ?? []) counts.set(r.type, (counts.get(r.type) ?? 0) + 1);
    const items = [{ heading: this.t("table.types") }, { id: "type-all", label: this.t("table.allTypes"), icon: "category", checked: !this.type, onClick: () => this.setType(null) }];
    if (counts.size) items.push({ separator: true });
    for (const [t, n] of [...counts].sort((a, b) => prettyType(a[0]).localeCompare(prettyType(b[0])))) {
      items.push({ id: `type-${t}`, label: prettyType(t), shortcut: fmt(n), checked: this.type === t, onClick: () => this.setType(t) });
    }
    this.viewer.contextMenu.show(0, 0, { below: this.typeButton, items });
  }

  /** Only the rows of one element type (`IFCWALL`), or all (null). */
  setType(type) {
    this.type = type;
    this._filter();
  }

  _exportMenu() {
    const has = !!this.shown?.length;
    this.viewer.contextMenu.show(0, 0, { below: this.exportButton, items: [
      { heading: this.t("table.export") },
      { id: "csv", label: this.t("table.csv"), icon: "download", disabled: !has, onClick: () => this.download() },
      { id: "copy", label: this.t("table.copy"), icon: "copy", disabled: !has, onClick: () => this.copy() },
    ] });
  }

  _matrix(plain = true) {
    const head = this.columns.map((f) => (f.includes(".") ? f : this.label(f)));
    return [head, ...this.rows().map((r) => this.columns.map((f) => this._text(r, f, { plain })))];
  }

  /** The rows shown as CSV (comma separated, quoted where needed), units as shown. */
  toCSV() {
    const q = (s) => (/[",\n\r]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s);
    return this._matrix().map((row) => row.map(q).join(",")).join("\r\n");
  }

  /** The rows shown as tab separated text (what spreadsheets paste). */
  toTSV() {
    return this._matrix().map((row) => row.map((s) => s.replace(/[\t\r\n]+/g, " ")).join("\t")).join("\n");
  }

  /** Save the rows shown as a CSV file. */
  download(name) {
    name ??= `${String(this.viewer.info?.name || "model").replace(/\.ifc(\.gz)?$/i, "")}-data.csv`;
    const url = URL.createObjectURL(new Blob(["﻿" + this.toCSV()], { type: "text/csv;charset=utf-8" }));
    const a = el("a", { href: url, download: name });
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    this.viewer.toast(this.t("table.saved", { name }));
    return name;
  }

  /** Copy the rows shown, to paste into a spreadsheet. */
  async copy() {
    try {
      await navigator.clipboard.writeText(this.toTSV());
      this.viewer.toast(this.t("table.copied", { n: fmt(this.rows().length) }));
    } catch (e) {
      this.viewer.toast(e.message, { kind: "error" });
    }
  }

  // ------------------------------------------------------------------ columns

  _showColumns(on = this.picker.hidden) {
    this.picker.hidden = !on;
    this.columnsButton.setAttribute("aria-pressed", String(on));
    this.columnsButton.classList.toggle("active", on);
    if (on) {
      this._picker();
      this._suggest();
      this.picker.querySelector("input")?.focus({ preventScroll: true });
    }
  }

  // what the column list offers: the built-in fields and the property names of (a part of) the model
  async _suggest() {
    const v = this.viewer;
    if (this._fields || !v.model) return;
    this._fields = new Map(); // set -> [prop]
    try {
      const recs = await v.engine.elements({ select: ["props"], limit: 5000 });
      for (const r of recs) for (const [set, props] of Object.entries(r.props ?? {})) {
        const list = this._fields.get(set) ?? this._fields.set(set, new Set()).get(set);
        for (const p of Object.keys(props)) list.add(p);
      }
    } catch {
      /* the built-in fields stay */
    }
    if (!this.picker.hidden) this._picker();
  }

  _picker() {
    const q = (this._pickQ ?? "").trim().toLowerCase();
    const on = new Set(this.columns);
    const row = (f, label, sub) => el("label.ifc-check", { "data-key": `col-${f}`, title: f },
      el("input", { type: "checkbox", checked: on.has(f), on: { change: (e) => this.setColumns(e.target.checked ? [...this.columns, f] : this.columns.filter((c) => c !== f)) } }),
      el("span", { text: label }), sub ? el("small", { text: sub }) : null);
    const match = (...s) => !q || s.some((x) => x.toLowerCase().includes(q));
    const groups = [];
    const builtIn = TABLE_FIELDS.filter((f) => match(f, this.label(f))).map((f) => row(f, this.label(f)));
    if (builtIn.length) groups.push(el("div.ifc-section-title", { text: this.t("table.attributes") }), ...builtIn);
    const sets = new Map(this._fields ?? []);
    for (const f of this.columns) if (f.includes(".")) { // chosen ones, even when not in the sample
      const [s, p] = [f.slice(0, f.indexOf(".")), f.slice(f.indexOf(".") + 1)];
      (sets.get(s) ?? sets.set(s, new Set()).get(s)).add(p);
    }
    for (const [s, props] of [...sets].sort((a, b) => a[0].localeCompare(b[0]))) {
      const rows = [...props].sort().filter((p) => match(s, p, `${s}.${p}`)).map((p) => row(`${s}.${p}`, p));
      if (rows.length) groups.push(el("div.ifc-section-title", { text: s }), ...rows);
    }
    const search = el("input.ifc-input", { type: "search", value: this._pickQ ?? "", placeholder: this.t("table.columnsSearch"), "data-key": "pick-search",
      on: { input: (e) => { this._pickQ = e.target.value; this._picker(); }, keydown: (e) => {
        e.stopPropagation();
        // Enter: add what is typed as a field (Pset.Property) when nothing matches
        if (e.key === "Enter" && e.target.value.trim()) {
          const f = e.target.value.trim();
          if (!this.columns.includes(f)) this.setColumns([...this.columns, f]);
        }
        if (e.key === "Escape") this._showColumns(false);
      } } });
    this.replaceKeepingFocus(this.picker,
      el("div.ifc-table-columns-head", {}, el("div.ifc-search", {}, icon("search"), search),
        el("button.ifc-btn.small.icon.ghost", { type: "button", "data-key": "pick-reset", "data-tip": this.t("table.resetColumns"), "aria-label": this.t("table.resetColumns"),
          on: { click: () => this.setColumns(this.options.columns ?? TABLE_COLUMNS) } }, icon("reset")),
        el("button.ifc-btn.small.icon.ghost", { type: "button", "data-key": "pick-close", "data-tip": this.t("panel.close"), "aria-label": this.t("panel.close"),
          on: { click: () => this._showColumns(false) } }, icon("close"))),
      el("div.ifc-table-columns-list", {}, ...groups,
        q && !groups.length ? el("div.ifc-table-columns-add", { text: this.t("table.addField", { field: this._pickQ.trim() }) }) : null,
        !this._fields ? el("div.ifc-table-columns-add", {}, el("div.ifc-spinner.small"), this.t("table.readingFields")) : null));
  }
}
