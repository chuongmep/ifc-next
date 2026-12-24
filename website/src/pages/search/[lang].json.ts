// The search index of one language: one entry per section (h2/h3) of every page.
// Fetched by the search dialog (src/scripts/site.js) the first time it opens.
import { getCollection } from "astro:content";
import { LANGS, href } from "../../lib/site";
import { slugify } from "../../plugins/slug.mjs";

export function getStaticPaths() {
  return LANGS.map((l) => ({ params: { lang: l.code } }));
}

/** Markdown and MDX to plain text, roughly: what a reader sees. */
const plain = (s: string) => s
  .replace(/^(```+|~~~+).*$/gm, "")
  .replace(/<\/?[A-Za-z][^>]*>/g, " ")
  .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
  .replace(/[*`#>]|\{#[\w-]+\}|\\(?=.)/g, "")
  .replace(/\|/g, " ")
  .replace(/^: /gm, "")
  .replace(/\s+/g, " ").trim();

export async function GET({ params }: { params: { lang: string } }) {
  const lang = params.lang;
  const pages = await getCollection("docs", (e) => e.id.startsWith(`${lang}/`));
  const out: { u: string; t: string; h: string; x: string }[] = [];
  for (const e of pages) {
    const url = href(lang, e.id.split("/")[1]);
    const parts = (e.body ?? "").split(/^(?=#{2,3} )/m);
    for (const part of parts) {
      const m = part.match(/^#{2,3} (.*?)(?:\s*\{#([\w-]+)\})?\s*$/m);
      const heading = m && part.startsWith("#") ? plain(m[1]) : "";
      const id = heading ? m![2] || slugify(plain(m![1])) : "";
      const body = heading ? part.slice(part.indexOf("\n") + 1) : part;
      out.push({ u: url + (id ? `#${id}` : ""), t: e.data.title, h: heading || e.data.title, x: plain(body).slice(0, 600) });
    }
  }
  return new Response(JSON.stringify(out), { headers: { "content-type": "application/json" } });
}
