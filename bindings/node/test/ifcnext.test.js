// Unit tests for the Node.js / Bun binding, with the built-in test runner (no dependencies).
//
//   cd bindings/node && npm test          (node --test)      or: bun test
//
// The library is found as for users (IFCNEXT_LIB, bundled native/<rid>/, next to ifcnext.js).
"use strict";
const { test, describe, beforeEach, afterEach } = require("node:test");
const assert = require("node:assert/strict");
const path = require("node:path");
const ifcnext = require("..");

const FIXTURE = process.env.IFCNEXT_FIXTURE ||
  path.join(__dirname, "..", "..", "..", "crates", "ifcnext-core", "tests", "data", "wall_opening.ifc");

describe("stateless", () => {
  test("version", () => {
    const v = ifcnext.version();
    assert.equal(v.abi, ifcnext.ABI_VERSION);
    assert.match(v.version, /^\d+\.\d+\.\d+/);
    assert.ok(v.model_ops.includes("elements (stream)"));
  });
  test("static operations", () => {
    assert.deepEqual(ifcnext.version().static_ops, ["version", "create", "edit", "merge", "clash", "convert", "validate", "validate_check", "log", "diagnostics"]);
  });
  test("diagnostics", () => {
    const d = ifcnext.diagnostics();
    assert.equal(d.abi, 1);
    assert.ok(d.version.length > 0);
    assert.ok(Array.isArray(d.recent));
    assert.equal(d.host, "c-abi");
    assert.ok(ifcnext.diagnostics(1).recent.length <= 1);
  });
  test("setLog", () => {
    const before = ifcnext.setLog();
    try {
      const c = ifcnext.setLog({ level: "debug" });
      assert.equal(c.level, "debug");
      assert.equal(c.file, before.file); // left out: unchanged
      assert.equal(c.capacity, 500);
      ifcnext.version();
      const recs = ifcnext.logRecords(c.seq);
      assert.ok(recs.some((r) => r.op === "version"), JSON.stringify(recs));
      assert.ok(recs.every((r) => r.seq > c.seq));
      assert.equal(ifcnext.setLog({ file: null }).file, null);
    } finally {
      ifcnext.setLog({ level: before.level, file: before.file, stderr: before.stderr });
    }
    assert.equal(ifcnext.setLog().level, before.level);
  });
  test("setLog bad level", () => {
    assert.throws(() => ifcnext.setLog({ level: "loud" }), (e) => e instanceof ifcnext.IfcError && e.code === "bad_request");
  });
  test("clash across models", () => {
    const r = ifcnext.clash([{ path: FIXTURE, name: "a" }, { path: FIXTURE, name: "b" }], [{ kind: "duplicate" }]);
    assert.deepEqual(r.models, ["a", "b"]);
    assert.equal(r.elements, 4);
    assert.equal(r.tests[0].count, 2);
    const c = r.tests[0].clashes[0];
    assert.equal(c.a.model, "a");
    assert.equal(c.b.model, "b");
    assert.equal(c.a.guid, "0aS3BCk291UvhgP2a6eflL");
    assert.equal(c.key, "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL");
    assert.equal(c.distance, 0);
    assert.throws(() => ifcnext.clash([FIXTURE, FIXTURE], [{ kind: "duplicate" }]), (e) => e.code === "bad_request");
  });
  test("unknown operation", () => {
    assert.throws(() => ifcnext.call("no_such_op"), (e) => e instanceof ifcnext.IfcError && e.code === "unknown_op");
  });
  test("missing file", () => {
    assert.throws(() => ifcnext.open(FIXTURE + ".missing"), (e) => ["io", "ifc"].includes(e.code));
  });
});

describe("model", () => {
  let m;
  beforeEach(() => { m = ifcnext.open(FIXTURE); });
  afterEach(() => { m.close(); });

  test("info", () => {
    const info = m.info();
    assert.equal(info.schema, "IFC4");
    assert.equal(info.entities, 69);
    assert.equal(info.types.IFCWALL, 1);
  });
  test("getEntity", () => {
    const e = m.getEntity(1);
    assert.equal(e.id, 1);
    assert.equal(e.type, "IFCPROJECT");
    assert.ok(Array.isArray(e.args));
    assert.equal(m.getEntity(999999), null);
  });
  test("tree", () => {
    const roots = m.tree();
    assert.deepEqual(roots.map((r) => [r.type, r.name]), [["IFCPROJECT", "Demo École"]]);
    const storey = roots[0].children[0].children[0].children[0];
    assert.deepEqual([storey.type, storey.name], ["IFCBUILDINGSTOREY", "Level 1"]);
    assert.deepEqual(storey.children.map((c) => [c.id, c.type, c.name]), [[100, "IFCWALL", "Wall 'A'"], [300, "IFCSLAB", "Slab"]]);
    assert.equal(storey.children[0].guid.length, 22);
    assert.deepEqual(storey.children[0].children, []);
  });
  test("units", () => {
    const u = m.units();
    assert.ok(u.project.LENGTHUNIT);
    assert.deepEqual(u.fields, {});
    assert.deepEqual(m.units(["Pset_NoSuch.Prop"]).fields, {});
  });
  test("group", () => {
    const g = m.group({ by: ["storey"], types: ["IfcWall"], sum: ["Qto_WallBaseQuantities.NetVolume"] });
    assert.deepEqual(g.by, ["storey"]);
    assert.deepEqual(g.sum, ["Qto_WallBaseQuantities.NetVolume"]);
    assert.equal(g.rows.length, 1);
    assert.deepEqual(g.rows[0].keys, ["Level 1"]);
    assert.equal(g.rows[0].count, 1);
    assert.equal(g.rows[0].sums.length, 1);
  });
  test("clash", () => {
    const r = m.clash([{ kind: "hard" }]);
    assert.equal(r.units, "m");
    assert.deepEqual(r.models, ["wall_opening"]);
    assert.equal(r.elements, 2);
    assert.equal(r.tests.length, 1);
    assert.equal(r.tests[0].count, 0);
    assert.deepEqual(m.clash([{ kind: "hard" }], "mine").models, ["mine"]);
  });
  test("count: exact, case-insensitive types", () => {
    assert.equal(m.count({ types: ["IfcWall"] }), 1);
    assert.equal(m.count({ types: ["ifcwall", "IfcSlab"] }), 2);
    assert.equal(m.count({ types: ["IfcElement"] }), 0);
  });
  test("get, missing id is null", () => {
    const [wall, missing] = m.get([100, 999999]);
    assert.equal(wall.type, "IFCWALL");
    assert.equal(wall.args[2], "Wall 'A'");
    assert.equal(missing, null);
  });
  test("elements with select", () => {
    const recs = [...m.elements({ types: ["IfcWall", "IfcSlab"], select: ["id", "name"] })];
    assert.deepEqual(recs.map((r) => r.id).sort((a, b) => a - b), [100, 300]);
    for (const r of recs) assert.deepEqual(Object.keys(r).sort(), ["id", "name"]);
  });
  test("elements limit", () => {
    assert.equal([...m.elements({ limit: 1 })].length, 1);
  });
  test("bad filter throws eagerly", () => {
    assert.throws(() => m.elements({ where: ["bad"] }), (e) => e.code === "bad_request");
  });
  test("breaking out of streams releases them", () => {
    for (let i = 0; i < 200; i++) for (const _ of m.elements()) break;
    assert.equal(m.count({ types: ["IfcWall"] }), 1);
  });
  test("entities", () => {
    assert.deepEqual([...m.entities("IfcWall")].map((e) => e.id), [100]);
  });
  test("generic call: group", () => {
    const g = m.call("group", { by: ["type"] });
    const rows = Object.fromEntries(g.rows.map((r) => [r.keys[0], r.count]));
    assert.equal(rows.IFCWALL, 1);
    assert.equal(rows.IFCSLAB, 1);
  });
  test("closed model", () => {
    m.close();
    assert.throws(() => m.info(), (e) => e.code === "closed");
    m.close();
  });
});

describe("writer", () => {
  const os = require("node:os");
  const fs = require("node:fs");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ifcnext_node_"));
  test("apartment with doors and windows", () => {
    const file = path.join(dir, "flat.ifc");
    const w = new ifcnext.Writer(file, { units: "mm", project: "Flat", seed: "t" });
    assert.equal(w.description.kind, "writer");
    w.storey("Level 1", 0);
    w.material("Brick", "#EDE6DA");
    const south = w.wall([0, 0], [6000, 0], 200, 3000, {
      external: true, material: "Brick",
      openings: [{ offset: 1000, width: 900, height: 2100, name: "D1" }, { offset: 3000, width: 1500, height: 1200, sill: 900 }],
    });
    assert.equal(south.openings.length, 2);
    assert.equal(south.openings[0].fill.guid.length, 22);
    w.slab(200, { rect: [0, 0, 6000, 4000] });
    w.space(3000, { rect: [0, 0, 6000, 4000], name: "101", long_name: "Living" });
    w.column([5800, 3800], 3000, { width: 300 });
    w.beam([0, 4000, 3000], [6000, 4000, 3000], 200, 400, { justify: "top" });
    w.box("IfcFurniture", [1000, 2000, 0], [3000, 3000, 800], { name: "Sofa" });
    const s = w.finish();
    assert.equal(s.openings, 2);
    assert.equal(s.elements, 7);
    w.close();
    const m = ifcnext.open(file);
    try {
      assert.equal(m.count({ types: ["IfcDoor", "IfcWindow"] }), 2);
      const [rec] = [...m.elements({ types: ["IfcWall"], select: ["Qto_WallBaseQuantities.NetSideArea"] })];
      assert.ok(Math.abs(rec["Qto_WallBaseQuantities.NetSideArea"] - (18 - 0.9 * 2.1 - 1.5 * 1.2)) < 1e-6);
    } finally { m.close(); }
  });
  test("create in one call, errors name the operation", () => {
    const file = path.join(dir, "one.ifc");
    const r = ifcnext.create(file, [{ op: "storey", name: "L1" }, { op: "slab", rect: [0, 0, 4, 3], thickness: 0.2 }]);
    assert.equal(r.summary.elements, 1);
    assert.throws(() => ifcnext.create(path.join(dir, "bad.ifc"), [{ op: "wall", start: [0, 0] }]),
      (e) => e.code === "bad_request" && e.message.includes("ops[0] (wall)"));
    assert.ok(!fs.existsSync(path.join(dir, "bad.ifc")));
  });
  test("bad request, close completes the file", () => {
    const file = path.join(dir, "e.ifc");
    const w = new ifcnext.Writer(file);
    assert.throws(() => w.wall([0, 0], [0, 0], 0.2, 3), (e) => e.code === "bad_request");
    w.close();
    w.close();
    const m = ifcnext.open(file);
    assert.ok(m.info().entities > 0);
    m.close();
  });
});

describe("editor", () => {
  const os = require("node:os");
  const fs = require("node:fs");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ifcnext_node_ed_"));
  test("edit round trip", () => {
    const src = path.join(dir, "src.ifc"), out = path.join(dir, "out.ifc");
    const r = ifcnext.create(src, [
      { op: "storey", name: "L1" },
      { op: "wall", name: "W1", start: [0, 0], end: [5, 0], thickness: 0.2, height: 3, openings: [{ offset: 1, width: 0.9, height: 2.1 }] },
      { op: "slab", name: "S1", rect: [0, 0, 5, 4], thickness: 0.2 }]);
    const wall = r.results[1].id, slab = r.results[2].id;
    const e = new ifcnext.Editor(src);
    assert.equal(e.description.kind, "editor");
    e.setAttributes(slab, { Name: "Floor", Tag: "S-01" });
    e.setProperty(slab, "Pset_SlabCommon", "IsExternal", true);
    e.setQuantity(slab, "Qto_Custom", "Things", 7, "count");
    const brick = e.setMaterial(slab, "Brick");
    assert.deepEqual([brick.elements, brick.created], [[slab], true]);
    assert.equal(e.setMaterial([slab], null).material, null);
    assert.equal(e.delete(wall).deleted.length, 3);
    assert.ok(e.removeUnused().types.IFCEXTRUDEDAREASOLID >= 1);
    assert.equal(e.setMapPosition("EPSG:25832", { east: 691000.5, north: 5334000.25, height: 512, rotation: 90 }).crs, "EPSG:25832");
    const w2 = e.wall([0, 4], [5, 4], 0.2, 3, { storey: "L1", name: "W2" }).id;
    assert.equal(e.get([wall])[0], null);
    assert.throws(() => e.delete(wall), (x) => x.code === "not_found");
    e.save(out);
    assert.throws(() => e.save(out), (x) => x.code === "exists");
    const merged = ifcnext.merge([src, out], `${out}.all.ifc`);
    assert.deepEqual([merged.models.length, merged.models[1].joined.at(-1).name], [2, "L1"]);
    e.close();
    const m = ifcnext.open(out);
    try {
      assert.equal(m.count({ types: ["IfcDoor", "IfcOpeningElement"] }), 0);
      assert.equal(m.count({ types: ["IfcSlab"], where: ["Pset_SlabCommon.IsExternal=true", "name=Floor"] }), 1);
      assert.equal(m.get([w2])[0].type, "IFCWALL");
    } finally { m.close(); }
    assert.equal(ifcnext.edit(out, [{ op: "set_attribute", id: slab, attribute: "Description", value: "x" }]).saved.changed, 1);
    assert.throws(() => ifcnext.edit(out, [{ op: "delete_element", id: 999999 }]), (x) => x.message.includes("ops[0] (delete_element)"));
  });
  test("null removes a property / quantity and clears an attribute", () => {
    const src = path.join(dir, "nulls.ifc");
    const r = ifcnext.create(src, [{ op: "storey", name: "L1" }, { op: "slab", name: "S1", rect: [0, 0, 5, 4], thickness: 0.2 }], { overwrite: true });
    const slab = r.results[1].id;
    let e = new ifcnext.Editor(src);
    e.setProperty(slab, "Custom", "Code", "A");
    e.setProperty(slab, "Custom", "Keep", "B");
    e.setQuantity(slab, "Qto_Custom", "Things", 7, "count");
    e.setAttribute(slab, "Description", "d");
    e.save(src, { overwrite: true });
    e.close();
    e = new ifcnext.Editor(src);
    e.setProperty(slab, "Custom", "Code", null);
    e.setQuantity(slab, "Qto_Custom", "Things", null);
    e.setAttribute(slab, "Description", null);
    assert.equal(e.getEntity(slab).args[3], null);
    e.save(src, { overwrite: true });
    e.close();
    const m = ifcnext.open(src);
    try {
      assert.equal(m.count({ types: ["IfcSlab"], where: ["Custom.Code?"] }), 0);
      assert.equal(m.count({ types: ["IfcSlab"], where: ["Custom.Keep?"] }), 1);
      assert.equal(m.count({ types: ["IfcSlab"], where: ["Qto_Custom.Things?"] }), 0);
    } finally { m.close(); }
  });
});

describe("binary input", () => {
  const os = require("node:os");
  const fs = require("node:fs");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ifcnext_node_bin_"));
  // one triangle: 3 f64 vertices (72 bytes) then 3 u32 indices (12 bytes), written at `at`
  const triangle = (buf, at) => {
    const v = new DataView(buf, at, 84);
    [0, 0, 0, 1, 0, 0, 0, 1, 0].forEach((x, i) => v.setFloat64(i * 8, x, true));
    [0, 1, 2].forEach((x, i) => v.setUint32(72 + i * 4, x, true));
    return v;
  };
  test("ArrayBuffer, DataView and offset views send their bytes", () => {
    const w = new ifcnext.Writer(path.join(dir, "mesh.ifc"));
    try {
      w.storey("L1");
      const ab = new ArrayBuffer(84);
      triangle(ab, 0);
      assert.equal(typeof w.call("mesh", { vertices: 3, triangles: 1 }, ab).item, "number");
      const big = new ArrayBuffer(100);
      const dv = triangle(big, 8); // a view that does not start at byte 0
      assert.equal(typeof w.call("mesh", { vertices: 3, triangles: 1 }, dv).item, "number");
      assert.equal(typeof w.call("mesh", { vertices: 3, triangles: 1 }, new Uint8Array(big, 8, 84)).item, "number");
      assert.throws(() => w.call("mesh", { vertices: 3, triangles: 1 }, [1, 2, 3]), TypeError);
    } finally { w.close(); }
  });
});

describe("cleanup", () => {
  const os = require("node:os");
  const fs = require("node:fs");
  const v8 = require("node:v8");
  const vm = require("node:vm");
  // The GC safety net is off under Bun (see ifcnext.js), and forcing a collection there aborts
  // inside koffi, so the two GC tests run on Node only.
  const underBun = typeof Bun !== "undefined";
  const gcTest = underBun ? test.skip : test;
  // Node: expose V8's gc(); Bun (JavaScriptCore) has Bun.gc and no V8 flags
  const gc = typeof Bun !== "undefined"
    ? () => Bun.gc(true)
    : (v8.setFlagsFromString("--expose-gc"), vm.runInNewContext("gc"));
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ifcnext_node_gc_"));
  const settle = async () => {
    for (let i = 0; i < 5; i++) { gc(); await new Promise((r) => setImmediate(r)); }
  };

  gcTest("forgotten models, writers, editors and streams are freed by the GC", async () => {
    const file = path.join(dir, "gc.ifc");
    for (let i = 0; i < 50; i++) {
      const m = ifcnext.open(FIXTURE);
      const it = m.elements();
      it.next(); // a stream left open
      m.entities(); // a stream never iterated
    }
    (() => {
      const w = new ifcnext.Writer(file); // never closed: the GC frees it
      w.storey("L1");
      w.slab(0.2, { rect: [0, 0, 4, 3] });
    })();
    for (let i = 0; i < 20; i++) new ifcnext.Editor(FIXTURE);
    await settle();
    // a writer that was never finished leaves no file behind (only finish() completes one)
    assert.equal(require("node:fs").existsSync(file), false);
  });

  gcTest("closed objects and finished streams are not freed twice", async () => {
    for (let i = 0; i < 50; i++) {
      const m = ifcnext.open(FIXTURE);
      const it = m.elements();
      [...it];
      it.return();
      m.close();
      m.close();
    }
    await settle();
    const m = ifcnext.open(FIXTURE);
    try { assert.equal(m.count({ types: ["IfcWall"] }), 1); } finally { m.close(); }
  });

  test("break, return and throw close the stream", () => {
    const m = ifcnext.open(FIXTURE);
    try {
      const a = m.elements();
      for (const _ of a) break;
      assert.equal(a._s, null);
      const b = m.elements();
      (() => { for (const _ of b) return; })();
      assert.equal(b._s, null);
      const c = m.elements();
      assert.throws(() => { for (const _ of c) throw new Error("x"); }, /x/);
      assert.equal(c._s, null);
      const d = m.elements();
      d.next();
      d[Symbol.dispose]();
      assert.equal(d._s, null);
      assert.deepEqual(d.next(), { done: true, value: undefined });
    } finally { m.close(); }
  });

  test("writer close() throws when finishing fails, and still frees the writer", () => {
    for (const fail of [
      () => { throw new ifcnext.IfcError("io", "disk full"); },
      () => ({ error: { code: "io", message: "disk full" } }),
    ]) {
      const w = new ifcnext.Writer(path.join(dir, "fail.ifc"), { overwrite: true });
      const call = w.call.bind(w);
      w.call = (op, ...rest) => (op === "finish" ? fail() : call(op, ...rest));
      assert.throws(() => w.close(), (e) => e instanceof ifcnext.IfcError && e.code === "io" && /disk full/.test(e.message));
      assert.equal(w._h, null);
      assert.equal(w.summary, null);
      w.close(); // closing again is a no-op
    }
  });
});
