// ifc.dataTable

import { el, fmt, icon, noFormula, prettyType, readJSON, writeJSON } from "../core/dom.js";
import { modelIndex } from "../core/models.js";
import { PanelExtension } from "./extension.js";

/** The built-in fields, in the order the column list shows them. */
export const TABLE_FIELDS = ["id", "guid", "name", "type", "type_name", "object_type", "storey", "container", "material", "tag", "description", "model"];
/** The columns at first. */
export const TABLE_COLUMNS = ["id", "name", "type", "type_name", "storey", "material"];

const ROW = 30; // px, every row
const WIDTH = { id: 84, guid: 210, name: 230, type: 160, type_name: 220, storey: 130, material: 180 };
const SCOPE_ICONS = { all: "box", visible: "eye", selected: "select" };
/** Rows per page offered (0: all on one page). */
export const PAGE_SIZES = [100, 250, 500, 1000, 0];
// type objects (IfcWallType, IfcDoorStyle) are definitions, not elements
const TYPE_OBJECT = /(TYPE|STYLE|^IFCTYPEPRODUCT|^IFCTYPEOBJECT)$/;

/**
 * The model's elements as a table: one row per element, one column per field
 * (name, IFC class, type, level, material, .. or any `Pset.Property`). Choose
 * the columns, sort by a column, filter the rows (text, element type, all /
 * visible / selected), resize columns; click a row to select the element,
 * double click to zoom to it. Export what is shown as CSV, or copy it to paste
 * into a spreadsheet. Numbers carry their unit when the viewer shows units
 * (`viewer.setShowUnits`, the Settings switch), in the table and its exports.
 *
 * The rows come in pages (`pageSize`, 250 by default; the user picks 100 to
 * 1,000 or all), and only the rows in view are drawn, so the table stays
 * instant with tens of thousands of elements. The data is read in the
 * background once a model is loaded: the table opens at once. Selecting an
 * element in 3D brings its row into view.
 *
 * Options: `columns` (the first columns: fields as in the `elements`
 * operation; default `TABLE_COLUMNS`), `pageSize` (0: no pages), `prefetch`
 * (read the data when the model is loaded, default true), `typeObjects`
 * (list IfcWallType and the like too, default false), `remember` (keep the
 * user's columns, widths and page size, default true), `open`, `panel`.
 * Methods: `setColumns(fields)`, `columns`, `setPage(n)`, `setPageSize(n)`,
 * `page`, `pages`, `rows()` (shown, in order, every page), `toCSV()`,
 * `toTSV()`, `download()`, `copy()`, `refresh()`.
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
    this.pageSize = saved?.pageSize ?? this.options.pageSize ?? 250;
    this.page = 0;
    this.sort = null; // {field, dir: 1 | -1}
    this.scope = "all";
    this.type = null; // one element type, or all
    this.data = null; // [{id, type, ..fields}]
    this.units = {}; // field -> unit
    this._modelUnits = null; // with several models: model -> {field -> unit}
    this._selected = new Set();

    // head: filter, then menus (rows, element type), columns, export
    this.search = el("input.ifc-input", { type: "search", on: { input: () => this._later() } });
    const menuButton = (key, onClick) => el(`button.ifc-btn.small.icon.ifc-menu-button`, { type: "button", "aria-haspopup": "menu", "data-key": key, on: { click: onClick } });
    this.scopeButton = menuButton("scope", () => this._scopeMenu());
    this.typeButton = menuButton("type", () => this._typeMenu());
    this.columnsButton = el("button.ifc-btn.small.icon.ifc-menu-button", { type: "button", "data-key": "columns", "aria-pressed": "false", on: { click: () => this._showColumns() } });
    this.exportButton = menuButton("export", () => this._exportMenu());
    this.count = el("span.ifc-table-count");
    // the foot: rows per page, the range shown, the page buttons
    const pageButton = (key, ic, go) => el(`button.ifc-btn.small.icon.ghost.ifc-page-${key}`, { type: "button", "data-key": `page-${key}`, on: { click: go } }, icon(ic));
    this.sizeButton = el("button.ifc-btn.small.ifc-menu-button.ifc-table-size", { type: "button", "aria-haspopup": "menu", "data-key": "page-size", on: { click: () => this._sizeMenu() } });
    this.pageButtons = { first: pageButton("first", "chevrons", () => this.setPage(0)), prev: pageButton("prev", "chevron", () => this.setPage(this.page - 1)),
      next: pageButton("next", "chevron", () => this.setPage(this.page + 1)), last: pageButton("last", "chevrons", () => this.setPage(this.pages - 1)) };
    this.range = el("span.ifc-table-range");
    this.sizeLabel = el("span.ifc-table-size-label");
    this.footer = el("div.ifc-table-footer", { hidden: true }, this.sizeLabel, this.sizeButton, el("span.ifc-table-grow"), this.range,
      this.pageButtons.first, this.pageButtons.prev, this.pageButtons.next, this.pageButtons.last);
    this.head = el("div.ifc-table-header", { role: "row" });
    this.spacer = el("div.ifc-table-spacer");
    this.bodyRows = el("div.ifc-table-rows", { role: "rowgroup" });
    this.scroller = el("div.ifc-table-scroll", { role: "grid", tabindex: "0", on: { scroll: () => this._frame() } }, this.head, el("div.ifc-table-body", {}, this.spacer, this.bodyRows));
    this.message = el("div.ifc-empty", { hidden: true });
    this.picker = el("aside.ifc-table-columns", { hidden: true });
    this.panel.content.classList.add("ifc-table-panel");
    this.panel.content.append(
      el("div.ifc-panel-toolbar.ifc-table-toolbar", {},
        el("div.ifc-search", {}, icon("search"), this.search),
        // which rows (scope, element type); what is shown and taken out (columns, export)
        el("div.ifc-btn-group", { role: "group" }, this.scopeButton, this.typeButton),
        el("div.ifc-btn-group", { role: "group" }, this.columnsButton, this.exportButton),
        this.count),
      el("div.ifc-table-main", {}, el("div.ifc-table-area", {}, this.scroller, this.message), this.picker), this.footer);
    this.scroller.addEventListener("keydown", (e) => this._key(e));
    const resized = new ResizeObserver(() => this._frame());
    resized.observe(this.scroller);
    this.onCleanup(() => resized.disconnect());

    this.listen("model-loading", () => this._clear());
    this.listen("model-unloaded", () => this._clear());
    // a model added or closed: the rows of every model open, read again
    for (const e of ["model-added", "model-removed"]) this.listen(e, () => {
      this._fields = null;
      if (this.panel.visible || this.data) this.refresh();
    });
    this.listen("model-loaded", () => {
      if (this.panel.visible) return this.refresh();
      // read in the background: the table then opens at once
      if (this.options.prefetch !== false) (window.requestIdleCallback ?? setTimeout)(() => !this.data && !this._reading && this.viewer.model && this.refresh(), { timeout: 4000 });
    });
    this.listen("selection", ({ selection }) => {
      // rows picked here stay the rows shown selected (a storey's row, not the walls it holds)
      this._selected = this._own && this._picked ? new Set(this._picked) : new Set(selection.map((h) => h.id));
      if (!this._own) this._picked = null;
      if (this.scope === "selected") return this._filter();
      // picked in 3D: its row into view (on its page)
      if (!this._own && selection.length === 1) this.reveal(selection[0].id);
      this._own = false;
      this._frame(true);
    });
    this.listen("visibility", () => this.scope === "visible" && this._filter());
    this.listen("units", () => ((this._hay = null), this._render()));
    this.listen("locale", () => ((this._hay = null), this._labels(), this._render()));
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
      const [rows, units] = await Promise.all([v.data.elements({ select: fields }), v.data.units(this.columns).catch(() => ({ fields: {} }))]);
      if (this._reading !== mine) return;
      this.data = this.options.typeObjects ? rows : rows.filter((r) => !TYPE_OBJECT.test(r.type));
      this.units = units?.fields ?? {};
      this._modelUnits = units?.models ? new Map(units.models.map((m) => [m.model, m.fields ?? {}])) : null;
      this._hay = null;
    } catch (e) {
      if (this._reading !== mine) return;
      this.data = [];
      this._error = this.viewer.errorText(e);
    }
    this._reading = null;
    this._filter();
    // the search text, made while idle: the first search is as quick as the next
    (window.requestIdleCallback ?? setTimeout)(() => this.data && this._haystack());
  }

  _clear() {
    this._anchor = null;
    this._picked = null;
    this._holdsP = null;
    this._reading = null;
    this.data = null;
    this.shown = [];
    this.type = null;
    this.page = 0;
    this._fields = null;
    this._hay = null;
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
    this._hay = null;
    this._save();
    this.viewer.emit("table-columns", { columns: [...next] });
    // also while the rows are being read: that read does not have the new columns
    if (added && (this.data || this._reading)) this.refresh();
    else this._filter();
    if (!this.picker.hidden) this._picker();
  }

  _save() {
    if (this.options.remember !== false) writeJSON(this.key, { columns: this.columns, widths: this.widths, pageSize: this.pageSize });
  }

  /** The rows shown, in their order (after the filters and the sort), every page. */
  rows() {
    return this.shown ?? [];
  }

  /** How many pages the rows shown take. */
  get pages() {
    return this.pageSize ? Math.max(1, Math.ceil((this.shown?.length ?? 0) / this.pageSize)) : 1;
  }

  /** Show page `n` (from 0). */
  setPage(n) {
    n = Math.max(0, Math.min(this.pages - 1, n | 0));
    if (n === this.page) return;
    this.page = n;
    this.scroller.scrollTop = 0;
    this._render();
  }

  /** Rows per page (0: all on one page). */
  setPageSize(n) {
    const first = this.page * this.pageSize;
    this.pageSize = Math.max(0, n | 0);
    this.page = this.pageSize ? Math.floor(first / this.pageSize) : 0;
    this._save();
    this._render();
  }

  // the rows of the page shown
  _pageRows() {
    const all = this.shown ?? [];
    return this.pageSize ? all.slice(this.page * this.pageSize, (this.page + 1) * this.pageSize) : all;
  }

  /** Bring an element's row into view (its page, scrolled to), if it is shown. */
  reveal(id) {
    const i = this.shown?.findIndex((r) => r.id === id) ?? -1;
    if (i < 0) return false;
    this._focusRow = id;
    const page = this.pageSize ? Math.floor(i / this.pageSize) : 0;
    if (page !== this.page) {
      this.page = page;
      this._render();
    }
    this._scrollTo(this.pageSize ? i % this.pageSize : i);
    return true;
  }

  _scrollTo(k) {
    const y = k * ROW, view = this.scroller.scrollTop, h = this.scroller.clientHeight - this.head.offsetHeight - ROW;
    if (y < view) this.scroller.scrollTop = y;
    else if (y > view + h) this.scroller.scrollTop = y - Math.max(0, h / 2);
    this._frame(true);
  }

  // each row's text, lower case, for the search (made once per data, columns and units)
  _haystack() {
    if (this._hay) return this._hay;
    const hay = (this._hay = new Map());
    for (const r of this.data ?? []) {
      let s = "";
      for (const f of this.columns) s += this._text(r, f) + "\u0000";
      hay.set(r, s.toLowerCase());
    }
    return hay;
  }

  // filter and sort the rows, then draw
  _filter() {
    const v = this.viewer, m = v.model;
    let rows = this.data ?? [];
    if (this.type) rows = rows.filter((r) => r.type === this.type);
    if (this.scope === "selected") rows = rows.filter((r) => this._selected.has(r.id));
    else if (this.scope === "visible" && m) rows = rows.filter((r) => !(m.hiddenIds.has(r.id) || (m.isolatedIds && !m.isolatedIds.has(r.id)) || !v.isTypeVisible(r.type)));
    const q = this.search.value.trim().toLowerCase();
    if (q) {
      const hay = this._haystack();
      rows = rows.filter((r) => hay.get(r).includes(q));
    }
    if (this.sort) {
      const { field, dir } = this.sort;
      if (this._coll?.locale !== v.locale) this._coll = { locale: v.locale, c: new Intl.Collator(v.locale, { numeric: true, sensitivity: "base" }) };
      const coll = this._coll.c;
      rows = [...rows].sort((a, b) => {
        const x = a[field], y = b[field];
        if (x == null || x === "") return y == null || y === "" ? 0 : 1; // empty last, both ways
        if (y == null || y === "") return -1;
        return dir * (typeof x === "number" && typeof y === "number" ? x - y : coll.compare(String(x), String(y)));
      });
    }
    this.shown = rows;
    this.page = 0;
    this.scroller.scrollTop = 0;
    this._render();
  }

  _later() {
    clearTimeout(this._searchT);
    this._searchT = setTimeout(() => this._filter(), 60);
  }

  // a cell as text: units when shown, the IFC class readable, ids as #id
  _text(r, f, { plain = false } = {}) {
    const val = r[f];
    // ids as in their own file (the viewer offsets those of added models)
    if (f === "id") return plain ? String(this.viewer.localId(val)) : `#${this.viewer.localId(val)}`;
    if (f === "type" && val) return plain ? val : prettyType(val);
    // with several models each row is in the unit of its own model
    const units = this._modelUnits ? this._modelUnits.get(modelIndex(r.id)) : this.units;
    return this.viewer.formatValue(val, { unit: units?.[f], plain });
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
    this.sizeLabel.textContent = this.t("table.perPage");
    this.sizeButton.replaceChildren(el("span", { text: this.pageSize ? fmt(this.pageSize) : this.t("table.all") }), icon("caretDown"));
    for (const k of ["first", "prev", "next", "last"]) tip(this.pageButtons[k], this.t(`table.page.${k}`));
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
      this.footer.hidden = true;
    };
    if (!v.model) return say(this.t("table.empty"));
    if (!this.data) return say(this.t("table.reading"), true);
    if (this._error) return say(this._error);
    this.message.hidden = true;
    this.scroller.hidden = false;
    const total = this.data.length, n = this.shown?.length ?? 0;
    this.count.textContent = n === total ? this.t("table.rows", { n: fmt(n) }) : this.t("table.some", { n: fmt(n), total: fmt(total) });
    // the page shown, and the foot that moves between pages
    if (this.page > this.pages - 1) this.page = this.pages - 1;
    const pageRows = this._pageRows(), from = this.pageSize ? this.page * this.pageSize : 0;
    this.footer.hidden = false;
    this.range.textContent = n ? this.t("table.range", { from: fmt(from + 1), to: fmt(from + pageRows.length), n: fmt(n) }) : "";
    const one = this.pages <= 1;
    this.pageButtons.first.disabled = this.pageButtons.prev.disabled = one || this.page === 0;
    this.pageButtons.next.disabled = this.pageButtons.last.disabled = one || this.page >= this.pages - 1;
    this._numericCols = new Set(this.columns.filter((f) => this._numeric(f)));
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
    this.spacer.style.height = `${pageRows.length * ROW}px`;
    this._frame(true);
  }

  _numeric(f) {
    const r = this.data?.find((r) => r[f] != null && r[f] !== "");
    return typeof r?.[f] === "number" && f !== "id";
  }

  // draw the rows in view (and a few more): thousands of rows stay smooth
  _frame(force = false) {
    if (!this.shown?.length || this.scroller.hidden || !this.panel.visible) return;
    const page = this._pageRows(), base = this.pageSize ? this.page * this.pageSize : 0;
    const top = Math.max(0, this.scroller.scrollTop - this.head.offsetHeight);
    const first = Math.max(0, Math.floor(top / ROW) - 8), last = Math.min(page.length, Math.ceil((top + this.scroller.clientHeight) / ROW) + 8);
    if (!force && this._range?.[0] === first && this._range?.[1] === last && this._range[2] === page) return;
    this._range = [first, last, page];
    const numeric = this._numericCols ?? new Set();
    const rows = [];
    for (let i = first; i < last; i++) {
      const r = page[i];
      rows.push(el("div.ifc-table-tr", {
        role: "row", "data-id": r.id, "data-index": base + i, "aria-selected": String(this._selected.has(r.id)), "data-focus": r.id === this._focusRow ? "" : null,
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

  // as in a spreadsheet: a click selects the row's element, Ctrl (Cmd) + click adds or
  // takes out one, Shift + click the rows from the last one clicked (with Ctrl: added).
  // The row keeps the focus mark even when the element has no geometry (a project, a storey) to select.
  _pick(r, e) {
    const toggle = e.ctrlKey || e.metaKey, range = e.shiftKey && this._anchor != null;
    let ids;
    if (range) {
      const at = (id) => this.shown.findIndex((x) => x.id === id);
      let [a, b] = [at(this._anchor), at(r.id)];
      if (a < 0) a = b;
      if (a > b) [a, b] = [b, a];
      ids = this.shown.slice(a, b + 1).map((x) => x.id);
      if (toggle) ids = [...new Set([...this._selected, ...ids])];
    } else if (toggle) {
      ids = this._selected.has(r.id) ? [...this._selected].filter((id) => id !== r.id) : [...this._selected, r.id];
      this._anchor = r.id;
    } else {
      ids = [r.id];
      this._anchor = r.id;
    }
    this._focusRow = r.id;
    this._select(ids);
  }

  // rows to select: shown selected at once, then their elements in the view
  _select(ids) {
    const picked = (this._picked = ids);
    this._selected = new Set(ids);
    this._frame(true);
    this._holds(ids).then((all) => {
      if (this._picked !== picked) return; // picked again meanwhile
      this._own = true;
      this.viewer.select(all.length ? all : null);
      this._frame(true);
    });
  }

  /**
   * What rows stand for in the view: an element itself (with its parts), a
   * row with no shape of its own (project, site, building, storey, space)
   * everything it holds, as in the model tree.
   */
  async _holds(ids) {
    this._holdsP ??= Promise.resolve(this.viewer.engine?.tree?.())
      .then((roots) => {
        const m = new Map();
        const walk = (n) => {
          const all = [n.id];
          for (const c of n.children ?? []) for (const id of walk(c)) all.push(id);
          if (all.length > 1) m.set(n.id, all);
          return all;
        };
        for (const r of roots ?? []) walk(r);
        return m;
      })
      .catch(() => new Map());
    const m = await this._holdsP;
    return [...new Set(ids.flatMap((id) => m.get(id) ?? [id]))];
  }

  /** Select the elements of every row shown (the filter, scope and type applied). */
  selectAll() {
    if (!this.shown?.length) return;
    this._select(this.shown.map((r) => r.id));
  }

  async _zoom(r) {
    const v = this.viewer, all = await this._holds([r.id]);
    this._picked = [r.id];
    this._own = true;
    v.select(all);
    const box = v.selectionBox();
    if (box && !box.isEmpty()) v.fit({ box });
  }

  // up and down move the selection, Enter zooms to it
  _key(e) {
    if (!this.shown?.length) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
      e.preventDefault();
      e.stopPropagation();
      return void this.selectAll();
    }
    const at = this.shown.findIndex((r) => r.id === this._focusRow);
    let i = at;
    if (e.key === "ArrowDown") i = Math.min(this.shown.length - 1, at + 1);
    else if (e.key === "ArrowUp") i = Math.max(0, at - 1);
    else if (e.key === "Enter" && at >= 0) return void this._zoom(this.shown[at]);
    else return;
    e.preventDefault();
    e.stopPropagation();
    const r = this.shown[i];
    this._pick(r, { shiftKey: e.shiftKey });
    this.reveal(r.id);
  }

  // ------------------------------------------------------------------ menus

  _scopeMenu() {
    const item = (s) => ({ id: `scope-${s}`, label: this.t(`table.scope.${s}`), icon: SCOPE_ICONS[s], checked: this.scope === s, onClick: () => this.setScope(s) });
    this.viewer.contextMenu.show(0, 0, { below: this.scopeButton, items: [{ heading: this.t("table.scope") }, item("all"), item("visible"), item("selected")] });
  }

  _sizeMenu() {
    this.viewer.contextMenu.show(0, 0, { below: this.sizeButton, items: [{ heading: this.t("table.perPage") },
      ...PAGE_SIZES.map((n) => ({ id: `size-${n}`, label: n ? fmt(n) : this.t("table.all"), checked: this.pageSize === n, onClick: () => this.setPageSize(n) }))] });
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

  // the cells as text; text from the model (not a number) that a spreadsheet
  // would run as a formula (`=HYPERLINK(..)`) starts with ' instead
  _matrix(plain = true) {
    const head = this.columns.map((f) => noFormula(f.includes(".") ? f : this.label(f)));
    return [head, ...this.rows().map((r) => this.columns.map((f) => {
      const s = this._text(r, f, { plain });
      return typeof r[f] === "number" ? s : noFormula(s);
    }))];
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
    name ??= `${String(this.viewer.info?.name || "model").replace(/\.ifc(\.gz|zip)?$/i, "")}-data.csv`;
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
      this.viewer.toast(this.viewer.errorText(e), { kind: "error" });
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
      const recs = await v.data.elements({ select: ["props"], limit: 5000 });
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
    // "model" only while several models are open
    const builtIn = TABLE_FIELDS.filter((f) => (f !== "model" || this.viewer.models.length > 1) && match(f, this.label(f))).map((f) => row(f, this.label(f)));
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
