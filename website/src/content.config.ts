// One collection: src/content/docs/<lang>/<page>.mdx. `index` is the home page of a language.
import { defineCollection } from "astro:content";
import { glob } from "astro/loaders";
import { z } from "astro/zod";

const docs = defineCollection({
  // ids: "en/quickstart", "vi/quickstart"; a home page (en/index.mdx) has the id "en"
  loader: glob({ pattern: "*/*.mdx", base: "./src/content/docs" }),
  schema: z.object({
    title: z.string(),
    // a mark after the title: "new", "beta" or "draft" (or its translation)
    badge: z.string().optional(),
    description: z.string().optional(),
    updated: z.string().optional(),
    // translations: the hash of the English page they follow (tools/i18n.mjs), or "stale"
    source: z.string().optional(),
  }),
});

export const collections = { docs };
