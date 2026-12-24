// A Shiki transformer for the code fence meta used by the docs:
//   ```sh verify               the block is run by tools/check.mjs and its output must match
//   ```js title="main.js"      a title bar
//   ```c source="path"         the block must equal that repository file (tools/check.mjs)
// Every block is wrapped in <div class="code"> (title bar, "tested" mark and, from site.js, the copy
// button sit on it, so they stay put when the code scrolls sideways). In shell blocks with `$ `
// prompts, command lines get `.cmd` and program output `.out` (dimmed, left out when copied).
const SHELLS = new Set(["sh", "bash", "shell", "powershell", "ps", "ps1", "console", "text"]);
const el = (tagName, className, children = []) => ({ type: "element", tagName, properties: { className: [className] }, children });
const txt = (value) => ({ type: "text", value });

export const codeMeta = {
  name: "ifcnext-code-meta",
  pre(node) {
    node.properties["data-lang"] = this.options.lang;
  },
  line(node, line) {
    if (!SHELLS.has(this.options.lang)) return;
    const kinds = (this._kinds ??= lineKinds(this.source));
    if (kinds[line - 1]) this.addClassToHast(node, kinds[line - 1]);
  },
  root(root) {
    const raw = this.options.meta?.__raw || "";
    const title = raw.match(/title="([^"]*)"/)?.[1];
    const verify = /(^|\s)verify(\s|$)/.test(raw);
    const pre = root.children[0];
    const box = el("div", "code", [...(title ? [el("div", "code-title", [txt(title)])] : []), pre]);
    if (verify) box.children.push(el("span", "code-tested", [txt("✓ tested")]));
    if (title) box.properties["data-titled"] = "";
    root.children = [box];
    return root;
  },
};

/** Per line: "cmd", "out" or "" (no prompts in the block: nothing marked). */
function lineKinds(source) {
  const lines = source.split("\n");
  if (!lines.some((l) => /^(\$|PS>) /.test(l))) return lines.map(() => "");
  let cont = false;
  return lines.map((l) => {
    const kind = /^(\$|PS>) /.test(l) || cont ? "cmd" : /^\s*#/.test(l) ? "" : "out";
    cont = kind === "cmd" && /\\$|`$/.test(l);
    return kind;
  });
}
