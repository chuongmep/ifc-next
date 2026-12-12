// Clash detection unit tests for the Node.js / Bun binding (node:test; also runs under `bun test`).
//
//   cd bindings/node && node --test test/clash.test.js      or: bun test ./test/clash.test.js
//
// Fixture: IFCNEXT_CLASH_FIXTURE, else crates/ifcnext-core/tests/data/clash.ifc.
"use strict";
const { test, describe, before, after } = require("node:test");
const assert = require("node:assert/strict");
const path = require("node:path");
const ifcnext = require("..");

const F = process.env.IFCNEXT_CLASH_FIXTURE ||
  path.join(__dirname, "..", "..", "..", "crates", "ifcnext-core", "tests", "data", "clash.ifc");

const W = "1imbKJ$rbU8vnC6J$fTCGl";
const C = "0o_W5bz5zHfQHZwkLdRPL2";
const B = "01GrTtnQ5V0f7ZzvXeFVBS";
const R = "3lK0iS1APSpRN6RGjhSvyT";
const EPS = 1e-6;

function near(got, want, what) {
  assert.equal(typeof got, "number", `${what}: not a number`);
  assert.ok(Math.abs(got - want) <= EPS, `${what}: expected ${want}, got ${got}`);
}
function nearVec(got, want, what) {
  assert.ok(Array.isArray(got) && got.length === want.length, `${what}: length`);
  want.forEach((w, i) => near(got[i], w, `${what}[${i}]`));
}
function nearBox(got, want, what) {
  assert.ok(Array.isArray(got) && got.length === 2, `${what}: box is not 2x3`);
  nearVec(got[0], want[0], `${what} min`);
  nearVec(got[1], want[1], `${what} max`);
}
function names(c) { return new Set([c.a.name, c.b.name]); }
function badRequest(fn, text) {
  assert.throws(fn, (e) => {
    assert.ok(e instanceof ifcnext.IfcError, "not an IfcError: " + e);
    assert.equal(e.code, "bad_request");
    assert.ok(e.message.includes(text), `message ${JSON.stringify(e.message)} lacks ${JSON.stringify(text)}`);
    return true;
  });
}
function checkItem(it) {
  assert.equal(typeof it.model, "string");
  assert.ok(Number.isInteger(it.id), "id is an integer");
  assert.equal(typeof it.guid, "string");
  assert.equal(typeof it.type, "string");
}

describe("clash", () => {
  let m;
  before(() => { m = new ifcnext.Model(F); });
  after(() => { m.close(); });

  test("1. report shape", () => {
    const r = m.clash([{ kind: "hard" }]);
    assert.equal(r.units, "m");
    assert.deepEqual(r.models, ["clash"]);
    assert.equal(r.elements, 5);
    assert.equal(r.triangles, 60);
    assert.deepEqual(r.errors, []);
    assert.equal(typeof r.mesh_ms, "number");
    assert.ok(r.mesh_ms >= 0);
    assert.equal(r.tests.length, 1);
    const t = r.tests[0];
    assert.equal(t.test.kind, "hard");
    assert.equal(t.test.name, "hard");
    near(t.test.tolerance, 0.001, "tolerance");
    assert.equal(t.test.limit, 10000);
    assert.equal(t.test.b ?? null, null);
    assert.equal(t.test.ignore.related, true);
    assert.equal(t.test.ignore.same_model, false);
    assert.equal(t.count, 3);
    assert.equal(t.listed, 3);
    assert.equal(t.candidates, 3);
    assert.equal(t.checked, 3);
    assert.equal(typeof t.ms, "number");
    assert.ok(t.ms >= 0);
    assert.ok(Array.isArray(t.clashes));
  });

  test("2. hard clash details", () => {
    const cs = m.clash([{ kind: "hard" }]).tests[0].clashes;
    assert.equal(cs.length, 3);
    for (const c of cs) {
      checkItem(c.a); checkItem(c.b);
      assert.equal(typeof c.key, "string");
      assert.equal(c.point.length, 3);
      assert.equal(c.box.length, 2);
      assert.ok(c.box.every((v) => v.length === 3));
      assert.ok(c.a.id !== 68 && c.b.id !== 68, "column clashes");
    }
    assert.equal(cs[0].a.name, "Wall A");
    assert.equal(cs[0].b.name, "Wall A copy");
    near(cs[0].distance, -0.2, "distance 0");
    nearVec(cs[0].point, [2, 0.1, 1.5], "point 0");
    nearBox(cs[0].box, [[0, 0, 0], [4, 0.2, 3]], "box 0");
    assert.equal(cs[0].key, `${C}|${W}`);

    assert.deepEqual(cs[1].a, { model: "clash", id: 36, guid: W, type: "IFCWALL", name: "Wall A", storey: "Level 1" });
    assert.deepEqual(cs[1].b, { model: "clash", id: 52, guid: B, type: "IFCBEAM", name: "Beam 1", storey: "Level 1" });
    near(cs[1].distance, -0.2, "distance 1");
    nearVec(cs[1].point, [1.15, 0.1, 2.15], "point 1");
    nearBox(cs[1].box, [[1, 0, 2], [1.3, 0.2, 2.3]], "box 1");
    assert.equal(cs[1].key, `${B}|${W}`);

    assert.equal(cs[2].a.name, "Wall A copy");
    assert.equal(cs[2].b.name, "Beam 1");
    near(cs[2].distance, -0.2, "distance 2");
    assert.equal(cs[2].key, `${B}|${C}`);
  });

  test("3. clearance", () => {
    const t = m.clash([{ kind: "clearance", tolerance: 0.05 }]).tests[0];
    assert.equal(t.count, 5);
    const rails = t.clashes.filter((c) => c.a.name === "Rail 1" || c.b.name === "Rail 1");
    assert.equal(rails.length, 2);
    const others = rails.map((c) => (c.a.name === "Rail 1" ? c.b.name : c.a.name)).sort();
    assert.deepEqual(others, ["Wall A", "Wall A copy"]);
    for (const c of rails) {
      near(c.distance, 0.03, "gap");
      near(c.point[1], 0.215, "point y");
      near(c.box[0][1], 0.2, "box min y");
      near(c.box[1][1], 0.23, "box max y");
    }

    const sel = { a: { types: ["IfcMember"] }, b: { types: ["IfcWall"] } };
    assert.equal(m.clash([{ kind: "clearance", tolerance: 0.02, ...sel }]).tests[0].count, 0);
    const r = m.clash([{ kind: "clearance", tolerance: 0.05, ...sel }]);
    assert.equal(r.elements, 3);
    assert.equal(r.tests[0].count, 2);
    const c0 = r.tests[0].clashes[0];
    assert.equal(c0.a.name, "Wall A");
    assert.equal(c0.b.name, "Rail 1");
    assert.equal(c0.key, `${W}|${R}`);
  });

  test("4. duplicate", () => {
    const t = m.clash([{ kind: "duplicate" }]).tests[0];
    assert.equal(t.count, 1);
    assert.equal(t.candidates, 3);
    assert.equal(t.checked, 3);
    assert.deepEqual(names(t.clashes[0]), new Set(["Wall A", "Wall A copy"]));
    near(t.clashes[0].distance, 0, "distance");
  });

  test("5. selections by type", () => {
    const r = m.clash([{ kind: "hard", name: "beam x wall", a: { types: ["IfcBeam"] }, b: { types: ["IfcWall"] } }]);
    assert.equal(r.elements, 3);
    const t = r.tests[0];
    assert.equal(t.count, 2);
    assert.equal(t.test.name, "beam x wall");
    assert.deepEqual(names(t.clashes[0]), new Set(["Wall A", "Beam 1"]));
    assert.deepEqual(names(t.clashes[1]), new Set(["Wall A copy", "Beam 1"]));
    assert.equal(m.clash([{ kind: "hard", a: { types: ["ifcbe*"] }, b: { types: ["IfcWall"] } }]).tests[0].count, 2);
  });

  test("6. selections by where", () => {
    assert.equal(m.clash([{ kind: "hard", a: { where: ["name=Beam 1"] }, b: { types: ["IfcWall"] } }]).tests[0].count, 2);
    const r = m.clash([{ kind: "hard", a: { where: ["name=Beam 1"] } }]);
    assert.equal(r.elements, 1);
    assert.equal(r.tests[0].count, 0);
  });

  test("7. limit", () => {
    const t = m.clash([{ kind: "hard", limit: 1 }]).tests[0];
    assert.equal(t.count, 3);
    assert.equal(t.listed, 1);
    assert.equal(t.clashes.length, 1);
  });

  test("8. ignore same", () => {
    const t = m.clash([{ kind: "hard", ignore: { same: ["type"] } }]).tests[0];
    assert.equal(t.count, 2);
    assert.equal(t.candidates, 3);
    assert.equal(t.checked, 2);
    for (const c of t.clashes) assert.ok(!(names(c).has("Wall A") && names(c).has("Wall A copy")));
  });

  test("9. several tests in order", () => {
    const r = m.clash([{ kind: "hard", name: "first" }, { kind: "duplicate", name: "second" }]);
    assert.equal(r.tests.length, 2);
    assert.equal(r.tests[0].test.name, "first");
    assert.equal(r.tests[0].count, 3);
    assert.equal(r.tests[1].test.name, "second");
    assert.equal(r.tests[1].count, 1);
  });

  test("10. model name", () => {
    const r = m.clash([{ kind: "hard" }], "site");
    assert.deepEqual(r.models, ["site"]);
    for (const c of r.tests[0].clashes) {
      assert.equal(c.a.model, "site");
      assert.equal(c.b.model, "site");
    }
  });

  test("11. static, two models", () => {
    const r = ifcnext.clash([{ path: F, name: "arch" }, { path: F, name: "mep" }],
      [{ kind: "hard", a: { models: ["arch"], types: ["IfcWall"] }, b: { models: ["mep"], types: ["IfcBeam"] } }]);
    assert.deepEqual(r.models, ["arch", "mep"]);
    assert.equal(r.elements, 3);
    assert.equal(r.tests[0].count, 2);
    const c = r.tests[0].clashes[0];
    assert.equal(c.a.model, "arch");
    assert.equal(c.a.id, 36);
    assert.equal(c.a.name, "Wall A");
    assert.equal(c.b.model, "mep");
    assert.equal(c.b.id, 52);
    assert.equal(c.b.name, "Beam 1");
    near(c.distance, -0.2, "distance");
    assert.equal(c.key, `${B}|${W}`);
  });

  test("12. static, plain path", () => {
    const r = ifcnext.clash([F], [{ kind: "duplicate" }]);
    assert.deepEqual(r.models, ["clash"]);
    assert.equal(r.tests[0].count, 1);
  });

  test("13. errors", () => {
    badRequest(() => m.clash([{ kind: "nope" }]), 'unknown kind "nope"');
    badRequest(() => m.clash([]), "no tests given");
    badRequest(() => m.clash([{ kind: "clearance", tolerance: -1 }]), "tolerance");
    badRequest(() => m.clash([{ kind: "hard", a: { where: ["bad filter"] } }]), "bad filter");
    badRequest(() => ifcnext.clash([{ path: F }, { path: F }], [{ kind: "hard" }]), "two models are named");
    badRequest(() => ifcnext.clash([], [{ kind: "hard" }]), "models");
    assert.throws(() => ifcnext.clash([F + ".missing"], [{ kind: "hard" }]),
      (e) => e instanceof ifcnext.IfcError && e.code !== "bad_request");
    assert.equal(m.clash([{ kind: "duplicate" }]).tests[0].count, 1);
  });

  test("14. value types", () => {
    const r = m.clash([{ kind: "hard" }]);
    for (const k of ["units", "models", "elements", "triangles", "mesh_ms", "errors", "tests"]) assert.ok(k in r, k);
    assert.ok(Number.isInteger(r.elements) && Number.isInteger(r.triangles));
    const t = r.tests[0];
    for (const k of ["test", "count", "listed", "candidates", "checked", "ms", "clashes"]) assert.ok(k in t, k);
    for (const k of ["count", "listed", "candidates", "checked"]) assert.ok(Number.isInteger(t[k]), k);
    for (const c of t.clashes) {
      for (const k of ["key", "a", "b", "distance", "point", "box"]) assert.ok(k in c, k);
      assert.equal(typeof c.distance, "number");
      assert.ok(c.point.every((v) => typeof v === "number"));
      assert.ok(c.box.every((p) => p.length === 3 && p.every((v) => typeof v === "number")));
      for (const it of [c.a, c.b]) {
        assert.deepEqual(Object.keys(it).sort(), ["guid", "id", "model", "name", "storey", "type"]);
        checkItem(it);
        assert.equal(typeof it.name, "string");
        assert.equal(typeof it.storey, "string");
      }
    }
  });
});
