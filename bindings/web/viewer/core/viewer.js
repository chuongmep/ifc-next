// The Viewer: canvas, camera, model, selection, commands, loading state and
// events. The UI parts and the extensions hang off it.

import { IfcTileScene, fitClipPlanes } from "../../ifcnext-three.js";
import { IfcEngine } from "../../ifcnext-worker.js";
import { STRINGS } from "../i18n/index.js";
import { ContextMenu } from "../ui/context-menu.js";
import { Toolbar } from "../ui/toolbar.js";
import { Tooltip, shortcutKeys } from "../ui/tooltip.js";
import { DEFAULTS } from "./defaults.js";
import { cssColor, el, fmt, formatValue, icon, kebab, loadCss, modelName, normalizeShortcut, pct, prettyType } from "./dom.js";
import { Emitter } from "./emitter.js";
import { installConsole } from "./console.js";
import { ModelData, federateChunk, federateMeta, localId, modelIndex } from "./models.js";
import { ICONS } from "./icons.js";
import { Navigation } from "./navigation.js";
import { registry } from "./registry.js";
import { ACCENTS, THEMES } from "./themes.js";
import { VIEWS } from "./views.js";

export class Viewer extends Emitter {
  /** The icons (name -> SVG inner markup); add or replace any before creating a viewer. */
  static icons = ICONS;
  /** Texts per locale; add a locale with `Viewer.strings.de = {...}`. Missing keys fall back to English. */
  static strings = STRINGS;
  /** Named themes for `setTheme(name)`; add yours with `Viewer.defineTheme`. */
  static themes = THEMES;
  static accents = ACCENTS;
  static defaults = DEFAULTS;

  /** Make extension class `cls` loadable as `id` by every viewer. */
  static registerExtension(id, cls) {
    registry.set(id, cls);
  }
  static unregisterExtension(id) {
    registry.delete(id);
  }
  /** The registered extension ids. */
  static get extensions() {
    return [...registry.keys()];
  }
  /** A theme: `base` ("light" or "dark") plus token overrides, e.g. `{accent: "#2563eb", radius: "4px"}`. */
  static defineTheme(name, { base = "light", tokens = {} } = {}) {
    THEMES[name] = { base, tokens };
  }

  /**
   * Create a viewer in `container` (an element or a selector): loads the
   * styles, starts the engine (workers) and loads the extensions. Options are
   * listed in `Viewer.defaults`; also `three` (the three.js module), `engine`
   * (an IfcEngine to share), `engineOptions` and `renderer` (WebGLRenderer options).
   */
  static async create(container, options = {}) {
    const three = options.three ?? (await import("three"));
    if (options.css !== false) await loadCss(options.css === true || options.css == null ? new URL("../../ifcnext-viewer.css", import.meta.url) : options.css);
    const engine = options.engine ?? (await IfcEngine.create(options.engineOptions));
    const viewer = new Viewer(container, { ...options, three, engine, _ownEngine: !options.engine });
    await viewer._loadExtensions();
    // console commands (window.ifc): true, or the name of the global
    const name = options.console ?? DEFAULTS.console;
    if (name) viewer.console = installConsole(viewer, typeof name === "string" ? name : "ifc");
    return viewer;
  }

  constructor(container, options = {}) {
    super();
    const o = (this.options = {
      ...DEFAULTS, ...options,
      navigation: { ...DEFAULTS.navigation, ...options.navigation },
      shortcuts: { ...DEFAULTS.shortcuts, ...options.shortcuts },
    });
    const THREE = (this.THREE = o.three);
    if (!THREE) throw new Error("ifcnext viewer: pass options.three or use Viewer.create");
    this.engine = o.engine;
    this.container = typeof container === "string" ? document.querySelector(container) : container;
    if (!this.container) throw new Error("ifcnext viewer: no container");
    this.locale = o.locale;
    this.showUnits = o.units !== false;
    this.ghost = o.ghost === true;
    this.extensionsLoaded = new Map();
    this.commands = new Map();
    this.panels = new Map();
    this._clips = new Map();
    this.selection = [];
    this.model = null;
    /** The models open, the first one (`load`) then those added (`add`): `{index, name, engine, visible, ready, ...}`. */
    this.models = [];
    /** Queries over every model open (`elements`, `group`, `tree`, `info`, `units`, `properties`): see ModelData. */
    this.data = new ModelData(this);
    this.info = {};
    this.loading = { active: false, phase: null, fraction: 0 };
    this._opening = 0;

    // IFC colours are plain RGB: shown as they are
    THREE.ColorManagement.enabled = false;

    // DOM: one root, the canvas and the overlay layers
    this.root = el("div.ifc-viewer", { tabindex: "-1", "data-theme": "light", "data-tool": "orbit" });
    this.renderer = new THREE.WebGLRenderer({ antialias: true, logarithmicDepthBuffer: true, ...o.renderer });
    this.renderer.outputColorSpace = THREE.LinearSRGBColorSpace;
    this.renderer.setPixelRatio(Math.min(globalThis.devicePixelRatio ?? 1, o.maxPixelRatio));
    this.canvas = this.renderer.domElement;
    this.canvas.classList.add("ifc-canvas");
    this.canvas.setAttribute("aria-label", this.t("a11y.view"));
    this.layers = {
      panels: el("div.ifc-panels"),
      progress: el("div.ifc-progress", {}, el("i")),
      splash: el("div.ifc-splash", { role: "status", "aria-live": "polite" }),
      status: el("div.ifc-status.ifc-surface", { role: "status", "aria-live": "polite" }),
      toasts: el("div.ifc-toasts"),
    };
    this.root.append(this.canvas, this.layers.panels, this.layers.progress, this.layers.splash, this.layers.status, this.layers.toasts);
    this.container.append(this.root);

    // 3D
    this.scene = new THREE.Scene();
    this.scene.background = new THREE.Color("#eef1f0");
    this.lights = {
      hemi: new THREE.HemisphereLight(0xffffff, 0x8a8f8c, 2.2),
      sun: new THREE.DirectionalLight(0xffffff, 1.4),
    };
    this.lights.sun.position.set(-0.5, 1, 0.7);
    this.scene.add(this.lights.hemi, this.lights.sun);
    this.camera = new THREE.PerspectiveCamera(45, 1, 0.05, 1e5);
    this.camera.position.set(10, 10, 10);
    this.camera.lookAt(0, 0, 0);

    this.navigation = new Navigation(this, o.navigation);
    this.toolbar = new Toolbar(this, o.toolbar);
    this.tooltip = new Tooltip(this);
    this.contextMenu = new ContextMenu(this);
    this._commands();
    this._defaultToolbar();

    this._resize = new ResizeObserver(() => this.resize());
    this._resize.observe(this.root);
    this.resize();
    this.root.addEventListener("keydown", (e) => this._key(e));
    this.canvas.addEventListener("pointerdown", () => this.root.focus({ preventScroll: true }));

    this._media = globalThis.matchMedia?.("(prefers-color-scheme: dark)");
    this._onMedia = () => this.theme === "auto" && this.setTheme("auto");
    this._media?.addEventListener?.("change", this._onMedia);
    this.setTheme(o.theme);
    if (o.tokens) this.setTokens(o.tokens);

    IfcTileScene.warm(THREE, this.renderer, this.scene, this.camera);
    this.renderer.setAnimationLoop((t) => this._frame(t));
  }

  // ------------------------------------------------------------ strings

  /** The text for `key` in the viewer's locale, with `{name}` replaced from `vars`. */
  t(key, vars = {}) {
    const s = this.options.strings?.[key] ?? STRINGS[this.locale]?.[key] ?? STRINGS.en[key] ?? key;
    return s.replace(/\{(\w+)\}/g, (_, k) => vars[k] ?? "");
  }

  /** Translate known loading errors without changing the error returned to callers. */
  errorText(error) {
    const message = error?.message ?? String(error);
    if (this.locale === "en") return message;
    if (message === "no model is open") return this.t("error.model");
    if (/cannot download|failed to fetch|networkerror|load failed/i.test(message)) {
      const status = message.match(/HTTP \d{3}/)?.[0];
      return this.t("error.network") + (status ? ` (${status})` : "");
    }
    if (/invalid IFC|not an IFC|ISO-10303-21|missing (?:HEADER|DATA)|invalid STEP|no IFC/i.test(message)) return this.t("error.file");
    if (error?.code === "ifc") return this.t("error.file");
    if (error?.code === "too_large") return this.t("error.size");
    if (error?.code === "changed") return this.t("error.changed");
    return message;
  }

  /** Change the language; every part redraws its texts. */
  setLocale(locale) {
    this.locale = locale;
    this.canvas.setAttribute("aria-label", this.t("a11y.view"));
    this.toolbar?.element.setAttribute("aria-label", this.t("a11y.toolbar"));
    this.emit("locale", { locale });
  }

  /**
   * Show units next to values (`4000 mm`) in the properties, the data table
   * and their exports (true), or the bare numbers (false). Option `units`.
   */
  setShowUnits(on) {
    on = !!on;
    if (on === this.showUnits) return;
    this.showUnits = on;
    this.emit("units", { show: on });
  }

  /**
   * A property value as shown: numbers rounded to `digits` decimals (default
   * 3) and grouped by the viewer's language (`plain`: not grouped), booleans
   * as yes / no, lists joined; `unit` appended when units are shown.
   */
  formatValue(value, { unit = null, digits, plain = false } = {}) {
    return formatValue(value, { unit: this.showUnits ? unit : null, digits, plain, locale: this.locale, yes: this.t("props.yes"), no: this.t("props.no") });
  }

  // ------------------------------------------------------------ theme

  /**
   * A theme: a name (`light`, `dark`, `auto` or one from `Viewer.defineTheme`),
   * or `{base, tokens}`. Tokens set with `setTokens` stay on top.
   */
  setTheme(theme) {
    const def = typeof theme === "string" ? (theme === "auto" ? null : THEMES[theme]) : theme;
    if (typeof theme === "string" && theme !== "auto" && !def) throw new Error(`unknown theme "${theme}"`);
    const dark = this._media?.matches;
    const base = def?.base ?? (dark ? "dark" : "light");
    this.theme = typeof theme === "string" ? theme : "custom";
    this.root.dataset.theme = base;
    for (const k of this._themeTokens ?? []) this.root.style.removeProperty(`--ifc-${kebab(k)}`);
    this._themeTokens = Object.keys(def?.tokens ?? {});
    for (const [k, v] of Object.entries(def?.tokens ?? {})) this.root.style.setProperty(`--ifc-${kebab(k)}`, v);
    for (const [k, v] of Object.entries(this._tokens ?? {})) this.root.style.setProperty(`--ifc-${kebab(k)}`, v);
    this._applyTokens();
    this.emit("theme", { theme: this.theme, base });
  }

  /** Override tokens (camelCase names of --ifc-* properties); `null` removes an override. */
  setTokens(tokens) {
    this._tokens ??= {};
    for (const [k, v] of Object.entries(tokens)) {
      if (v == null) {
        delete this._tokens[k];
        this.root.style.removeProperty(`--ifc-${kebab(k)}`);
        // back to the theme's value, if the theme sets this token
        const own = THEMES[this.theme]?.tokens?.[k];
        if (own != null) this.root.style.setProperty(`--ifc-${kebab(k)}`, own);
      } else {
        this._tokens[k] = v;
        this.root.style.setProperty(`--ifc-${kebab(k)}`, v);
      }
    }
    this._applyTokens();
    this.emit("theme", { theme: this.theme, base: this.root.dataset.theme });
  }

  /** The current value of a token (camelCase), as computed. */
  token(name) {
    return getComputedStyle(this.root).getPropertyValue(`--ifc-${kebab(name)}`).trim();
  }

  /** Colours the 3D view takes from the tokens: background and selection. */
  _applyTokens() {
    const bg = cssColor(this.token("canvas")), sel = cssColor(this.token("selection"));
    if (bg) this.scene.background.setRGB(bg[0] / 255, bg[1] / 255, bg[2] / 255);
    if (sel) {
      this.selectionColor = [...sel, 255];
      if (this.selection.length && this.model) this.model.highlight(this.selection, this.selectionColor);
    }
    this._applyGhost();
    if (this.model) this.model.dirty = true;
  }

  /**
   * While something is selected, draw every other element in see-through
   * faded, in their own colours (true, the option `ghost`), or as they are
   * (false). Tokens: `ghostOpacity` (how much shows), `ghostTint` (0..1 of
   * the `ghost` colour mixed in: 1 for plain grey).
   */
  setGhost(on) {
    on = !!on;
    if (on === this.ghost) return;
    this.ghost = on;
    this._applyGhost();
    this.invalidate();
    this.emit("ghost", { ghost: on });
  }

  _applyGhost() {
    const color = cssColor(this.token("ghost")), opacity = parseFloat(this.token("ghostOpacity")), tint = parseFloat(this.token("ghostTint"));
    this.model?.setGhost?.(this.ghost && this.selection.length > 0, this.selectionColor, {
      color: color ?? undefined, opacity: Number.isFinite(opacity) ? opacity : undefined, tint: Number.isFinite(tint) ? tint : undefined });
  }

  // ------------------------------------------------------------ size and drawing

  resize() {
    const r = this.root.getBoundingClientRect(), w = Math.max(1, r.width), h = Math.max(1, r.height);
    this.renderer.setSize(w, h, false);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    this.emit("resize", { width: w, height: h });
  }

  /** Ask for a new picture (after changing the scene, lights or materials yourself). */
  invalidate() {
    if (this.model) this.model.dirty = true;
  }

  _frame(time) {
    this.navigation.update(time);
    const cam = this.camera;
    cam.updateMatrixWorld();
    if (!this._lastCam?.equals(cam.matrixWorld)) {
      this._lastCam = cam.matrixWorld.clone();
      this.emit("camera", { camera: cam });
    }
    let complete = true;
    if (this.model) {
      fitClipPlanes(cam, this.model.box(), this.renderer);
      complete = this.model.render(this.renderer, this.scene, cam);
    } else {
      this.renderer.render(this.scene, cam);
    }
    if (complete !== this._complete) {
      this._complete = complete;
      this.emit("render", { complete });
    }
    if (time - (this._lastStatus ?? 0) > 150) {
      this._lastStatus = time;
      this._updateStatus();
    }
  }

  // ------------------------------------------------------------ models

  /**
   * Open a model: a File, Blob, ArrayBuffer, URL or URL string (.ifc,
   * .ifc.gz or .ifczip). Shows the loading UI, frames the model as soon as its tiles are
   * known and resolves when it is loaded. `name`: shown while loading.
   * Other options go to the engine (`types`, `exclude`, ...).
   */
  load(source, options = {}) {
    const p = this._load(source, options);
    this._busy = p;
    return p;
  }

  async _load(source, { name, ...stream } = {}) {
    name ??= modelName(source);
    this.unload(); // also stops what an earlier load still delivers
    const mine = ++this._opening;
    const t0 = (this._loadT0 = performance.now());
    const model = (this.model = new IfcTileScene(this.THREE, {
      memory: this.options.memory,
      // tiles read back from the cache (of the model that has them); without one, nothing can be read back
      load: this.engine.cache ? (i) => this._readTile(i) : null,
    }));
    const entry = { index: 0, name, source, engine: this.engine, base: 0, tiles: 0, offset: [0, 0, 0], shift: [0, 0, 0], visible: true, ready: false, own: false };
    this.models = [entry];
    this._nextIndex = 1;
    this.scene.add(model.group);
    this.modelName = name;
    this.info = { name };
    this.navigation.userMoved = false;
    this._shown = false;
    this._converting = false;
    this._setLoading({ active: true, phase: "read", name });
    this.emit("model-loading", { name, source });
    try {
      const r = await this.engine.open(source, {
        ...stream,
        onProgress: ({ phase, done, total }) => {
          if (mine !== this._opening) return;
          if (phase === "tiles") this.info.done = done;
          this._setLoading({ phase, done, total });
        },
        onManifest: (m) => {
          if (mine !== this._opening) return;
          model.setManifest(m);
          entry.tiles = Math.max(entry.tiles, m.tiles.length);
          entry.offset = m.info.offset ?? entry.offset;
          Object.assign(this.info, { products: m.info.products, schema: m.info.schema, bytes: m.info.bytes, cached: m.cached });
          if (m.cached && m.complete) this._setLoading({ phase: "cache" });
          if (!this.navigation.userMoved) this.fit({ animate: false });
          this.emit("manifest", { manifest: m });
        },
        onTile: (i, chunk, meta) => {
          if (mine !== this._opening) return;
          entry.tiles = Math.max(entry.tiles, i + 1);
          model.addTile(i, chunk, meta);
          if (i === 0 && !this.navigation.userMoved) this.fit({ animate: false });
          this.emit("tile", { index: i });
        },
      });
      if (mine !== this._opening) return null;
      entry.ready = true;
      entry.products = r.products;
      this.info.loadedMs = performance.now() - t0;
      this.info.done = undefined;
      if (!r.cached && !this.navigation.userMoved) this.fit({ animate: false });
      this._converting = false;
      this._setLoading({ phase: "stream" });
      this.emit("model-loaded", { ...r, name });
      // properties answer at once on the first click when the IFC is open already
      const idle = globalThis.requestIdleCallback ?? setTimeout;
      idle(() => mine === this._opening && this.engine.warm().catch(() => {}));
      // shown from the cache at once; then the whole file is compared with what the cache was made from
      idle(async () => {
        const same = mine === this._opening ? await this.engine.verify?.().catch(() => null) : null;
        if (same === false && mine === this._opening) this.load(source, { name, ...stream }).catch(() => {});
      });
      return r;
    } catch (e) {
      if (mine !== this._opening || e.message === "cancelled") return null;
      this._setLoading({ active: false, error: e });
      this.emit("error", { error: e, name });
      throw e;
    }
  }

  /** Close the open model (its GPU memory goes at once); a load still running is dropped. */
  unload() {
    this._opening++; // tiles and events of a load in progress are ignored from now on
    for (const m of this.models) if (m.own) m.engine?.terminate();
    this.models = [];
    if (!this.model) return;
    this.select(null);
    this.model.dispose();
    this.model = null;
    this.info = {};
    this._setLoading({ active: false });
    this.emit("model-unloaded", {});
  }

  /**
   * Add a model to the view, beside the ones open: same sources and options
   * as `load` (with nothing open, it is `load`). It is placed by its own
   * coordinates, so the models of one project line up, and it has an engine
   * of its own. An add waits for the loads before it. Resolves with the model
   * (its `viewer.models` entry) once it is loaded, or null if it was closed first.
   */
  add(source, options = {}) {
    if (!this.model) return this.load(source, options).then((r) => (r ? this.models[0] : null));
    const p = this._add(source, options, this._busy, this._opening);
    this._busy = p;
    return p;
  }

  async _add(source, { name, ...stream } = {}, before, gen) {
    await before?.catch(() => {});
    if (gen !== this._opening || !this.model) return null;
    name ??= modelName(source);
    for (let n = 2, base = name; this.models.some((m) => m.name === name); n++) name = `${base} (${n})`;
    // listed at once (the models panel shows it loading); it can be closed from now on
    const model = this.model, first = this.models[0];
    const entry = { index: this._nextIndex++, name, source, engine: null, base: model.tiles.length, tiles: 0, offset: null, shift: [0, 0, 0], visible: true, ready: false, own: true };
    this.models.push(entry);
    const live = () => gen === this._opening && this.model === model && this.models.includes(entry);
    const off = (from, to) => !entry.visible && model.setTilesOff(from, to, true);
    this._setLoading({ active: true, phase: "read", name });
    this.emit("model-adding", { model: entry, source });
    try {
      const engine = await IfcEngine.create(this.options.engineOptions);
      if (!live()) {
        engine.terminate();
        return null;
      }
      entry.engine = engine;
      const r = await engine.open(source, {
        ...stream,
        onProgress: ({ phase, done, total }) => live() && this._setLoading({ phase, done, total }),
        onManifest: (m) => {
          if (!live()) return;
          // moved to the first model's origin: both are then where their coordinates put them
          entry.offset = m.info.offset ?? [0, 0, 0];
          entry.shift = entry.offset.map((v, i) => v - (first.offset?.[i] ?? 0));
          entry.tiles = Math.max(entry.tiles, m.tiles.length);
          model.addMetas(entry.base, m.tiles.map((meta) => federateMeta(meta, entry.index, entry.shift)));
          off(entry.base, entry.base + m.tiles.length);
          if (!this.navigation.userMoved) this.fit({ animate: false });
        },
        onTile: (i, chunk, meta) => {
          if (!live()) return;
          entry.tiles = Math.max(entry.tiles, i + 1);
          model.addTile(entry.base + i, federateChunk(chunk, entry.index, entry.shift), federateMeta(meta, entry.index, entry.shift));
          off(entry.base + i, entry.base + i + 1);
        },
      });
      if (!live()) return null;
      entry.ready = true;
      entry.products = r.products;
      if (!this.navigation.userMoved) this.fit({ animate: false });
      this._setLoading({ phase: "stream" });
      this.emit("model-added", { model: entry, ...r });
      (globalThis.requestIdleCallback ?? setTimeout)(() => live() && entry.engine.warm().catch(() => {}));
      return entry;
    } catch (e) {
      if (!live() || e.message === "cancelled") return null;
      this.removeModel(entry);
      this._setLoading({ active: false, error: e });
      this.emit("error", { error: e, name });
      throw e;
    }
  }

  /** A model of `viewer.models`: the entry itself, its name or its index. */
  getModel(m) {
    if (m && typeof m === "object") return this.models.includes(m) ? m : null;
    return this.models.find((x) => x.name === m || x.index === m) ?? null;
  }

  /** The model a product (a handle or the viewer's id) belongs to. */
  modelOf(product) {
    return this.models.find((m) => m.index === modelIndex(product)) ?? null;
  }

  /** The STEP id of a product in its own file (the viewer offsets the ids of added models). */
  localId(product) {
    return localId(product);
  }

  // the tiles of a model in the scene: [first, past the last]
  _range(m) {
    const next = this.models.find((x) => x.base > m.base);
    return [m.base, next ? next.base : (this.model?.tiles.length ?? m.base)];
  }

  /**
   * Close one model (its engine and GPU memory go). The first model holds the
   * view's origin and engine: removing it closes every model (`unload`).
   */
  removeModel(m) {
    const e = this.getModel(m);
    if (!e) return false;
    if (e.index === 0) {
      this.unload();
      return true;
    }
    const [from, to] = this._range(e);
    this.models = this.models.filter((x) => x !== e);
    e.engine?.terminate(); // a load still running stops with it
    if (!e.ready) this._setLoading({ active: false }); // it was the load running (adds come one at a time)
    if (this.model) {
      this.select(this.selection.filter((h) => h.tile < from || h.tile >= to));
      this.model.removeTiles(from, to);
    }
    this.emit("model-removed", { model: e });
    return true;
  }

  /** Show or hide a whole model. */
  setModelVisible(m, visible) {
    const e = this.getModel(m);
    if (!e || !this.model) return;
    e.visible = !!visible;
    const [from, to] = this._range(e);
    this.model.setTilesOff(from, to, !e.visible);
    if (!e.visible) this.select(this.selection.filter((h) => h.tile < from || h.tile >= to));
    this.emit("visibility", { model: e, visible: e.visible });
  }

  /** Frame one model. */
  fitModel(m, options = {}) {
    const e = this.getModel(m);
    if (!e || !this.model) return;
    const box = this.model.boxOfTiles(...this._range(e));
    if (!box.isEmpty()) this.fit({ ...options, box });
  }

  // tile i of the scene, read back from the cache of the model it belongs to
  _readTile(i) {
    const m = this.models.find((x) => x.engine && i >= x.base && i < x.base + x.tiles);
    if (!m) return Promise.reject(new Error(`tile ${i} belongs to no open model`));
    return m.engine.tile(i - m.base).then((c) => federateChunk(c, m.index, m.shift));
  }

  /**
   * `{entity, properties, units}` of a product (a handle or the viewer's id), from
   * the model it belongs to; `units` by set and property (`{Qto_WallBaseQuantities: {Length: "mm"}}`).
   */
  properties(product) {
    return this.data.properties(typeof product === "number" ? product : product.id);
  }

  /** Element types of the model: `[[TYPE, count]]`, most first. */
  types() {
    return this.model ? [...this.model.types()].sort((a, b) => b[1] - a[1]) : [];
  }

  // ------------------------------------------------------------ selection and visibility

  /** What is at canvas position (`x`, `y`, CSS pixels): `{product, point}` or null. */
  hitTest(x, y) {
    return this.model?.hitAt(this.renderer, this.camera, x, y) ?? null;
  }

  /**
   * Select products (handles, or null to clear). `add`: add to the selection
   * (toggling those already in it).
   */
  select(products, { add = false, point = null } = {}) {
    const list = this._handles(products);
    const key = (h) => `${h.tile}:${h.row}`;
    let next;
    if (add) {
      const have = new Map(this.selection.map((h) => [key(h), h]));
      for (const h of list) have.has(key(h)) ? have.delete(key(h)) : have.set(key(h), h);
      next = [...have.values()];
    } else next = list;
    if (this.model) {
      const keep = new Set(next.map(key));
      this.model.highlight(this.selection.filter((h) => !keep.has(key(h))), null);
      if (next.length) this.model.highlight(next, this.selectionColor);
    }
    this.selection = next;
    this._applyGhost();
    // where the user clicked the selection: what orbiting turns around
    // (only while the element it was clicked on stays selected)
    const kept = new Set(next.map(key)), clicked = point && list.find((h) => kept.has(key(h)));
    if (clicked) [this._selectionPoint, this._selectionPointKey] = [point.clone?.() ?? null, key(clicked)];
    else if (!kept.has(this._selectionPointKey)) [this._selectionPoint, this._selectionPointKey] = [null, null];
    this.emit("selection", { selection: next, product: next[next.length - 1] ?? null });
  }

  /**
   * The point to orbit around while something is selected: where it was
   * clicked, else the middle of the tiles that hold it. Null with no selection.
   */
  selectionCenter() {
    if (!this.selection.length) return null;
    if (this._selectionPoint) return this._selectionPoint.clone();
    const box = this.selectionBox();
    return box && !box.isEmpty() ? box.getCenter(new this.THREE.Vector3()) : null;
  }

  /** The box of the selection (each product's own box once its part of the model is loaded), or null. */
  selectionBox() {
    if (!this.selection.length || !this.model) return null;
    const box = this.model.boxOf(this.selection);
    return box.isEmpty() ? null : box;
  }

  /**
   * Select what is in a rectangle of the view (CSS pixels from the canvas'
   * top left, any corner order). `mode`: `window` (wholly inside, even behind
   * others), `crossing` (touched, as drawn, plus the window ones) or `auto`
   * (window when dragged left to right, crossing when right to left, as in
   * most CAD programs). `add`: add to the selection, `remove`: take out of it.
   * Returns the handles found.
   */
  selectRect(x0, y0, x1, y1, { mode = "auto", add = false, remove = false } = {}) {
    if (!this.model) return [];
    const crossing = mode === "crossing" || (mode === "auto" && x1 < x0);
    const found = this.model.productsInRect(this.renderer, this.camera, x0, y0, x1, y1, { crossing });
    const key = (h) => `${h.tile}:${h.row}`;
    if (remove) {
      const out = new Set(found.map(key));
      this.select(this.selection.filter((h) => !out.has(key(h))));
    } else if (add) {
      const have = new Set(this.selection.map(key));
      this.select([...this.selection, ...found.filter((h) => !have.has(key(h)))]);
    } else this.select(found);
    this.emit("select-rect", { rect: [x0, y0, x1, y1], crossing, found });
    return found;
  }

  /** Handles from handles or STEP ids (ids of tiles not loaded yet are left out). */
  _handles(products) {
    const list = [].concat(products ?? []).filter((p) => p != null && p !== false);
    const ids = list.filter((p) => typeof p === "number");
    const handles = list.filter((p) => typeof p === "object");
    if (ids.length && this.model) handles.push(...this.model.handlesOf(ids));
    return handles;
  }

  /**
   * Hide products: handles (from a pick, the selection) or STEP ids. Ids work
   * for parts of the model not loaded yet. Without an argument, the selection.
   */
  hide(products = this.selection) {
    this._visibility(products, false);
    if (products === this.selection) this.select(null);
    this.emit("visibility", { hidden: products });
  }
  show(products) {
    this._visibility(products, true);
    this.emit("visibility", { shown: products });
  }
  _visibility(products, visible) {
    const list = [].concat(products ?? []);
    const ids = list.filter((p) => typeof p === "number");
    if (ids.length && this.model) {
      this.model.setVisibleIds(ids, visible);
      if (visible) {
        // also what was hidden by handle (a pick, H) and what an isolation leaves out
        const loaded = this.model.handlesOf(ids).filter((h) => this.model.tiles[h.tile]?.products);
        if (loaded.length) this.model.setVisible(loaded, true);
        if (this.model.isolatedIds) this.model.isolateIds([...this.model.isolatedIds, ...ids]);
      }
    }
    const handles = list.filter((p) => p && typeof p === "object");
    if (handles.length) {
      // a handle hidden by id stays hidden: show its id too
      if (visible) this.model?.setVisibleIds(handles.map((h) => h.id), true);
      this.model?.setVisible(handles, visible);
    }
  }
  /** Show only these products (handles or STEP ids); the rest is hidden. */
  isolate(products = this.selection) {
    const list = [].concat(products ?? []);
    if (list.some((p) => typeof p === "number")) {
      this.model?.isolate(null);
      this.model?.isolateIds(list.map((p) => (typeof p === "number" ? p : p.id)));
    } else {
      this.model?.isolateIds(null);
      this.model?.isolate(list);
    }
    this.emit("visibility", { isolated: products });
  }
  showAll() {
    this.model?.showAll();
    this.emit("visibility", { all: true });
  }
  setTypeVisible(type, visible) {
    this.model?.setTypeVisible(type, visible);
    this.emit("visibility", { type, visible });
  }

  /**
   * Clipping planes of one owner (an extension: the section plane, the crop
   * box, ...): the view is cut by every owner's planes at once. `[]` or null
   * removes the owner's.
   */
  setClipPlanes(owner, planes) {
    if (planes?.length) this._clips.set(owner, planes);
    else this._clips.delete(owner);
    this.renderer.clippingPlanes = [...this._clips.values()].flat();
    this.invalidate();
  }

  isTypeVisible(type) {
    return !this.model?.hiddenTypes.has(type);
  }

  // ------------------------------------------------------------ camera

  /** Frame the model (or `box`), looking along `direction` (default: the 3D view). */
  fit({ box, direction, animate = true } = {}) {
    box ??= this.model?.box();
    if (!box || box.isEmpty()) return;
    const THREE = this.THREE, cam = this.camera;
    const c = box.getCenter(new THREE.Vector3()), r = Math.max(box.getSize(new THREE.Vector3()).length() / 2, 1e-3);
    // the part of the view that the toolbar leaves free, as fractions of the view
    const free = this._freeArea();
    const tan = Math.tan((cam.fov * Math.PI) / 360);
    const vf = Math.atan(tan * free.height), hf = Math.atan(tan * cam.aspect * free.width);
    const d = (r / Math.sin(Math.min(vf, hf))) * 1.05;
    const dir = direction ? new THREE.Vector3(...[].concat(direction.toArray?.() ?? direction)).normalize()
      : cam.position.clone().sub(this.navigation.target).normalize();
    if (!direction && (!isFinite(dir.x) || dir.lengthSq() < 0.5)) dir.set(...VIEWS.iso).normalize();
    // look beside the middle of the box, so that the box is in the middle of the free part
    const turn = this.navigation.rotationFor(dir);
    const move = new THREE.Vector3(-free.x * tan * cam.aspect * d, -free.y * tan * d, 0).applyQuaternion(turn);
    const target = c.clone().add(move);
    this.navigation.flyTo(target.clone().addScaledVector(dir, d), target, { animate });
  }

  /** Where the toolbar does not cover the view: `width` and `height` from 0 to 1, and its middle (`x`, `y` from -1 to 1, y up). */
  _freeArea() {
    const view = this.root.getBoundingClientRect(), bar = this.toolbar?.element.getBoundingClientRect(), side = this.toolbar?.position;
    if (!bar?.width || !bar.height || !view.width || !view.height) return { width: 1, height: 1, x: 0, y: 0 };
    // never more than a third: in a small view the model comes first
    const part = (px, of) => Math.min(Math.max(px / of, 0), 1 / 3);
    const bottom = side === "bottom" ? part(view.bottom - bar.top, view.height) : 0;
    const top = side === "top" ? part(bar.bottom - view.top, view.height) : 0;
    const left = side === "left" ? part(bar.right - view.left, view.width) : 0;
    const right = side === "right" ? part(view.right - bar.left, view.width) : 0;
    return { width: 1 - left - right, height: 1 - top - bottom, x: left - right, y: bottom - top };
  }

  /** A standard view: top, bottom, front, back, left, right or iso; or a direction [x, y, z]. */
  setView(view, { animate = true } = {}) {
    const dir = typeof view === "string" ? VIEWS[view] : view;
    if (!dir) throw new Error(`unknown view "${view}"`);
    this.fit({ direction: dir, animate });
  }

  // ------------------------------------------------------------ panels and messages

  /** A short message at the top of the view. */
  toast(text, { kind = "", ms = 2400 } = {}) {
    const t = el(`div.ifc-toast.ifc-surface${kind ? "." + kind : ""}`, { text });
    this.layers.toasts.append(t);
    setTimeout(() => t.remove(), ms);
  }

  // ------------------------------------------------------------ commands and shortcuts

  /** A named action (toolbar buttons, menus and shortcuts call them by name). */
  addCommand(id, run) {
    this.commands.set(id, run);
  }
  run(id, ...args) {
    const f = this.commands.get(id);
    if (!f) throw new Error(`unknown command "${id}"`);
    return f(...args);
  }

  _commands() {
    const c = (id, f) => this.addCommand(id, f);
    c("view.fit", () => this.fit());
    c("view.home", () => this.setView(this.options.homeView));
    c("view.fitSelection", () => {
      const box = this.selectionBox();
      box ? this.fit({ box }) : this.fit();
    });
    for (const v of Object.keys(VIEWS)) c(`view.${v}`, () => this.setView(v));
    c("selection.clear", () => this.select(null));
    c("selection.hide", () => this.selection.length && this.hide());
    c("selection.isolate", () => this.selection.length && this.isolate());
    c("visibility.showAll", () => this.showAll());
    c("tool.orbit", () => this.navigation.setTool("orbit"));
    c("tool.pan", () => this.navigation.setTool("pan"));
    c("tool.select", () => this.navigation.setTool(this.navigation.tool === "select" ? "orbit" : "select"));
  }

  _key(e) {
    if (/^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName) || e.target.isContentEditable) return;
    const k = normalizeShortcut([e.ctrlKey && "ctrl", e.altKey && "alt", e.shiftKey && "shift", e.metaKey && "meta", e.key].filter(Boolean).join("+"));
    const id = Object.entries(this.options.shortcuts).find(([s]) => normalizeShortcut(s) === k)?.[1];
    if (!id || !this.commands.has(id)) return;
    e.preventDefault();
    this.run(id);
  }

  /** The shortcut of a command as shown to users ("Shift+F"), or undefined. */
  shortcutLabel(command) {
    const s = Object.entries(this.options.shortcuts).find(([, id]) => id === command)?.[0];
    return s ? shortcutKeys(s).join("+") : undefined;
  }

  _defaultToolbar() {
    const nav = this.toolbar.addGroup("navigation");
    nav.addButton({ id: "home", icon: "home", tooltip: () => this.t("toolbar.home"), command: "view.home" });
    const orbit = nav.addButton({ id: "orbit", icon: "orbit", tooltip: () => this.t("toolbar.orbit"), description: () => this.t("toolbar.orbitHint"), toggle: true, active: true, command: "tool.orbit" });
    const pan = nav.addButton({ id: "pan", icon: "pan", tooltip: () => this.t("toolbar.pan"), description: () => this.t("toolbar.panHint"), toggle: true, command: "tool.pan" });
    const select = nav.addButton({ id: "select", icon: "marquee", tooltip: () => this.t("toolbar.select"), description: () => this.t("toolbar.selectHint"), toggle: true, command: "tool.select" });
    this.on("tool", ({ tool }) => {
      orbit.setActive(tool === "orbit");
      pan.setActive(tool === "pan");
      select.setActive(tool === "select");
    });
    const views = nav.addButton({
      id: "views", icon: "views", tooltip: () => this.t("toolbar.views"),
      onClick: () => {
        const r = views.element.getBoundingClientRect(), root = this.root.getBoundingClientRect(), side = this.toolbar.position;
        // next to the button, on the side away from the toolbar's edge
        const [x, y] = side === "top" ? [r.left, r.bottom + 8] : side === "left" ? [r.right + 8, r.top] : side === "right" ? [r.left - 8, r.top] : [r.left, r.top];
        this.contextMenu.show(x - root.left, y - root.top, {
          items: Object.keys(VIEWS).map((v) => ({ label: this.t(`view.${v}`), icon: v === "iso" ? "box" : null, onClick: () => this.setView(v) })),
          above: side === "bottom",
          before: side === "right",
        });
      },
    });
    this.toolbar.addGroup("model");
    this.toolbar.addGroup("tools");
    this.toolbar.addGroup("settings");
    this.contextMenu.addProvider(({ product }) => {
      const sel = this.selection.length > 0;
      return [
        { id: "isolate", label: this.t("menu.isolate"), icon: "isolate", shortcut: this.shortcutLabel("selection.isolate"), disabled: !sel, onClick: () => this.run("selection.isolate") },
        { id: "hide", label: this.t("menu.hide"), icon: "eyeOff", shortcut: this.shortcutLabel("selection.hide"), disabled: !sel, onClick: () => this.run("selection.hide") },
        product && { id: "hideType", label: this.t("menu.hideType", { type: prettyType(product.type) }), icon: "layers", onClick: () => this.setTypeVisible(product.type, false) },
        { id: "showAll", label: this.t("menu.showAll"), icon: "showAll", shortcut: this.shortcutLabel("visibility.showAll"), onClick: () => this.run("visibility.showAll") },
        { separator: true },
        sel && { id: "fitSelection", label: this.t("menu.fitSelection"), icon: "target", shortcut: this.shortcutLabel("view.fitSelection"), onClick: () => this.run("view.fitSelection") },
        { id: "fit", label: this.t("menu.fit"), icon: "fit", shortcut: this.shortcutLabel("view.fit"), onClick: () => this.run("view.fit") },
        sel && { id: "clear", label: this.t("menu.clear"), icon: "close", shortcut: this.shortcutLabel("selection.clear"), onClick: () => this.run("selection.clear") },
      ];
    });
  }

  // ------------------------------------------------------------ pointer results (from Navigation)

  _click(x, y, e) {
    if (!this.model) return;
    const hit = this.hitTest(x, y);
    const add = e.ctrlKey || e.metaKey || e.shiftKey;
    if (hit?.product) this.select(hit.product, { add, point: hit.point });
    else if (!add) this.select(null);
    this.emit("click", { x, y, hit, event: e });
  }

  _contextMenu(x, y, e) {
    if (!this.options.contextMenu) return;
    const hit = this.model ? this.hitTest(x, y) : null;
    if (hit?.product && !this.selection.some((h) => h.tile === hit.product.tile && h.row === hit.product.row)) this.select(hit.product);
    this.contextMenu.show(x, y, { product: hit?.product ?? null, point: hit?.point ?? null, event: e });
  }

  // ------------------------------------------------------------ loading UI

  _setLoading(patch) {
    const L = (this.loading = { ...this.loading, ...patch });
    if (patch.active === false) Object.assign(L, { phase: null, error: patch.error ?? null });
    if (patch.active) L.error = null;
    const { phase, done, total } = L;
    let fraction = null, text = "";
    const mb = (b) => (b / 2 ** 20).toFixed(b < 10 * 2 ** 20 ? 1 : 0);
    if (phase === "download") {
      fraction = total ? done / total : null;
      text = total ? this.t("loading.download", { done: mb(done), total: mb(total) }) : this.t("loading.downloadUnknown", { done: mb(done) });
    } else if (phase === "read") text = this.t("loading.read");
    else if (phase === "prepare") text = this.t("loading.prepare");
    else if (phase === "cache") text = this.t("loading.cache");
    else if (phase === "tiles") {
      this._converting = true;
      fraction = total ? done / total : null;
      text = this.t("loading.tiles", { done: fmt(done), total: fmt(total) });
    }
    if (phase && phase !== "stream") {
      L.fraction = fraction;
      L.text = text;
    }
    this._renderLoading();
    if (phase && phase !== "stream") this.emit("loading", { phase, done, total, fraction, text });
  }

  /** Streaming and drawing progress, from the scene: shown once the model is open. */
  _updateStatus() {
    const L = this.loading;
    if (!this.model || L.error || !L.active) return;
    const p = this.model.progress();
    if (!this._shown && p.readyInView > 0) {
      this._shown = true;
      this.emit("first-view", { ms: performance.now() - (this._loadT0 ?? 0) });
    }
    if (L.phase === "stream" || (this._shown && !this._converting && L.phase !== "download")) {
      const missing = p.inView - p.readyInView;
      if (missing > 0) {
        L.fraction = p.inView ? p.readyInView / p.inView : null;
        L.text = this.t("loading.stream", { done: fmt(p.readyInView), total: fmt(p.inView) });
      } else if (p.drawn < 1) {
        L.fraction = p.drawn;
        L.text = this.t("loading.draw");
      } else if (L.phase === "stream") {
        L.active = false;
        L.phase = null;
        this.emit("loading", { phase: "done", fraction: 1, text: this.t("loading.done") });
      }
      L.streamPhase = missing > 0 ? "stream" : "draw";
      if (L.active) this.emit("loading", { phase: L.streamPhase, done: p.readyInView, total: p.inView, fraction: L.fraction, text: L.text });
    }
    this._renderLoading();
  }

  _renderLoading() {
    const L = this.loading, o = this.options;
    const bar = this.layers.progress, splash = this.layers.splash, status = this.layers.status;
    const active = !!L.active;
    // the thin bar at the top: always while anything loads
    bar.classList.toggle("show", active);
    bar.classList.toggle("indeterminate", active && L.fraction == null);
    bar.firstChild.style.width = L.fraction == null ? "" : pct(L.fraction);
    // the card in the middle: on error; with the `splash` option also until the first geometry shows
    const splashOn = (L.error && (o.splash || o.status)) || (o.splash && active && !this._shown);
    splash.classList.toggle("show", !!splashOn);
    splash.classList.toggle("error", !!L.error);
    if (splashOn) {
      if (!splash.firstChild) {
        splash.append(el("div.ifc-splash-card.ifc-surface", {},
          el("div.ifc-spinner"), el("div.ifc-splash-title"), el("div.ifc-splash-phase"),
          el("div.ifc-splash-bar", {}, el("i")),
          el("button.ifc-btn.small", { hidden: true, on: { click: () => this._setLoading({ active: false, error: null }) } })));
      }
      const [, title, phase, sbar, btn] = splash.firstChild.children;
      title.textContent = this.t("loading.title", { name: this.modelName ?? "" });
      title.title = this.modelName ?? "";
      phase.textContent = L.error ? this.t("loading.error", { name: this.modelName ?? "", message: this.errorText(L.error) }) : L.text ?? "";
      sbar.classList.toggle("indeterminate", L.fraction == null);
      sbar.firstChild.style.width = L.fraction == null ? "" : pct(L.fraction);
      btn.hidden = !L.error;
      btn.textContent = this.t("loading.dismiss");
    }
    // the pill at the bottom left: from the start, while the view is already there to use
    const statusOn = o.status && active && !L.error && !splashOn;
    status.classList.toggle("show", !!statusOn);
    if (statusOn) {
      if (!status.firstChild) status.append(el("div.ifc-spinner.small"), el("span.ifc-status-text"), el("span.ifc-status-pct"));
      status.children[1].textContent = L.text ?? "";
      status.children[2].textContent = L.fraction == null ? "" : pct(L.fraction);
    }
  }

  // ------------------------------------------------------------ extensions

  async _loadExtensions() {
    for (const id of this.options.extensions ?? []) {
      try {
        await this.loadExtension(id, this.options.extensionOptions?.[id]);
      } catch (e) {
        console.error(`ifcnext viewer: extension "${id}" failed to load`, e);
      }
    }
  }

  /** Load a registered extension (or an Extension class) with options; returns it. */
  async loadExtension(id, options = {}) {
    const cls = typeof id === "function" ? id : registry.get(id);
    const key = typeof id === "function" ? (cls.id ?? cls.name) : id;
    if (!cls) throw new Error(`unknown extension "${id}"`);
    if (this.extensionsLoaded.has(key)) return this.extensionsLoaded.get(key);
    const ext = new cls(this, options ?? {});
    ext.id = key;
    this.extensionsLoaded.set(key, ext);
    try {
      const ok = await ext.load();
      if (ok === false) throw new Error("load() returned false");
    } catch (e) {
      this.extensionsLoaded.delete(key);
      ext._cleanup();
      throw e;
    }
    this.emit("extension-loaded", { id: key, extension: ext });
    return ext;
  }

  /** Unload an extension: its buttons, panels and listeners go with it. */
  async unloadExtension(id) {
    const ext = this.extensionsLoaded.get(id);
    if (!ext) return false;
    await ext.unload();
    ext._cleanup();
    this.extensionsLoaded.delete(id);
    this.emit("extension-unloaded", { id, extension: ext });
    return true;
  }

  getExtension(id) {
    return this.extensionsLoaded.get(id) ?? null;
  }

  /** Remove the viewer and free everything (the engine too, if the viewer started it). */
  dispose() {
    for (const id of [...this.extensionsLoaded.keys()]) this.unloadExtension(id).catch((e) => console.error(e));
    this.renderer.setAnimationLoop(null);
    this.contextMenu.hide();
    this.unload();
    this.navigation.dispose();
    this.tooltip.dispose();
    this._resize.disconnect();
    this._media?.removeEventListener?.("change", this._onMedia);
    this.renderer.dispose();
    this.renderer.forceContextLoss(); // browsers allow only a few live WebGL contexts
    this.root.remove();
    if (this.options._ownEngine) this.engine.terminate();
    this.emit("dispose", {});
  }
}
