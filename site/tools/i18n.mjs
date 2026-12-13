// Translations of the docs. site/<lang>/ mirrors site/: index.html and docs/*.html.
// English is the source; a translated page keeps the English page's structure exactly
// (code blocks, inline code, heading ids, links, tabs) and only its prose changes.
//
//   node site/tools/i18n.mjs prepare <lang> [page ...]   copy English pages that have no translation yet,
//                                                       ready to translate (all pages when none named)
//   node site/tools/i18n.mjs check [lang] [page ...]     structure equal to the English page; lists stale pages
//   node site/tools/i18n.mjs stale [lang]                pages whose English source changed since translation
//
// Each translated page records the English it was translated from in
// <meta name="ifcnext-source" content="HASH">. After updating a translation, run
// `node site/tools/i18n.mjs stamp <lang> <page>` to record the current English.
import { readFileSync, writeFileSync, existsSync, readdirSync, mkdirSync } from "node:fs";
import { createHash } from "node:crypto";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const LANGS = ["vi", "zh", "ja"];
export const site = resolve(dirname(fileURLToPath(import.meta.url)), "..");

const read = (p) => readFileSync(p, "utf8").replace(/\r\n/g, "\n");
const decode = (s) => s
  .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'")
  .replace(/&nbsp;/g, " ").replace(/&amp;/g, "&");
const strip = (s) => decode(s.replace(/<[^>]+>/g, ""));
const slugify = (t) => t.toLowerCase().replace(/[`'"’]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");

/** English pages, as paths under site/. */
export function englishPages() {
  return ["index.html", ...readdirSync(join(site, "docs")).filter((f) => f.endsWith(".html")).sort().map((f) => `docs/${f}`)];
}

export const sourceHash = (page) => createHash("sha1").update(read(join(site, page))).digest("hex").slice(0, 12);

/** h2/h3 without an id get the id app.js would give them from the English text, so anchors survive translation. */
function withIds(src) {
  return src.replace(/<h([23])(\s[^>]*)?>([\s\S]*?)<\/h\1>/g, (m, n, attrs = "", inner) =>
    /\sid="/.test(attrs) ? m : `<h${n}${attrs} id="${slugify(strip(inner))}">${inner}</h${n}>`);
}

/** One level deeper: data-root, relative links that leave the page's folder, the language's search index. */
function localize(src, page, lang, hash) {
  const isIndex = page === "index.html";
  let out = src
    .replace(/<html lang="[^"]*">/, `<html lang="${lang}">`)
    .replace(/data-root="([^"]*)"/, (_, r) => `data-root="../${r}"`)
    .replace(/(<script src="[^"]*assets\/search-index)\.js"/, `$1.${lang}.js"`)
    .replace(/<meta charset="utf-8">/, `<meta charset="utf-8">\n<meta name="ifcnext-source" content="${hash}">`);
  out = out.replace(/(\s(?:href|src)=")([^"]*)"/g, (m, pre, url) => {
    if (/^(https?:|mailto:|data:|javascript:|#)/.test(url) || url === "") return m;
    if (isIndex) return url.startsWith("docs/") ? m : `${pre}../${url}"`;
    if (url.startsWith("../") && url !== "../index.html" && !url.startsWith("../index.html#") && !url.startsWith("../docs/")) return `${pre}../${url}"`;
    return m;
  });
  return out;
}

/** What a translation must keep: the English page, made ready for <lang>. */
export function expected(page, lang) {
  return localize(withIds(read(join(site, page))), page, lang, sourceHash(page));
}

/** The parts of a page that translation must not change. */
function structure(src) {
  const pre = [...src.matchAll(/<pre[^>]*>[\s\S]*?<\/pre>/g)].map((m) => m[0]);
  const noPre = src.replace(/<pre[^>]*>[\s\S]*?<\/pre>/g, "");
  const code = [...noPre.matchAll(/<code>([\s\S]*?)<\/code>/g)].map((m) => m[1]).sort();
  const ids = [...src.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]).sort();
  const links = [...src.matchAll(/\s(?:href|src)="([^"]*)"/g)].map((m) => m[1]).sort();
  const tabs = [...src.matchAll(/data-tab="([^"]*)"/g)].map((m) => m[1]);
  const page = (src.match(/data-page="([^"]*)"/) || [])[1];
  const root = (src.match(/data-root="([^"]*)"/) || [])[1];
  const lang = (src.match(/<html lang="([^"]*)"/) || [])[1];
  return { pre, code, ids, links, tabs, page, root, lang };
}

function diffList(name, want, got) {
  const out = [];
  const count = (a) => a.reduce((m, x) => m.set(x, (m.get(x) || 0) + 1), new Map());
  const w = count(want), g = count(got);
  for (const [k, n] of w) if ((g.get(k) || 0) < n) out.push(`${name} missing: ${k.length > 120 ? k.slice(0, 120) + "…" : k}`);
  for (const [k, n] of g) if ((w.get(k) || 0) < n) out.push(`${name} not in English: ${k.length > 120 ? k.slice(0, 120) + "…" : k}`);
  return out;
}

/**
 * Problems of one translated page (empty when its structure matches the English page).
 * `stale`: it was translated from an older English page, so its code, ids, links and tabs
 * may differ from today's English: only what does not follow the English is checked
 * (page, root, lang, the ifcnext-source meta).
 */
export function checkPage(page, lang, { stale = false } = {}) {
  const file = join(site, lang, page);
  if (!existsSync(file)) return [`missing: run node site/tools/i18n.mjs prepare ${lang} ${page}`];
  const want = structure(expected(page, lang)), got = structure(read(file));
  const out = [];
  for (const k of ["page", "root", "lang"]) if (want[k] !== got[k]) out.push(`${k} is "${got[k]}", should be "${want[k]}"`);
  if (/<html lang="[^"]*">[\s\S]*<main/.test(read(file)) && !/<meta name="ifcnext-source"/.test(read(file))) out.push("no <meta name=\"ifcnext-source\">");
  if (stale) return out;
  if (want.pre.length !== got.pre.length) out.push(`${got.pre.length} code blocks, English has ${want.pre.length}`);
  else want.pre.forEach((p, i) => { if (p !== got.pre[i]) out.push(`code block ${i + 1} differs from English (code is not translated):\n      ${got.pre[i].slice(0, 160).replace(/\n/g, "⏎")}`); });
  out.push(...diffList("inline <code>", want.code, got.code));
  out.push(...diffList("id", want.ids, got.ids));
  out.push(...diffList("link", want.links, got.links));
  if (want.tabs.join("|") !== got.tabs.join("|")) out.push(`tabs ${got.tabs.join(", ")}; English: ${want.tabs.join(", ")}`);
  return out;
}

/** Translated pages whose English changed since they were translated. */
export function stalePages(lang) {
  return englishPages().filter((p) => {
    const f = join(site, lang, p);
    if (!existsSync(f)) return false;
    const m = read(f).match(/<meta name="ifcnext-source" content="([^"]+)">/);
    return !m || m[1] !== sourceHash(p);
  });
}

function prepare(lang, pages) {
  let n = 0;
  for (const p of pages) {
    const f = join(site, lang, p);
    if (existsSync(f)) continue;
    mkdirSync(dirname(f), { recursive: true });
    writeFileSync(f, expected(p, lang));
    n++;
  }
  console.log(`${lang}: ${n} page(s) prepared`);
}

/** Record the current English as the source of translated pages; false when one has no ifcnext-source meta. */
function stamp(lang, pages) {
  const meta = /(<meta name="ifcnext-source" content=")[^"]*(">)/;
  let ok = true;
  for (const p of pages) {
    const f = join(site, lang, p);
    if (!existsSync(f)) { console.log(`${lang}/${p}: no translation, skipped`); continue; }
    const src = read(f);
    if (!meta.test(src)) { console.error(`${lang}/${p}: no <meta name="ifcnext-source">, not stamped`); ok = false; continue; }
    writeFileSync(f, src.replace(meta, `$1${sourceHash(p)}$2`));
    console.log(`${lang}/${p}: stamped`);
  }
  return ok;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [cmd, lang, ...rest] = process.argv.slice(2);
  const norm = (p) => (p.endsWith(".html") ? p : `${p}.html`).replace(/^(?!docs\/|index\.html)/, "docs/");
  const pages = rest.length ? rest.map(norm) : englishPages();
  const langs = lang ? [lang] : LANGS;
  if (lang && !LANGS.includes(lang)) { console.error(`unknown language ${lang} (${LANGS.join(", ")})`); process.exit(2); }
  if (cmd === "prepare") langs.forEach((l) => prepare(l, pages));
  else if (cmd === "stamp") {
    // only pages named: stamping every page would mark untranslated changes as done
    if (!rest.length) { console.error("usage: node site/tools/i18n.mjs stamp [lang] <page ...>"); process.exit(2); }
    const ok = langs.map((l) => stamp(l, pages)).every(Boolean);
    process.exit(ok ? 0 : 1);
  }
  else if (cmd === "stale") langs.forEach((l) => console.log(`${l}: ${stalePages(l).join(" ") || "none"}`));
  else if (cmd === "check") {
    let bad = 0;
    for (const l of langs) for (const p of pages) {
      const probs = checkPage(p, l);
      if (probs.length) { bad++; console.log(`${l}/${p}:\n  - ${probs.join("\n  - ")}`); }
    }
    console.log(bad ? `${bad} page(s) with problems` : "OK");
    process.exit(bad ? 1 : 0);
  } else {
    console.error("usage: node site/tools/i18n.mjs prepare|check|stale|stamp [lang] [page ...]");
    process.exit(2);
  }
}
