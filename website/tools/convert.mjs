// Converts the hand-written HTML site (site/) to MDX pages for the Astro site (website/).
//
//   bun tools/convert.mjs                 every page, every language (the one-time migration)
//   bun tools/convert.mjs --only sdk-,build-from-source   only pages whose names start so (gen-sdk.mjs)
//   bun tools/convert.mjs --lang en       only one language
//
// Writes src/content/docs/<lang>/<page>.mdx (index.html becomes <lang>/index.mdx) and, on a full
// run, src/data/nav.json and src/data/i18n.json from site/assets/app.js. After the migration the
// MDX files are the source: edit them, not site/. Only the SDK pages are still generated from HTML
// (site/tools/gen-sdk.mjs writes them, tools/gen-sdk.mjs converts them).
import { readFileSync, writeFileSync, readdirSync, existsSync, mkdirSync } from "node:fs";
import { createHash } from "node:crypto";
import { join, dirname, resolve, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "parse5";
import { slugify } from "../src/plugins/slug.mjs";
import { PATCHES, NAV_ADD } from "./patches.mjs";
import { mdxHash } from "./lib.mjs";

const web = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const site = resolve(web, "../site");
const out = join(web, "src/content/docs");
const LANGS = ["en", "vi", "zh", "ja"];
const arg = (name) => { const i = process.argv.indexOf(name); return i > 0 ? process.argv[i + 1] : null; };

// ------------------------------------------------------------------ DOM helpers

const attr = (n, name) => n.attrs?.find((a) => a.name === name)?.value ?? null;
const has = (n, name) => !!n.attrs?.some((a) => a.name === name);
const classes = (n) => (attr(n, "class") || "").split(/\s+/).filter(Boolean);
const isEl = (n) => !!n.tagName;
const kids = (n) => (n.tagName === "template" ? n.content.childNodes : n.childNodes || []);
const text = (n) => (n.nodeName === "#text" ? n.value : kids(n).map(text).join(""));
const find = (n, pred) => { if (pred(n)) return n; for (const c of kids(n)) { const r = find(c, pred); if (r) return r; } return null; };
const findAll = (n, pred, acc = []) => { if (pred(n)) acc.push(n); for (const c of kids(n)) findAll(c, pred, acc); return acc; };
const INLINE = new Set(["a", "code", "b", "strong", "em", "i", "kbd", "sup", "sub", "span", "br", "small", "img", "abbr", "u", "s", "svg", "mark", "time"]);
const isInline = (n) => n.nodeName === "#text" || (isEl(n) && INLINE.has(n.tagName) && !(n.tagName === "a" && /\b(card|tile|btn|pill)\b/.test(attr(n, "class") || "")));
const q = (s) => s.replace(/"/g, "&quot;");
const attrsOf = (n, skip = []) => (n.attrs || []).filter((a) => !skip.includes(a.name))
  .map((a) => (a.value === "" && /^(data-verify|open|hidden)$/.test(a.name) ? ` ${a.name}` : ` ${a.name}="${q(a.value)}"`)).join("");

// ------------------------------------------------------------------ inline

/** Escape text so MDX shows it as written. */
function esc(s) {
  return s
    .replace(/[\\`*{}[\]<>~|]/g, "\\$&")
    .replace(/(^|[^A-Za-z0-9])_|_(?=[^A-Za-z0-9]|$)/g, (m) => m.replace("_", "\\_"))
    .replace(/&(?=[a-zA-Z#][a-zA-Z0-9]*;)/g, "&amp;");
}
function codeSpan(s) {
  s = s.replace(/\s+/g, " ");
  const runs = s.match(/`+/g) || [];
  const fence = "`".repeat(Math.max(0, ...runs.map((r) => r.length)) + 1);
  const pad = fence.length > 1 || /^ | $/.test(s) ? " " : "";
  return fence + pad + s + pad + fence;
}
/** Wrap with a Markdown marker, or with the tag when a word character touches it (flanking rules). */
function mark(n, marker, inner, before, after) {
  if (!inner.trim()) return inner;
  const tight = /[A-Za-z0-9]$/.test(before) || /^[A-Za-z0-9]/.test(after) || /^\s|\s$/.test(inner);
  return tight ? `<${n.tagName}>${inner}</${n.tagName}>` : marker + inner + marker;
}
function inline(nodes) {
  let s = "";
  nodes.forEach((n, i) => {
    const next = nodes[i + 1] ? text(nodes[i + 1]) : "";
    s += inlineNode(n, s, next);
  });
  return s;
}
function inlineNode(n, before, after) {
  if (n.nodeName === "#text") return esc(n.value.replace(/\s+/g, " "));
  if (n.nodeName === "#comment" || !isEl(n)) return "";
  const t = n.tagName, inner = () => inline(kids(n));
  switch (t) {
    case "code": return codeSpan(text(n));
    case "b": case "strong": return mark(n, "**", inner(), before, after);
    case "em": case "i": return mark(n, "*", inner(), before, after);
    case "br": return "<br />";
    case "a": return link(n, inner());
    case "img": return image(n);
    case "svg": return svg(n);
    default: return `<${t}${attrsOf(n)}>${inner()}</${t}>`;
  }
}
/** A relative link that leaves site/ (e.g. ../../examples/web-viewer/) goes to the repository on GitHub. */
let pageDir = site;
function fixHref(href) {
  if (/^([a-z]+:|#|\/)/.test(href)) return href;
  const [file, anchor] = href.split("#");
  const abs = resolve(pageDir, file);
  if (!relative(site, abs).startsWith("..")) return href;
  const rel = relative(resolve(site, ".."), abs).replace(/\\/g, "/");
  return `https://github.com/chuongmep/ifc-next/tree/main/${rel}${href.endsWith("/") ? "/" : ""}${anchor ? "#" + anchor : ""}`;
}
function link(n, inner) {
  for (const a of n.attrs || []) if (a.name === "href") a.value = fixHref(a.value);
  const href = attr(n, "href") || "";
  if (classes(n).length || has(n, "target") || has(n, "title")) return `<a${attrsOf(n)}>${inner}</a>`;
  return `[${inner}](${/[\s()<>]/.test(href) ? `<${href}>` : href})`;
}
function image(n) {
  if (has(n, "width") || has(n, "height") || classes(n).length) return `<img${attrsOf(n)} />`;
  return `![${esc(attr(n, "alt") || "")}](${attr(n, "src")})`;
}
const svg = (n) => serialize(n).replace(/\s+/g, " ");
function serialize(n) {
  if (n.nodeName === "#text") return n.value;
  if (!isEl(n)) return "";
  const inner = kids(n).map(serialize).join("");
  return inner ? `<${n.tagName}${attrsOf(n)}>${inner}</${n.tagName}>` : `<${n.tagName}${attrsOf(n)} />`;
}

// ------------------------------------------------------------------ blocks

const LANG = { ps: "powershell", ps1: "powershell", rs: "rust", py: "python", cs: "csharp", kt: "kotlin", rb: "ruby", ts: "typescript" };

function fence(n) {
  const code = find(n, (x) => x.tagName === "code") || n;
  const body = text(code).replace(/\r/g, "").replace(/\n$/, "");
  const lang = LANG[attr(n, "data-lang")] || attr(n, "data-lang") || "text";
  const meta = [has(n, "data-verify") && "verify",
    attr(n, "data-title") && `title="${attr(n, "data-title")}"`,
    attr(n, "data-source") && `source="${attr(n, "data-source")}"`].filter(Boolean);
  const ticks = "`".repeat(Math.max(3, ...(body.match(/^`{3,}/gm) || []).map((r) => r.length + 1)));
  return `${ticks}${lang}${meta.length ? " " + meta.join(" ") : ""}\n${body}\n${ticks}`;
}
const indent = (s, by) => s.split("\n").map((l) => (l ? by + l : l)).join("\n");

function list(n) {
  const ordered = n.tagName === "ol";
  let k = Number(attr(n, "start") || 1);
  const items = kids(n).filter((c) => c.tagName === "li").map((li) => {
    const marker = ordered ? `${k++}. ` : "- ";
    const body = blocks(kids(li)).join("\n\n") || " ";
    return marker + indent(body, " ".repeat(marker.length)).slice(marker.length);
  });
  const loose = kids(n).some((li) => li.tagName === "li" && kids(li).some((c) => isEl(c) && !isInline(c)));
  return items.join(loose ? "\n\n" : "\n");
}

function table(n) {
  const rows = findAll(n, (x) => x.tagName === "tr");
  const cells = (tr) => kids(tr).filter((c) => c.tagName === "td" || c.tagName === "th");
  const simple = rows.length > 1 && cells(rows[0]).every((c) => c.tagName === "th") &&
    rows.every((r) => cells(r).every((c) => !has(c, "colspan") && !has(c, "rowspan") && kids(c).every(isInline)) && cells(r).length === cells(rows[0]).length);
  if (!simple) return jsxTable(n, rows, cells);
  const cell = (c) => inline(kids(c)).trim().replace(/(?<!\\)\|/g, "\\|") || " ";
  const head = cells(rows[0]);
  const body = rows.slice(1);
  const align = head.map((h, i) => (body.every((r) => classes(cells(r)[i]).includes("num")) ? "--:" : "---"));
  return [`| ${head.map(cell).join(" | ")} |`, `|${align.join("|")}|`, ...body.map((r) => `| ${cells(r).map(cell).join(" | ")} |`)].join("\n");
}
function jsxTable(n, rows, cells) {
  const cell = (c) => {
    const blockish = !kids(c).every(isInline);
    const inner = blockish ? `\n\n${blocks(kids(c)).join("\n\n")}\n\n` : inline(kids(c)).trim();
    return `<${c.tagName}${attrsOf(c)}>${inner}</${c.tagName}>`;
  };
  return `<table${attrsOf(n)}>\n${rows.map((r) => `<tr>${cells(r).map(cell).join("")}</tr>`).join("\n")}\n</table>`;
}

function tabs(n) {
  const panels = kids(n).filter((c) => isEl(c) && attr(c, "data-tab") != null);
  return `<Tabs>\n${panels.map((p) => `<Tab label="${q(attr(p, "data-tab"))}">\n\n${blocks(kids(p)).join("\n\n")}\n\n</Tab>`).join("\n")}\n</Tabs>`;
}
function cards(n) {
  const items = kids(n).filter(isEl).map((c) => {
    const h = find(c, (x) => /^h[3-6]$/.test(x.tagName || ""));
    const rest = kids(c).filter((x) => x !== h && !(x.nodeName === "#text" && !x.value.trim()));
    const href = attr(c, "href");
    const body = rest.length && rest.every(isInline) ? inline(rest).trim() : blocks(rest).join("\n\n");
    const t = h ? text(h).replace(/\s+/g, " ").trim() : "";
    return `<Card${href ? ` href="${q(href)}"` : ""} title="${q(t)}">${body.includes("\n") ? `\n\n${body}\n\n` : body}</Card>`;
  });
  return `<Cards>\n${items.join("\n")}\n</Cards>`;
}
function definitions(n) {
  const out = [];
  for (const c of kids(n).filter(isEl)) {
    if (c.tagName === "dt") out.push((out.length ? "\n" : "") + inline(kids(c)).trim());
    else out.push(": " + inline(kids(c)).trim());
  }
  return out.join("\n");
}
function wrap(n, tag = n.tagName) {
  const body = blocks(kids(n)).join("\n\n");
  return `<${tag}${attrsOf(n)}>\n\n${body}\n\n</${tag}>`;
}

function heading(n) {
  const level = Number(n.tagName[1]);
  const id = attr(n, "id");
  const md = inline(kids(n)).trim();
  const rest = (n.attrs || []).filter((a) => a.name !== "id");
  if (rest.length) return `<${n.tagName}${attrsOf(n)}>${md}</${n.tagName}>`;
  const auto = slugify(text(n).replace(/\s+/g, " ").trim());
  return "#".repeat(level) + " " + md + (id && id !== auto ? ` {#${id}}` : "");
}

function block(n) {
  if (!isEl(n)) return null;
  const t = n.tagName, cls = classes(n);
  if (/^h[1-6]$/.test(t)) return heading(n);
  switch (t) {
    case "p": {
      const md = inline(kids(n)).trim();
      if (!md) return null;
      return n.attrs?.length ? `<p${attrsOf(n)}>${md}</p>` : md.replace(/^(\d+)\. /, "$1\\. ").replace(/^([-+#>]) /, "\\$1 ");
    }
    case "pre": return fence(n);
    case "ul": case "ol":
      if (cls.includes("steps")) return `<Steps>\n\n${list(n)}\n\n</Steps>`;
      return n.attrs?.length ? `<div class="${cls.join(" ")}">\n\n${list(n)}\n\n</div>` : list(n);
    case "table": return table(n);
    case "dl": return definitions(n);
    case "hr": return "---";
    case "blockquote": return blocks(kids(n)).join("\n\n").split("\n").map((l) => "> " + l).join("\n");
    case "details": {
      const s = kids(n).find((c) => c.tagName === "summary");
      return `<details${attrsOf(n)}>\n<summary>${s ? inline(kids(s)).trim() : ""}</summary>\n\n${blocks(kids(n).filter((c) => c !== s)).join("\n\n")}\n\n</details>`;
    }
    case "script": case "style": case "template": return null;
    case "div":
      if (cls.includes("tabs")) return tabs(n);
      if (cls.includes("cards")) return cards(n);
      if (cls.includes("table-wrap")) return blocks(kids(n)).join("\n\n");
      if (cls.includes("callout")) return `<Callout${cls.includes("warn") ? ' type="warn"' : ""}>\n\n${blocks(kids(n)).join("\n\n")}\n\n</Callout>`;
      return wrap(n);
    default: return wrap(n);
  }
}

/** Block children: runs of inline nodes become one paragraph. */
function blocks(nodes) {
  const out = [];
  let run = [];
  const flush = () => {
    const md = inline(run).trim();
    if (md) out.push(md);
    run = [];
  };
  for (const n of nodes) {
    if (n.nodeName === "#comment") continue;
    if (isInline(n)) { run.push(n); continue; }
    flush();
    const b = block(n);
    if (b != null && b !== "") out.push(b);
  }
  flush();
  return out;
}

// ------------------------------------------------------------------ pages

const yaml = (v) => JSON.stringify(v);

function convertPage(file, lang, name) {
  const html = readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  pageDir = dirname(file);
  const doc = parse(html);
  const main = find(doc, (n) => n.tagName === "main");
  const body = find(doc, (n) => n.tagName === "body");
  const meta = (key) => attr(find(doc, (n) => n.tagName === "meta" && (attr(n, "name") === key || attr(n, "property") === key)) || {}, "content");
  const isHome = name === "index";
  const h1 = isHome ? null : kids(main).find((n) => n.tagName === "h1");
  const titleTag = text(find(doc, (n) => n.tagName === "title") || { nodeName: "#text", value: "" }).trim();
  // a "new" / "beta" / "draft" mark in the title becomes the badge field
  const mark = h1 && kids(h1).find((n) => isEl(n) && /\b(tag|badge)\b/.test(attr(n, "class") || ""));
  const title = h1 ? kids(h1).filter((n) => n !== mark).map(text).join("").replace(/\s+/g, " ").trim() : titleTag;
  const fm = { title, badge: mark ? text(mark).trim() : undefined, description: meta("description") || undefined, updated: attr(body, "data-updated") || undefined };
  if (lang !== "en") fm.source = translationSource(name, lang, meta("ifcnext-source"));
  const parts = blocks(kids(main).filter((n) => n !== h1));
  let md = parts.join("\n\n") + "\n";
  for (const p of PATCHES.filter((x) => x.page === name && (x.lang || "en") === lang)) md = p.apply(md);
  const front = Object.entries(fm).filter(([, v]) => v != null).map(([k, v]) => `${k}: ${yaml(v)}`).join("\n");
  return `---\n${front}\n---\n\n${md}`;
}

/** A translation records which English MDX it follows: the current one if it was up to date, else "stale". */
function translationSource(name, lang, hash) {
  const enFile = join(site, name === "index" ? "index.html" : `docs/${name}.html`);
  const enHash = createHash("sha1").update(readFileSync(enFile, "utf8").replace(/\r\n/g, "\n")).digest("hex").slice(0, 12);
  return hash === enHash ? "current" : "stale";
}

function pagesOf(lang) {
  const base = lang === "en" ? site : join(site, lang);
  if (!existsSync(base)) return [];
  const docs = readdirSync(join(base, "docs")).filter((f) => f.endsWith(".html")).map((f) => [join(base, "docs", f), f.slice(0, -5)]);
  return existsSync(join(base, "index.html")) ? [[join(base, "index.html"), "index"], ...docs] : docs;
}

function main() {
  const only = arg("--only")?.split(","), langs = arg("--lang") ? [arg("--lang")] : LANGS;
  let n = 0;
  const later = [];
  for (const lang of langs) {
    mkdirSync(join(out, lang), { recursive: true });
    for (const [file, name] of pagesOf(lang)) {
      if (only && !only.some((o) => name.startsWith(o))) continue;
      const mdx = convertPage(file, lang, name);
      if (/source: "current"/.test(mdx)) later.push([lang, name]);
      writeFileSync(join(out, lang, `${name}.mdx`), mdx);
      n++;
    }
  }
  stampCurrent(later);
  if (!only) writeNav();
  console.log(`converted ${n} page(s) to ${out}`);
}

/** "current" becomes the hash of the English MDX just written (what tools/check.mjs compares). */
function stampCurrent(list) {
  for (const [lang, name] of list) {
    const en = join(out, "en", `${name}.mdx`);
    if (!existsSync(en)) continue;
    const hash = mdxHash(readFileSync(en, "utf8"));
    const f = join(out, lang, `${name}.mdx`);
    writeFileSync(f, readFileSync(f, "utf8").replace('source: "current"', `source: "${hash}"`));
  }
}

function writeNav() {
  const app = readFileSync(join(site, "assets/app.js"), "utf8");
  const grab = (start, end) => app.slice(app.indexOf(start) + start.length, app.indexOf(end, app.indexOf(start)));
  const NAV = new Function(`return ${grab("var NAV =", "var PAGES")}`.replace(/;\s*$/, ""))();
  const L10N = new Function(`return ${grab("var L10N =", "var LANG =")}`.trim().replace(/;$/, ""))();
  const nav = NAV.map(([section, pages]) => ({ section, pages: pages.map(([slug, title, tag]) => ({ slug, title, ...(tag ? { tag } : {}) })) }));
  for (const [section, slug, title, tr] of NAV_ADD) {
    nav.find((s) => s.section === section).pages.push({ slug, title });
    for (const [l, text] of Object.entries(tr)) L10N[l].pages[slug] = text;
  }
  mkdirSync(join(web, "src/data"), { recursive: true });
  writeFileSync(join(web, "src/data/nav.json"), JSON.stringify(nav, null, 2) + "\n");
  writeFileSync(join(web, "src/data/i18n.json"), JSON.stringify(L10N, null, 2) + "\n");
}

main();
