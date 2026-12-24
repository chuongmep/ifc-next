// Markdown tables go in <div class="table-wrap">: a wide table scrolls sideways on its own, never
// the page. (Tables written as JSX in MDX are wrapped by src/scripts/site.js.)
export const wrapTables = {
  name: "ifcnext-wrap-tables",
  element: {
    filter: ["table"],
    visit(node, ctx) {
      if (node.properties?.dataWrapped != null) return;
      const table = { ...node, properties: { ...node.properties, dataWrapped: "" } };
      ctx.replaceNode(node, { type: "element", tagName: "div", properties: { className: ["table-wrap"] }, children: [table] });
    },
  },
};
