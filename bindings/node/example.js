// ifcnext from Node.js / Bun: the example used in the docs (ifcnext.org/docs/sdk-javascript.html).
// usage: IFCNEXT_LIB=<path to ifcnext library> node example.js <model.ifc>
"use strict";
const ifcnext = require("@chuongmep/ifcnext"); // npm install @chuongmep/ifcnext

const m = ifcnext.open(process.argv[2]);
try {
  const info = m.info();
  console.log(`schema ${info.schema}, ${info.entities} entities`);

  console.log("walls:", m.count({ types: ["IfcWall"] })); // answered from the index

  // elements: a lazy iterator of plain objects; breaking out frees the native stream
  for (const rec of m.elements({ types: ["IfcWall", "IfcSlab"], select: ["id", "name", "storey"] })) {
    console.log(rec.id, rec.name, rec.storey);
  }

  // group by storey and count, like SQL GROUP BY
  for (const row of m.group({ types: ["IfcWall", "IfcSlab"], by: ["storey"] }).rows) {
    console.log(`${row.keys[0]}: ${row.count} elements`);
  }

  // errors are IfcError with a machine-readable code
  try {
    m.elements({ where: ["bad filter"] });
  } catch (e) {
    if (!(e instanceof ifcnext.IfcError)) throw e;
    console.log("error:", e.code);
  }
} finally {
  m.close();
}
