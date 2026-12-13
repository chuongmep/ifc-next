// End-to-end check of the docs site in a real browser, with Playwright: every page in every
// language at desktop and phone width (loads, no script errors or 404s, no horizontal overflow,
// sidebar/pager/logo stay in the language, in-page anchors, copy buttons, tabs), then the
// language menu, search, tabs, copy, theme and the phone menu.
//
//   npm install --no-save playwright-core
//   npx playwright-core install chromium        # or use an installed browser: PW_CHANNEL=msedge / chrome
//   node site/tools/e2e.mjs
import { chromium } from "playwright-core";
import { spawn } from "node:child_process";
import { readdirSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const site = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const PORT = 4190, BASE = `http://127.0.0.1:${PORT}/`;
const LANGS = ["en", "vi", "zh", "ja"];
const docs = readdirSync(join(site, "docs")).filter((f) => f.endsWith(".html")).map((f) => f.slice(0, -5));
const pageList = [];
for (const l of LANGS) {
  const pre = l === "en" ? "" : l + "/";
  pageList.push({ lang: l, slug: null, path: pre + "index.html" });
  for (const s of docs) pageList.push({ lang: l, slug: s, path: `${pre}docs/${s}.html` });
}

const server = spawn(process.execPath, [join(site, "tools/serve.mjs"), String(PORT)], { stdio: "ignore" });
await new Promise((r) => setTimeout(r, 700));
const browser = await chromium.launch(process.env.PW_CHANNEL ? { channel: process.env.PW_CHANNEL } : {});
const problems = [];
const bad = (p, msg) => problems.push(`${p.path}: ${msg}`);

async function checkPage(ctx, p, width) {
  const page = await ctx.newPage();
  const errors = [], failed = [];
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("requestfailed", (r) => failed.push(`${r.url()} (${r.failure()?.errorText})`));
  page.on("response", (r) => { if (r.status() >= 400 && r.url().startsWith(BASE)) failed.push(`${r.url()} → ${r.status()}`); });
  const res = await page.goto(BASE + p.path, { waitUntil: "load" });
  if (!res || res.status() !== 200) { bad(p, `HTTP ${res?.status()}`); await page.close(); return; }
  await page.waitForTimeout(50);
  const info = await page.evaluate(({ slug, lang }) => {
    const q = (s) => document.querySelector(s), qa = (s) => [...document.querySelectorAll(s)];
    const side = qa(".sidebar a");
    const prefix = lang === "en" ? "/docs/" : `/${lang}/docs/`;
    const offenders = [];
    // elements wider than the viewport that are not scroll containers (pre, table-wrap) or inside one
    const vw = document.documentElement.clientWidth;
    for (const el of qa("main *, .topbar *")) {
      if (el.closest("pre, .table-wrap, .tabs .tab-list, .results")) continue;
      const r = el.getBoundingClientRect();
      if (r.width && r.right > vw + 2 && getComputedStyle(el).position !== "fixed") offenders.push(el.tagName.toLowerCase() + "." + el.className + " " + (el.textContent || "").trim().slice(0, 40));
    }
    return {
      lang: document.documentElement.lang,
      title: document.title,
      h1: (q("h1")?.textContent || "").trim(),
      topbar: !!q(".topbar"),
      select: q("select.lang")?.value,
      sideCount: side.length,
      sideWrong: side.filter((a) => !new URL(a.href).pathname.startsWith(prefix)).map((a) => a.getAttribute("href")).slice(0, 3),
      active: q(".sidebar a.active") ? new URL(q(".sidebar a.active").href).pathname : null,
      sideFirst: side[0]?.textContent.trim(),
      badAnchors: qa("main a[href^='#']").map((a) => a.getAttribute("href").slice(1)).filter((id) => id && !document.getElementById(decodeURIComponent(id))),
      tocCount: qa(".toc a").length,
      heads: qa("main h2, main h3").length,
      headsNoId: qa("main h2, main h3").filter((h) => !h.id).length,
      pres: qa("main pre").length, copies: qa("main pre > button.copy").length,
      copyText: q("main pre > button.copy")?.textContent,
      tabs: qa(".tabs").length, tabsOk: qa(".tabs").every((t) => t.querySelectorAll(":scope > .panel.on").length === 1),
      brokenImgs: qa("img").filter((i) => !i.complete || !i.naturalWidth).map((i) => i.getAttribute("src")),
      scrollW: document.documentElement.scrollWidth, clientW: vw, offenders: offenders.slice(0, 3),
      logo: new URL(q(".topbar .logo").href).pathname,
      pager: qa(".pager a").map((a) => new URL(a.href).pathname),
    };
  }, p);

  const want = p.lang;
  if (errors.length) bad(p, `console errors: ${errors.slice(0, 3).join(" | ")}`);
  if (failed.length) bad(p, `failed requests: ${failed.slice(0, 3).join(" | ")}`);
  if (info.lang !== want) bad(p, `html lang ${info.lang}`);
  if (!info.title || /undefined/.test(info.title)) bad(p, `title "${info.title}"`);
  if (!info.h1) bad(p, "no h1");
  if (!info.topbar) bad(p, "no top bar");
  if (info.select !== want) bad(p, `language menu shows ${info.select}`);
  const homePath = want === "en" ? "/index.html" : `/${want}/index.html`;
  if (info.logo !== homePath) bad(p, `logo goes to ${info.logo}`);
  if (info.brokenImgs.length) bad(p, `broken images ${info.brokenImgs.join(", ")}`);
  if (info.scrollW > info.clientW + 2) bad(p, `horizontal overflow at ${width}px: ${info.scrollW} > ${info.clientW}; ${info.offenders.join(" ; ")}`);
  if (info.pres !== info.copies) bad(p, `${info.pres} code blocks, ${info.copies} copy buttons`);
  if (!info.tabsOk) bad(p, "a tab group has no visible panel");
  if (p.slug) {
    if (info.sideCount !== docs.length) bad(p, `sidebar has ${info.sideCount} links, ${docs.length} pages`);
    if (info.sideWrong.length) bad(p, `sidebar links leave the language: ${info.sideWrong.join(", ")}`);
    const self = (want === "en" ? "/docs/" : `/${want}/docs/`) + p.slug + ".html";
    if (info.active !== self) bad(p, `active sidebar link ${info.active}`);
    if (info.badAnchors.length) bad(p, `in-page links to missing ids: ${info.badAnchors.join(", ")}`);
    if (info.heads && info.tocCount !== info.heads) bad(p, `toc ${info.tocCount} for ${info.heads} headings`);
    if (want !== "en" && info.headsNoId) bad(p, `${info.headsNoId} headings without id`);
    if (want !== "en" && info.sideFirst === "Introduction") bad(p, "sidebar not translated");
    if (want !== "en" && info.copyText === "Copy") bad(p, "copy button not translated");
    for (const u of info.pager) if (!u.startsWith(want === "en" ? "/docs/" : `/${want}/docs/`)) bad(p, `pager link ${u}`);
  }
  await page.close();
  return info;
}

// 1. every page, desktop and phone width
for (const [width, height] of [[1280, 900], [390, 844]]) {
  const ctx = await browser.newContext({ viewport: { width, height } });
  const queue = [...pageList];
  await Promise.all(Array.from({ length: 6 }, async () => {
    while (queue.length) { const p = queue.shift(); try { await checkPage(ctx, p, width); } catch (e) { bad(p, `${width}px: ${e.message.split("\n")[0]}`); } }
  }));
  await ctx.close();
}

// 2. interactions: language menu, search, tabs, copy, mobile menu, theme
const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 }, permissions: ["clipboard-read", "clipboard-write"] });
const page = await ctx.newPage();
page.on("pageerror", (e) => problems.push(`interaction: page error ${e}`));
const queries = { en: "units", vi: "đơn vị", zh: "单位", ja: "単位" };
for (const from of LANGS) {
  for (const to of LANGS) {
    if (from === to) continue;
    const pre = from === "en" ? "" : from + "/";
    await page.goto(`${BASE}${pre}docs/querying.html#units`);
    await Promise.all([page.waitForURL((u) => u.pathname === (to === "en" ? "/docs/querying.html" : `/${to}/docs/querying.html`)), page.selectOption("select.lang", to)]);
    const u = new URL(page.url());
    if (u.hash !== "#units") problems.push(`language ${from}→${to}: anchor lost (${page.url()})`);
    if ((await page.evaluate(() => document.documentElement.lang)) !== to) problems.push(`language ${from}→${to}: wrong page`);
  }
  // search in that language
  const pre = from === "en" ? "" : from + "/";
  await page.goto(`${BASE}${pre}docs/introduction.html`);
  await page.fill(".search input", queries[from]);
  await page.waitForTimeout(150);
  const hits = await page.$$eval(".results a", (as) => as.map((a) => new URL(a.href).pathname));
  if (!hits.length) problems.push(`search ${from} "${queries[from]}": no results`);
  else {
    if (hits.some((h) => !h.startsWith(from === "en" ? "/docs/" : `/${from}/docs/`))) problems.push(`search ${from}: results in another language: ${hits.slice(0, 2)}`);
    await Promise.all([page.waitForNavigation(), page.keyboard.press("Enter")]);
    if (!/\.html/.test(page.url())) problems.push(`search ${from}: Enter did not open a page`);
  }
  // home page language menu
  await page.goto(`${BASE}${pre}index.html`);
  const next = LANGS[(LANGS.indexOf(from) + 1) % LANGS.length];
  await Promise.all([page.waitForNavigation(), page.selectOption("select.lang", next)]);
  const want = next === "en" ? "/index.html" : `/${next}/index.html`;
  if (new URL(page.url()).pathname !== want) problems.push(`home ${from}→${next}: went to ${page.url()}`);
}
// tabs: click the second tab, it shows and is remembered on another page
await page.goto(`${BASE}vi/docs/parse.html`);
const tabNames = await page.$$eval(".tabs .tab-list button", (b) => b.map((x) => x.textContent));
if (tabNames.length >= 2) {
  await page.click(".tabs .tab-list button:nth-child(2)");
  const shown = await page.$eval(".tabs .panel.on", (p) => p.getAttribute("data-tab"));
  if (shown !== tabNames[1]) problems.push(`tabs: clicked ${tabNames[1]}, shown ${shown}`);
  await page.goto(`${BASE}zh/docs/querying.html`);
  const kept = await page.$eval(".tabs .panel.on", (p) => p.getAttribute("data-tab"));
  if (kept !== tabNames[1]) problems.push(`tabs: choice not remembered across pages (${kept})`);
}
// copy button copies the command, not the prompt or output
await page.goto(`${BASE}ja/docs/parse.html`);
await page.click("main pre[data-lang='sh'] > button.copy");
const clip = await page.evaluate(() => navigator.clipboard.readText());
if (!/^ifcnext /.test(clip)) problems.push(`copy: clipboard has "${clip.slice(0, 60)}"`);
const copied = await page.$eval("main pre[data-lang='sh'] > button.copy", (b) => b.textContent);
if (copied !== "コピーしました") problems.push(`copy: button says "${copied}"`);
// theme toggle
const before = await page.evaluate(() => document.documentElement.dataset.theme);
await page.click(".topbar .theme");
const after = await page.evaluate(() => document.documentElement.dataset.theme);
if (before === after) problems.push("theme toggle does nothing");
await page.click(".topbar .theme");
await ctx.close();

// mobile menu
const mctx = await browser.newContext({ viewport: { width: 390, height: 844 } });
const m = await mctx.newPage();
await m.goto(`${BASE}zh/docs/cli.html`);
await m.click(".menu-btn");
const open = await m.evaluate(() => document.body.classList.contains("nav-open") && getComputedStyle(document.querySelector(".sidebar")).visibility !== "hidden");
if (!open) problems.push("mobile: menu button does not open the sidebar");
const sel = await m.isVisible("select.lang");
if (!sel) problems.push("mobile: language menu hidden");
await m.waitForTimeout(400);
for (const w of [320, 390]) {
  await m.setViewportSize({ width: w, height: 700 });
  await m.goto(`${BASE}vi/docs/querying.html`);
  const clash = await m.evaluate(() => {
    const i = document.querySelector(".search input").getBoundingClientRect(), s = document.querySelector("select.lang").getBoundingClientRect();
    return i.right > s.left + 1 ? `search ends ${Math.round(i.right)}, language menu starts ${Math.round(s.left)}` : "";
  });
  if (clash) problems.push(`mobile ${w}px: ${clash}`);
}
await mctx.close();

await browser.close();
server.kill();
console.log(`${pageList.length} pages × 2 widths, ${LANGS.length * (LANGS.length - 1)} language switches, search in ${LANGS.length} languages`);
if (problems.length) { console.log(`\n${problems.length} problem(s):\n- ` + problems.join("\n- ")); process.exit(1); }
console.log("OK");
