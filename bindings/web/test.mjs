// node --test bindings/web/test.mjs   (after ./build.sh or ./build.ps1)
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { load, IfcError } from "./ifcnext.js";

const here = new URL(".", import.meta.url);
const ifc = await load(readFileSync(new URL("ifcnext.wasm", here)));
const bytes = (name) => readFileSync(new URL(`../../crates/ifcnext/tests/data/${name}`, here));

test("meshes: every product has triangles, indices stay in their batch", () => {
  const m = ifc.open(bytes("wall_opening.ifc"));
  const g = m.meshes();
  assert.ok(g.products.length > 0);
  for (const [i, b] of g.batches.entries()) {
    const nv = b.positions.length / 3;
    assert.equal(b.colors.length, nv * 4, `batch ${i} colors`);
    for (const k of b.indices) assert.ok(k < nv);
  }
  const tris = g.products.flatMap((p) => p.ranges).filter((r) => r[0] === 0).reduce((a, r) => a + r[4], 0);
  assert.equal(tris, g.batches[0].indices.length / 3);
  m.close();
});

test("types filter, properties, queries", () => {
  const m = ifc.open(bytes("wall_opening.ifc"));
  const g = m.meshes({ types: ["IfcWall"] });
  assert.ok(g.products.every((p) => p.type.startsWith("IFCWALL")));
  const p = m.properties(g.products[0].id);
  assert.equal(p.entity.id, g.products[0].id);
  assert.ok(m.count({ types: ["IfcWall"] }).count >= 1);
  // a list may be one comma-separated string; other types are refused
  assert.deepEqual(m.meshes({ types: "IfcWall" }).products, g.products);
  assert.ok(m.count({ types: "IfcWall" }).count < m.count().count);
  assert.throws(() => m.meshes({ types: 5 }), (e) => e instanceof IfcError && e.code === "bad_request");
  assert.equal(m.info().schema, "IFC4");
  m.close();
});

test("errors are IfcError with a code", () => {
  assert.throws(() => ifc.open(new TextEncoder().encode("not an ifc")), (e) => e instanceof IfcError && e.code === "ifc");
  const m = ifc.open(bytes("geometry.ifc"));
  assert.throws(() => m._call("elements"), (e) => e.code === "bad_request");
  m.close();
  assert.throws(() => m.info(), (e) => e.code === "bad_handle");
});
