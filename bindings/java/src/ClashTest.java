// Clash unit tests on crates/ifcnext-core/tests/data/clash.ifc (see docs/ABI.md, "clash").
// javac -d out src/dev/ifcnext/Ifcnext.java src/ClashTest.java
// java --enable-native-access=ALL-UNNAMED -cp out ClashTest [clash.ifc]
// The fixture is argv[0], else IFCNEXT_CLASH_FIXTURE, else crates/ifcnext-core/tests/data/clash.ifc
// found from the working directory upwards.
import dev.ifcnext.Ifcnext;
import dev.ifcnext.Ifcnext.IfcException;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;

public class ClashTest {
    static final String W = "1imbKJ$rbU8vnC6J$fTCGl"; // Wall A, #36
    static final String C = "0o_W5bz5zHfQHZwkLdRPL2"; // Wall A copy, #44
    static final String B = "01GrTtnQ5V0f7ZzvXeFVBS"; // Beam 1, #52
    static final String R = "3lK0iS1APSpRN6RGjhSvyT"; // Rail 1, #60
    static final double EPS = 1e-6;

    static int cases = 0;

    static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    static void eq(long expected, long got, String what) {
        check(expected == got, what + ": expected " + expected + ", got " + got);
    }

    static void eq(Object expected, Object got, String what) {
        check(Objects.equals(expected, got), what + ": expected " + expected + ", got " + got);
    }

    static void near(double expected, double got, String what) {
        check(Math.abs(expected - got) <= EPS, what + ": expected " + expected + ", got " + got);
    }

    static void near(double[] expected, double[] got, String what) {
        check(got != null && got.length == expected.length, what + ": expected " + expected.length + " numbers, got "
                + (got == null ? "null" : String.valueOf(got.length)));
        for (int i = 0; i < expected.length; i++) near(expected[i], got[i], what + "[" + i + "]");
    }

    static void box(double[] min, double[] max, double[][] got, String what) {
        eq(2L, got.length, what + " corners");
        near(min, got[0], what + " min");
        near(max, got[1], what + " max");
    }

    static double num(Object v, String what) {
        check(v instanceof Number, what + ": expected a number, got " + v);
        return ((Number) v).doubleValue();
    }

    static Set<String> names(Ifcnext.Clash c) {
        Set<String> s = new HashSet<>();
        s.add(c.a().name());
        s.add(c.b().name());
        return s;
    }

    static void pass(String name) {
        cases++;
        System.out.println("ok " + cases + " " + name);
    }

    interface Body {
        void run();
    }

    /** Runs body, which must throw an IfcException; returns it. */
    static IfcException error(String what, Body body) {
        try {
            body.run();
        } catch (IfcException e) {
            return e;
        }
        throw new AssertionError(what + ": expected an IfcException, got none");
    }

    static void badRequest(String what, String contains, Body body) {
        IfcException e = error(what, body);
        eq("bad_request", e.code, what + " code");
        check(e.detail != null && e.detail.contains(contains), what + ": expected the message to contain " + contains + ", got " + e.detail);
    }

    static String fixture(String[] args) {
        if (args.length > 0 && !args[0].isEmpty()) return args[0];
        String env = System.getenv("IFCNEXT_CLASH_FIXTURE");
        if (env != null && !env.isEmpty()) return env;
        for (Path d = Path.of("").toAbsolutePath(); d != null; d = d.getParent()) {
            Path p = d.resolve(Path.of("crates", "ifcnext-core", "tests", "data", "clash.ifc"));
            if (Files.isRegularFile(p)) return p.toString();
        }
        return Path.of("..", "..", "crates", "ifcnext-core", "tests", "data", "clash.ifc").toString();
    }

    public static void main(String[] args) {
        String file = fixture(args);
        try {
            run(file);
        } catch (AssertionError e) {
            System.err.println("FAIL java clash: " + e.getMessage());
            System.exit(1);
        }
        System.out.println("PASS java clash: " + cases + " cases");
    }

    static void run(String file) {
        try (Ifcnext.Model m = Ifcnext.open(file)) {
            reportShape(m);
            hardDetails(m);
            clearance(m);
            duplicate(m);
            selectionsByType(m);
            selectionsByWhere(m);
            limit(m);
            ignoreSame(m);
            severalTests(m);
            modelName(m);
            staticTwoModels(file);
            staticPlainPath(file);
            errors(m, file);
            typedViews(m);
        }
    }

    // 1
    static void reportShape(Ifcnext.Model m) {
        Ifcnext.ClashReport r = m.clash(List.of(Map.of("kind", "hard")));
        eq("m", r.units(), "units");
        eq(List.of("clash"), r.models(), "models");
        eq(5L, r.elements(), "elements");
        eq(60L, r.triangles(), "triangles");
        check(r.errors().isEmpty(), "errors: expected none, got " + r.errors());
        check(r.meshMs() >= 0, "mesh_ms: expected >= 0, got " + r.meshMs());
        eq(1L, r.tests().size(), "tests");
        Ifcnext.ClashTestResult t = r.tests().get(0);
        Map<String, Object> test = t.test();
        eq("hard", test.get("kind"), "test.kind");
        eq("hard", test.get("name"), "test.name");
        near(0.001, num(test.get("tolerance"), "test.tolerance"), "test.tolerance");
        eq(10000L, (long) num(test.get("limit"), "test.limit"), "test.limit");
        check(test.get("b") == null, "test.b: expected null, got " + test.get("b"));
        check(test.get("ignore") instanceof Map<?, ?>, "test.ignore: expected an object, got " + test.get("ignore"));
        Map<?, ?> ignore = (Map<?, ?>) test.get("ignore");
        eq(Boolean.TRUE, ignore.get("related"), "test.ignore.related");
        eq(Boolean.FALSE, ignore.get("same_model"), "test.ignore.same_model");
        eq(3L, t.count(), "count");
        eq(3L, t.listed(), "listed");
        eq(3L, t.candidates(), "candidates");
        eq(3L, t.checked(), "checked");
        check(t.ms() >= 0, "ms: expected >= 0, got " + t.ms());
        pass("report shape");
    }

    // 2
    static void hardDetails(Ifcnext.Model m) {
        List<Ifcnext.Clash> cs = m.clash(List.of(Map.of("kind", "hard"))).tests().get(0).clashes();
        eq(3L, cs.size(), "clashes");
        Ifcnext.Clash c0 = cs.get(0);
        eq("Wall A", c0.a().name(), "[0].a.name");
        eq("Wall A copy", c0.b().name(), "[0].b.name");
        near(-0.2, c0.distance(), "[0].distance");
        near(new double[]{2, 0.1, 1.5}, c0.point(), "[0].point");
        box(new double[]{0, 0, 0}, new double[]{4, 0.2, 3}, c0.box(), "[0].box");
        eq(C + "|" + W, c0.key(), "[0].key");

        Ifcnext.Clash c1 = cs.get(1);
        Ifcnext.ClashItem a = c1.a(), b = c1.b();
        eq("clash", a.model(), "[1].a.model");
        eq(36L, a.id(), "[1].a.id");
        eq(W, a.guid(), "[1].a.guid");
        eq("IFCWALL", a.type(), "[1].a.type");
        eq("Wall A", a.name(), "[1].a.name");
        eq("Level 1", a.storey(), "[1].a.storey");
        eq("clash", b.model(), "[1].b.model");
        eq(52L, b.id(), "[1].b.id");
        eq(B, b.guid(), "[1].b.guid");
        eq("IFCBEAM", b.type(), "[1].b.type");
        eq("Beam 1", b.name(), "[1].b.name");
        eq("Level 1", b.storey(), "[1].b.storey");
        near(-0.2, c1.distance(), "[1].distance");
        near(new double[]{1.15, 0.1, 2.15}, c1.point(), "[1].point");
        box(new double[]{1, 0, 2}, new double[]{1.3, 0.2, 2.3}, c1.box(), "[1].box");
        eq(B + "|" + W, c1.key(), "[1].key");

        Ifcnext.Clash c2 = cs.get(2);
        eq("Wall A copy", c2.a().name(), "[2].a.name");
        eq("Beam 1", c2.b().name(), "[2].b.name");
        near(-0.2, c2.distance(), "[2].distance");
        eq(B + "|" + C, c2.key(), "[2].key");

        for (Ifcnext.Clash c : cs) check(c.a().id() != 68 && c.b().id() != 68, "column #68 clashes: " + c);
        pass("hard clash details");
    }

    // 3
    static void clearance(Ifcnext.Model m) {
        Ifcnext.ClashTestResult t = m.clash(List.of(Map.of("kind", "clearance", "tolerance", 0.05))).tests().get(0);
        eq(5L, t.count(), "clearance count");
        List<Set<String>> rails = new ArrayList<>();
        for (Ifcnext.Clash c : t.clashes()) {
            if (!names(c).contains("Rail 1")) continue;
            rails.add(names(c));
            near(0.03, c.distance(), "rail distance");
            near(0.215, c.point()[1], "rail point y");
            double[][] bx = c.box();
            eq(2L, bx.length, "rail box corners");
            near(0.2, bx[0][1], "rail box min y");
            near(0.23, bx[1][1], "rail box max y");
        }
        eq(2L, rails.size(), "rail clashes");
        check(rails.contains(Set.of("Wall A", "Rail 1")) && rails.contains(Set.of("Wall A copy", "Rail 1")), "rail pairs " + rails);

        Ifcnext.ClashReport none = m.clash(List.of(Map.of("kind", "clearance", "tolerance", 0.02,
                "a", Map.of("types", List.of("IfcMember")), "b", Map.of("types", List.of("IfcWall")))));
        eq(0L, none.tests().get(0).count(), "clearance 0.02 member x wall count");

        Ifcnext.ClashReport sel = m.clash(List.of(Map.of("kind", "clearance", "tolerance", 0.05,
                "a", Map.of("types", List.of("IfcMember")), "b", Map.of("types", List.of("IfcWall")))));
        Ifcnext.ClashTestResult st = sel.tests().get(0);
        eq(2L, st.count(), "clearance 0.05 member x wall count");
        eq(3L, sel.elements(), "clearance 0.05 member x wall elements");
        Ifcnext.Clash first = st.clashes().get(0);
        eq("Wall A", first.a().name(), "clearance first a.name");
        eq("Rail 1", first.b().name(), "clearance first b.name");
        eq(W + "|" + R, first.key(), "clearance first key");
        pass("clearance");
    }

    // 4
    static void duplicate(Ifcnext.Model m) {
        Ifcnext.ClashTestResult t = m.clash(List.of(Map.of("kind", "duplicate"))).tests().get(0);
        eq(1L, t.count(), "duplicate count");
        eq(3L, t.candidates(), "duplicate candidates");
        eq(3L, t.checked(), "duplicate checked");
        Ifcnext.Clash c = t.clashes().get(0);
        eq(Set.of("Wall A", "Wall A copy"), names(c), "duplicate names");
        near(0, c.distance(), "duplicate distance");
        pass("duplicate");
    }

    // 5
    static void selectionsByType(Ifcnext.Model m) {
        Ifcnext.ClashReport r = m.clash(List.of(Map.of("kind", "hard", "name", "beam x wall",
                "a", Map.of("types", List.of("IfcBeam")), "b", Map.of("types", List.of("IfcWall")))));
        Ifcnext.ClashTestResult t = r.tests().get(0);
        eq(3L, r.elements(), "beam x wall elements");
        eq(2L, t.count(), "beam x wall count");
        eq("beam x wall", t.test().get("name"), "beam x wall test.name");
        List<Set<String>> pairs = new ArrayList<>();
        for (Ifcnext.Clash c : t.clashes()) pairs.add(names(c));
        eq(2L, pairs.size(), "beam x wall clashes");
        check(pairs.contains(Set.of("Wall A", "Beam 1")) && pairs.contains(Set.of("Wall A copy", "Beam 1")), "beam x wall pairs " + pairs);

        Ifcnext.ClashReport wild = m.clash(List.of(Map.of("kind", "hard",
                "a", Map.of("types", List.of("ifcbe*")), "b", Map.of("types", List.of("IfcWall")))));
        eq(2L, wild.tests().get(0).count(), "ifcbe* x wall count");
        pass("selections by type");
    }

    // 6
    static void selectionsByWhere(Ifcnext.Model m) {
        Ifcnext.ClashReport r = m.clash(List.of(Map.of("kind", "hard",
                "a", Map.of("where", List.of("name=Beam 1")), "b", Map.of("types", List.of("IfcWall")))));
        eq(2L, r.tests().get(0).count(), "where beam x wall count");
        Ifcnext.ClashReport self = m.clash(List.of(Map.of("kind", "hard", "a", Map.of("where", List.of("name=Beam 1")))));
        eq(1L, self.elements(), "where beam alone elements");
        eq(0L, self.tests().get(0).count(), "where beam alone count");
        pass("selections by where");
    }

    // 7
    static void limit(Ifcnext.Model m) {
        Ifcnext.ClashTestResult t = m.clash(List.of(Map.of("kind", "hard", "limit", 1))).tests().get(0);
        eq(3L, t.count(), "limit count");
        eq(1L, t.listed(), "limit listed");
        eq(1L, t.clashes().size(), "limit clashes");
        pass("limit");
    }

    // 8
    static void ignoreSame(Ifcnext.Model m) {
        Ifcnext.ClashTestResult t = m.clash(List.of(Map.of("kind", "hard", "ignore", Map.of("same", List.of("type"))))).tests().get(0);
        eq(2L, t.count(), "ignore same count");
        eq(3L, t.candidates(), "ignore same candidates");
        eq(2L, t.checked(), "ignore same checked");
        for (Ifcnext.Clash c : t.clashes()) {
            check(!names(c).equals(Set.of("Wall A", "Wall A copy")), "ignore same: walls still clash " + c);
        }
        pass("ignore same");
    }

    // 9
    static void severalTests(Ifcnext.Model m) {
        List<Ifcnext.ClashTestResult> ts = m.clash(List.of(Map.of("kind", "hard", "name", "first"),
                Map.of("kind", "duplicate", "name", "second"))).tests();
        eq(2L, ts.size(), "several tests");
        eq("first", ts.get(0).test().get("name"), "tests[0].name");
        eq(3L, ts.get(0).count(), "tests[0].count");
        eq("second", ts.get(1).test().get("name"), "tests[1].name");
        eq(1L, ts.get(1).count(), "tests[1].count");
        pass("several tests in order");
    }

    // 10
    static void modelName(Ifcnext.Model m) {
        Ifcnext.ClashReport r = m.clash(List.of(Map.of("kind", "hard")), "site");
        eq(List.of("site"), r.models(), "named models");
        List<Ifcnext.Clash> cs = r.tests().get(0).clashes();
        check(!cs.isEmpty(), "named: no clashes");
        for (Ifcnext.Clash c : cs) {
            eq("site", c.a().model(), "named a.model");
            eq("site", c.b().model(), "named b.model");
        }
        pass("model name");
    }

    // 11
    static void staticTwoModels(String file) {
        Ifcnext.ClashReport r = Ifcnext.clash(List.of(Map.of("path", file, "name", "arch"), Map.of("path", file, "name", "mep")),
                List.of(Map.of("kind", "hard",
                        "a", Map.of("models", List.of("arch"), "types", List.of("IfcWall")),
                        "b", Map.of("models", List.of("mep"), "types", List.of("IfcBeam")))));
        eq(List.of("arch", "mep"), r.models(), "static models");
        eq(3L, r.elements(), "static elements");
        Ifcnext.ClashTestResult t = r.tests().get(0);
        eq(2L, t.count(), "static count");
        Ifcnext.Clash c = t.clashes().get(0);
        eq("arch", c.a().model(), "static a.model");
        eq(36L, c.a().id(), "static a.id");
        eq("Wall A", c.a().name(), "static a.name");
        eq("mep", c.b().model(), "static b.model");
        eq(52L, c.b().id(), "static b.id");
        eq("Beam 1", c.b().name(), "static b.name");
        near(-0.2, c.distance(), "static distance");
        eq(B + "|" + W, c.key(), "static key");
        pass("static, two models");
    }

    // 12
    static void staticPlainPath(String file) {
        Ifcnext.ClashReport r = Ifcnext.clash(List.of(file), List.of(Map.of("kind", "duplicate")));
        eq(List.of("clash"), r.models(), "plain path models");
        eq(1L, r.tests().get(0).count(), "plain path count");
        pass("static, plain path");
    }

    // 13
    static void errors(Ifcnext.Model m, String file) {
        badRequest("unknown kind", "unknown kind \"nope\"", () -> m.clash(List.of(Map.of("kind", "nope"))));
        badRequest("no tests", "no tests given", () -> m.clash(List.of()));
        badRequest("negative tolerance", "tolerance", () -> m.clash(List.of(Map.of("kind", "clearance", "tolerance", -1))));
        badRequest("bad filter", "bad filter", () -> m.clash(List.of(Map.of("kind", "hard", "a", Map.of("where", List.of("bad filter"))))));
        badRequest("same name twice", "two models are named",
                () -> Ifcnext.clash(List.of(Map.of("path", file), Map.of("path", file)), List.of(Map.of("kind", "hard"))));
        badRequest("no models", "models", () -> Ifcnext.clash(List.of(), List.of(Map.of("kind", "hard"))));
        IfcException missing = error("missing file", () -> Ifcnext.clash(List.of(file + ".missing"), List.of(Map.of("kind", "hard"))));
        check(!"bad_request".equals(missing.code), "missing file: expected a code other than bad_request, got " + missing.code);
        eq(1L, m.clash(List.of(Map.of("kind", "duplicate"))).tests().get(0).count(), "after errors: duplicate count");
        pass("errors");
    }

    // 14: typed views (ids are longs, point/box are double arrays) next to the raw JSON
    static void typedViews(Ifcnext.Model m) {
        Ifcnext.ClashReport r = m.clash(List.of(Map.of("kind", "hard")));
        check(r.json().startsWith("{") && r.has("tests") && r.get("tests") instanceof List<?>, "raw report " + r.json());
        Ifcnext.Clash c = r.tests().get(0).clashes().get(1);
        long id = c.a().id();
        eq(36L, id, "typed a.id");
        check(c.a().get("id") instanceof Long, "raw a.id: expected a Long, got " + c.a().get("id"));
        check(c.get("distance") instanceof Number, "raw distance: expected a number, got " + c.get("distance"));
        double[] p = c.point();
        eq(3L, p.length, "typed point length");
        double[][] bx = c.box();
        check(bx.length == 2 && bx[0].length == 3 && bx[1].length == 3, "typed box: expected 2x3");
        check(c.get("point") instanceof List<?> l && l.size() == 3, "raw point " + c.get("point"));
        check(c.get("box") instanceof List<?> l2 && l2.size() == 2, "raw box " + c.get("box"));
        for (int i = 0; i < 3; i++) check(bx[0][i] <= p[i] + EPS && p[i] <= bx[1][i] + EPS, "point inside box, axis " + i);
        pass("typed views");
    }
}
