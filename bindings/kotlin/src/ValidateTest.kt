// Validation unit tests on crates/ifcnext-core/tests/data/wall_opening.ifc (see docs/ABI.md, "validate"):
// Wall 'A' (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
// kotlinc -cp ../java/out src/Ifcnext.kt src/ValidateTest.kt -include-runtime -d validate.jar
// java --enable-native-access=ALL-UNNAMED -cp validate.jar;../java/out ValidateTestKt [wall_opening.ifc]
// The fixture is args[0], else IFCNEXT_FIXTURE, else crates/ifcnext-core/tests/data/wall_opening.ifc
// found from the working directory upwards.
import dev.ifcnext.kotlin.*
import java.io.File
import kotlin.system.exitProcess

private val RULES: List<Any> = listOf(
    "IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\\d+\$'",
    mapOf("id" to "T", "types" to "IfcWall", "check" to "[Tag] is not null", "message" to "{[Name]} has no tag"),
)

private fun verify(ok: Boolean, what: String) {
    if (!ok) throw AssertionError(what)
}

private fun eq(expected: Any?, got: Any?, what: String) = verify(expected == got, "$what: expected $expected, got $got")

private fun code(f: () -> Unit): String =
    try {
        f()
        ""
    } catch (e: IfcException) {
        e.code
    }

private fun fixture(args: Array<String>): String {
    args.firstOrNull()?.takeIf { it.isNotEmpty() }?.let { return it }
    System.getenv("IFCNEXT_FIXTURE")?.takeIf { it.isNotEmpty() }?.let { return it }
    var d: File? = File("").absoluteFile
    while (d != null) {
        val p = File(d, "crates/ifcnext-core/tests/data/wall_opening.ifc")
        if (p.isFile) return p.path
        d = d.parentFile
    }
    return "../../crates/ifcnext-core/tests/data/wall_opening.ifc"
}

fun main(args: Array<String>) {
    val file = fixture(args)
    try {
        IfcModel.open(file).use { m ->
            // rules that pass and fail
            var r = m.validate(RULES)
            verify(!r.ok, "not ok")
            eq("passed", r.rules[0].status, "rule 0 status")
            val t = r.rules[1]
            eq(Triple("T", "failed", 1L), Triple(t.id, t.status, t.failed), "rule 1")
            val f = t.failures[0]
            eq(Triple(100L, "IFCWALL", "fail"), Triple(f.id, f.type, f.result), "failure")
            eq("Wall 'A' has no tag", f.message, "failure message")

            // text rule sets and options
            r = m.validate("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1")
            verify(r.ok, "text rules ok")
            eq(2, r.rules.size, "text rules")
            r = m.validate(mapOf("name" to "set", "rules" to RULES), mapOf("max_failures" to 0, "only" to listOf("T")))
            eq("set", r.name, "rule set name")
            eq(1, r.rules.size, "only T")
            eq(1L, r.rules[0].failed, "failed counted")
            verify(r.rules[0].failures.isEmpty(), "no failures listed")
            r = m.validate(RULES, mapOf("format" to "csv"))
            verify(r.text()?.startsWith("rule,severity,id,guid,type,name,result,message\n") == true, "CSV header: ${r.text()}")
            verify(m.validate(listOf(mapOf("types" to "IfcWall", "check" to "false", "severity" to "warning"))).ok, "a warning is ok")

            // evaluate
            var v = m.evaluate("upper([Name])", types = listOf("IfcWall"))
            eq("WALL 'A'", v[0].value, "upper name")
            eq(100L, v[0].id, "evaluate id")
            v = m.evaluate("count(elements('IfcWall'))")
            eq(0L, v[0].id, "model formula id")
            eq(1L, v[0].value, "model formula value")
            val err = m.evaluate("[Name] + 1", types = listOf("IfcWall"))[0].error
            verify(err?.contains("not a number") == true, "evaluate error: $err")

            // errors and formula checks
            eq("bad_request", code { m.validate(listOf("IfcWall: [Name] ==")) }, "rule that does not compile")
            var c = IfcModel.checkFormula("[A] > 1")
            verify(c.ok, "formula ok")
            eq(listOf("A"), c.fields(), "formula fields")
            c = IfcModel.checkFormula("lenn(1)")
            verify(!c.ok, "formula not ok")
            verify(c.problem?.message?.contains("did you mean \"len\"") == true, "did you mean: $c")
            verify("regex_replace" in IfcModel.checkFormula().functions, "functions")
        }

        // without keeping the model open
        eq(1L, IfcModel.validate(file, RULES).rules[1].failed, "static validate")
    } catch (e: AssertionError) {
        System.err.println("FAIL kotlin validate: ${e.message}")
        exitProcess(1)
    }
    println("PASS kotlin validate")
}
