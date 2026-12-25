val fields = listOf("Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating")
val unit = m.units(fields).fields // {Qto_WallBaseQuantities.Length=mm}: text has no unit
for (w in m.elements(types = listOf("IfcWall"), select = listOf("name") + fields)) {
    for (f in fields) {
        println("${w.name} $f = ${w.get(f)}")                            // without unit
        println("${w.name} $f = ${w.get(f)} ${unit[f] ?: ""}".trimEnd()) // with unit
    }
}

println("length unit: ${m.units().project["LENGTHUNIT"]}")
