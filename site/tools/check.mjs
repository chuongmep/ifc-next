// Checks the docs site and rebuilds its search index. No dependencies.
//
//   node site/tools/check.mjs            # links, anchors, navigation, examples
//   node site/tools/check.mjs --no-run   # skip running the examples
//
// 1. Every internal link points to an existing file, and every #anchor exists.
// 2. Every page in the sidebar exists, and every page is in the sidebar.
// 3. Every <pre data-verify> block is run against the real `ifcnext` binary
//    (from the repository root, with Git Bash or sh) and its output must match.
//    Expected lines may use "…" for "anything"; a line that is only "…" skips
//    any number of lines. HTTP examples use localhost:8080: the check starts a real
//    `ifcnext serve --root crates/ifcnext-core/tests/data` on a private port for them.
// 4. Translations (site/vi, site/zh, site/ja): every page exists and keeps the English page's
//    code, inline code, ids, links and tabs (site/tools/i18n.mjs check); stale ones are listed.
// 5. Writes site/assets/search-index.js and search-index.<lang>.js (only if their content changed).
//
// The binary is $IFCNEXT_BIN, else target/release/ifcnext(.exe).
import { readFileSync, writeFileSync, existsSync, readdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname, resolve, relative } from "node:path";
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { LANGS, checkPage, stalePages } from "./i18n.mjs";

const site = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repo = resolve(site, "..");
const run = !process.argv.includes("--no-run");
const problems = [];
const fail = (where, msg) => problems.push(`${where}: ${msg}`);

const decode = (s) => s
  .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'")
  .replace(/&nbsp;/g, " ").replace(/&amp;/g, "&");
const strip = (s) => decode(s.replace(/<[^>]+>/g, ""));
const slugify = (t) => t.toLowerCase().replace(/[`'"’]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");

const english = ["index.html", ...readdirSync(join(site, "docs")).filter((f) => f.endsWith(".html")).map((f) => `docs/${f}`)];
const translated = LANGS.flatMap((l) => english.filter((p) => existsSync(join(site, l, p))).map((p) => `${l}/${p}`));
const pages = [...english, ...translated];
const langOf = (p) => (LANGS.find((l) => p.startsWith(l + "/")) || "en");
const baseOf = (p) => (langOf(p) === "en" ? p : p.slice(3));
// LF everywhere: a Windows checkout (core.autocrlf) has CRLF pages, the committed files LF
const html = Object.fromEntries(pages.map((p) => [p, readFileSync(join(site, p), "utf8").replace(/\r\n/g, "\n")]));

// ids of each page: explicit id="" plus generated ids of h2/h3 (same rule as app.js)
const ids = {};
for (const [p, src] of Object.entries(html)) {
  const set = new Set();
  for (const m of src.matchAll(/\sid="([^"]+)"/g)) set.add(m[1]);
  for (const m of src.matchAll(/<h([23])(\s[^>]*)?>([\s\S]*?)<\/h\1>/g)) {
    if (!/\sid="/.test(m[2] || "")) set.add(slugify(strip(m[3])));
  }
  ids[p] = set;
}

// 1. links
for (const [p, src] of Object.entries(html)) {
  for (const m of src.matchAll(/\s(?:href|src)="([^"]+)"/g)) {
    const url = m[1];
    if (/^(https?:|mailto:|data:|javascript:)/.test(url)) continue;
    const [file, anchor] = url.split("#");
    const target = file ? relative(site, resolve(join(site, dirname(p)), file)).replace(/\\/g, "/") : p;
    // demo/ is assembled at deploy time by build-demo.sh, after this check
    if (/^demo(\/|$)/.test(target)) continue;
    // only site/ is published: a file elsewhere in the repository exists here and is a 404 online
    if (target.startsWith("../")) { fail(p, `link leaves site/ ${url}: use its GitHub address`); continue; }
    if (file && !existsSync(join(site, target))) { fail(p, `broken link ${url}`); continue; }
    if (anchor && ids[target] && !ids[target].has(anchor)) fail(p, `missing anchor ${url}`);
  }
}

// 2. navigation
const app = readFileSync(join(site, "assets/app.js"), "utf8");
const navBlock = app.slice(app.indexOf("var NAV"), app.indexOf("var PAGES"));
const nav = [...navBlock.matchAll(/\["([a-z0-9-]+)", "([^"]+)"/g)].map((m) => m[1]);
for (const slug of nav) if (!html[`docs/${slug}.html`]) fail("app.js", `sidebar page docs/${slug}.html is missing`);
for (const p of english) {
  if (p === "index.html") continue;
  const slug = p.slice(5, -5);
  if (!nav.includes(slug)) fail(p, "not in the sidebar (app.js NAV)");
  const page = (html[p].match(/data-page="([^"]+)"/) || [])[1];
  if (page !== slug) fail(p, `data-page="${page}" should be "${slug}"`);
}

// 3. examples
let ran = 0;
const scratch = mkdtempSync(join(tmpdir(), "ifcnext-docs-"));
const bin = process.env.IFCNEXT_BIN ||
  [join(repo, "target/release/ifcnext.exe"), join(repo, "target/release/ifcnext")].find(existsSync);
const shell = ["C:/Program Files/Git/bin/bash.exe", "/usr/bin/bash", "/bin/sh"].find(existsSync) || "bash";
function matches(expected, actual) {
  // returns true if `actual` lines match `expected` lines with "…" wildcards
  const rx = (line) => new RegExp("^" + line.split("…").map((s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join(".*") + "$");
  const go = (i, j) => {
    if (i === expected.length) return j === actual.length;
    if (expected[i] === "…") {
      for (let k = j; k <= actual.length; k++) if (go(i + 1, k)) return true;
      return false;
    }
    return j < actual.length && rx(expected[i]).test(actual[j]) && go(i + 1, j + 1);
  };
  return go(0, 0);
}
// a real server for the HTTP API / MCP examples (docs say localhost:8080)
const PORT = 8471;
let server = null;
if (run && bin) {
  server = spawn(bin, ["serve", "--root", join(repo, "crates/ifcnext-core/tests/data"), "--bind", `127.0.0.1:${PORT}`], { stdio: "ignore" });
  for (let i = 0; i < 100; i++) {
    if (spawnSync(shell, ["-c", `curl -sf -o /dev/null http://127.0.0.1:${PORT}/health`]).status === 0) break;
    spawnSync(shell, ["-c", "sleep 0.1"]);
  }
}
if (run) {
  if (!bin) fail("examples", "no ifcnext binary: run `cargo build --release` or set IFCNEXT_BIN");
  else {
    for (const p of english) {
      const src = html[p];
      for (const m of src.matchAll(/<pre([^>]*\sdata-verify[^>]*)>(?:<code>)?([\s\S]*?)(?:<\/code>)?<\/pre>/g)) {
        const lines = strip(m[2]).replace(/\r/g, "").split("\n");
        const blocks = [];
        for (const line of lines) {
          if (line.startsWith("$ ")) blocks.push({ cmd: line.slice(2), out: [] });
          else if (blocks.length) blocks.at(-1).out.push(line.replace(/\s+$/, ""));
        }
        for (const b of blocks) {
          while (b.out.length && b.out.at(-1) === "") b.out.pop();
          // run in a scratch folder so outputs (e.g. wall.glb) never land in the repository;
          // sample paths (crates/...) are made absolute
          const cmd = b.cmd
            .replace(/(^|\|\s*|&&\s*|;\s*)ifcnext\b/g, `$1"${bin.replace(/\\/g, "/")}"`)
            .replace(/(^|[\s'"=])crates\//g, `$1${repo.replace(/\\/g, "/")}/crates/`)
            .replace(/localhost:8080/g, `127.0.0.1:${PORT}`);
          const r = spawnSync(shell, ["-c", `${cmd} 2>&1`], { cwd: scratch, encoding: "utf8" });
          const actual = (r.stdout || "").replace(/\r/g, "").split("\n").map((l) => l.replace(/\s+$/, ""));
          while (actual.length && actual.at(-1) === "") actual.pop();
          ran++;
          if (!matches(b.out, actual)) {
            fail(p, `example output differs\n  $ ${b.cmd}\n  expected:\n    ${b.out.join("\n    ")}\n  actual:\n    ${actual.join("\n    ")}`);
          }
        }
      }
    }
  }
}

if (server) server.kill();
rmSync(scratch, { recursive: true, force: true });

// 3b. <pre data-source="path"> must show that repository file exactly (SDK guide examples
// and their expected output, which bindings/test_all.ps1 -Examples checks against real runs)
let sources = 0;
for (const p of english) {
  const src = html[p];
  for (const m of src.matchAll(/<pre[^>]*\sdata-source="([^"]+)"[^>]*>(?:<code>)?([\s\S]*?)(?:<\/code>)?<\/pre>/g)) {
    const file = join(repo, m[1]);
    sources++;
    if (!existsSync(file)) { fail(p, `data-source ${m[1]} does not exist`); continue; }
    const want = readFileSync(file, "utf8").replace(/\r\n/g, "\n").replace(/\n+$/, "");
    // both sides LF: a Windows checkout (core.autocrlf) gives the HTML CRLF line ends too
    if (decode(m[2]).replace(/\r\n/g, "\n") !== want) fail(p, `code differs from ${m[1]}: run node site/tools/gen-sdk.mjs`);
  }
}

// 4. translations
// a translation older than its English page is listed (it catches up later) and checked only for
// what does not follow the English (page, root, lang, source meta; its links and anchors are
// checked in 1. like every page's); a current one that lost code, ids or links fails
const stale = LANGS.map((l) => [l, stalePages(l)]).filter(([, s]) => s.length);
for (const l of LANGS) {
  const old = new Set((stale.find(([k]) => k === l) || [, []])[1]);
  for (const p of english) for (const msg of checkPage(p, l, { stale: old.has(p) })) fail(`${l}/${p}`, msg);
}

// 5. search index (one per language)
const titleOf = (src) => strip((src.match(/<h1[^>]*>([\s\S]*?)<\/h1>/) || src.match(/<title>([\s\S]*?)<\/title>/) || ["", ""])[1]).trim();
const indexes = Object.fromEntries(["en", ...LANGS].map((l) => [l, []]));
for (const [p, src] of Object.entries(html)) {
  if (baseOf(p) === "index.html") continue;
  const index = indexes[langOf(p)];
  const body = (src.match(/<main[^>]*>([\s\S]*)<\/main>/) || ["", ""])[1]
    .replace(/<script[\s\S]*?<\/script>/g, "");
  const title = titleOf(src);
  const parts = body.split(/(?=<h[23][\s>])/);
  for (const part of parts) {
    const hm = part.match(/^<h([23])(\s[^>]*)?>([\s\S]*?)<\/h\1>/);
    const heading = hm ? strip(hm[3]).trim() : "";
    const id = hm ? ((hm[2] || "").match(/id="([^"]+)"/) || [])[1] || slugify(heading) : "";
    const text = strip(hm ? part.slice(hm[0].length) : part.replace(/<h1[\s\S]*?<\/h1>/, ""))
      .replace(/\s+/g, " ").trim().slice(0, 600);
    index.push({ u: p + (id ? "#" + id : ""), t: title, h: heading || title, x: text });
  }
}
// written only when the content changed (line ends ignored), so a check leaves the
// working tree alone
for (const [l, index] of Object.entries(indexes)) {
  const name = l === "en" ? "search-index.js" : `search-index.${l}.js`;
  const indexFile = join(site, "assets", name);
  const indexSrc = "// Generated by site/tools/check.mjs — do not edit.\nwindow.IFCNEXT_SEARCH = " + JSON.stringify(index) + ";\n";
  const indexOld = existsSync(indexFile) ? readFileSync(indexFile, "utf8").replace(/\r\n/g, "\n") : null;
  if (indexOld !== indexSrc) {
    writeFileSync(indexFile, indexSrc);
    console.log(`updated site/assets/${name}`);
  }
}

console.log(`${english.length} pages (+${translated.length} translated), ${nav.length} in sidebar, ${indexes.en.length} search entries, ${ran} examples run, ${sources} embedded files checked`);
for (const [l, list] of stale) console.log(`${l}: ${list.length} translation(s) older than the English page: ${list.join(" ")} (update, then node site/tools/i18n.mjs stamp ${l} <page>)`);
if (problems.length) {
  console.error(`\n${problems.length} problem(s):\n- ` + problems.join("\n- "));
  process.exit(1);
}
console.log("OK");
