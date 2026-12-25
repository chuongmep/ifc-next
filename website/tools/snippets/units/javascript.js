const fields = ["Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"];
const unit = m.units(fields).fields; // { "Qto_WallBaseQuantities.Length": "mm" }: text has no unit
for (const w of m.elements({ types: ["IfcWall"], select: ["name", ...fields] })) {
  for (const f of fields) {
    console.log(w.name, f, "=", w[f]);                              // without unit
    console.log(w.name, f, "=", `${w[f]} ${unit[f] ?? ""}`.trim()); // with unit
  }
}

console.log("length unit:", m.units().project.LENGTHUNIT);
