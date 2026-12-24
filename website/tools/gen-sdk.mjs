// The SDK guides (sdk-<lang>.mdx) and build-from-source.mdx are generated, as on the old site:
// site/tools/gen-sdk.mjs writes them as HTML from the bindings (their example files and expected
// output), then tools/convert.mjs turns those pages into MDX here. Edit site/tools/gen-sdk.mjs,
// not the generated pages, then run:
//
//   bun run gen-sdk        (from website/)
//
// Only the English pages are generated; translations are kept by hand (tools/check.mjs lists the
// ones that fall behind).
import { spawnSync } from "node:child_process";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const web = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const run = (args) => {
  const r = spawnSync(process.execPath, args, { stdio: "inherit", cwd: web });
  if (r.status !== 0) process.exit(r.status ?? 1);
};
run([join(web, "../site/tools/gen-sdk.mjs")]);
run([join(web, "tools/convert.mjs"), "--only", "sdk-,build-from-source", "--lang", "en"]);
