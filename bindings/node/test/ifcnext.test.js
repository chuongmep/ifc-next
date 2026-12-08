// Unit tests for the Node.js / Bun binding, with the built-in test runner (no dependencies).
//
//   cd bindings/node && npm test          (node --test)      or: bun test
//
// The library is found as for users (IFCNEXT_LIB, bundled native/<rid>/, loader path).
"use strict";
const { test, describe, beforeEach, afterEach } = require("node:test");
const assert = require("node:assert/strict");
const path = require("node:path");
const ifcnext = require("..");

const FIXTURE = process.env.IFCNEXT_FIXTURE ||
  path.join(__dirname, "..", "..", "..", "crates", "ifcnext", "tests", "data", "wall_opening.ifc");

describe("stateless", () => {
  test("version", () => {
    const v = ifcnext.version();
    assert.equal(v.abi, ifcnext.ABI_VERSION);
    assert.match(v.version, /^\d+\.\d+\.\d+/);
    assert.ok(v.model_ops.includes("elements (stream)"));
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
