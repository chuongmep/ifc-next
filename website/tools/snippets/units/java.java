List<String> fields = List.of("Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating");
Map<String, String> unit = m.units(fields).fields(); // {Qto_WallBaseQuantities.Length=mm}: text has no unit
List<String> select = new ArrayList<>(List.of("name"));
select.addAll(fields);
for (Ifcnext.ElementRecord w : m.elements(List.of("IfcWall"), null, select)) {
    for (String f : fields) {
        System.out.println(w.name() + " " + f + " = " + w.get(f));                                         // without unit
        System.out.println((w.name() + " " + f + " = " + w.get(f) + " " + unit.getOrDefault(f, "")).strip()); // with unit
    }
}

System.out.println("length unit: " + m.units().project().get("LENGTHUNIT"));
