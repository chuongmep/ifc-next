// Small DOM and value helpers shared by every part of the viewer.

import { ICONS } from "./icons.js";

export const SVG = "http://www.w3.org/2000/svg";
export function icon(name) {
  const s = document.createElementNS(SVG, "svg");
  s.setAttribute("viewBox", "0 0 24 24");
  s.setAttribute("class", "ifc-icon");
  s.setAttribute("aria-hidden", "true");
  const markup = ICONS[name] ?? (name?.startsWith?.("<") ? name : ICONS.box);
  if (/^\s*<svg[\s>]/i.test(markup)) {
    // a whole <svg>: keep its own viewBox and attributes
    const t = document.createElement("template");
    t.innerHTML = markup.trim();
    const own = t.content.firstElementChild;
    own.classList.add("ifc-icon");
    own.setAttribute("aria-hidden", "true");
    return own;
  }
  s.innerHTML = markup;
  return s;
}

/** A DOM element: `el("div.a.b", {attr, on: {click}}, ...children)`. */
export function el(spec, props = {}, ...kids) {
  const [tag, ...classes] = spec.split(".");
  const e = document.createElement(tag || "div");
  if (classes.length) e.className = classes.join(" ");
  for (const [k, v] of Object.entries(props ?? {})) {
    if (v == null || v === false) continue;
    if (k === "on") for (const [ev, f] of Object.entries(v)) e.addEventListener(ev, f);
    else if (k === "style" && typeof v === "object") for (const [n, x] of Object.entries(v)) n.startsWith("--") ? e.style.setProperty(n, x) : (e.style[n] = x);
    else if (k === "text") e.textContent = v;
    else if (k in e && typeof v !== "string") e[k] = v;
    else e.setAttribute(k, v === true ? "" : v);
  }
  for (const k of kids.flat()) if (k != null && k !== false) e.append(k instanceof Node ? k : String(k));
  return e;
}

export const fmt = (n) => (n ?? 0).toLocaleString();
export const pct = (f) => `${Math.round(Math.max(0, Math.min(1, f)) * 100)}%`;
export const kebab = (s) => s.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());
/**
 * Text for a CSV / TSV cell that a spreadsheet never runs as a formula: one
 * starting with = + - @, a tab or a carriage return gets a leading '. For text
 * only: a number's own minus sign stays.
 */
export const noFormula = (s) => (/^[=+\-@\t\r]/.test(s) ? `'${s}` : s);
// the words of IFC type names, to write IFCBUILDINGSTOREY as IfcBuildingStorey
const WORDS = new Set(("accessory actuator air alarm alignment analysis anchor annotation appliance assembly audio " +
  "bar beam bearing boiler borehole box bridge building built burner cable carrier case chiller chimney civil coil " +
  "collector column communications component compressor condenser controller conversion cooling course covering " +
  "curtain cut damper deep device discrete distribution door duct earthworks electric element energy engine " +
  "evaporator exchanger external facility fan fastener feature fill filter fire fitting fixture flight flow " +
  "footing foundation furnishing furniture generator geographic geomodel geoslice geotechnical grid heat humidifier " +
  "impact instrument interceptor isolator junction kerb lamp light linear marine mechanical medical member mesh " +
  "meter mooring motor moving opening outlet panel part pavement pile pipe plate port positioning project " +
  "projection protection protective proxy pump rail railing railway ramp referent reinforcing road roof sanitary " +
  "segment sensor shading sign signal site slab solar space spatial stack stair standard storage storey stratum " +
  "structural suppression surface switching system tank tendon terminal tower track transformer transport " +
  "treatment type product object unit valve vibration virtual visual voiding wall waste window zone").split(" "));
/** `IFCBUILDINGSTOREY` as `IfcBuildingStorey` (words it does not know stay lower case). */
export const prettyType = (t) => {
  const s = String(t ?? "");
  if (!/^IFC/i.test(s)) return s;
  const rest = s.slice(3).toLowerCase();
  let out = "Ifc";
  for (let i = 0; i < rest.length;) {
    let n = 0;
    for (let k = Math.min(rest.length, i + 14); k > i + 1; k--) if (WORDS.has(rest.slice(i, k))) { n = k - i; break; }
    if (n) {
      out += rest[i].toUpperCase() + rest.slice(i + 1, i + n);
      i += n;
    } else {
      // unknown: up to the next known word
      let j = i + 1;
      while (j < rest.length && ![...Array(Math.min(14, rest.length - j))].some((_, d) => WORDS.has(rest.slice(j, j + d + 2)))) j++;
      out += (out === "Ifc" ? rest[i].toUpperCase() : rest[i]) + rest.slice(i + 1, j);
      i = j;
    }
  }
  return out;
};

export function loadCss(href) {
  const url = String(href);
  const have = [...document.querySelectorAll("link[data-ifcnext-viewer]")].find((l) => l.href === new URL(url, location.href).href);
  if (have) return Promise.resolve();
  return new Promise((resolve) => {
    const l = el("link", { rel: "stylesheet", href: url, "data-ifcnext-viewer": "" });
    l.onload = l.onerror = () => resolve();
    document.head.append(l);
  });
}

export let colorCtx = null;
/** A CSS colour as [r, g, b] (0-255), or null. */
export function cssColor(value) {
  if (!value) return null;
  colorCtx ??= document.createElement("canvas").getContext("2d");
  // a value the canvas does not take leaves fillStyle as it was: try two
  // different starting colours, so "not a colour" is told apart from them
  const read = (start) => {
    colorCtx.fillStyle = start;
    colorCtx.fillStyle = value;
    return colorCtx.fillStyle;
  };
  const s = read("#010203");
  if (s === "#010203" && read("#040506") === "#040506") return null;
  if (s.startsWith("#")) return [1, 3, 5].map((i) => parseInt(s.slice(i, i + 2), 16));
  const m = s.match(/[\d.]+/g);
  return m ? m.slice(0, 3).map(Number) : null;
}

/**
 * One spelling for a shortcut: lower case, modifiers in the order ctrl, alt,
 * shift, meta, then the key ("Shift+Ctrl+E" → "ctrl+shift+e").
 */
export function normalizeShortcut(s) {
  const parts = String(s).toLowerCase().split("+");
  const key = parts.pop() || "+";
  const mods = ["ctrl", "alt", "shift", "meta"].filter((m) => parts.includes(m) || (m === "meta" && (parts.includes("cmd") || parts.includes("command"))));
  return [...mods, key === "esc" ? "escape" : key].join("+");
}

/** A name to show for a model source: a File's name, the last part of a URL, else "model". */
export function modelName(source) {
  if (source?.name) return source.name;
  const url = typeof source === "string" ? source : source instanceof URL ? source.href : null;
  if (!url) return "model";
  const last = url.split(/[?#]/)[0].split("/").pop() || "model";
  try {
    return decodeURIComponent(last);
  } catch {
    return last; // a stray % in the name
  }
}

export function toHex(value) {
  const c = cssColor(value) ?? [0, 0, 0];
  return "#" + c.map((x) => Math.round(x).toString(16).padStart(2, "0")).join("");
}

export function readJSON(key) {
  try {
    return JSON.parse(localStorage.getItem(key) ?? "null");
  } catch {
    return null;
  }
}
export function writeJSON(key, value) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch { /* private mode or full */ }
}

// number formats are slow to make: one per language and precision
const NUMBER_FORMATS = new Map();
function numberFormat(locale, digits) {
  const key = `${locale}|${digits}`;
  let f = NUMBER_FORMATS.get(key);
  if (!f) NUMBER_FORMATS.set(key, (f = new Intl.NumberFormat(locale, { maximumFractionDigits: digits })));
  return f;
}


/** The decimals `v` is shown with: `digits`, more for a small number, so that 0.0004 is not shown as 0. */
function decimals(v, digits) {
  const size = Math.abs(v);
  if (!size || size >= 0.1 || !Number.isFinite(size)) return digits;
  return Math.min(20, digits - 1 - Math.floor(Math.log10(size)));
}

/**
 * A property value as text: numbers rounded to `digits` decimals (3; a number
 * below 0.1 to as many digits after its zeros) and grouped for `locale`;
 * with `plain`, for copies and exports, not grouped, and not rounded unless
 * `digits` is given. Booleans as `yes` / `no`, lists joined, bounded values as
 * `lower – upper`; `unit` appended (`4,000 mm`).
 */
export function formatValue(v, { unit = null, digits, plain = false, locale, yes = "Yes", no = "No" } = {}) {
  if (v == null || v === "") return "";
  let text;
  if (typeof v === "number") {
    const round = decimals(v, digits ?? 3);
    // 15 digits: 0.1 + 0.2 is 0.3
    if (plain) text = String(digits != null ? +v.toFixed(round) : Number.isInteger(v) ? v : +v.toPrecision(15));
    else text = numberFormat(locale, round).format(v);
  } else if (typeof v === "boolean") return v ? yes : no;
  else if (Array.isArray(v)) return v.map((x) => formatValue(x, { unit, digits, plain, locale, yes, no })).join(", ");
  else if (typeof v === "object") {
    if ("upper" in v || "lower" in v) {
      // a bounded value: its range, then its set point in brackets
      const show = (x) => formatValue(x, { digits, plain, locale });
      const range = v.lower == null && v.upper == null ? "" : [v.lower, v.upper].map(show).join(" – ");
      const setPoint = v.set_point == null ? "" : show(v.set_point);
      const both = range && setPoint ? `${range} (${setPoint})` : range || setPoint;
      return unit && both ? `${both} ${unit}` : both;
    }
    return JSON.stringify(v);
  } else text = String(v);
  return unit && typeof v === "number" ? `${text} ${unit}` : text;
}
