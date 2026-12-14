// Validation unit tests on crates/ifcnext-core/tests/data/wall_opening.ifc (see docs/ABI.md, "validate"):
// Wall 'A' (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
// javac -d out src/dev/ifcnext/Ifcnext.java src/ValidateTest.java
// java --enable-native-access=ALL-UNNAMED -cp out ValidateTest [wall_opening.ifc]
// The fixture is argv[0], else IFCNEXT_FIXTURE, else crates/ifcnext-core/tests/data/wall_opening.ifc
// found from the working directory upwards.
import dev.ifcnext.Ifcnext;
import dev.ifcnext.Ifcnext.IfcException;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.Objects;

public class ValidateTest {
    static final List<Object> RULES = List.of(
            "IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\\d+$'",
            Map.of("id", "T", "types", "IfcWall", "check", "[Tag] is not null", "message", "{[Name]} has no tag"));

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

    public static void main(String[] args) {
        String file = fixture(args);
        try {
            run(file);
        } catch (AssertionError e) {
            System.err.println("FAIL java validate: " + e.getMessage());
            System.exit(1);
        }
        System.out.println("PASS java validate");
    }

    static void run(String file) {
        try (Ifcnext.Model m = Ifcnext.open(file)) {
            // rules that pass and fail
            Ifcnext.ValidationReport r = m.validate(RULES);
            check(!r.ok(), "not ok");
            eq("passed", r.rules().get(0).status(), "rule 0 status");
            Ifcnext.ValidationRule t = r.rules().get(1);
            eq("T", t.id(), "rule id");
            eq("failed", t.status(), "rule 1 status");
            eq(1L, t.failed(), "rule 1 failed");
            Ifcnext.ValidationFailure f = t.failures().get(0);
            eq(100L, f.id(), "failure id");
            eq("IFCWALL", f.type(), "failure type");
            eq("fail", f.result(), "failure result");
            eq("Wall 'A' has no tag", f.message(), "failure message");

            // text rule sets and options
            r = m.validate("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1");
            check(r.ok(), "text rules ok");
            eq(2, r.rules().size(), "text rules");
            r = m.validate(Map.of("name", "set", "rules", RULES), Map.of("max_failures", 0, "only", List.of("T")));
            eq("set", r.name(), "rule set name");
            eq(1, r.rules().size(), "only T");
            eq(1L, r.rules().get(0).failed(), "failed counted");
            check(r.rules().get(0).failures().isEmpty(), "no failures listed");
            r = m.validate(RULES, Map.of("format", "csv"));
            check(r.text() != null && r.text().startsWith("rule,severity,id,guid,type,name,result,message\n"), "CSV header: " + r.text());
            check(m.validate(List.of(Map.of("types", "IfcWall", "check", "false", "severity", "warning"))).ok(), "a warning is ok");

            // evaluate
            List<Ifcnext.FormulaValue> v = m.evaluate("upper([Name])", List.of("IfcWall"));
            eq("WALL 'A'", v.get(0).value(), "upper name");
            eq(100L, v.get(0).id(), "evaluate id");
            v = m.evaluate("count(elements('IfcWall'))");
            eq(0L, v.get(0).id(), "model formula id");
            eq(1L, v.get(0).value(), "model formula value");
            String err = m.evaluate("[Name] + 1", List.of("IfcWall")).get(0).error();
            check(err != null && err.contains("not a number"), "evaluate error: " + err);

            // errors and formula checks
            eq("bad_request", code(() -> m.validate(List.of("IfcWall: [Name] =="))), "rule that does not compile");
            Ifcnext.FormulaCheck c = Ifcnext.checkFormula("[A] > 1");
            check(c.ok(), "formula ok");
            eq(List.of("A"), c.fields(), "formula fields");
            c = Ifcnext.checkFormula("lenn(1)");
            check(!c.ok(), "formula not ok");
            check(c.problem() != null && c.problem().message().contains("did you mean \"len\""), "did you mean: " + c);
            check(Ifcnext.checkFormula().functions().contains("regex_replace"), "functions");
        }

        // without keeping the model open
        eq(1L, Ifcnext.validate(file, RULES).rules().get(1).failed(), "static validate");
    }
}
