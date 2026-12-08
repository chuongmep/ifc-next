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
