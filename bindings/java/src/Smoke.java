// javac -d out src/dev/ifcnext/Ifcnext.java src/Smoke.java
// java --enable-native-access=ALL-UNNAMED -cp out Smoke <fixture.ifc>
import dev.ifcnext.Ifcnext;
import dev.ifcnext.Ifcnext.IfcException;

import java.util.ArrayList;
import java.util.List;

public class Smoke {
    static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError("FAIL " + what);
    }

    public static void main(String[] args) {
        String file = args[0];
        check(Ifcnext.version().contains("\"abi\":1"), "version");
        List<String> recs = new ArrayList<>();
        try (Ifcnext.Model m = Ifcnext.open(file)) {
            String info = m.info();
            check(info.contains("\"schema\":\"IFC4\"") && info.contains("\"entities\":69"), "info " + info);
            check(m.count(List.of("IfcWall"), null) == 1, "count");
            String wall = m.get(100);
            check(wall.contains("\"type\":\"IFCWALL\"") && wall.contains("Wall 'A'"), "get " + wall);
            for (String r : m.elements(List.of("IfcWall", "IfcSlab"), null, List.of("id", "name"))) recs.add(r);
            check(recs.size() == 2 && recs.stream().anyMatch(r -> r.startsWith("{\"id\":100,"))
                    && recs.stream().anyMatch(r -> r.startsWith("{\"id\":300,")), "elements " + recs);
            try {
                m.elements(null, List.of("bad"), null);
                check(false, "bad filter accepted");
            } catch (IfcException e) {
                check(e.code.equals("bad_request"), "error code " + e.code);
            }
        }
        try {
            Ifcnext.open(file + ".missing");
            check(false, "missing file opened");
        } catch (IfcException e) {
            check(e.code.equals("io") || e.code.equals("ifc"), "open error " + e.code);
        }
        System.out.println("PASS java: 69 entities, elements=" + recs.size());
    }
}
