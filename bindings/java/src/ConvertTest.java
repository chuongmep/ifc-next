// Conversion unit tests on crates/ifcnext-core/tests/data/wall_opening.ifc (see docs/ABI.md, "convert").
// javac -d out src/dev/ifcnext/Ifcnext.java src/ConvertTest.java
// java --enable-native-access=ALL-UNNAMED -cp out ConvertTest [wall_opening.ifc]
// The fixture is argv[0], else IFCNEXT_FIXTURE, else crates/ifcnext-core/tests/data/wall_opening.ifc
// found from the working directory upwards.
import dev.ifcnext.Ifcnext;
import dev.ifcnext.Ifcnext.IfcException;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.List;
import java.util.Map;
import java.util.Objects;

public class ConvertTest {
    static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    static void eq(Object expected, Object got, String what) {
        check(Objects.equals(expected, got), what + ": expected " + expected + ", got " + got);
    }

    static String code(Runnable r) {
        try {
            r.run();
        } catch (IfcException e) {
            return e.code;
        }
        return "";
    }

    static List<String> names(Ifcnext.ConvertReport r) {
        List<String> n = new ArrayList<>();
        for (Ifcnext.ConvertTable t : r.tables()) n.add(t.name());
        return n;
    }

    static String head(Path p, int n) throws IOException {
        byte[] b = Files.readAllBytes(p);
        return new String(b, 0, Math.min(n, b.length), StandardCharsets.ISO_8859_1);
    }

    static String fixture(String[] args) {
        if (args.length > 0 && !args[0].isEmpty()) return args[0];
        String env = System.getenv("IFCNEXT_FIXTURE");
        if (env != null && !env.isEmpty()) return env;
        for (Path d = Path.of("").toAbsolutePath(); d != null; d = d.getParent()) {
            Path p = d.resolve(Path.of("crates", "ifcnext-core", "tests", "data", "wall_opening.ifc"));
            if (Files.isRegularFile(p)) return p.toString();
        }
        return Path.of("..", "..", "crates", "ifcnext-core", "tests", "data", "wall_opening.ifc").toString();
    }

    public static void main(String[] args) throws IOException {
        String file = fixture(args);
        Path dir = Files.createTempDirectory("ifcnext-java-convert-");
        try {
            run(file, dir);
        } catch (AssertionError e) {
            System.err.println("FAIL java convert: " + e.getMessage());
            System.exit(1);
        } finally {
            try (var w = Files.walk(dir)) {
                w.sorted(Comparator.reverseOrder()).forEach(p -> p.toFile().delete());
            }
        }
        System.out.println("PASS java convert");
    }

    static void run(String file, Path dir) throws IOException {
        try (Ifcnext.Model m = Ifcnext.open(file)) {
            // a file, the format from the extension
            Ifcnext.ConvertReport r = m.convert(dir.resolve("w.csv").toString());
            eq("csv", r.format(), "format");
            eq(List.of("elements"), names(r), "tables");
            eq(7L, r.tables().get(0).rows(), "rows");
            eq(1, r.files().size(), "files");
            eq("id,type,", head(dir.resolve("w.csv"), 8), "CSV header");

            // bytes
            Ifcnext.ConvertedBytes b = m.convertBytes("csv", Map.of("types", List.of("IfcWall"), "select", List.of("id", "name", "Pset_WallCommon.FireRating")));
            eq("id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n", new String(b.data(), StandardCharsets.UTF_8), "CSV bytes");
            check(b.report().files().isEmpty() && b.report().bytes() == b.data().length, "bytes report");
            Ifcnext.ConvertedBytes glb = m.convertBytes("glb", null);
            eq("glTF", new String(Arrays.copyOf(glb.data(), 4), StandardCharsets.ISO_8859_1), "GLB magic");
            eq(2L, glb.report().geometry().products(), "GLB products");
            eq("bad_request", code(() -> m.convertBytes("obj", null)), "obj has no bytes");

            // static, tables, overwrite
            Path db = dir.resolve("w.sqlite");
            r = Ifcnext.convert(file, db.toString());
            eq(List.of("elements", "properties", "tree", "model"), names(r), "SQLite tables");
            eq("SQLite format 3\0", head(db, 16), "SQLite header");
            eq("exists", code(() -> Ifcnext.convert(file, db.toString())), "existing file kept");
            r = Ifcnext.convert(file, db.toString(), Map.of("overwrite", true, "tables", List.of("elements"), "wide", true));
            check(r.tables().size() == 1 && r.tables().get(0).columns() > 12, "wide elements");

            // geometry and schedule
            r = m.convert(dir.resolve("w.glb").toString(), Map.of("center", true));
            check(r.geometry() != null && r.geometry().products() == 2 && r.geometry().failed() == 0, "GLB report");
            Path xer = dir.resolve("w.xer");
            eq("bad_request", code(() -> m.convert(xer.toString())), "no tasks, no XER");
            check(!Files.exists(xer), "a failed conversion leaves nothing");
            r = m.convert(xer.toString(), Map.of("activities", "elements"));
            eq(List.of("CALENDAR", "PROJECT", "PROJWBS", "TASK", "TASKPRED"), names(r), "XER tables");

            // formats
            List<String> fs = new ArrayList<>();
            for (Ifcnext.ConvertFormat f : Ifcnext.convertFormats()) {
                fs.add(f.name());
                if (f.name().equals("obj")) check(!f.inMemory(), "obj is two files");
            }
            for (String n : List.of("csv", "xlsx", "sqlite", "parquet", "duckdb", "xer", "obj", "glb", "gltf", "usd")) check(fs.contains(n), "format " + n);
        }
    }
}
