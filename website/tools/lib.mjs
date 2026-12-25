// Shared by the tools and the site.
import { createHash } from "node:crypto";

/**
 * The hash a translation records (frontmatter `source`) of the English page it follows: of the
 * page's text after the frontmatter, so it is the same from the file and from an entry's `body`.
 */
export const mdxHash = (src) => createHash("sha1")
  .update(src.replace(/\r\n/g, "\n").replace(/^---\n[\s\S]*?\n---\n/, "").trim())
  .digest("hex").slice(0, 12);
