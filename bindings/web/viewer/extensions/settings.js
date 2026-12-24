// ifc.settings

import { el, icon, readJSON, toHex, writeJSON } from "../core/dom.js";
import { registry } from "../core/registry.js";
import { ACCENTS } from "../core/themes.js";
import { STRINGS } from "../i18n/index.js";
import { PanelExtension } from "./extension.js";

/**
 * Theme, colours, navigation and display, saved in the browser (`persist`,
 * default true; `storageKey`). Options: `open`, `locales` (offered languages).
 */
export class SettingsExtension extends PanelExtension {
  load() {
    const v = this.viewer;
    this.key = this.options.storageKey ?? "ifcnext-viewer:settings";
    this.defaults = {
      theme: v.theme, accent: null, canvas: null, selection: null, locale: v.locale,
      zoomSpeed: v.navigation.zoomSpeed, orbitSpeed: v.navigation.orbitSpeed, invertZoom: v.navigation.invertZoom, pivot: v.navigation.pivot, orbitSelection: v.navigation.orbitSelection,
      navCube: true, stats: !!v.getExtension("ifc.stats"), units: v.showUnits, ghost: v.ghost,
    };
    // only what the user changed is saved (with "v": 2), so new defaults reach them; a save
    // of every value (before) carries the old default of `ghost` (on): it is dropped
    const saved = (this.options.persist !== false ? readJSON(this.key) : null) ?? {};
    if (!saved.v) delete saved.ghost;
    delete saved.v;
    this.values = { ...this.defaults, ...saved };
    this._panelButton("settings", { id: "settings", icon: "settings", tooltip: () => this.t("toolbar.settings"), title: () => this.t("settings.title"), height: 520 });
    this.apply(true);
    if (this.values.stats && !v.getExtension("ifc.stats")) v.loadExtension("ifc.stats").catch(() => {});
    this.listen("locale", () => this.render());
    this.listen("extension-loaded", ({ id }) => id !== this.id && this.apply(true));
    this.panel.on("show", () => this.render());
  }
  /** Change settings (same keys as `values`) and save them. `render: false`: leave the panel (a slider or colour picker is moving). */
  set(patch, { render = true } = {}) {
    Object.assign(this.values, patch);
    if (this.options.persist !== false) {
      const changed = Object.fromEntries(Object.entries(this.values).filter(([k, x]) => x !== this.defaults[k]));
      writeJSON(this.key, { v: 2, ...changed });
    }
    this.apply(false, patch);
    if (render) this.render();
    this.viewer.emit("settings", { ...this.values });
  }
  reset() {
    this.values = { ...this.defaults };
    try {
      localStorage.removeItem(this.key);
    } catch { /* no storage */ }
    this.apply(false, this.values);
    this.render();
  }
  apply(all, patch = this.values) {
    const v = this.viewer, s = this.values, has = (k) => all || k in patch;
    if (has("theme") && s.theme !== v.theme) v.setTheme(s.theme);
    if (has("accent") || has("canvas") || has("selection")) v.setTokens({ accent: s.accent, canvas: s.canvas, selection: s.selection });
    if (has("locale") && s.locale !== v.locale) v.setLocale(s.locale);
    for (const k of ["zoomSpeed", "orbitSpeed", "invertZoom", "pivot", "orbitSelection"]) if (has(k)) v.navigation[k] = s[k];
    if (has("navCube")) v.getExtension("ifc.navCube")?.setVisible(s.navCube);
    if (has("units")) v.setShowUnits(s.units);
    if (has("ghost")) v.setGhost(s.ghost);
    if (has("stats") && !all) s.stats ? v.loadExtension("ifc.stats").catch(() => {}) : v.unloadExtension("ifc.stats");
  }
  /** What the browser keeps of the models opened here, and buttons to clean it. */
  _storage() {
    const engine = this.viewer.engine, label = el("span.ifc-label", { text: "…" });
    const size = (n) => (n < 2 ** 30 ? `${(n / 2 ** 20).toFixed(n < 10 * 2 ** 20 ? 1 : 0)} MB` : `${(n / 2 ** 30).toFixed(1)} GB`);
    const show = () => engine.cacheInfo().then((c) => (label.textContent = this.t("settings.storageUsed", { used: size(c.bytes), limit: size(c.limit), models: c.models.length }))).catch(() => (label.textContent = ""));
    const button = (key, run) => el("button.ifc-btn.small.outline", { type: "button", "data-key": key, on: { click: (e) => {
      e.currentTarget.disabled = true;
      run().catch(() => {}).then(show).then(() => (e.target.closest("button").disabled = false));
    } } }, this.t(`settings.${key}`));
    show();
    return el("div.ifc-field", { style: { alignItems: "flex-start", flexDirection: "column", gap: "8px", padding: "6px 0" } }, label,
      el("div", { style: { display: "flex", gap: "8px" } }, button("storageClean", () => engine.trimCache()), button("storageClear", () => engine.clearCache({ keepOpen: true }))));
  }
  render() {
    if (!this.panel?.visible) return;
    const v = this.viewer, s = this.values, t = (k) => this.t(k);
    const seg = (key, options) => el("div.ifc-segmented", {}, ...options.map(([val, label, ic]) => el("button", {
      type: "button", "data-key": `${key}-${val}`, "aria-pressed": String(s[key] === val), on: { click: () => this.set({ [key]: val }) } }, ic ? icon(ic) : null, label)));
    const sw = (key) => el("input.ifc-switch", { type: "checkbox", "data-key": key, "aria-label": t(`settings.${key}`), checked: !!s[key], on: { change: (e) => this.set({ [key]: e.target.checked }) } });
    const range = (key, min, max) => el("input.ifc-range", { type: "range", "data-key": key, "aria-label": t(`settings.${key}`), min, max, step: 0.05, value: s[key], on: { input: (e) => this.set({ [key]: +e.target.value }, { render: false }) } });
    const color = (key, token) => el("input.ifc-color", { type: "color", "data-key": key, "aria-label": key, value: toHex(s[key] ?? v.token(token)),
      on: { input: (e) => this.set({ [key]: e.target.value }, { render: false }), change: () => this.render() } });
    const accent = s.accent ?? null;
    const swatches = el("div.ifc-swatches", {}, ...ACCENTS.map((c) => el("button.ifc-swatch", {
      type: "button", "data-key": `accent-${c}`, "aria-label": c, "aria-pressed": String(accent === c || (!accent && c === ACCENTS[0] && v.root.dataset.theme === "light")),
      style: { background: c }, on: { click: () => this.set({ accent: c }) } })), color("accent", "accent"));
    const locales = this.options.locales ?? Object.keys(STRINGS);
    this.replaceKeepingFocus(this.panel.content,
      el("div.ifc-section-title", { text: t("settings.appearance") }),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.theme") }),
        seg("theme", [["light", t("settings.light"), "sun"], ["dark", t("settings.dark"), "moon"], ["auto", t("settings.auto"), "auto"]])),
      el("div.ifc-field", { style: { alignItems: "flex-start", flexDirection: "column", gap: "8px", padding: "6px 0" } }, el("span.ifc-label", { text: t("settings.accent") }), swatches),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.background") }), color("canvas", "canvas")),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.selection") }), color("selection", "selection")),
      locales.length > 1 && el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.language") }),
        seg("locale", locales.map((l) => [l, l.toUpperCase()]))),
      el("div.ifc-section-title", { text: t("settings.navigation") }),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.zoomSpeed") }), range("zoomSpeed", 0.2, 3)),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.orbitSpeed") }), range("orbitSpeed", 0.2, 3)),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.invertZoom") }), sw("invertZoom")),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.orbitSelection") }), sw("orbitSelection")),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.pivot") }), sw("pivot")),
      el("div.ifc-section-title", { text: t("settings.display") }),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.navCube") }), sw("navCube")),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.ghost") }), sw("ghost")),
      el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.units") }), sw("units")),
      registry.has("ifc.stats") && el("div.ifc-field", {}, el("span.ifc-label", { text: t("settings.stats") }), sw("stats")),
      v.engine?.cache && v.engine.cacheInfo && el("div.ifc-section-title", { text: t("settings.storage") }),
      v.engine?.cache && v.engine.cacheInfo && this._storage(),
      el("div", { style: { marginTop: "14px" } }, el("button.ifc-btn.small.outline", { type: "button", "data-key": "reset", on: { click: () => this.reset() } }, icon("reset"), t("settings.reset"))),
    );
  }
}
