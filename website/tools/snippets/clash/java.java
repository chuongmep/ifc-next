List<Map<String, Object>> tests = List.of(
    Map.of("name", "beam in wall", "kind", "hard",
           "a", Map.of("types", List.of("IfcBeam")), "b", Map.of("types", List.of("IfcWall"))),
    Map.of("name", "rail near wall", "kind", "clearance", "tolerance", 0.05,
           "a", Map.of("types", List.of("IfcMember")), "b", Map.of("types", List.of("IfcWall"))));
Ifcnext.ClashReport report = m.clash(tests);
for (Ifcnext.ClashTestResult t : report.tests()) {
    System.out.println(t.test().get("name") + ": " + t.count() + " clashes");
    for (Ifcnext.Clash c : t.clashes())
        System.out.println("  " + c.a().name() + " x " + c.b().name() + ", distance " + c.distance() + " m");
}
