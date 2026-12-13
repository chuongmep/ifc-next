val tests = listOf(
    mapOf("name" to "beam in wall", "kind" to "hard",
          "a" to mapOf("types" to listOf("IfcBeam")), "b" to mapOf("types" to listOf("IfcWall"))),
    mapOf("name" to "rail near wall", "kind" to "clearance", "tolerance" to 0.05,
          "a" to mapOf("types" to listOf("IfcMember")), "b" to mapOf("types" to listOf("IfcWall"))),
)
val report = m.clash(tests)
for (t in report.tests) {
    println("${t.test["name"]}: ${t.count} clashes")
    for (c in t.clashes) println("  ${c.a.name} x ${c.b.name}, distance ${c.distance} m")
}
