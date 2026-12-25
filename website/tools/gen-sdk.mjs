// Writes the generated pages: the SDK guides (sdk-<lang>.mdx) and build-from-source.mdx.
//
//   bun run gen-sdk        (from website/)
//
// tools/sdk-pages.mjs makes them from the bindings (their example files and expected output): edit
// that, not the pages. Only the English pages are generated; translations are kept by hand
// (tools/check.mjs lists the ones that fall behind).
import { writeFileSync } from "node:fs";
import { toMdx } from "./convert.mjs";
import { PAGES } from "./sdk-pages.mjs";

for (const [name, html] of Object.entries(PAGES)) {
  writeFileSync(new URL(`../src/content/docs/en/${name}.mdx`, import.meta.url), toMdx(html));
}
console.log(`${Object.keys(PAGES).length} pages written to src/content/docs/en`);
