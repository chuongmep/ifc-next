// usage: IFCNEXT_LIB=<library> node smoke_test.js <fixture.ifc>   (also: bun smoke_test.js ...)
"use strict";
const ifcnext = require("./ifcnext");

function check(cond, what) {
  if (!cond) throw new Error("FAIL " + what);
}

const file = process.argv[2];
const runtime = typeof Bun !== "undefined" ? "bun" : "node";
check(ifcnext.version().abi === 1, "version.abi");
const m = ifcnext.open(file);
const info = m.info();
check(info.schema === "IFC4", "info.schema");
check(info.entities === m.description.entities && info.entities > 0, "info.entities");
check(m.count({ types: ["IfcWall"] }) === 1, "count IfcWall");
const [wall] = m.get([100]);
check(wall.type === "IFCWALL" && wall.args[2] === "Wall 'A'", "get 100 " + JSON.stringify(wall));
const recs = [...m.elements({ types: ["IfcWall", "IfcSlab"], select: ["id", "name"] })];
const ids = recs.map((r) => r.id).sort((a, b) => a - b);
check(JSON.stringify(ids) === "[100,300]", "elements " + JSON.stringify(recs));
const cr = m.clash([{ kind: "hard" }]);
check(cr.units === "m" && JSON.stringify(cr.models) === '["wall_opening"]' && cr.elements === 2, "clash " + JSON.stringify(cr));
check(cr.tests.length === 1 && cr.tests[0].count === 0, "clash tests");
{
  const sr = ifcnext.clash([{ path: file, name: "a" }, { path: file, name: "b" }], [{ kind: "duplicate" }]);
  check(JSON.stringify(sr.models) === '["a","b"]' && sr.elements === 4 && sr.tests[0].count === 2, "static clash");
  const c = sr.tests[0].clashes[0];
  check(c.a.model === "a" && c.b.model === "b" && c.a.guid === "0aS3BCk291UvhgP2a6eflL" && c.distance === 0, "clash item");
  check(c.key === "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL", "clash key");
}
// break out of a stream early: return() frees it
for (const _ of m.entities()) break;
try {
  m.elements({ where: ["bad"] });
  check(false, "bad filter accepted");
} catch (e) {
  check(e instanceof ifcnext.IfcError && e.code === "bad_request", "error code " + e.code);
}
m.close();
try {
  ifcnext.open(file + ".missing");
  check(false, "missing file opened");
} catch (e) {
  check(e instanceof ifcnext.IfcError && (e.code === "io" || e.code === "ifc"), "open error " + e.code);
}
// edit round trip: create -> Editor (property, rename, delete, add wall) -> save -> reopen
{
  const os = require("node:os"), fs = require("node:fs"), path = require("node:path");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ifcnext_smoke_"));
  const src = path.join(dir, "src.ifc"), out = path.join(dir, "out.ifc");
  const r = ifcnext.create(src, [
    { op: "storey", name: "L1" },
    { op: "wall", name: "W1", start: [0, 0], end: [5, 0], thickness: 0.2, height: 3, openings: [{ offset: 1, width: 0.9, height: 2.1 }] },
    { op: "slab", name: "S1", rect: [0, 0, 5, 4], thickness: 0.2 }]);
  const wall = r.results[1].id, slab = r.results[2].id;
  const e = new ifcnext.Editor(src);
  e.setProperty(slab, "Pset_SlabCommon", "IsExternal", true);
  e.setAttribute(slab, "Name", "Floor");
  check(e.delete([wall]).deleted.length === 3, "delete wall+opening+door");
  e.wall([0, 4], [5, 4], 0.2, 3, { storey: "L1", name: "W2" });
  e.save(out);
  e.close();
  const em = ifcnext.open(out);
  check(em.count({ types: ["IfcDoor"] }) === 0, "door deleted");
  const walls = [...em.elements({ types: ["IfcWall"], select: ["name"] })].map((w) => w.name);
  check(JSON.stringify(walls) === '["W2"]', "walls " + JSON.stringify(walls));
  check(em.get([slab])[0].args[2] === "Floor", "renamed");
  check(em.count({ types: ["IfcSlab"], where: ["Pset_SlabCommon.IsExternal=true"] }) === 1, "property");
  em.close();
}
// open from bytes and from streams: plain and gzip
(async () => {
  const fs = require("node:fs"), zlib = require("node:zlib"), { Readable } = require("node:stream");
  const data = fs.readFileSync(file), packed = zlib.gzipSync(data);
  const pieces = (b, n) => Array.from({ length: Math.ceil(b.length / n) }, (_, i) => b.subarray(i * n, i * n + n));
  const opened = [
    ifcnext.openBytes(data, { name: "mem://model.ifc" }),
    ifcnext.openBytes(new Uint8Array(packed).buffer),
    await ifcnext.openStream(fs.createReadStream(file, { highWaterMark: 7 }), { size: data.length }),
    await ifcnext.openStream(Readable.from(pieces(packed, 3))),
    await ifcnext.openStream(new Blob([data]).stream()),
    await ifcnext.openStream(pieces(data, 5)),
  ];
  for (const s of opened) {
    check(s.count({ types: ["IfcWall"] }) === 1, "stream count IfcWall");
    check(s.get([100])[0].args[2] === "Wall 'A'", "stream get 100");
  }
  check(opened[0].description.path === "mem://model.ifc", "name " + JSON.stringify(opened[0].description));
  opened.forEach((s) => s.close());
  try {
    ifcnext.openBytes(packed.subarray(0, packed.length >> 1));
    check(false, "cut gzip opened");
  } catch (e) {
    check(e instanceof ifcnext.IfcError && e.code === "ifc", "cut gzip code " + e.code);
  }
  console.log(`PASS ${runtime}: edit ok, bytes ok (${opened.length} ways), ${info.entities} entities, elements=${JSON.stringify(ids)}`);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
