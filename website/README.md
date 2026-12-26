# ifcnext docs site

The documentation at [ifcnext.org](https://ifcnext.org), built with [Astro](https://astro.build)
and MDX. Every page is a Markdown file; live 3D views of IFC files can sit inside any page.

```
website/
  src/content/docs/<lang>/<page>.mdx   the pages (en, vi, zh, ja); index.mdx is the home page
  src/data/nav.json                    the sidebar: groups and order (also Previous / Next)
  src/data/videos.json                 the YouTube videos: id, length and title in each language
  src/data/i18n.json                   texts of the interface in each language
  src/components/                      Tabs, Tab, Callout, Cards, Card, Steps, View3D, Video, the layout parts
  src/layouts/                         Base (head, top bar, footer), DocPage (sidebar, contents, page)
  src/plugins/                         heading ids, code block meta, table wrapping (Markdown pipeline)
  src/scripts/                         the browser side: theme, drawer, tabs, copy, search, View3D
  src/styles/global.css                the one stylesheet (light and dark tokens at the top)
  public/                              files served as they are (_headers, _redirects, assets/)
  tools/                               copy-engine, check, verify, i18n, gen-sdk (sdk-pages, convert, snippets/), build-pages.sh
```

## Develop

```sh
sh bindings/web/build.sh        # once: the browser engine (bindings/web/ifcnext.wasm is not in git)
cd website
bun install
bun run dev                     # http://localhost:4321, reloads as you save
```

`bun run dev` and `bun run build` first run `tools/copy-engine.mjs`, which copies the engine from
`bindings/web/` and three.js into `public/engine/`, and the sample models into `public/samples/`.
Both folders are in `.gitignore`. Without a built engine the site still builds; the 3D views then
show an error instead of the model.

## Build

```sh
bun run build                   # static site in website/dist/
bun run preview                 # serve dist/ to look at it
```

The URLs are those of the old site (`/docs/quickstart.html`, `/vi/docs/quickstart.html`,
`/vi/index.html`), so every existing link keeps working.

## Deploy (Cloudflare Pages)

| Setting | Value |
|---|---|
| Root directory | (the repository root) |
| Build command | `sh website/tools/build-pages.sh` |
| Build output directory | `website/dist` |
| Environment variable | `BUN_VERSION` = `1.5.0` (or newer) |

`tools/build-pages.sh` installs Rust when the build machine has none, builds the engine
(`bindings/web/build.sh`), runs `bun install --frozen-lockfile` and builds the site. `public/_headers` and
`public/_redirects` (the short `install.sh` / `install.ps1` links) are copied to `dist/` as they are.

## Write a page

1. Create `src/content/docs/en/my-page.mdx`:

   ```md
   ---
   title: "My page"
   description: "One sentence for search engines and link previews."
   updated: "2026-12-22"
   ---

   <p class="lead">The opening paragraph.</p>

   ## A section

   Text, `code`, [a link](quickstart.html).
   ```

2. Add `{ "slug": "my-page", "title": "My page" }` to its group in `src/data/nav.json`.

A heading's id comes from its text (the same rule as the old site); keep a fixed one with
`## Heading {#my-id}`. Components need no import:

````md
<Tabs>
<Tab label="Windows (PowerShell)">

```powershell
$ irm https://ifcnext.org/install.ps1 | iex
```

</Tab>
<Tab label="Linux / macOS">

```sh
$ curl -fsSL https://ifcnext.org/install.sh | sh
```

</Tab>
</Tabs>

<Callout type="warn">Leave an empty line around Markdown inside a component.</Callout>

<View3D src="/samples/apartment.ifc" height="420" caption="An apartment" />
````

`<View3D>` loads the engine only when it scrolls into view. The mouse wheel scrolls the page, also over the
model; with Ctrl (⌘ on a Mac) held it zooms. Attributes: `src` (a file in
`public/` or a URL), `height`, `caption`, `tools` for the viewer's full toolbar and panels, and `open` for a button (and drag and
drop) that opens the reader's own `.ifc` file in the view.
`<Video name="install-windows" />` shows a video of the YouTube channel; its id and titles are in
`src/data/videos.json`.
The page [Writing docs](src/content/docs/en/writing-docs.mdx) (`/docs/writing-docs.html`) shows
every component, rendered.

Code fences take a language and, optionally: `title="name"` (a title bar), `verify` (run by the
check, see below) and `source="path"` (must equal that repository file). In shell blocks, lines
starting with `$ ` are commands: the copy button copies only them.

## Checks

```sh
bun run check                   # needs target/release/ifcnext (cargo build --release) or IFCNEXT_BIN
bun run check --no-run       # without running the examples
```

`tools/check.mjs` fails when a link or `#anchor` does not resolve, a page is missing from the
sidebar (or the sidebar names a missing page), a ```` ```sh verify ```` block's output differs
from what the real binary prints (`…` matches anything), a `source=` block differs from its file,
or an up-to-date translation lost the English page's code, heading ids or links.
`.github/workflows/website.yml` runs it, and builds the site, on every pull request.

## Translations

`src/content/docs/vi|zh|ja/<page>.mdx` keep the English page's code, ids and links; only prose
changes. Their `source` field is the hash of the English page they follow:

```sh
bun tools/i18n.mjs stale              # translations behind their English page
bun tools/i18n.mjs new vi my-page     # start one from a copy of the English page
bun tools/i18n.mjs stamp vi my-page   # after updating it
```

A page with no translation is shown in English at the translated address, with a note.

## Generated pages

`sdk-*.mdx` and `build-from-source.mdx` (English) are generated from the bindings' example files
and expected output: edit `tools/sdk-pages.mjs` (the text) or `tools/snippets/` (the code of the
clash and units sections), then `bun run gen-sdk`. `tools/convert.mjs` turns the HTML of the
generator into MDX. The workflow fails when the pages in the repository are not what it writes.
