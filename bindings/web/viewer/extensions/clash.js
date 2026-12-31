// ifc.clash

import { el, fmt, icon, noFormula, prettyType } from "../core/dom.js";
import { toScene } from "../core/axes.js";
import { globalId } from "../core/models.js";
import { PanelExtension } from "./extension.js";

// a model's name as the report gives it: without .ifc / .ifc.gz / .ifczip
const stripIfc = (name) => name.replace(/\.ifc(\.gz|zip)?$/i, "");

// a model of the view as a File (the clash worker opens files): the IFC its engine read, else its source
async function fileOf(m) {
  const s = m.engine._model?.source ?? m.source;
  const name = m.name;
  if (s instanceof File) return s;
  if (s instanceof Blob) return new File([s], name);
  if (s instanceof ArrayBuffer || ArrayBuffer.isView(s)) return new File([s], name);
  const res = await fetch(new URL(String(s), globalThis.location?.href));
  if (!res.ok) throw new Error(`cannot download ${s}: HTTP ${res.status}`);
  return new File([await res.blob()], name);
}

// element types by discipline, for the quick tests (globs, case-insensitive)
const GROUPS = {
  structure: ["IFCBEAM*", "IFCCOLUMN*", "IFCSLAB*", "IFCWALL*", "IFCFOOTING", "IFCMEMBER*", "IFCPILE", "IFCPLATE*", "IFCROOF", "IFCSTAIR*", "IFCRAMP*"],
  mep: ["IFCPIPE*", "IFCDUCT*", "IFCCABLE*", "IFCFLOW*", "IFCDISTRIBUTION*", "IFCAIRTERMINAL*", "IFCLIGHTFIXTURE", "IFCSANITARYTERMINAL", "IFCVALVE", "IFCPUMP", "IFCFAN", "IFCDAMPER", "IFCENERGYCONVERSIONDEVICE", "IFCUNITARYEQUIPMENT", "IFCBOILER", "IFCCHILLER", "IFCTANK", "IFCELECTRIC*", "IFCFIRESUPPRESSIONTERMINAL", "IFCOUTLET", "IFCJUNCTIONBOX", "IFCSWITCHINGDEVICE"],
};

// the quick tests: what a click on a preset adds
const PRESETS = [
  { id: "all", kind: "hard", tolerance: 0.001 },
  { id: "structureMep", kind: "hard", tolerance: 0.001, a: GROUPS.structure, b: GROUPS.mep },
  { id: "mepClearance", kind: "clearance", tolerance: 0.05, a: GROUPS.mep, b: GROUPS.structure },
  { id: "duplicates", kind: "duplicate", tolerance: 0.001 },
];

const KINDS = ["hard", "clearance", "duplicate"];
const STATUSES = ["new", "active", "approved", "resolved"];
const COLOR_A = [239, 68, 68, 255];
const COLOR_B = [37, 99, 235, 255];
const STORE = "ifcnext.clash";
const PAGE = 200;

const store = {
  get(k, d) {
    try {
      return JSON.parse(localStorage.getItem(`${STORE}.${k}`)) ?? d;
    } catch {
      return d;
    }
  },
  set(k, v) {
    try {
      localStorage.setItem(`${STORE}.${k}`, JSON.stringify(v));
    } catch {
      // private mode or full: kept for this session only
    }
  },
};

let seq = 0;
const uid = () => `t${Date.now().toString(36)}${(seq++).toString(36)}`;

/**
 * Clash detection, as in Navisworks' Clash Detective but simpler: tests of
 * one set of elements against another (or against itself) for hard clashes,
 * clearance or duplicates, in the open model and against other IFC files.
 * The tests run in the engine's worker (the `clash` operation of the core),
 * the results list the clashes worst first; a click colours the two elements
 * (A red, B blue), flies to the clash and marks it. Each clash keeps a status
 * between runs: new, active (found before), approved (accepted, by the user)
 * or resolved (gone since the last run).
 *
 * Options: `open`, `panel`, `tests` (the tests to start with).
 * Methods: `run()`, `tests` (the list), `addTest(spec)`, `results`, `focus(i)`.
 */
export class ClashExtension extends PanelExtension {
  load() {
    const v = this.viewer;
    this.tests = this.options.tests?.map((t) => this._norm(t)) ?? store.get("tests", null)?.map((t) => this._norm(t)) ?? [this._preset("all")];
    this.others = []; // [{name, source: File}]
    this.results = null; // {report, rows, resolved}
    this.view = "tests";
    this.filter = { test: "all", status: "open", q: "" };
    this.shown = PAGE;
    this.current = -1;
    this.running = false;
    this.isolated = false;
    this.openPick = null; // "testId:a" while a type picker is open
    this._panelButton("tools", { id: "clash", icon: "clash", tooltip: () => this.t("toolbar.clash"), description: () => this.t("toolbar.clashHint"), title: () => this.t("clash.title"), width: 400, height: 660, flush: true, shortcut: "c" });
    this.panel.element.classList.add("ifc-clash");
    this._marker();
    this.render();
    // the worker opens the model while the tests are set up: the first run starts at once
    this.panel.on("show", () => {
      this.render();
      this._warm();
    });
    this.panel.on("hide", () => this._clearFocus());
    this.listen("locale", () => this.render());
    this.listen("theme", () => this._markerColor());
    this.listen("model-loaded", () => {
      this.render();
      if (this.panel.visible) this._warm();
    });
    // a model added to the view or closed: it is one of the models to check, or no longer
    this.listen("model-added", () => this.render());
    this.listen("model-removed", ({ model }) => {
      this._dropModel(stripIfc(model.name));
      this.render();
    });
    this.listen("model-unloaded", () => {
      this.results = null;
      this.current = -1;
      this._clearFocus();
      this.render();
    });
    this.addCommand("view.clash", () => this.panel.toggle(), "c");
  }

  // the worker meshes the model while the tests are set up; a line in the
  // footer says so (shown and hidden in place: a render would lose what the
  // user is typing)
  _warm() {
    const v = this.viewer;
    if (!v.model || v.loading?.active || v.engine.clashReady || !v.engine.warmClash) return;
    this.preparing = true;
    if (this.prepEl) this.prepEl.hidden = false;
    v.engine.warmClash().catch(() => {}).finally(() => {
      this.preparing = false;
      if (this.prepEl) this.prepEl.hidden = true;
    });
  }

  unload() {
    this._clearFocus();
    this.viewer.scene.remove(this.markerGroup);
    this.markerBox.geometry.dispose();
    this.markerBox.material.dispose();
    this.markerDot.geometry.dispose();
    this.markerDot.material.dispose();
    return true;
  }

  // ------------------------------------------------------------ tests

  _norm(t) {
    const side = (s) => ({ models: [].concat(s?.models ?? []), types: [].concat(s?.types ?? []), where: [].concat(s?.where ?? []) });
    return {
      id: t.id ?? uid(), on: t.on !== false, name: t.name ?? "", kind: KINDS.includes(t.kind) ? t.kind : "hard",
      tolerance: Number.isFinite(t.tolerance) ? t.tolerance : t.kind === "clearance" ? 0.05 : 0.001,
      a: side(t.a), b: t.b ? side(t.b) : null,
      ignore: { related: t.ignore?.related !== false, same: [].concat(t.ignore?.same ?? []), same_model: !!t.ignore?.same_model },
      limit: t.limit,
    };
  }

  _preset(id) {
    const p = PRESETS.find((x) => x.id === id);
    return this._norm({ name: this.t(`clash.preset.${id}`), kind: p.kind, tolerance: p.tolerance, a: { types: p.a ?? [] }, b: p.b ? { types: p.b } : null });
  }

  /** Add a test (a preset id or a spec as in the `clash` operation); returns it. */
  addTest(spec) {
    const t = typeof spec === "string" ? this._preset(spec) : this._norm(spec);
    this.tests.push(t);
    this._save();
    this.render();
    return t;
  }

  _save() {
    store.set("tests", this.tests);
  }

  // the tests as the core takes them; names made unique (statuses are kept by test name)
  _spec() {
    const seen = new Set();
    return this.tests.filter((t) => t.on).map((t, i) => {
      let name = t.name.trim() || this.t(`clash.kind.${t.kind}`);
      while (seen.has(name)) name += ` (${i + 1})`;
      seen.add(name);
      const side = (s) => ({ models: s.models, types: s.types, where: s.where });
      return { name, kind: t.kind, tolerance: t.tolerance, a: side(t.a), b: t.b ? side(t.b) : null, ignore: t.ignore, ...(t.limit ? { limit: t.limit } : {}) };
    });
  }

  get modelName() {
    return stripIfc(this.viewer.modelName ?? "") || "model";
  }

  // the other models of the view (viewer.add): checked with the first, and drawn
  _viewModels() {
    return this.viewer.models.filter((m) => m.index > 0 && m.ready).map((m) => ({ name: stripIfc(m.name), index: m.index, entry: m }));
  }

  // every model a test can point at besides the first: those of the view, then the files added here
  _otherNames() {
    return [...this._viewModels().map((m) => m.name), ...this.others.map((o) => o.name)];
  }

  // the models of the view as the clash worker takes them: a File each (read once)
  async _viewSources() {
    const out = [];
    for (const m of this._viewModels()) {
      m.entry.clashFile ??= await fileOf(m.entry);
      out.push({ name: m.name, source: m.entry.clashFile });
    }
    return out;
  }

  // the viewer's id of an element of the report, when its model is drawn (null for a file added here only)
  _idOf(it) {
    if (!it) return null;
    if (it.model === this.modelName) return it.id;
    const m = this._viewModels().find((x) => x.name === it.model);
    return m ? globalId(m.index, it.id) : null;
  }

  /** Run the tests that are on; resolves with the report. */
  async run() {
    const v = this.viewer, tests = this._spec();
    if (!v.model || this.running || !tests.length) return null;
    this.running = true;
    this.error = null;
    this.render();
    const t0 = performance.now();
    try {
      const others = [...(await this._viewSources()), ...this.others];
      const report = await v.engine.clash(tests, { name: this.modelName, others });
      report.wallMs = performance.now() - t0;
      this._take(report);
      this.view = "results";
      v.emit("clash", { report });
      return report;
    } catch (e) {
      this.error = this.viewer.errorText(e);
      return null;
    } finally {
      this.running = false;
      this.render();
    }
  }

  // the report as rows, with statuses from the last run
  _take(report) {
    const key = `status.${this.modelName}`;
    const before = store.get(key, {});
    const now = {};
    const rows = [];
    report.tests.forEach((t, ti) => {
      for (const c of t.clashes) {
        const k = `${t.test.name}|${c.key}`, was = before[k];
        const status = was?.s === "approved" ? "approved" : was && was.s !== "resolved" ? "active" : "new";
        rows.push({ ...c, test: t.test.name, kind: t.test.kind, ti, k, status });
        now[k] = { s: status, a: label(c.a), b: label(c.b), d: c.distance };
      }
    });
    // what was there and is not any more, in the tests that ran
    const ran = new Set(report.tests.map((t) => t.test.name));
    const resolved = [];
    for (const [k, was] of Object.entries(before)) {
      const test = k.slice(0, k.indexOf("|"));
      if (now[k] || !ran.has(test) || was.s === "resolved") continue;
      resolved.push({ k, test, status: "resolved", a: was.a, b: was.b, distance: was.d });
      now[k] = { ...was, s: "resolved" };
    }
    store.set(key, now);
    this.results = { report, rows, resolved };
    this.current = -1;
    this.shown = PAGE;
    this.filter.test = "all";
  }

  _setStatus(row, status) {
    row.status = status;
    const key = `status.${this.modelName}`, all = store.get(key, {});
    if (all[row.k]) all[row.k].s = status;
    store.set(key, all);
    this.render();
  }

  // ------------------------------------------------------------ focus in the view

  _marker() {
    const THREE = this.viewer.THREE;
    this.markerGroup = new THREE.Group();
    this.markerGroup.visible = false;
    this.markerGroup.renderOrder = 20;
    this.markerBox = new THREE.LineSegments(new THREE.EdgesGeometry(new THREE.BoxGeometry(1, 1, 1)), new THREE.LineBasicMaterial({ color: 0xf59e0b, depthTest: false, transparent: true }));
    this.markerDot = new THREE.Mesh(new THREE.SphereGeometry(1, 20, 14), new THREE.MeshBasicMaterial({ color: 0xf59e0b, depthTest: false, transparent: true, opacity: 0.85 }));
    this.markerBox.renderOrder = this.markerDot.renderOrder = 20;
    this.markerGroup.add(this.markerBox, this.markerDot);
    this.viewer.scene.add(this.markerGroup);
  }

  _markerColor() {
    const c = this.viewer.token("warning") || "#f59e0b";
    this.markerBox.material.color.set(c);
    this.markerDot.material.color.set(c);
    this.viewer.invalidate();
  }

  // a point of the report (metres, model axes) in the scene
  _toScene(p) {
    const THREE = this.viewer.THREE, o = this.viewer.model?.manifest?.info?.offset ?? [0, 0, 0];
    return toScene(new THREE.Vector3(p[0], p[1], p[2])).sub(new THREE.Vector3(o[0], o[1], o[2]));
  }

  /** Show clash `i` of the filtered list: colour its elements, fly to it, mark it. */
  focus(i, { fly = true } = {}) {
    const rows = this._rows(), r = rows[i];
    if (!r) return;
    this.current = i;
    const v = this.viewer, THREE = v.THREE;
    this._highlight(r);
    if (r.box) {
      const box = new THREE.Box3().setFromPoints([this._toScene(r.box[0]), this._toScene(r.box[1])]);
      const size = box.getSize(new THREE.Vector3()), c = box.getCenter(new THREE.Vector3());
      const r0 = Math.max(size.length() / 2, 0.15);
      this.markerBox.position.copy(c);
      this.markerBox.scale.set(Math.max(size.x, 0.02), Math.max(size.y, 0.02), Math.max(size.z, 0.02));
      this.markerDot.position.copy(this._toScene(r.point));
      this.markerDot.scale.setScalar(Math.min(Math.max(r0 * 0.08, 0.03), 0.25));
      this.markerGroup.visible = true;
      this._markerColor();
      if (fly) {
        // the clash and a little of what is around it
        const view = box.clone().expandByScalar(Math.max(r0 * 1.5, 1.2));
        v.fit({ box: view });
      }
    } else this.markerGroup.visible = false;
    v.invalidate();
    this._renderResults();
    this.list?.querySelector(`[data-i="${i}"]`)?.scrollIntoView({ block: "nearest" });
  }

  _highlight(r) {
    const v = this.viewer;
    // the elements of models in the view (the first, or one added to it)
    const [ia, ib] = [this._idOf(r.a), this._idOf(r.b)];
    const ids = [ia, ib].filter((id) => id != null);
    // both elements are described in the panel: the properties panel stays as it is
    const props = v.getExtension("ifc.properties"), auto = props?.options.autoOpen;
    if (props) props.options.autoOpen = false;
    v.select(ids.length ? ids : null);
    if (props) props.options.autoOpen = auto;
    const m = v.model;
    if (m) {
      if (ia != null) m.highlight(m.handlesOf([ia]), COLOR_A);
      if (ib != null) m.highlight(m.handlesOf([ib]), COLOR_B);
      m.dirty = true;
    }
    if (this.isolated) v.isolate(ids);
  }

  _clearFocus() {
    this.markerGroup.visible = false;
    if (this.isolated) {
      this.isolated = false;
      this.viewer.showAll();
    }
    this.viewer.invalidate();
  }

  _toggleIsolate() {
    this.isolated = !this.isolated;
    const r = this._rows()[this.current];
    if (this.isolated && r) this._highlight(r);
    else if (!this.isolated) {
      this.viewer.showAll();
      if (r) this._highlight(r);
    }
    this._renderResults();
  }

  // ------------------------------------------------------------ drawing

  render() {
    if (!this.panel.visible) return;
    const v = this.viewer;
    this.panel.setSubtitle(this.results ? this.t("clash.subtitle", { n: fmt(this.results.rows.length) }) : null);
    const tabs = el("div.ifc-clash-tabs", { role: "tablist" },
      ...["tests", "results"].map((k) => el("button", {
        type: "button", role: "tab", "data-key": `tab-${k}`, "aria-selected": String(this.view === k),
        on: { click: () => { this.view = k; this.render(); } },
      }, this.t(`clash.tab.${k}`), k === "results" && this.results ? el("span.ifc-badge", { text: fmt(this._openCount()) }) : null)));
    const body = !v.model ? el("div.ifc-empty", {}, icon("clash"), this.t("clash.empty"))
      : this.view === "tests" ? this._testsView() : this._resultsView();
    this.replaceKeepingFocus(this.panel.content, tabs, body);
  }

  _openCount() {
    return this.results ? this.results.rows.filter((r) => r.status === "new" || r.status === "active").length : 0;
  }

  _testsView() {
    const presets = el("div.ifc-clash-presets", {},
      el("span.ifc-clash-hint", { text: this.t("clash.add") }),
      ...PRESETS.map((p) => el("button.ifc-chip", { type: "button", "data-key": `preset-${p.id}`, on: { click: () => this.addTest(p.id) } }, icon("plus"), this.t(`clash.preset.${p.id}`))));
    const cards = this.tests.length ? this.tests.map((t) => this._card(t)) : [el("div.ifc-empty.small", { text: this.t("clash.noTests") })];
    const on = this.tests.filter((t) => t.on).length;
    const run = el("button.ifc-btn.primary.ifc-clash-run", {
      type: "button", "data-key": "run", disabled: this.running || !on,
      on: { click: () => this.run() },
    }, this.running ? el("span.ifc-spinner.small") : icon("play"), this.running ? this.t("clash.running") : this.t(on === 1 ? "clash.run1" : "clash.run", { n: on }));
    return el("div.ifc-clash-view", {},
      el("div.ifc-clash-scroll", {}, presets, ...cards, this._othersBlock()),
      el("div.ifc-clash-foot", {},
        this.error ? el("div.ifc-clash-error", { role: "alert" }, icon("info"), this.error) : null,
        (this.prepEl = el("div.ifc-clash-prep", { hidden: !this.preparing || this.running, role: "status" }, el("span.ifc-spinner.small"), this.t("clash.preparing"))),
        el("div.ifc-clash-foot-row", {}, run,
          el("button.ifc-btn.small.icon", { type: "button", "data-key": "export-tests", "aria-label": this.t("clash.saveTests"), "data-tip": this.t("clash.saveTests"), on: { click: () => this._download("clash-tests.json", JSON.stringify({ tests: this._spec() }, null, 2), "application/json") } }, icon("download")),
          el("button.ifc-btn.small.icon", { type: "button", "data-key": "import-tests", "aria-label": this.t("clash.loadTests"), "data-tip": this.t("clash.loadTests"), on: { click: () => this._importTests() } }, icon("file")))));
  }

  _card(t) {
    const set = (patch) => {
      Object.assign(t, patch);
      this._save();
      this.render();
    };
    const kinds = el("div.ifc-segmented", { role: "group", "aria-label": this.t("clash.kind") },
      ...KINDS.map((k) => el("button", {
        type: "button", "data-key": `${t.id}-kind-${k}`, "aria-pressed": String(t.kind === k), "data-tip": this.t(`clash.kindHint.${k}`),
        on: { click: () => set({ kind: k, tolerance: k === "clearance" && t.kind !== "clearance" ? 0.05 : k !== "clearance" && t.kind === "clearance" ? 0.001 : t.tolerance }) },
      }, this.t(`clash.kind.${k}`))));
    const tol = el("input.ifc-input.ifc-clash-tol", {
      type: "number", min: "0", step: t.kind === "clearance" ? "5" : "1", value: String(Math.round(t.tolerance * 1e4) / 10), "data-key": `${t.id}-tol`,
      "aria-label": this.t(`clash.tol.${t.kind}`),
      on: { change: (e) => { const mm = parseFloat(e.target.value); if (Number.isFinite(mm) && mm >= 0) set({ tolerance: mm / 1000 }); } },
    });
    const ignore = [
      ["related", t.ignore.related, (on) => ({ ...t.ignore, related: on })],
      ["storey", t.ignore.same.includes("storey"), (on) => ({ ...t.ignore, same: on ? [...t.ignore.same, "storey"] : t.ignore.same.filter((f) => f !== "storey") })],
      this._otherNames().length ? ["sameModel", t.ignore.same_model, (on) => ({ ...t.ignore, same_model: on })] : null,
    ].filter(Boolean).map(([k, on, next]) => el("label.ifc-check", {},
      el("input", { type: "checkbox", checked: on, "data-key": `${t.id}-ig-${k}`, on: { change: (e) => set({ ignore: next(e.target.checked) }) } }),
      el("span", { text: this.t(`clash.ignore.${k}`) })));
    return el(`section.ifc-clash-card${t.on ? "" : ".off"}`, { "data-test": t.id },
      el("div.ifc-clash-card-head", {},
        el("input.ifc-switch", { type: "checkbox", checked: t.on, "data-key": `${t.id}-on`, "aria-label": this.t("clash.enabled"), on: { change: (e) => set({ on: e.target.checked }) } }),
        el("input.ifc-input.ifc-clash-name", { value: t.name, placeholder: this.t(`clash.kind.${t.kind}`), "data-key": `${t.id}-name`, "aria-label": this.t("clash.name"), on: { change: (e) => set({ name: e.target.value }) } }),
        el("button.ifc-btn.small.icon", { type: "button", "data-key": `${t.id}-copy`, "aria-label": this.t("clash.duplicateTest"), "data-tip": this.t("clash.duplicateTest"), on: { click: () => { this.tests.splice(this.tests.indexOf(t) + 1, 0, this._norm({ ...structuredClone(t), id: undefined })); this._save(); this.render(); } } }, icon("copy")),
        el("button.ifc-btn.small.icon", { type: "button", "data-key": `${t.id}-del`, "aria-label": this.t("clash.remove"), "data-tip": this.t("clash.remove"), on: { click: () => { this.tests = this.tests.filter((x) => x !== t); this._save(); this.render(); } } }, icon("trash"))),
      el("div.ifc-clash-row", {}, kinds, el("label.ifc-clash-tolbox", {}, el("span", { text: this.t(`clash.tol.${t.kind}`) }), tol, el("span.ifc-clash-unit", { text: "mm" }))),
      this._side(t, "a"),
      this._side(t, "b"),
      el("div.ifc-clash-ignore", {}, el("span.ifc-clash-hint", { text: this.t("clash.ignore") }), ...ignore));
  }

  // one side of a test: which models, which types
  _side(t, k) {
    const s = t[k], same = k === "b" && !s;
    const set = (next) => {
      t[k] = next;
      this._save();
      this.render();
    };
    const summary = same ? this.t("clash.sameAsA") : s.types.length ? s.types.map((x) => prettyType(x.replace(/\*$/, "")) + (x.endsWith("*") ? "…" : "")).slice(0, 3).join(", ") + (s.types.length > 3 ? ` +${s.types.length - 3}` : "") : this.t("clash.allElements");
    const pickKey = `${t.id}:${k}`, open = this.openPick === pickKey;
    const head = el("button.ifc-clash-side-btn", {
      type: "button", "data-key": `${t.id}-${k}-pick`, "aria-expanded": String(open),
      on: { click: () => { this.openPick = open ? null : pickKey; this.render(); } },
    }, el(`span.ifc-clash-tag.${k}`, { text: k.toUpperCase() }), el("span.ifc-clash-side-text", { text: summary }), icon("caretDown"));
    const models = this._otherNames().length && !same ? el("select.ifc-input.ifc-clash-models", {
      "data-key": `${t.id}-${k}-models`, "aria-label": this.t("clash.models"),
      on: { change: (e) => set({ ...s, models: e.target.value ? [e.target.value] : [] }) },
    }, el("option", { value: "", text: this.t("clash.anyModel") }),
    ...[this.modelName, ...this._otherNames()].map((n) => el("option", { value: n, text: n, selected: s.models[0] === n }))) : null;
    return el("div.ifc-clash-side", {}, el("div.ifc-clash-side-head", {}, el("span.ifc-clash-hint", { text: this.t(`clash.side.${k}`) }), head, models), open ? this._picker(t, k) : null);
  }

  // the type list of a side: the model's types, checked or not, and any glob typed in
  _picker(t, k) {
    const s = t[k] ?? { models: [], types: [], where: [] };
    const chosen = new Set(s.types.map((x) => x.toUpperCase()));
    const set = (types) => {
      t[k] = { ...s, types };
      this._save();
      this.render();
    };
    const q = (this._pickQ ??= "");
    const all = this.viewer.types().map(([ty, n]) => [ty, n]);
    const globs = s.types.filter((x) => !all.some(([ty]) => ty === x.toUpperCase()));
    const rows = all.filter(([ty]) => !q || prettyType(ty).toLowerCase().includes(q.toLowerCase()) || ty.toLowerCase().includes(q.toLowerCase()));
    const search = el("input.ifc-input", {
      type: "search", value: q, placeholder: this.t("clash.typeSearch"), "data-key": `${t.id}-${k}-q`,
      on: {
        input: (e) => { this._pickQ = e.target.value; this.render(); },
        keydown: (e) => {
          if (e.key !== "Enter" || !e.target.value.trim()) return;
          const g = e.target.value.trim().toUpperCase().replace(/^IFC/, "IFC");
          this._pickQ = "";
          set([...new Set([...s.types, g.startsWith("IFC") ? g : `IFC${g}`])]);
        },
      },
    });
    return el("div.ifc-clash-pick", {},
      el("div.ifc-clash-pick-bar", {}, search,
        k === "b" ? el("button.ifc-btn.small", { type: "button", "data-key": `${t.id}-b-same`, on: { click: () => { t.b = null; this.openPick = null; this._save(); this.render(); } } }, this.t("clash.sameAsA")) : null,
        el("button.ifc-btn.small", { type: "button", "data-key": `${t.id}-${k}-all`, on: { click: () => set([]) } }, this.t("clash.allElements"))),
      el("ul.ifc-clash-types", { role: "listbox", "aria-multiselectable": "true" },
        ...globs.map((g) => el("li", {}, el("label.ifc-check", {}, el("input", { type: "checkbox", checked: true, on: { change: () => set(s.types.filter((x) => x !== g)) } }), el("code", { text: g })))),
        ...rows.map(([ty, n]) => el("li", {}, el("label.ifc-check", {},
          el("input", { type: "checkbox", checked: chosen.has(ty), "data-key": `${t.id}-${k}-${ty}`, on: { change: (e) => set(e.target.checked ? [...s.types, ty] : s.types.filter((x) => x.toUpperCase() !== ty)) } }),
          el("span", { text: prettyType(ty) }), el("span.ifc-badge", { text: fmt(n) }))))),
      el("div.ifc-clash-hint.small", { text: this.t("clash.typeGlob") }));
  }

  _othersBlock() {
    const add = el("input", { type: "file", accept: ".ifc,.ifczip,.gz", multiple: true, hidden: true, on: { change: (e) => this._addOthers(e.target.files) } });
    return el("section.ifc-clash-others", {},
      el("div.ifc-clash-side-head", {}, el("span.ifc-clash-hint", { text: this.t("clash.others") }),
        el("button.ifc-btn.small", { type: "button", "data-key": "add-model", on: { click: () => add.click() } }, icon("plus"), this.t("clash.addModel")), add),
      this._otherNames().length ? el("ul.ifc-clash-model-list", {},
        // the models of the view: checked as they are, closed from the models panel
        ...this._viewModels().map((m) => el("li", { title: this.t("clash.inViewHint") }, icon("layers"), el("span", { text: m.name }), el("span.ifc-badge", { text: this.t("clash.inView") }))),
        ...this.others.map((o) => el("li", {}, icon("file"), el("span", { text: o.name }), el("span.ifc-badge", { text: `${(o.source.size / 1e6).toFixed(1)} MB` }),
        el("button.ifc-btn.tiny.icon", { type: "button", "aria-label": this.t("clash.remove"), on: { click: () => { this.others = this.others.filter((x) => x !== o); this._dropModel(o.name); this.render(); } } }, icon("close")))))
        : el("p.ifc-clash-hint.small", { text: this.t("clash.othersHint") }));
  }

  _addOthers(files) {
    for (const f of files) {
      let name = f.name.replace(/\.(ifc|ifczip|ifc\.gz|gz)$/i, "");
      while (name === this.modelName || this._otherNames().includes(name)) name += "'";
      this.others.push({ name, source: f });
    }
    this.render();
  }

  // a model removed: tests that pointed at it check any model again
  _dropModel(name) {
    for (const t of this.tests) for (const s of [t.a, t.b]) if (s) s.models = s.models.filter((m) => m !== name);
    this._save();
  }

  _importTests() {
    const f = el("input", { type: "file", accept: ".json,application/json" });
    f.addEventListener("change", async () => {
      try {
        const j = JSON.parse(await f.files[0].text());
        const list = Array.isArray(j) ? j : j.tests ?? [j];
        this.tests = list.map((t) => this._norm(t));
        this._save();
        this.render();
      } catch (e) {
        this.viewer.toast(this.t("clash.badFile", { message: e instanceof SyntaxError ? this.t("error.tests") : this.viewer.errorText(e) }), { kind: "error" });
      }
    });
    f.click();
  }

  // ------------------------------------------------------------ results

  _rows() {
    if (!this.results) return [];
    const { rows, resolved } = this.results, f = this.filter, q = f.q.trim().toLowerCase();
    const list = f.status === "resolved" ? resolved : rows.filter((r) => f.status === "all" || (f.status === "open" ? r.status === "new" || r.status === "active" : r.status === f.status));
    return list.filter((r) => (f.test === "all" || r.test === f.test) && (!q || `${label(r.a)} ${label(r.b)} ${r.a?.storey ?? ""}`.toLowerCase().includes(q)));
  }

  _resultsView() {
    if (!this.results) {
      return el("div.ifc-empty", {}, icon("clash"), this.t("clash.noResults"),
        el("button.ifc-btn.primary", { type: "button", "data-key": "run-empty", disabled: this.running, on: { click: () => this.run() } }, icon("play"), this.t(this.tests.filter((t) => t.on).length === 1 ? "clash.run1" : "clash.run", { n: this.tests.filter((t) => t.on).length })));
    }
    const { report, rows, resolved } = this.results;
    const summary = el("div.ifc-clash-summary", {},
      ...report.tests.map((t) => el(`button.ifc-clash-stat${this.filter.test === t.test.name ? ".on" : ""}`, {
        type: "button", "data-key": `stat-${t.test.name}`, "aria-pressed": String(this.filter.test === t.test.name),
        on: { click: () => { this.filter.test = this.filter.test === t.test.name ? "all" : t.test.name; this.shown = PAGE; this.current = -1; this.render(); } },
      }, el("b", { text: fmt(t.count) }), el("span", { text: t.test.name }), el("small", { text: `${this.t(`clash.kind.${t.test.kind}`)} · ${fmtMs(t.ms)}` }))));
    const count = (s) => (s === "resolved" ? resolved.length : s === "open" ? rows.filter((r) => r.status === "new" || r.status === "active").length : s === "all" ? rows.length : rows.filter((r) => r.status === s).length);
    const statuses = el("div.ifc-segmented.ifc-clash-status", { role: "group", "aria-label": this.t("clash.status") },
      ...["open", "approved", "resolved", "all"].map((s) => el("button", {
        type: "button", "data-key": `status-${s}`, "aria-pressed": String(this.filter.status === s),
        on: { click: () => { this.filter.status = s; this.shown = PAGE; this.current = -1; this.render(); } },
      }, this.t(`clash.status.${s}`), el("span.ifc-clash-n", { text: fmt(count(s)) }))));
    const search = el("div.ifc-search", {}, icon("search"), el("input.ifc-input", {
      type: "search", value: this.filter.q, placeholder: this.t("clash.search"), "data-key": "q",
      on: { input: (e) => { this.filter.q = e.target.value; this.shown = PAGE; this.current = -1; this._renderResults(); } },
    }));
    this.list = el("ol.ifc-clash-list", { role: "listbox", tabindex: "0", "aria-label": this.t("clash.title"), on: { keydown: (e) => this._key(e) } });
    this.info = el("div.ifc-clash-info");
    const meta = this.t("clash.meta", { elements: fmt(report.elements), triangles: fmt(report.triangles), ms: fmtMs(report.wallMs ?? report.mesh_ms) });
    const tool = (key, ic, tip, onClick, extra = {}) => el("button.ifc-btn.small.icon", { type: "button", "data-key": key, "aria-label": tip, "data-tip": tip, on: { click: onClick }, ...extra }, ic);
    const tools = el("div.ifc-clash-tools", {}, search,
      tool("isolate", icon("isolate"), this.t("clash.isolate"), () => this._toggleIsolate(), { "aria-pressed": String(this.isolated) }),
      tool("rerun", this.running ? el("span.ifc-spinner.small") : icon("reset"), this.t("clash.rerun"), () => this.run(), { disabled: this.running }),
      tool("csv", icon("download"), this.t("clash.csv"), () => this._exportCsv()));
    const view = el("div.ifc-clash-view", {},
      el("div.ifc-clash-results-head", {}, summary, statuses, tools, el("div.ifc-clash-meta", { text: meta })),
      this.list, this.info,
      report.errors?.length ? el("div.ifc-clash-hint.small.warn", { text: this.t("clash.errors", { n: fmt(report.errors.length) }) }) : null);
    this._renderResults();
    return view;
  }

  _renderResults() {
    if (!this.list) return;
    const rows = this._rows(), shown = rows.slice(0, this.shown);
    const items = shown.map((r, i) => {
      const d = r.distance, sev = r.status === "resolved" ? "done" : d < -0.05 ? "high" : d < -0.01 ? "mid" : "low";
      const approve = r.status !== "resolved" ? el("button.ifc-btn.tiny.icon.ifc-clash-approve", {
        type: "button", "aria-pressed": String(r.status === "approved"), "aria-label": this.t(r.status === "approved" ? "clash.unapprove" : "clash.approve"), "data-tip": this.t(r.status === "approved" ? "clash.unapprove" : "clash.approve"),
        on: { click: (e) => { e.stopPropagation(); this._setStatus(r, r.status === "approved" ? "active" : "approved"); } },
      }, icon("check")) : null;
      return el(`li.ifc-clash-item.${r.status}`, {
        role: "option", "data-i": String(i), "aria-selected": String(i === this.current),
        on: { click: () => r.status !== "resolved" && this.focus(i) },
      },
      el(`span.ifc-clash-sev.${sev}`, { text: fmtDist(d, r.kind) }),
      el("span.ifc-clash-pair", {}, elLine("a", r.a), elLine("b", r.b)),
      el("span.ifc-clash-side", {}, el(`span.ifc-clash-pill.${r.status}`, { text: this.t(`clash.status.${r.status}`) }), approve));
    });
    if (!rows.length) items.push(el("li.ifc-empty.small", { text: this.t(this.results.rows.length ? "clash.noneMatch" : "clash.none") }));
    if (rows.length > shown.length) {
      items.push(el("li.ifc-clash-more", {}, el("button.ifc-btn.small", { type: "button", on: { click: () => { this.shown += PAGE; this._renderResults(); } } }, this.t("clash.more", { n: fmt(rows.length - shown.length) }))));
    }
    this.list.replaceChildren(...items);
    const r = rows[this.current];
    this.info.replaceChildren(...(r ? this._detail(r) : [el("span.ifc-clash-hint", { text: this.t("clash.pick") })]));
  }

  _detail(r) {
    const line = (k, it) => it && el("div.ifc-clash-detail", {}, el(`span.ifc-clash-tag.${k}`, { text: k.toUpperCase() }),
      el("span", {}, el("b", { text: it.name || this.t("props.noName") }), el("small", { text: ` ${prettyType(it.type)} · #${it.id}${it.storey ? ` · ${it.storey}` : ""}${this.results.report.models.length > 1 ? ` · ${it.model}` : ""}` })));
    const nav = el("span.ifc-clash-nav", {},
      el("button.ifc-btn.tiny.icon", { type: "button", "aria-label": this.t("clash.prev"), "data-tip": this.t("clash.prev"), disabled: this.current <= 0, on: { click: () => this.focus(this.current - 1) } }, icon("chevronUp")),
      el("span", { text: `${this.current + 1} / ${fmt(this._rows().length)}` }),
      el("button.ifc-btn.tiny.icon", { type: "button", "aria-label": this.t("clash.next"), "data-tip": this.t("clash.next"), disabled: this.current >= this._rows().length - 1, on: { click: () => this.focus(this.current + 1) } }, icon("chevronDown")));
    return [el("div.ifc-clash-detail-head", {}, el("b", { text: `${r.test} · ${fmtDist(r.distance, r.kind, true)}` }), nav), line("a", r.a), line("b", r.b)];
  }

  _key(e) {
    const n = this._rows().length;
    if (!n) return;
    const step = { ArrowDown: 1, ArrowUp: -1, PageDown: 10, PageUp: -10 }[e.key];
    if (step) {
      e.preventDefault();
      const i = Math.max(0, Math.min(n - 1, (this.current < 0 ? -1 : this.current) + step));
      if (i >= this.shown) this.shown = i + PAGE;
      this.focus(i);
    } else if (e.key === " " && this.current >= 0) {
      e.preventDefault();
      const r = this._rows()[this.current];
      if (r.status !== "resolved") this._setStatus(r, r.status === "approved" ? "active" : "approved");
    }
  }

  _exportCsv() {
    // numbers as they are; text never run as a formula, quoted where needed
    const q = (v) => {
      const s = typeof v === "number" ? String(v) : noFormula(String(v ?? ""));
      return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
    };
    const head = "test,status,distance_m,a_model,a_id,a_guid,a_type,a_name,a_level,b_model,b_id,b_guid,b_type,b_name,b_level,x,y,z";
    const it = (x) => (typeof x === "object" && x ? [x.model, x.id, x.guid, x.type, x.name, x.storey] : ["", "", "", "", x ?? "", ""]).map(q).join(",");
    const lines = [...this.results.rows, ...this.results.resolved].map((r) => [q(r.test), q(r.status), q(r.distance ?? ""), it(r.a), it(r.b), ...(r.point ?? ["", "", ""]).map(q)].join(","));
    this._download(`${this.modelName}-clashes.csv`, [head, ...lines].join("\n"), "text/csv");
  }

  _download(name, text, type) {
    const a = el("a", { href: URL.createObjectURL(new Blob([text], { type })), download: name });
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  }
}

/** One element of a clash row: its name, then its type, faint. */
function elLine(k, it) {
  if (!it || typeof it === "string") return el("span.ifc-clash-el", {}, el(`i.${k}`), el("span", { text: it ?? "" }));
  const type = prettyType(it.type).replace(/^Ifc/, "");
  return el("span.ifc-clash-el", { title: `${it.name} · ${prettyType(it.type)} #${it.id}` }, el(`i.${k}`),
    el("span", {}, it.name || `#${it.id}`, el("small", { text: ` ${type}` })));
}

/** An element of the report as a short line (resolved rows keep a string). */
function label(it) {
  if (!it || typeof it === "string") return it ?? "";
  return `${it.name || `#${it.id}`} (${prettyType(it.type).replace(/^Ifc/, "")})`;
}

function fmtMs(ms) {
  return ms >= 1000 ? `${(ms / 1000).toFixed(1)} s` : `${Math.round(ms)} ms`;
}

/** A clash distance for people: "−120 mm" deep, "35 mm" apart, "−0.3 mm" when that is all, "=" for duplicates. */
export function fmtDist(d, kind, long = false) {
  if (d == null) return "–";
  if (kind === "duplicate") return long ? "duplicate" : "=";
  const mm = Math.abs(d) * 1000;
  // less than a millimetre keeps a decimal, else a clash would read "−0 mm"
  if (mm > 0 && mm < 0.05) return "<0.1 mm";
  const v = mm >= 999.5 ? `${Math.abs(d).toFixed(2)} m` : mm > 0 && mm < 0.95 ? `${mm.toFixed(1)} mm` : `${Math.round(mm)} mm`;
  return d < 0 ? `−${v}` : v;
}
