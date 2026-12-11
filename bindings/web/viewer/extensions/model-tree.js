// ifc.modelTree

import { el, fmt, icon, prettyType } from "../core/dom.js";
import { PanelExtension } from "./extension.js";

/** Spatial elements: drawn as places (open at first), not as products. */
const SPATIAL = /^IFC(PROJECT|SITE|BUILDING|BUILDINGSTOREY|SPACE|FACILITY|FACILITYPART|BRIDGE|BRIDGEPART|ROAD|ROADPART|RAILWAY|RAILWAYPART|MARINEFACILITY|ZONE|SPATIALZONE|EXTERNALSPATIALELEMENT)$/;

/**
 * The spatial structure of the model as a tree: project, site, building,
 * storeys, spaces and the elements in them (`IfcRelAggregates`,
 * `IfcRelNests`, `IfcRelContainedInSpatialStructure`). Click a node to select
 * everything in it, double click to zoom to it; the eye hides or shows it, the
 * target shows only it. Selecting in the 3D view opens the tree at the element.
 *
 * Options: `open` (show the panel at start), `expand` (levels open at first,
 * default: down to the building), `page` (children shown at once, default 200),
 * `label(node)` (the text of a node), `panel` (panel options).
 * Methods: `reveal(id)`, `expandAll(false)`, `idsOf(node)`, `find(id)`, `tree`.
 */
export class ModelTreeExtension extends PanelExtension {
  load() {
    const v = this.viewer;
    this._panelButton("model", { id: "tree", icon: "tree", tooltip: () => this.t("toolbar.tree"), title: () => this.t("tree.title"), dock: "left", flush: true, width: 340, height: 520 });
    this.search = el("input.ifc-input", { type: "search", on: { input: () => this._searchLater() } });
    this.list = el("ul.ifc-tree", { role: "tree" });
    this.collapseBtn = el("button.ifc-btn.small.icon", { type: "button", on: { click: () => this.expandAll(false) } }, icon("tree"));
    this.panel.actions.prepend(this.collapseBtn);
    this.panel.content.append(el("div.ifc-panel-toolbar", {}, el("div.ifc-search", {}, icon("search"), this.search)), this.list);
    this.open = new Set(); // node ids shown open
    this.more = new Map(); // node id -> children shown
    this.tree = null; // [{id, type, name, guid, children}]
    this._clear();
    // the structure is read once the model is open (not while it loads: the engine has the last one)
    this.listen("model-loading", () => ((this._loaded = false), this._clear()));
    this.listen("model-unloaded", () => ((this._loaded = false), this._clear()));
    this.listen("model-loaded", () => ((this._loaded = true), this.panel.visible && this._read()));
    this._loaded = !!v.model && v.info?.loadedMs != null;
    this.listen("visibility", () => this.render());
    this.listen("locale", () => this.render());
    this.listen("selection", ({ selection }) => this._selected(selection));
    this.panel.on("show", () => (this.tree ? this.render() : this._read()));
    this.addMenuItems(({ product }) => [product && { id: "reveal", label: this.t("menu.reveal"), icon: "tree", onClick: () => this.reveal(product.id) }]);
    this.list.addEventListener("keydown", (e) => this._key(e));
    this.render();
  }

  _clear() {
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
    if (!v.model || !this._loaded || this.tree || this._reading) return;
    const mine = (this._reading = Promise.resolve().then(() => v.engine.tree()));
    this.render();
    let tree;
    try {
      tree = await mine;
    } catch (e) {
      if (this._reading === mine) {
        this._reading = null;
        this.list.replaceChildren(el("li.ifc-empty", { text: e.message }));
      }
      return;
    }
    if (this._reading !== mine) return;
    this._reading = null;
    this.tree = tree ?? [];
    const walk = (n, parent, depth) => {
      this.nodes.set(n.id, n);
      if (parent) this.parent.set(n.id, parent);
      if (depth < (this.options.expand ?? 3) && SPATIAL.test(n.type)) this.open.add(n.id);
      for (const c of n.children) walk(c, n, depth + 1);
    };
    for (const r of this.tree) walk(r, null, 0);
    this._selected(v.selection);
    this.render();
  }

  /** The node of a STEP id, or null. */
  find(id) {
    return this.nodes.get(id) ?? null;
  }

  /** Every STEP id in a node: itself and all below it. */
  idsOf(node) {
    let ids = this._ids.get(node.id);
    if (!ids) {
      ids = [];
      const stack = [node];
      while (stack.length) {
        const n = stack.pop();
        ids.push(n.id);
        for (const c of n.children) stack.push(c);
      }
      this._ids.set(node.id, ids);
    }
    return ids;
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
    this.collapseBtn.dataset.tip = this.t("tree.collapse");
    this.collapseBtn.setAttribute("aria-label", this.t("tree.collapse"));
    const elements = this.tree ? [...this.nodes.values()].filter((n) => !SPATIAL.test(n.type)).length : 0;
    this.panel.setSubtitle(this.tree?.length ? this.t("tree.count", { n: fmt(elements) }) : null);
    if (!v.model) return this.list.replaceChildren(el("li.ifc-empty", {}, icon("tree"), this.t("tree.empty")));
    if (!this.tree) return this.list.replaceChildren(el("li.ifc-empty", {}, el("div.ifc-spinner.small", { style: { margin: "0 auto 8px" } }), this.t("tree.reading")));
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
    const kids = node.children.length, open = this.open.has(node.id);
    const byType = !SPATIAL.test(node.type) && !v.isTypeVisible(node.type);
    const hidden = byType || m.hiddenIds.has(node.id) || (m.isolatedIds && !m.isolatedIds.has(node.id));
    const c = m.typeColor(node.type);
    const btn = (ic, tip, f) => el("button.ifc-btn.small.icon", { type: "button", "aria-label": tip, "data-tip": tip,
      on: { click: (e) => { e.stopPropagation(); f(); } } }, icon(ic));
    const caret = kids && !path
      ? el("button.ifc-tree-caret", { type: "button", tabindex: "-1", "aria-label": "", on: { click: (e) => { e.stopPropagation(); this._toggle(node); } } }, icon("chevron"))
      : el("span.ifc-tree-caret");
    let sub = prettyType(node.type);
    if (path) {
      const up = [];
      for (let p = this.parent.get(node.id); p; p = this.parent.get(p.id)) up.unshift(this.label(p));
      if (up.length) sub = up.slice(-2).join(" › ");
    }
    return el(`li.ifc-row.ifc-tree-row${hidden ? ".off" : ""}`, {
      role: "treeitem", tabindex: "-1", "data-id": node.id, "data-kind": SPATIAL.test(node.type) ? "spatial" : "element", "aria-selected": String(this.selected.has(node.id)),
      "aria-expanded": kids ? String(open) : null, title: `${node.type} #${node.id}`, style: { "--depth": depth },
      on: { click: (e) => this.select(node, { add: e.ctrlKey || e.metaKey || e.shiftKey }), dblclick: () => this.zoomTo(node) },
    },
    caret,
    SPATIAL.test(node.type) ? icon(node.type === "IFCBUILDINGSTOREY" ? "layers" : node.type === "IFCPROJECT" ? "file" : "box")
      : el("i.ifc-dot", { style: { background: c ? `rgb(${c[0]},${c[1]},${c[2]})` : "var(--ifc-border-strong)" } }),
    el("span.ifc-row-label", {}, el("span", { text: this.label(node) }), node.name || path ? el("small", { text: sub }) : null),
    el("span.ifc-row-actions", {},
      btn("target", this.t("tree.fit"), () => this.zoomTo(node)),
      btn("isolate", this.t("tree.isolate"), () => v.isolate(this.idsOf(node))),
      // hidden with its type: shown again from the element types panel, not here
      byType ? btn("eyeOff", this.t("tree.typeHidden", { type: prettyType(node.type) }), () => v.getExtension("ifc.modelBrowser")?.panel.show())
        : btn(hidden ? "eyeOff" : "eye", this.t(hidden ? "tree.show" : "tree.hide"), () => (hidden ? v.show(this.idsOf(node)) : v.hide(this.idsOf(node))))),
    kids ? el("span.ifc-badge", { text: fmt(kids) }) : null);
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
