// Headings without an explicit `{#id}` get the old site's id (src/plugins/slug.mjs), not
// github-slugger's, so links to /docs/page.html#anchor from anywhere keep working.
import { slugify } from "./slug.mjs";

export const headingIds = {
  name: "ifcnext-heading-ids",
  element: {
    filter: ["h2", "h3", "h4", "h5", "h6"],
    visit(node, ctx) {
      if (node.properties?.id) return;
      ctx.setProperty(node, "id", slugify(ctx.textContent(node)));
    },
  },
};
