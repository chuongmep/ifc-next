// Translations: src/content/docs/<lang>/<page>.mdx follows src/content/docs/en/<page>.mdx.
// Its frontmatter `source` is the hash of the English file it was translated from.
//
//   bun tools/i18n.mjs stale [lang]           pages whose English changed since they were translated
//   bun tools/i18n.mjs stamp <lang> <page>..  record the current English as translated
//   bun tools/i18n.mjs new <lang> <page>      start a translation from a copy of the English page
import { readFileSync, writeFileSync, existsSync, readdirSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { mdxHash } from "./lib.mjs";

const content = join(resolve(dirname(fileURLToPath(import.meta.url)), ".."), "src/content/docs");
const LANGS = ["vi", "zh", "ja"];
const file = (lang, page) => join(content, lang, `${page}.mdx`);
const english = () => readdirSync(join(content, "en")).filter((f) => f.endsWith(".mdx")).map((f) => f.slice(0, -4));
const hashOf = (page) => mdxHash(readFileSync(file("en", page), "utf8"));
const sourceOf = (src) => (src.match(/^source:\s*"?([\w-]+)"?/m) || [])[1];

function setSource(src, hash) {
  return /^source:/m.test(src) ? src.replace(/^source:.*$/m, `source: "${hash}"`) : src.replace(/^---\n/, `---\nsource: "${hash}"\n`);
}

const [cmd, ...args] = process.argv.slice(2);
if (cmd === "stale") {
  for (const lang of args.length ? args : LANGS) {
    const list = english().filter((p) => existsSync(file(lang, p)) && sourceOf(readFileSync(file(lang, p), "utf8")) !== hashOf(p));
    console.log(`${lang}: ${list.length ? list.join(" ") : "none"}`);
  }
} else if (cmd === "stamp" && args.length >= 2) {
  const [lang, ...pages] = args;
  for (const p of pages) {
    writeFileSync(file(lang, p), setSource(readFileSync(file(lang, p), "utf8").replace(/\r\n/g, "\n"), hashOf(p)));
    console.log(`${lang}/${p}: follows the current English page`);
  }
} else if (cmd === "new" && args.length === 2) {
  const [lang, page] = args;
  if (existsSync(file(lang, page))) throw new Error(`${lang}/${page}.mdx exists`);
  writeFileSync(file(lang, page), setSource(readFileSync(file("en", page), "utf8").replace(/\r\n/g, "\n"), "stale"));
  console.log(`wrote ${file(lang, page)}: translate the prose, then: bun tools/i18n.mjs stamp ${lang} ${page}`);
} else {
  console.log("usage: bun tools/i18n.mjs stale [lang] | stamp <lang> <page>... | new <lang> <page>");
  process.exit(1);
}
