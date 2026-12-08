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
console.log(`PASS ${runtime}: ${info.entities} entities, elements=${JSON.stringify(ids)}`);
