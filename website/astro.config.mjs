// The ifcnext docs site: plain Astro + MDX, static output for Cloudflare Pages.
import { defineConfig } from "astro/config";
import mdx from "@astrojs/mdx";
import { satteri } from "@astrojs/markdown-satteri";
import { headingIds } from "./src/plugins/heading-ids.mjs";
import { codeMeta } from "./src/plugins/code-meta.mjs";
import { wrapTables } from "./src/plugins/tables.mjs";

export default defineConfig({
  site: "https://ifcnext.org",
  // /docs/quickstart.html and /vi/index.html, as on the old site: every old link keeps working
  build: { format: "preserve" },
  trailingSlash: "ignore",
  devToolbar: { enabled: false },
  markdown: {
    processor: satteri({
      // `## Heading {#id}`, definition lists; no smart quotes (they would change code-like prose)
      features: { attributes: true, definitionList: true, smartPunctuation: false },
      hastPlugins: [headingIds, wrapTables],
    }),
    shikiConfig: {
      themes: { light: "github-light", dark: "github-dark" },
      defaultColor: false,
      langAlias: { ps: "powershell", ps1: "powershell" },
      transformers: [codeMeta],
    },
  },
  integrations: [mdx()],
});
