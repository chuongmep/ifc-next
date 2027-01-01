// Checks the MDX sources of the docs site. No dependencies.
//
//   bun tools/check.mjs            # links, anchors, sidebar, examples, translations
//   bun tools/check.mjs --no-run   # skip running the examples
//
// 1. Every internal link and src points to a page or a file of the site, and every #anchor exists.
// 2. Every page of the sidebar (src/data/nav.json) exists, and every English page is in it.
// 3. Every code fence marked `verify` (```sh verify) is run against the real `ifcnext` binary (from
//    the repository root, with Git Bash or sh) and its output must match. Expected lines may use "…"
//    for "anything"; a line that is only "…" skips any number of lines. HTTP examples use
//    localhost:8080: the check starts `ifcnext serve --root crates/ifcnext-core/tests/data` for them.
// 3b. A fence with source="path" must show that repository file exactly.
// 4. Translations (src/content/docs/vi, zh, ja) that are up to date keep the English page's code,
//    heading ids and links; stale and untranslated pages are listed.
//
// 5. Every <Video name> is in src/data/videos.json, every video there is used, and an up-to-date
//    translation shows the videos of its English page.
//
// The binary is $IFCNEXT_BIN, else target/release/ifcnext(.exe).
import { readFileSync, existsSync, readdirSync } from "node:fs";
import { join, dirname, resolve, posix } from "node:path";
import { fileURLToPath } from "node:url";
import { slugify } from "../src/plugins/slug.mjs";
import { mdxHash } from "./lib.mjs";
import { runExamples } from "./verify.mjs";

const web = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repo = resolve(web, "..");
const content = join(web, "src/content/docs");
const LANGS = ["en", "vi", "zh", "ja"];
const problems = [];
const fail = (where, msg) => problems.push(`${where}: ${msg}`);

// ------------------------------------------------------------------ reading MDX

/** Split MDX into code fences ({lang, meta, code}) and the prose between them. */
function parseMdx(src) {
  const lines = src.replace(/\r\n/g, "\n").replace(/^---\n[\s\S]*?\n---\n/, "").split("\n");
  const fences = [], prose = [];
  for (let i = 0; i < lines.length; i++) {
    const open = lines[i].match(/^(\s*)(`{3,}|~{3,})\s*([^\s`]*)\s*(.*)$/);
    if (!open) { prose.push(lines[i]); continue; }
    const [, pad, mark, lang, meta] = open, body = [];
    const close = new RegExp(`^\\s*${mark[0] === "`" ? "`" : "~"}{${mark.length},}\\s*$`);
    for (i++; i < lines.length && !close.test(lines[i]); i++) body.push(lines[i].startsWith(pad) ? lines[i].slice(pad.length) : lines[i].trimStart());
    fences.push({ lang, meta, code: body.join("\n") });
  }
  return { fences, prose: prose.join("\n") };
}

/** Plain text of a heading as the browser shows it (tags dropped, their text kept). */
const plain = (s) => s.replace(/<[^>]+>/g, "").replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
  .replace(/`+([^`]*)`+/g, "$1").replace(/(\*\*|__|\*)/g, "").replace(/\\(.)/g, "$1")
  .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&").trim();

function idsOf(prose) {
  const ids = new Set();
  for (const m of prose.matchAll(/^#{1,6} (.*?)(?:\s+\{#([\w-]+)\})?\s*$/gm)) ids.add(m[2] || slugify(plain(m[1])));
  for (const m of prose.matchAll(/\sid="([^"]+)"/g)) ids.add(m[1]);
  return ids;
}
function linksOf(prose) {
  const out = [];
  for (const m of prose.matchAll(/\]\((<[^>]+>|[^)\s]+)\)/g)) out.push(m[1].replace(/^<|>$/g, ""));
  for (const m of prose.matchAll(/\s(?:href|src)="([^"]+)"/g)) out.push(m[1]);
  return out;
}

// ------------------------------------------------------------------ the pages

const urlOf = (lang, slug) => (lang === "en" ? "" : `/${lang}`) + (slug === "index" ? "/index.html" : `/docs/${slug}.html`);
const pages = {};
for (const lang of LANGS) {
  const dir = join(content, lang);
  if (!existsSync(dir)) continue;
  // in one order everywhere: the examples of a page use files that the pages before it wrote
  for (const f of readdirSync(dir).filter((f) => f.endsWith(".mdx")).sort()) {
    const slug = f.slice(0, -4), src = readFileSync(join(dir, f), "utf8");
    const { fences, prose } = parseMdx(src);
    const source = (src.match(/^source:\s*"?([\w-]+)"?/m) || [])[1];
    pages[`${lang}/${slug}`] = { lang, slug, src, fences, prose, source, ids: idsOf(prose), url: urlOf(lang, slug) };
  }
}
const english = Object.values(pages).filter((p) => p.lang === "en");
const byUrl = new Map(Object.values(pages).map((p) => [p.url, p]));
// a page not translated yet is served in English at the translated address
for (const lang of LANGS.slice(1)) for (const p of english) if (!byUrl.has(urlOf(lang, p.slug))) byUrl.set(urlOf(lang, p.slug), p);

// files served besides the pages: public/, the copied engine and samples, the search index
const SAMPLES = readFileSync(join(web, "tools/copy-engine.mjs"), "utf8").match(/const SAMPLES = \{([^}]*)\}/)[1];
const generated = new Set([...SAMPLES.matchAll(/"([\w.-]+)":/g)].map((m) => `/samples/${m[1]}`));
const fileExists = (path) => existsSync(join(web, "public", path)) || generated.has(path) || /^\/(engine|search)\//.test(path);

// ------------------------------------------------------------------ 1. links and anchors

function checkLinks(p) {
  const base = posix.dirname(p.url) + "/";
  for (const link of linksOf(p.prose)) {
    if (/^(https?:|mailto:|data:|javascript:)/.test(link)) continue;
    const [file, anchor] = link.split("#");
    let path = file ? posix.normalize(file.startsWith("/") ? file : base + file) : p.url;
    if (path.endsWith("/")) path += "index.html";
    const target = byUrl.get(path);
    if (!target && !fileExists(path)) { fail(p.url, `broken link ${link}`); continue; }
    if (anchor && target && !target.ids.has(anchor)) fail(p.url, `missing anchor ${link}`);
  }
}
Object.values(pages).forEach(checkLinks);

// ------------------------------------------------------------------ 2. sidebar

const nav = JSON.parse(readFileSync(join(web, "src/data/nav.json"), "utf8")).flatMap((s) => s.pages.map((x) => x.slug));
for (const slug of nav) if (!pages[`en/${slug}`]) fail("src/data/nav.json", `sidebar page ${slug} has no src/content/docs/en/${slug}.mdx`);
for (const p of english) if (p.slug !== "index" && !nav.includes(p.slug)) fail(p.url, "not in the sidebar (src/data/nav.json)");

// ------------------------------------------------------------------ 3. examples and embedded files

const examples = english.flatMap((p) => p.fences.filter((f) => /(^|\s)verify(\s|$)/.test(f.meta)).map((f) => ({ page: p.url, code: f.code })));
const ran = process.argv.includes("--no-run") ? 0 : runExamples(examples, repo, fail);

let sources = 0;
for (const p of english) for (const f of p.fences) {
  const path = (f.meta.match(/source="([^"]+)"/) || [])[1];
  if (!path) continue;
  sources++;
  const file = join(repo, path);
  if (!existsSync(file)) { fail(p.url, `source ${path} does not exist`); continue; }
  const want = readFileSync(file, "utf8").replace(/\r\n/g, "\n").replace(/\n+$/, "");
  if (f.code !== want) fail(p.url, `code differs from ${path}: run bun run gen-sdk`);
}

// ------------------------------------------------------------------ 4. translations

/** Where the links of a page go, without its language prefix (vi pages link to /vi/...). */
function targets(p) {
  const base = posix.dirname(p.url) + "/";
  return linksOf(p.prose).filter((l) => !/^(https?:|mailto:)/.test(l)).map((l) => {
    const [file, anchor] = l.split("#");
    const path = file ? posix.normalize(file.startsWith("/") ? file : base + file) : "";
    return path.replace(/^\/(vi|zh|ja)(?=\/)/, "") + (anchor ? "#" + anchor : "");
  }).sort();
}

/** The names of the videos of a page, in order. */
const videosOf = (p) => [...p.prose.matchAll(/<Video\s+name="([^"]*)"/g)].map((m) => m[1]);

const stale = {}, missing = {};
for (const lang of LANGS.slice(1)) {
  stale[lang] = []; missing[lang] = [];
  for (const en of english) {
    const tr = pages[`${lang}/${en.slug}`];
    if (!tr) { missing[lang].push(en.slug); continue; }
    if (tr.source !== mdxHash(en.src)) { stale[lang].push(en.slug); continue; }
    const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
    if (!same(tr.fences.map((f) => f.code), en.fences.map((f) => f.code))) fail(tr.url, "code blocks differ from the English page");
    if (!same([...tr.ids].sort(), [...en.ids].sort())) fail(tr.url, "heading ids differ from the English page");
    if (!same(targets(tr), targets(en))) fail(tr.url, "links differ from the English page");
    if (!same(videosOf(tr), videosOf(en))) fail(tr.url, "videos differ from the English page");
  }
}

// ------------------------------------------------------------------ 5. videos

const videos = JSON.parse(readFileSync(join(web, "src/data/videos.json"), "utf8"));
for (const p of Object.values(pages)) for (const name of videosOf(p)) if (!videos[name]) fail(p.url, `video ${name} is not in src/data/videos.json`);
const shown = new Set(english.flatMap(videosOf));
for (const [name, v] of Object.entries(videos)) {
  if (!shown.has(name)) fail("src/data/videos.json", `video ${name} is on no English page`);
  for (const lang of LANGS) if (!v.title[lang]) fail("src/data/videos.json", `video ${name} has no title in ${lang}`);
}

console.log(`${english.length} pages (+${Object.keys(pages).length - english.length} translated), ${nav.length} in sidebar, ${examples.length} verify blocks (${ran} commands run), ${sources} embedded files checked`);
for (const lang of LANGS.slice(1)) {
  if (stale[lang].length) console.log(`${lang}: ${stale[lang].length} translation(s) older than the English page: ${stale[lang].join(" ")} (update, then bun tools/i18n.mjs stamp ${lang} <page>)`);
  if (missing[lang].length) console.log(`${lang}: not translated yet (shown in English): ${missing[lang].join(" ")}`);
}
if (problems.length) {
  console.error(`\n${problems.length} problem(s):\n- ` + problems.join("\n- "));
  process.exit(1);
}
console.log("OK");
