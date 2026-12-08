// javac -d out src/dev/ifcnext/Ifcnext.java src/Smoke.java
// java --enable-native-access=ALL-UNNAMED -cp out Smoke <fixture.ifc>
import dev.ifcnext.Ifcnext;
import dev.ifcnext.Ifcnext.IfcException;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;

public class Smoke {
    static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError("FAIL " + what);
    }

    public static void main(String[] args) throws Exception {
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
        writer();
    }

    static void writer() throws Exception {
        String tmp = System.getProperty("java.io.tmpdir");
        String out = Path.of(tmp, "ifcnext_smoke_writer_java.ifc").toString();
        String summary;
        try (Ifcnext.Writer w = new Ifcnext.Writer(out, "mm")) {
            w.storey("Level 1", 0);
            w.wall(new double[]{0, 0}, new double[]{6000, 0}, 200, 3000, Map.of(
                    "external", true,
                    "openings", List.of(
                            Map.of("offset", 1000, "width", 900, "height", 2100),
                            Map.of("offset", 3000, "width", 1500, "height", 1200, "sill", 900))));
            w.slab(200, new double[]{0, 0, 6000, 4000});
            summary = w.finish();
        }
        long openings = Ifcnext.jsonLong(summary, "openings"), elements = Ifcnext.jsonLong(summary, "elements");
        check(openings == 2 && elements == 4, "writer summary " + summary);
        try (Ifcnext.Model m = Ifcnext.open(out)) {
            check(m.count(List.of("IfcDoor", "IfcWindow"), null) == 2, "writer reopen " + m.info());
        }

        String created = Path.of(tmp, "ifcnext_smoke_create_java.ifc").toString();
        Files.deleteIfExists(Path.of(created));
        String r = Ifcnext.create(created, List.of(
                Map.of("op", "storey", "name", "L1"),
                Map.of("op", "slab", "rect", List.of(0, 0, 4, 3), "thickness", 0.2)));
        int at = r.indexOf("\"summary\":");
        check(at >= 0 && Ifcnext.jsonLong(r.substring(at), "elements") == 1, "create " + r);
        check(Files.exists(Path.of(created)), "create wrote no file");
        try {
            Ifcnext.create(created, List.of(Map.of("op", "wall", "start", List.of(0, 0))));
            check(false, "create accepted a wall without end");
        } catch (IfcException e) {
            check(e.code.equals("bad_request") && e.getMessage().contains("ops[0] (wall)"), "create error " + e.getMessage());
        }
        System.out.println("PASS java writer: " + elements + " elements, " + openings + " openings");
    }
}
