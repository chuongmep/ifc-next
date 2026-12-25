// Conversion unit tests for the Node.js / Bun binding (node:test; also runs under `bun test`).
//
//   cd bindings/node && node --test test/convert.test.js      or: bun test ./test/convert.test.js
//
// Fixture: IFCNEXT_FIXTURE, else crates/ifcnext-core/tests/data/wall_opening.ifc (seven
// objects, among them Wall 'A' #100 with FireRating REI60, and a slab).
"use strict";
const { test, describe, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const ifcnext = require("..");

const F = process.env.IFCNEXT_FIXTURE ||
  path.join(__dirname, "..", "..", "..", "crates", "ifcnext-core", "tests", "data", "wall_opening.ifc");

function code(fn, want) {
  assert.throws(fn, (e) => {
    assert.ok(e instanceof ifcnext.IfcError, "not an IfcError: " + e);
    assert.equal(e.code, want);
    return true;
  });
}

describe("convert", () => {
  let m, dir;
  before(() => {
    m = ifcnext.open(F);
    dir = fs.mkdtempSync(path.join(os.tmpdir(), "ifcnext-node-convert-"));
  });
  after(() => {
    m.close();
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const out = (n) => path.join(dir, n);

  test("a file, the format from the extension", () => {
    const r = m.convert(out("w.csv"));
    assert.equal(r.format, "csv");
    assert.equal(r.tables[0].name, "elements");
    assert.equal(r.tables[0].rows, 7);
    assert.equal(r.files.length, 1);
    assert.ok(fs.readFileSync(out("w.csv"), "utf8").startsWith("id,type,"));
  });

  test("bytes", () => {
    const { data, report } = m.convertBytes("csv", { types: ["IfcWall"], select: ["id", "name", "Pset_WallCommon.FireRating"] });
    assert.equal(data.toString("utf8"), "id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n");
    assert.deepEqual(report.files, []);
    assert.equal(report.bytes, data.length);
    const glb = m.convertBytes("glb");
    assert.equal(glb.data.subarray(0, 4).toString("latin1"), "glTF");
    assert.equal(glb.report.geometry.products, 2);
    code(() => m.convertBytes("obj"), "bad_request");
    // no output is a mistake, not a file named "undefined"
    assert.throws(() => m.convert(undefined, { format: "csv" }), TypeError);
    assert.throws(() => ifcnext.convert(F), TypeError);
    // a near miss of an option name is an error, not ignored
    code(() => m.convertBytes("glb", { yUp: true }), "bad_request");
  });

  test("static, tables, overwrite", () => {
    const r = ifcnext.convert(F, out("w.sqlite"));
    assert.deepEqual(r.tables.map((t) => t.name), ["elements", "properties", "tree", "model"]);
    assert.equal(fs.readFileSync(out("w.sqlite")).subarray(0, 16).toString("latin1"), "SQLite format 3\0");
    code(() => ifcnext.convert(F, out("w.sqlite")), "exists");
    const again = ifcnext.convert(F, out("w.sqlite"), { overwrite: true, tables: ["elements"], wide: true });
    assert.equal(again.tables.length, 1);
    assert.ok(again.tables[0].columns > 12);
  });

  test("geometry and schedule", () => {
    const r = m.convert(out("w.glb"), { center: true });
    assert.equal(r.geometry.products, 2);
    assert.equal(r.geometry.failed, 0);
    code(() => m.convert(out("w.xer")), "bad_request");
    assert.ok(!fs.existsSync(out("w.xer")));
    const x = m.convert(out("w.xer"), { activities: "elements" });
    assert.deepEqual(x.tables.map((t) => t.name), ["CALENDAR", "PROJECT", "PROJWBS", "TASK", "TASKPRED"]);
  });

  test("formats", () => {
    const names = ifcnext.convertFormats().map((f) => f.name);
    for (const n of ["csv", "xlsx", "sqlite", "parquet", "duckdb", "xer", "obj", "glb", "gltf", "usd"]) assert.ok(names.includes(n), n);
  });
});
