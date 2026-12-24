// Heading ids, the same rule as the old site (site/assets/app.js), so every old #anchor still works.
// Used by the Markdown pipeline (astro.config.mjs), the converter and tools/check.mjs.
export const slugify = (t) => t.toLowerCase().replace(/[`'"’]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
