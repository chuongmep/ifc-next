// ifc.modelTree

import { el, fmt, icon, prettyType, readJSON, writeJSON } from "../core/dom.js";
import { PanelExtension } from "./extension.js";

/** Spatial elements: drawn as places (open at first), not as products. */
const SPATIAL = /^IFC(PROJECT|SITE|BUILDING|BUILDINGSTOREY|SPACE|FACILITY|FACILITYPART|BRIDGE|BRIDGEPART|ROAD|ROADPART|RAILWAY|RAILWAYPART|MARINEFACILITY|ZONE|SPATIALZONE|EXTERNALSPATIALELEMENT)$/;

/** The ways to group offered by default; "custom" asks for any field or `Pset.Property`. */
export const TREE_GROUPS = ["structure", "level", "category", "type_name", "material", "custom"];
/** The icon of each way to group (any other field: "property"). */
const GROUP_ICONS = { structure: "tree", level: "levels", category: "category", type_name: "tag", object_type: "tag", material: "material", custom: "property" };
/** Groupings the tree makes itself; any other value is a field of the `elements` operation. */
const OWN = new Set(["structure", "level", "category"]);
/** Fields offered when typing a custom one (property names of the model are added). */
const FIELDS = ["name", "type_name", "object_type", "material", "storey", "container", "tag", "description"];

/**
 * The model as a tree. By default its spatial structure: project, site,
 * building, storeys, spaces and the elements in them (`IfcRelAggregates`,
 * `IfcRelNests`, `IfcRelContainedInSpatialStructure`). It can also group the
 * elements by level (then category), by category, or by the value of any
 * field or property (type, material, `Pset_WallCommon.FireRating`, ..): the
 * button next to the search switches, `group` sets the first one. Click a node to select
 * everything in it, double click to zoom to it; the eye hides or shows it, the
 * target shows only it. Selecting in the 3D view opens the tree at the element.
 *
 * In the structure, what is right under a place (its spaces and elements)
 * is grouped by class (option `classes: false`: listed as they come); a
 * place's count is the elements in it, all the way down.
 * Options: `open` (show the panel at start), `group` ("structure" (default),
 * "level", "category" or a field), `groups` (the entries of the menu: values
 * of `group`, "custom", or `{value, label, icon}`; default `TREE_GROUPS`), `remember` (keep the
 * user's choice, default true), `expand` (levels open at first, default: down
 * to the building), `page` (children shown at once, default 200),
 * `label(node)` (the text of a node), `panel` (panel options).
 * Methods: `setGroup(group)`, `group`, `reveal(id)`, `expandAll(false)`,
 * `idsOf(node)`, `find(id)`, `tree`. Event: `tree-group` `{group}`.
 */
export class ModelTreeExtension extends PanelExtension {
  load() {
    const v = this.viewer;
    this._panelButton("model", { id: "tree", icon: "tree", tooltip: () => this.t("toolbar.tree"), title: () => this.t("tree.title"), dock: "left", flush: true, width: 340, height: 520 });
    this.search = el("input.ifc-input", { type: "search", on: { input: () => this._searchLater() } });
    this.list = el("ul.ifc-tree", { role: "tree" });
    this.panel.addAction({ id: "expandAll", icon: "expandAll", tooltip: () => this.t("tree.expand"), onClick: () => this.expandAll(true) });
    this.collapseBtn = this.panel.addAction({ id: "collapseAll", icon: "collapseAll", tooltip: () => this.t("tree.collapse"), onClick: () => this.expandAll(false) });
    // group by: a menu button next to the search, and a field to type for "custom"
    this.groupButton = el("button.ifc-btn.small.icon.ifc-menu-button.ifc-tree-groupby", { type: "button", "aria-haspopup": "menu", on: { click: () => this._groupMenu() } });
    this.fieldInput = el("input.ifc-input", { type: "text", spellcheck: "false", list: `ifc-tree-fields-${Math.random().toString(36).slice(2)}`,
      on: { keydown: (e) => { e.stopPropagation(); if (e.key === "Enter") this._applyField(); else if (e.key === "Escape") this._showField(false); } } });
    this.fieldList = el("datalist", { id: this.fieldInput.getAttribute("list") });
    this.fieldApply = el("button.ifc-btn.small.icon.primary", { type: "button", on: { click: () => this._applyField() } }, icon("check"));
    this.fieldCancel = el("button.ifc-btn.small.icon.ghost", { type: "button", on: { click: () => this._showField(false) } }, icon("close"));
    this.fieldRow = el("div.ifc-tree-field", { hidden: true }, el("div.ifc-search", {}, icon("property"), this.fieldInput), this.fieldList, this.fieldApply, this.fieldCancel);
    this.panel.content.append(el("div.ifc-panel-toolbar.ifc-tree-head", {}, el("div.ifc-search", {}, icon("search"), this.search), this.groupButton, this.fieldRow), this.list);
    const saved = this.options.remember !== false ? readJSON("ifcnext-viewer:tree-group") : null;
    this.mode = saved?.group ?? this.options.group ?? "structure";
    this.open = new Set(); // node ids shown open
    this.more = new Map(); // node id -> children shown
    this.tree = null; // [{id, type, name, guid, children}]
    this._clear();
    // the structure is read once the model is open (not while it loads: the engine has the last one)
    this.listen("model-loading", () => ((this._loaded = false), this._clear()));
    this.listen("model-unloaded", () => ((this._loaded = false), this._clear()));
    this.listen("model-loaded", () => ((this._loaded = true), this.panel.visible && this._read()));
    // a model added or closed: the structure of every model open, read again
    for (const e of ["model-added", "model-removed"]) this.listen(e, () => {
      if (!this._loaded) return;
      this._clear();
      if (this.panel.visible) this._read();
    });
    this._loaded = !!v.model && v.info?.loadedMs != null;
    this.listen("visibility", () => this.render());
    this.listen("locale", () => (this._groupLabel(), this.render()));
    this._groupLabel();
    this.listen("selection", ({ selection }) => this._selected(selection));
    this.panel.on("show", () => (this.source ? this.render() : this._read()));
    this.addMenuItems(({ product }) => [product && { id: "reveal", label: this.t("menu.reveal"), icon: "tree", onClick: () => this.reveal(product.id) }]);
    this.list.addEventListener("keydown", (e) => this._key(e));
    this.render();
  }

  /** How the tree is grouped: "structure", "level", "category" or a field. */
  get group() {
    return this.mode;
  }

  /** Group the tree another way (see `group`); the user's choice is kept when `remember` is on. */
  setGroup(group, { save = true } = {}) {
    group = String(group || "structure").trim();
    if (group === "custom") return this._showField(true);
    this._showField(false);
    if (group !== this.mode) {
      this.mode = group;
      if (save && this.options.remember !== false) writeJSON("ifcnext-viewer:tree-group", { group });
      this.viewer.emit("tree-group", { group });
      if (this.source) this._build();
    }
    this._groupLabel();
  }

  _choices() {
    return (this.options.groups ?? TREE_GROUPS).map((g) => (typeof g === "string" ? { value: g } : g));
  }

  /** The name of a way to group, as shown. */
  groupLabel(group = this.mode) {
    const c = this._choices().find((c) => c.value === group);
    return c?.label ?? (TREE_GROUPS.includes(group) ? this.t(`tree.group.${group}`) : group);
  }

  _groupIcon(group = this.mode) {
    return this._choices().find((c) => c.value === group)?.icon ?? GROUP_ICONS[group] ?? "property";
  }

  // the button shows the icon of the current grouping; its tooltip names it
  _groupLabel() {
    const tip = `${this.t("tree.groupBy")}: ${this.groupLabel()}`;
    this.groupButton.replaceChildren(icon(this._groupIcon()), icon("caretDown"));
    this.groupButton.dataset.tip = tip;
    this.groupButton.setAttribute("aria-label", tip);
    this.groupButton.classList.toggle("active", this.mode !== "structure");
    this.fieldInput.placeholder = this.t("tree.field");
    for (const [b, k] of [[this.fieldApply, "tree.apply"], [this.fieldCancel, "panel.close"]]) {
      b.dataset.tip = this.t(k);
      b.setAttribute("aria-label", this.t(k));
    }
  }

  // the menu of ways to group, the current one ticked; a custom field shows as an entry of its own
  _groupMenu() {
    const choices = this._choices(), known = choices.some((c) => c.value === this.mode);
    const item = (value, label, ic, checked) => ({ id: `group-${value}`, label, icon: ic, checked,
      onClick: () => this.setGroup(value) });
    const items = [{ heading: this.t("tree.groupBy") }];
    for (const c of choices) {
      if (c.value === "custom") {
        items.push({ separator: true });
        if (!known) items.push(item(this.mode, this.mode, this._groupIcon(), true));
        items.push({ id: "group-custom", label: this.t("tree.group.custom"), icon: "property", onClick: () => this._showField(true) });
      } else items.push(item(c.value, this.groupLabel(c.value), this._groupIcon(c.value), c.value === this.mode));
    }
    this.viewer.contextMenu.show(0, 0, { items, below: this.groupButton });
  }

  _showField(on) {
    if (this.fieldRow.hidden === !on) return;
    this.fieldRow.hidden = !on;
    if (on) {
      if (!OWN.has(this.mode)) this.fieldInput.value = this.mode;
      this._suggest();
      this.fieldInput.focus();
      this.fieldInput.select();
    }
    this._groupLabel();
  }

  _applyField() {
    const f = this.fieldInput.value.trim();
    if (f) this.setGroup(f);
  }

  // what to offer when typing a field: the built-in ones and the property names of (a part of) the model
  async _suggest() {
    const v = this.viewer;
    if (this._fields || !v.model || !this._loaded) return;
    this._fields = new Set(FIELDS);
    const fill = () => this.fieldList.replaceChildren(...[...this._fields].map((f) => el("option", { value: f })));
    fill();
    try {
      const recs = await v.data.elements({ select: ["props"], limit: 4000 });
      for (const r of recs) for (const [set, props] of Object.entries(r.props ?? {})) for (const p of Object.keys(props)) this._fields.add(`${set}.${p}`);
      fill();
    } catch {
      /* the built-in fields stay */
    }
  }

  _clear() {
    this.source = null;
    this.modelRoots = null;
    this._fields = null;
    this._building = null;
    this._grouping = null;
    this.tree = null;
    this.parent = new Map(); // id -> parent node
    this.nodes = new Map(); // id -> node
    this._ids = new Map(); // node id -> every id in it (memo)
    this.open.clear();
    this.more.clear();
    this.selected = new Set();
    this._reading = null;
    this._readP = null;
    this.render();
  }

  /** Read the structure from the engine (once per model); the same promise while a read is running. */
  _read() {
    if (this._readP) return this._readP;
    const p = (this._readP = this._doRead().finally(() => this._readP === p && (this._readP = null)));
    return p;
  }

  async _doRead() {
    const v = this.viewer;
    if (!v.model || !this._loaded || this.source || this._reading) return;
    const mine = (this._reading = Promise.resolve().then(() => v.data.tree()));
    this.render();
    let tree;
    try {
      tree = await mine;
    } catch (e) {
      if (this._reading === mine) {
        this._reading = null;
        this.list.replaceChildren(el("li.ifc-empty", { text: this.viewer.errorText(e) }));
      }
      return;
    }
    if (this._reading !== mine) return;
    this._reading = null;
    // several models: a root per model ({model, name, children}) over its projects
    const perModel = tree?.length && tree.every((r) => r.id == null && r.model != null);
    this.modelRoots = perModel ? tree : null;
    this.source = perModel ? tree.flatMap((r) => r.children) : tree ?? [];
    await this._build();
  }

  /** Make the tree shown from the structure, grouped as `group` says. */
  async _build() {
    const v = this.viewer, mode = this.mode, mine = (this._building = {});
    let roots;
    this._gid = 0;
    if (!this.source.length) roots = this.source;
    else if (mode === "structure") {
      const shape = (nodes) => (this.options.classes === false ? nodes : this._byClass(nodes));
      // a model's count: its elements (not its places)
      const count = (nodes) => nodes.reduce((a, n) => a + (SPATIAL.test(n.type) ? 0 : 1) + count(n.children ?? []), 0);
      roots = this.modelRoots
        ? this.modelRoots.map((r) => Object.assign(this._groupNode("model", r.model, r.name, shape(r.children)), { count: count(r.children) }))
        : shape(this.source);
    }
    else if (mode === "level") roots = this._byLevel();
    else if (mode === "category") roots = this._byKey(this._leaves(), (l) => l.node.type, "category");
    else {
      this.tree = null;
      this._grouping = mode;
      this.render();
      let recs;
      try {
        recs = await v.data.elements({ select: ["id", mode] });
      } catch (e) {
        if (this._building !== mine) return;
        this._grouping = null;
        this.tree = [];
        return this.list.replaceChildren(el("li.ifc-empty", { text: this.viewer.errorText(e) }));
      }
      if (this._building !== mine) return;
      this._grouping = null;
      const value = new Map(recs.map((r) => [r.id, r[mode]]));
      roots = this._byKey(this._leaves(), (l) => value.get(l.node.id), "value");
    }
    this._index(roots);
    this._selected(v.selection);
    this.render();
  }

  // the structure, with what is right under each place (storey, space, ..) in a group per
  // class (spaces, walls, doors, ..), after the larger places in it (storeys of a building stay
  // as they are); the source itself is left as it is
  _byClass(nodes) {
    const place = (c) => SPATIAL.test(c.type) && c.type !== "IFCSPACE";
    const copy = (n) => {
      const kids = n.children.map(copy);
      if (!SPATIAL.test(n.type)) return { ...n, children: kids };
      const places = kids.filter(place), things = kids.filter((c) => !place(c));
      return { ...n, children: things.length ? [...places, ...this._byKey(things.map((node) => ({ node })), (l) => l.node.type, "category")] : places };
    };
    return nodes.map(copy);
  }

  // every element (not a place) of the structure once, with its storey
  _leaves() {
    const out = [], seen = new Set();
    const walk = (n, storey) => {
      if (n.type === "IFCBUILDINGSTOREY") storey = n;
      if (!SPATIAL.test(n.type) && !seen.has(n.id)) {
        seen.add(n.id);
        out.push({ node: { id: n.id, type: n.type, name: n.name, guid: n.guid, children: [] }, storey });
      }
      for (const c of n.children) walk(c, storey);
    };
    for (const r of this.source) walk(r, null);
    return out;
  }

  _groupNode(kind, key, name, children) {
    let count = 0;
    for (const c of children) count += c.group ? c.count : 1;
    return { id: --this._gid, type: "", group: kind, key, name, children, count };
  }

  // levels in the order of the structure, then the elements of each by category
  _byLevel() {
    const leaves = this._leaves(), by = new Map(), none = [];
    for (const l of leaves) {
      if (!l.storey) none.push(l);
      else (by.get(l.storey) ?? by.set(l.storey, []).get(l.storey)).push(l);
    }
    // with several models, a level says which model it is of
    const of = (s) => (this.modelRoots ? ` · ${this.viewer.modelOf(s.id)?.name ?? ""}` : "");
    const out = [...by].map(([s, ls]) => this._groupNode("level", s.id, (s.name || prettyType(s.type)) + of(s), this._byKey(ls, (l) => l.node.type, "category")));
    if (none.length) out.push(this._groupNode("level", null, this.t("tree.noLevel"), this._byKey(none, (l) => l.node.type, "category")));
    return out;
  }

  // one group per value, sorted (numbers as numbers), "no value" last
  _byKey(leaves, keyOf, kind) {
    const by = new Map();
    for (const l of leaves) {
      let k = keyOf(l);
      if (k === "" || k === undefined) k = null;
      if (k !== null && typeof k === "object") k = JSON.stringify(k);
      (by.get(k) ?? by.set(k, []).get(k)).push(l.node);
    }
    const text = (k) => (k === null ? this.t("tree.noValue") : kind === "category" ? prettyType(k) : k === true ? this.t("props.yes") : k === false ? this.t("props.no") : String(k));
    return [...by.keys()]
      .sort((a, b) => (a === null) - (b === null) || (a === null ? 0 : text(a).localeCompare(text(b), undefined, { numeric: true, sensitivity: "base" })))
      .map((k) => this._groupNode(kind, k, text(k), by.get(k)));
  }

  _index(roots) {
    this.tree = roots;
    this.parent = new Map();
    this.nodes = new Map();
    this._ids = new Map();
    this.open.clear();
    this.more.clear();
    const structure = this.mode === "structure";
    const walk = (n, parent, depth) => {
      this.nodes.set(n.id, n);
      if (parent) this.parent.set(n.id, parent);
      if (n.group === "model" || (structure ? depth < (this.options.expand ?? 3) && SPATIAL.test(n.type) : n.group === "level" || (depth === 0 && roots.length === 1))) this.open.add(n.id);
      for (const c of n.children) walk(c, n, depth + 1);
    };
    for (const r of roots) walk(r, null, 0);
  }

  /** The node of a STEP id, or null. */
  find(id) {
    return this.nodes.get(id) ?? null;
  }

  /** Every STEP id in a node: itself and all below it (a group: the elements in it). */
  idsOf(node) {
    let ids = this._ids.get(node.id);
    if (!ids) {
      ids = [];
      const stack = [node];
      while (stack.length) {
        const n = stack.pop();
        if (!n.group) ids.push(n.id);
        for (const c of n.children) stack.push(c);
      }
      this._ids.set(node.id, ids);
    }
    return ids;
  }

  // how many elements (not places) a place holds, all the way down
  _elementsIn(node) {
    const k = `n${node.id}`;
    let n = this._ids.get(k);
    if (n === undefined) this._ids.set(k, (n = this.idsOf(node).filter((id) => !SPATIAL.test(this.nodes.get(id)?.type)).length));
    return n;
  }

  /** Open the tree down to `id`, select its row and scroll to it. */
  reveal(id) {
    if (!this.panel.visible) this.panel.show();
    if (!this.tree) return void this._read().then(() => this.tree && this.reveal(id));
    for (let p = this.parent.get(id); p; p = this.parent.get(p.id)) this.open.add(p.id);
    this._showChild(id);
    this.render();
    this.list.querySelector(`[data-id="${id}"]`)?.scrollIntoView({ block: "nearest" });
  }

  /** Open (true) or close (false) every node. */
  expandAll(on = true) {
    if (on) for (const [id, n] of this.nodes) n.children.length && this.open.add(id);
    else this.open.clear();
    this.render();
  }

  // a child beyond the first page of its parent: page on until it shows
  _showChild(id) {
    const p = this.parent.get(id);
    if (!p) return;
    const i = p.children.findIndex((c) => c.id === id), page = this.options.page ?? 200;
    if (i >= (this.more.get(p.id) ?? page)) this.more.set(p.id, Math.ceil((i + 1) / page) * page);
    this._showChild(p.id);
  }

  _selected(selection) {
    this.selected = new Set(selection.map((h) => h.id));
    // one element picked in the view: open the tree at it
    if (selection.length === 1 && !this._fromTree && this.tree && this.panel.visible) return this.reveal(selection[0].id);
    this.render();
  }

  _searchLater() {
    clearTimeout(this._searchT);
    this._searchT = setTimeout(() => this.render(), 150);
  }

  label(n) {
    return this.options.label?.(n) ?? (n.name || prettyType(n.type));
  }

  render() {
    if (!this.panel?.visible) return;
    const v = this.viewer;
    this.search.placeholder = this.t("tree.search");
    const elements = this.tree ? [...this.nodes.values()].filter((n) => !n.group && !SPATIAL.test(n.type)).length : 0;
    const by = this.mode === "structure" ? "" : ` · ${this.groupLabel()}`;
    this.panel.setSubtitle(this.tree?.length ? this.t("tree.count", { n: fmt(elements) }) + by : null);
    if (!v.model) return this.list.replaceChildren(el("li.ifc-empty", {}, icon("tree"), this.t("tree.empty")));
    if (!this.tree) return this.list.replaceChildren(el("li.ifc-empty", {}, el("div.ifc-spinner.small", { style: { margin: "0 auto 8px" } }),
      this._grouping ? this.t("tree.grouping", { field: this._grouping }) : this.t("tree.reading")));
    if (!this.tree.length) return this.list.replaceChildren(el("li.ifc-empty", { text: this.t("tree.noStructure") }));
    const q = this.search.value.trim().toLowerCase();
    const rows = [];
    if (q) {
      // matches, each with its path: at most 500
      let n = 0;
      const hit = (node) => this.label(node).toLowerCase().includes(q) || node.type.toLowerCase().includes(q) || `#${node.id}` === q || String(node.id) === q;
      for (const node of this.nodes.values()) {
        if (!hit(node)) continue;
        if (++n > 500) break;
        rows.push(this._row(node, 0, { path: true }));
      }
      if (!rows.length) rows.push(el("li.ifc-empty", { text: this.t("tree.none") }));
    } else {
      const add = (node, depth) => {
        rows.push(this._row(node, depth));
        if (!this.open.has(node.id)) return;
        const page = this.more.get(node.id) ?? this.options.page ?? 200;
        node.children.slice(0, page).forEach((c) => add(c, depth + 1));
        const left = node.children.length - page;
        if (left > 0) {
          rows.push(el("li.ifc-tree-more", { style: { "--depth": depth + 1 } }, el("button.ifc-btn.small", {
            type: "button", on: { click: () => { this.more.set(node.id, page + (this.options.page ?? 200)); this.render(); } },
          }, this.t("tree.more", { n: fmt(Math.min(left, this.options.page ?? 200)) }))));
        }
      };
      for (const r of this.tree) add(r, 0);
    }
    this.list.replaceChildren(...rows);
  }

  _row(node, depth, { path = false } = {}) {
    const v = this.viewer, m = v.model;
    const kids = node.children.length, open = this.open.has(node.id), g = node.group;
    const type = g === "category" ? node.key : node.type;
    const byType = (g === "category" || (!g && !SPATIAL.test(type))) && !v.isTypeVisible(type);
    const off = (id) => m.hiddenIds.has(id) || (m.isolatedIds && !m.isolatedIds.has(id));
    // a group is hidden when everything in it is
    const hidden = (g === "model" && !v.getModel(node.key)?.visible) || byType || (g ? this.idsOf(node).every((id) => off(id) || !v.isTypeVisible(this.nodes.get(id)?.type)) : off(node.id));
    const c = m.typeColor(type);
    const btn = (ic, tip, f) => el("button.ifc-btn.small.icon", { type: "button", "aria-label": tip, "data-tip": tip,
      on: { click: (e) => { e.stopPropagation(); f(); } } }, icon(ic));
    const caret = kids && !path
      ? el("button.ifc-tree-caret", { type: "button", tabindex: "-1", "aria-label": "", on: { click: (e) => { e.stopPropagation(); this._toggle(node); } } }, icon("chevron"))
      : el("span.ifc-tree-caret");
    let sub = g ? "" : prettyType(node.type);
    if (path) {
      const up = [];
      for (let p = this.parent.get(node.id); p; p = this.parent.get(p.id)) up.unshift(this.label(p));
      if (up.length) sub = up.slice(-2).join(" › ");
    }
    return el(`li.ifc-row.ifc-tree-row${hidden ? ".off" : ""}`, {
      role: "treeitem", tabindex: "-1", "data-id": node.id, "data-kind": g ? "group" : SPATIAL.test(node.type) ? "spatial" : "element", "data-group": g ?? null, "aria-selected": String(this.selected.has(node.id)),
      "aria-expanded": kids ? String(open) : null, title: g ? node.name : `${node.type} #${v.localId(node.id)}`, style: { "--depth": depth },
      on: { click: (e) => this.select(node, { add: e.ctrlKey || e.metaKey || e.shiftKey }), dblclick: () => this.zoomTo(node) },
    },
    caret,
    g === "model" ? icon("file") : g === "level" ? icon("levels") : g === "value" ? icon(this._groupIcon())
      : SPATIAL.test(node.type) ? icon(node.type === "IFCBUILDINGSTOREY" ? "levels" : node.type === "IFCPROJECT" ? "file" : "box")
        : el("i.ifc-dot", { style: { background: c ? `rgb(${c[0]},${c[1]},${c[2]})` : "var(--ifc-border-strong)" } }),
    el("span.ifc-row-label", {}, el("span", { text: g ? node.name : this.label(node) }), (node.name || path) && sub ? el("small", { text: sub }) : null),
    el("span.ifc-row-actions", {},
      btn("target", this.t("tree.fit"), () => this.zoomTo(node)),
      btn("isolate", this.t("tree.isolate"), () => v.isolate(this.idsOf(node))),
      // hidden with its type: shown again from the element types panel, not here
      byType ? btn("eyeOff", this.t("tree.typeHidden", { type: prettyType(type) }), () => v.getExtension("ifc.modelBrowser")?.panel.show())
        : btn(hidden ? "eyeOff" : "eye", this.t(hidden ? "tree.show" : "tree.hide"), () => (hidden ? v.show(this.idsOf(node)) : v.hide(this.idsOf(node))))),
    kids ? el("span.ifc-badge", { text: fmt(g ? node.count : SPATIAL.test(node.type) ? this._elementsIn(node) : kids) }) : null);
  }

  _toggle(node) {
    this.open.has(node.id) ? this.open.delete(node.id) : this.open.add(node.id);
    this.render();
    this.list.querySelector(`[data-id="${node.id}"]`)?.focus({ preventScroll: true });
  }

  /** Select everything in a node (the loaded part of it). */
  select(node, { add = false } = {}) {
    this._fromTree = true;
    try {
      this.viewer.select(this.idsOf(node), { add });
    } finally {
      this._fromTree = false;
    }
    this.selected.add(node.id);
    this.render();
    this.list.querySelector(`[data-id="${node.id}"]`)?.focus({ preventScroll: true });
  }

  /** Select a node and frame it. */
  zoomTo(node) {
    this.select(node);
    const v = this.viewer, box = v.selectionBox();
    if (box && !box.isEmpty()) v.fit({ box });
  }

  // arrows move, left and right close and open, Enter selects
  _key(e) {
    const rows = [...this.list.querySelectorAll(".ifc-tree-row")];
    const i = rows.indexOf(document.activeElement);
    if (i < 0) return;
    const node = this.nodes.get(+rows[i].dataset.id);
    if (e.key === "ArrowDown") rows[i + 1]?.focus();
    else if (e.key === "ArrowUp") rows[i - 1]?.focus();
    else if (e.key === "ArrowRight" && node.children.length && !this.open.has(node.id)) this._toggle(node);
    else if (e.key === "ArrowLeft" && this.open.has(node.id)) this._toggle(node);
    else if (e.key === "ArrowLeft" && this.parent.get(node.id)) this.list.querySelector(`[data-id="${this.parent.get(node.id).id}"]`)?.focus();
    else if (e.key === "Enter" || e.key === " ") this.select(node);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
}
