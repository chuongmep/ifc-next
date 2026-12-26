let fields = ["Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"]
let unit = try m.units(fields).fields // ["Qto_WallBaseQuantities.Length": "mm"]: text has no unit
for item in try m.elements(types: ["IfcWall"], select: ["name"] + fields) {
    let w = try item.get() // each item is a Result: a mid-stream error surfaces here
    for f in fields {
        let value = w.value(f).map { "\($0)" } ?? ""
        print("\(w.name ?? "") \(f) = \(value)")                                                        // without unit
        print("\(w.name ?? "") \(f) = \(value) \(unit[f] ?? "")".trimmingCharacters(in: .whitespaces)) // with unit
    }
}

let project = try m.units().project
print("length unit: \(project["LENGTHUNIT"] ?? "")")
