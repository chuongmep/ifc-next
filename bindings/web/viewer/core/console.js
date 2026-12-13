// Short commands for the browser console, to explore a model and debug a page:
//
//   ifc.find("IfcWall", "storey=Level 1")     a table of the records (and the records)
//   ifc.select("IfcDoor")   ifc.isolate("IfcWall", "Pset_WallCommon.IsExternal=true")
//   ifc.props()             the properties of the selection
//   ifc.help()              every command
//
// Installed by Viewer.create(el, { console: true }) (or a name: { console: "bim" }),
// and by ifcnext-embed.js. `consoleCommands(viewer)` builds the object without a global.
//
// A query is any mix of: entity types ("IfcWall", "IfcWall,IfcSlab"), filters
// FIELD OP VALUE ("storey=Level 1", "name~door", "Qto_WallBaseQuantities.NetVolume>2.5",
// all must match), other text (a name contains it), STEP ids (123 or [123, 456]) and a
// query object ({ types, where, limit, select }) as in viewer.engine.elements().

const TYPE = /^ifc\w+(\s*,\s*ifc\w+)*$/i;
const FILTER = /[=~<>!]/;

/** `{ ids, query }` from the arguments of a command (see the top of the file). */
export function parseQuery(args) {
  const ids = [], types = [], where = [];
  let extra = {};
  for (const a of args.flat(Infinity)) {
    if (a == null || a === "") continue;
    if (typeof a === "number") ids.push(a);
    else if (typeof a === "object" && typeof a.id === "number" && !("types" in a || "where" in a)) ids.push(a.id); // a handle or a record
    else if (typeof a === "object") {
      extra = { ...extra, ...a };
      if (a.types) types.push(...[].concat(a.types));
      if (a.where) where.push(...[].concat(a.where));
    } else {
      const s = String(a).trim();
      if (TYPE.test(s)) types.push(...s.split(",").map((t) => t.trim()));
      else if (FILTER.test(s)) where.push(s);
      else where.push(`name~${s}`);
    }
  }
  const query = { ...extra };
  if (types.length) query.types = types;
  else delete query.types;
  if (where.length) query.where = where;
  else delete query.where;
  return { ids, query, empty: !ids.length && !types.length && !where.length };
}

const name = (n) => (n.name ? ` "${n.name}"` : "");
const short = (r) => ({ id: r.id, type: r.type, name: r.name ?? "", storey: r.storey ?? "", material: r.material ?? "", ...(r.model != null ? { model: r.model } : {}) });

/** Properties as one flat table: `{ "Pset_WallCommon.IsExternal": true, ... }`. */
function flatten(p) {
  const out = {};
  for (const [set, props] of Object.entries(p?.properties ?? {})) {
    const units = p.units?.[set] ?? {};
    for (const [k, v] of Object.entries(props ?? {})) out[`${set}.${k}`] = units[k] ? `${v} ${units[k]}` : v;
  }
  return out;
}

/** The console commands of `viewer`, as an object (nothing global). */
export function consoleCommands(viewer, { quiet = false } = {}) {
  const log = (...a) => quiet || console.log(...a);
  // every model open (viewer.data); an engine alone where there is no viewer.data
  const data = () => viewer.data ?? viewer.engine;
  const table = (rows, cols) => quiet || (rows.length ? console.table(rows, cols) : console.log("(none)"));
  // a model, loaded: commands typed while it still loads wait for it (select and
  // hide find elements by the tiles that hold them)
  const need = async () => {
    if (!viewer.model) throw new Error("no model is open: viewer.load(url) first");
    if (viewer.info?.loadedMs != null || !viewer.once) return;
    await new Promise((resolve, reject) => {
      const offs = [
        viewer.once("model-loaded", () => (offs.forEach((f) => f?.()), resolve())),
        viewer.once("error", ({ error }) => (offs.forEach((f) => f?.()), reject(error))),
        viewer.once("model-unloaded", () => (offs.forEach((f) => f?.()), reject(new Error("the model was closed")))),
      ];
    });
  };
  // STEP ids of a query: the ids given, or those the query finds
  const idsOf = async (args) => {
    const { ids, query, empty } = parseQuery(args);
    if (empty || !(query.types || query.where)) return ids;
    await need();
    const rows = await data().elements({ ...query, select: ["id"] });
    return [...ids, ...rows.map((r) => r.id)];
  };

  const ifc = {
    /** Every command, with an example. */
    help() {
      const rows = [
        ["info()", "schema, size and entity counts of the open model (of every model, when several are open)"],
        ["models()", "the models open: name, elements, shown or not (viewer.add(url) adds one)"],
        ["tree(depth?)", "the spatial structure, indented (project, site, building, storeys, elements)"],
        ["find(...query)", 'records as a table: find("IfcWall", "storey=Level 1")'],
        ["count(...query)", 'how many: count("IfcDoor")'],
        ["group(by, ...query)", 'counts by fields: group("type"), group(["storey", "type"], "IfcWall")'],
        ["ids(...query)", "STEP ids only"],
        ["select(...query)", 'select and highlight: select("IfcDoor"), select(123), select() clears'],
        ["isolate(...query)", "show only these (no query: the selection)"],
        ["hide(...query)", "hide these (no query: the selection)"],
        ["show(...query)", "show these again (no query: everything)"],
        ["zoom(...query)", "frame these (no query: the selection, or the whole model)"],
        ["props(id?)", "properties of an element (no id: the selected ones)"],
        ["units(...fields)", 'project units, and those of fields: units("Qto_WallBaseQuantities.Length")'],
        ["selected", "the selected elements: [{ id, type }]"],
        ["viewer, engine, THREE", "the objects behind it, for anything else"],
      ];
      if (!quiet) {
        console.log('A query mixes types ("IfcWall"), filters ("storey=Level 1", "name~door", "Pset.Prop>2"), text (a name contains it), ids and { types, where, limit }.');
        console.table(Object.fromEntries(rows));
      }
      return rows.map((r) => r[0]);
    },

    async info() {
      await need();
      const i = await data().info();
      log(`${viewer.modelName ?? "model"}: ${i.schema}, ${i.entities} entities, ${i.bytes} bytes`);
      table(Object.entries(i.types ?? {}).sort((a, b) => b[1] - a[1]).map(([type, count]) => ({ type, count })));
      return i;
    },

    /** The models open: `[{name, index, elements, visible}]`. */
    models() {
      const rows = (viewer.models ?? []).map((m) => ({ name: m.name, index: m.index, elements: m.products ?? null, visible: m.visible, loaded: m.ready }));
      table(rows);
      return rows;
    },

    async tree(depth = Infinity) {
      await need();
      const t = await data().tree();
      const lines = [];
      const walk = (nodes, d) => {
        for (const n of nodes) {
          const head = n.id == null ? `model "${n.name}"` : `${n.type}${name(n)} #${n.id}`; // a model's root, when several are open
          lines.push(`${"  ".repeat(d)}${head}${n.children?.length && d + 1 >= depth ? ` (+${n.children.length})` : ""}`);
          if (n.children?.length && d + 1 < depth) walk(n.children, d + 1);
        }
      };
      walk(t, 0);
      log(lines.join("\n"));
      return t;
    },

    async find(...args) {
      await need();
      const { ids, query } = parseQuery(args);
      let rows = await data().elements(query);
      if (ids.length) {
        const want = new Set(ids);
        rows = rows.filter((r) => want.has(r.id));
      }
      table(rows.map(short));
      return rows;
    },

    async count(...args) {
      await need();
      const { query } = parseQuery(args);
      const g = await data().group({ ...query, by: [] });
      const n = g.rows?.[0]?.count ?? 0;
      log(n);
      return n;
    },

    async group(by = "type", ...args) {
      await need();
      const fields = [].concat(by);
      const { query } = parseQuery(args);
      const g = await data().group({ ...query, by: fields });
      const rows = g.rows.map((r) => ({ ...Object.fromEntries(fields.map((f, i) => [f, r.keys[i]])), count: r.count }));
      table(rows);
      return rows;
    },

    async ids(...args) {
      const ids = await idsOf(args);
      log(ids);
      return ids;
    },

    async select(...args) {
      const ids = await idsOf(args);
      viewer.select(ids.length ? ids : null);
      log(`${viewer.selection.length} selected`);
      return ids;
    },

    async isolate(...args) {
      await need();
      const ids = args.length ? await idsOf(args) : viewer.selection;
      viewer.isolate(ids);
      return ids.map((h) => (typeof h === "number" ? h : h.id));
    },

    async hide(...args) {
      await need();
      const ids = args.length ? await idsOf(args) : viewer.selection;
      viewer.hide(ids);
      return ids.map((h) => (typeof h === "number" ? h : h.id));
    },

    async show(...args) {
      await need();
      if (!args.length) return viewer.showAll(), [];
      const ids = await idsOf(args);
      viewer.show(ids);
      return ids;
    },

    async zoom(...args) {
      await need();
      if (args.length) viewer.select(await idsOf(args));
      viewer.fit({ box: viewer.selectionBox() ?? undefined });
      return viewer.selection.map((h) => h.id);
    },

    async props(id) {
      await need();
      const list = id != null ? [].concat(id).map((x) => (typeof x === "number" ? x : x.id)) : viewer.selection.map((h) => h.id);
      if (!list.length) throw new Error("nothing is selected: props(id), or select first");
      const out = [];
      for (const i of list) {
        const p = await viewer.properties(i);
        out.push(p);
        if (!quiet) {
          const e = p.entity ?? {};
          console.log(`#${i} ${e.type ?? ""}`);
          const flat = flatten(p);
          Object.keys(flat).length ? console.table(flat) : console.log("(no property sets)");
        }
      }
      return list.length === 1 && id != null && !Array.isArray(id) ? out[0] : out;
    },

    async units(...fields) {
      await need();
      const u = await data().units(fields.flat());
      if (!quiet) {
        console.table(u.project);
        if (Object.keys(u.fields ?? {}).length) console.table(u.fields);
      }
      return u;
    },

    get selected() {
      return viewer.selection.map((h) => ({ id: h.id, type: h.type }));
    },
    get viewer() {
      return viewer;
    },
    get engine() {
      return viewer.engine;
    },
    get THREE() {
      return viewer.THREE;
    },
  };
  return ifc;
}

/** Put the commands of `viewer` on `window[name]` (`ifc` by default); removed when the viewer is disposed. */
export function installConsole(viewer, name = "ifc") {
  if (typeof window === "undefined") return null;
  const ifc = consoleCommands(viewer);
  window[name] = ifc;
  viewer.once?.("dispose", () => {
    if (window[name] === ifc) delete window[name];
  });
  console.info(`ifcnext: the console commands are in "${name}" (${name}.help() lists them)`);
  return ifc;
}
