// Validation unit tests for the Node.js / Bun binding (node:test; also runs under `bun test`).
//
//   cd bindings/node && node --test test/validate.test.js      or: bun test ./test/validate.test.js
//
// Fixture: IFCNEXT_FIXTURE, else crates/ifcnext-core/tests/data/wall_opening.ifc: Wall 'A'
// (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
"use strict";
const { test, describe, before, after } = require("node:test");
const assert = require("node:assert/strict");
const path = require("node:path");
const ifcnext = require("..");

const F = process.env.IFCNEXT_FIXTURE ||
  path.join(__dirname, "..", "..", "..", "crates", "ifcnext-core", "tests", "data", "wall_opening.ifc");

const RULES = [
  String.raw`IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\d+$'`,
  { id: "T", types: "IfcWall", check: "[Tag] is not null", message: "{[Name]} has no tag" },
];

function code(fn, want) {
  assert.throws(fn, (e) => {
    assert.ok(e instanceof ifcnext.IfcError, "not an IfcError: " + e);
    assert.equal(e.code, want);
    return true;
  });
}

describe("validate", () => {
  let m;
  before(() => { m = ifcnext.open(F); });
  after(() => { m.close(); });

  test("rules pass and fail", () => {
    const r = m.validate(RULES);
    assert.equal(r.ok, false);
    assert.equal(r.rules[0].status, "passed");
    const t = r.rules[1];
    assert.deepEqual([t.id, t.status, t.failed], ["T", "failed", 1]);
    const f = t.failures[0];
    assert.deepEqual([f.id, f.type, f.result], [100, "IFCWALL", "fail"]);
    assert.equal(f.message, "Wall 'A' has no tag");
  });

  test("text rule sets and options", () => {
    let r = m.validate("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1");
    assert.equal(r.ok, true);
    assert.equal(r.rules.length, 2);
    r = m.validate({ name: "set", rules: RULES }, { max_failures: 0, only: ["T"] });
    assert.equal(r.name, "set");
    assert.equal(r.rules.length, 1);
    assert.equal(r.rules[0].failed, 1);
    assert.deepEqual(r.rules[0].failures, []);
    const csv = m.validate(RULES, { format: "csv" });
    assert.ok(csv.text.startsWith("rule,severity,id,guid,type,name,result,message\n"), csv.text);
    assert.equal(m.validate([{ types: "IfcWall", check: "false", severity: "warning" }]).ok, true);
  });

  test("evaluate", () => {
    let v = m.evaluate("upper([Name])", { types: ["IfcWall"] });
    assert.equal(v[0].value, "WALL 'A'");
    assert.equal(v[0].id, 100);
    v = m.evaluate("count(elements('IfcWall'))");
    assert.deepEqual([v[0].id, v[0].value], [0, 1]);
    assert.ok(m.evaluate("[Name] + 1", { types: "IfcWall" })[0].error.includes("not a number"));
  });

  test("errors and checkFormula", () => {
    code(() => m.validate(["IfcWall: [Name] =="]), "bad_request");
    assert.deepEqual(ifcnext.checkFormula("[A] > 1"), { ok: true, fields: ["A"] });
    const p = ifcnext.checkFormula("lenn(1)");
    assert.equal(p.ok, false);
    assert.ok(p.problem.message.includes('did you mean "len"'), p.problem.message);
    assert.ok(ifcnext.checkFormula().functions.includes("regex_replace"));
  });

  test("without keeping the model open", () => {
    const r = ifcnext.validate(F, RULES);
    assert.equal(r.rules[1].failed, 1);
  });
});
