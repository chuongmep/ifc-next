// Clash unit tests on crates/ifcnext-core/tests/data/clash.ifc (see docs/ABI.md, "clash").
// kotlinc -cp ../java/out src/Ifcnext.kt src/ClashTest.kt -include-runtime -d clash.jar
// java --enable-native-access=ALL-UNNAMED -cp clash.jar;../java/out ClashTestKt [clash.ifc]
// The fixture is args[0], else IFCNEXT_CLASH_FIXTURE, else crates/ifcnext-core/tests/data/clash.ifc
// found from the working directory upwards.
import dev.ifcnext.kotlin.*
import java.io.File
import kotlin.math.abs
import kotlin.system.exitProcess

private const val W = "1imbKJ\$rbU8vnC6J\$fTCGl" // Wall A, #36
private const val C = "0o_W5bz5zHfQHZwkLdRPL2" // Wall A copy, #44
private const val B = "01GrTtnQ5V0f7ZzvXeFVBS" // Beam 1, #52
private const val R = "3lK0iS1APSpRN6RGjhSvyT" // Rail 1, #60
private const val EPS = 1e-6

private var cases = 0

private fun verify(ok: Boolean, what: String) {
    if (!ok) throw AssertionError(what)
}

private fun eq(expected: Long, got: Long, what: String) = verify(expected == got, "$what: expected $expected, got $got")

private fun eq(expected: Int, got: Int, what: String) = verify(expected == got, "$what: expected $expected, got $got")

private fun eq(expected: Any?, got: Any?, what: String) = verify(expected == got, "$what: expected $expected, got $got")

private fun near(expected: Double, got: Double, what: String) =
    verify(abs(expected - got) <= EPS, "$what: expected $expected, got $got")

private fun near(expected: List<Double>, got: List<Double>, what: String) {
    verify(got.size == expected.size, "$what: expected ${expected.size} numbers, got $got")
    for (i in expected.indices) near(expected[i], got[i], "$what[$i]")
}

private fun box(min: List<Double>, max: List<Double>, got: List<List<Double>>, what: String) {
    eq(2, got.size, "$what corners")
    near(min, got[0], "$what min")
    near(max, got[1], "$what max")
}

private fun num(v: Any?, what: String): Double {
    verify(v is Number, "$what: expected a number, got $v")
    return (v as Number).toDouble()
}

private fun names(c: Clash): Set<String?> = setOf(c.a.name, c.b.name)

private fun pass(name: String) {
    cases++
    println("ok $cases $name")
}

/** Runs [body], which must throw an [IfcException]; returns it. */
private fun error(what: String, body: () -> Unit): IfcException {
    try {
        body()
    } catch (e: IfcException) {
        return e
    }
    throw AssertionError("$what: expected an IfcException, got none")
}

private fun badRequest(what: String, contains: String, body: () -> Unit) {
    val e = error(what, body)
    eq("bad_request", e.code, "$what code")
    verify(e.detail?.contains(contains) == true, "$what: expected the message to contain $contains, got ${e.detail}")
}

private fun fixture(args: Array<String>): String {
    args.firstOrNull()?.takeIf { it.isNotEmpty() }?.let { return it }
    System.getenv("IFCNEXT_CLASH_FIXTURE")?.takeIf { it.isNotEmpty() }?.let { return it }
    var d: File? = File("").absoluteFile
    while (d != null) {
        val p = File(d, "crates/ifcnext-core/tests/data/clash.ifc")
        if (p.isFile) return p.path
        d = d.parentFile
    }
    return "../../crates/ifcnext-core/tests/data/clash.ifc"
}

fun main(args: Array<String>) {
    val file = fixture(args)
    try {
        IfcModel.open(file).use { m ->
            reportShape(m)
            hardDetails(m)
            clearance(m)
            duplicate(m)
            selectionsByType(m)
            selectionsByWhere(m)
            limit(m)
            ignoreSame(m)
            severalTests(m)
            modelName(m)
            staticTwoModels(file)
            staticPlainPath(file)
            errors(m, file)
            typedViews(m)
        }
    } catch (e: AssertionError) {
        System.err.println("FAIL kotlin clash: ${e.message}")
        exitProcess(1)
    }
    println("PASS kotlin clash: $cases cases")
}

// 1
private fun reportShape(m: IfcModel) {
    val r = m.clash(listOf(mapOf("kind" to "hard")))
    eq("m", r.units, "units")
    eq(listOf("clash"), r.models, "models")
    eq(5L, r.elements, "elements")
    eq(60L, r.triangles, "triangles")
    verify(r.errors.isEmpty(), "errors: expected none, got ${r.errors}")
    verify(r.meshMs >= 0, "mesh_ms: expected >= 0, got ${r.meshMs}")
    eq(1, r.tests.size, "tests")
    val t = r.tests[0]
    val test = t.test
    eq("hard", test["kind"], "test.kind")
    eq("hard", test["name"], "test.name")
    near(0.001, num(test["tolerance"], "test.tolerance"), "test.tolerance")
    eq(10000L, num(test["limit"], "test.limit").toLong(), "test.limit")
    verify(test["b"] == null, "test.b: expected null, got ${test["b"]}")
    val ignore = test["ignore"] as? Map<*, *>
    verify(ignore != null, "test.ignore: expected an object, got ${test["ignore"]}")
    eq(true, ignore?.get("related"), "test.ignore.related")
    eq(false, ignore?.get("same_model"), "test.ignore.same_model")
    eq(3L, t.count, "count")
    eq(3L, t.listed, "listed")
    eq(3L, t.candidates, "candidates")
    eq(3L, t.checked, "checked")
    verify(t.ms >= 0, "ms: expected >= 0, got ${t.ms}")
    pass("report shape")
}

// 2
private fun hardDetails(m: IfcModel) {
    val cs = m.clash(listOf(mapOf("kind" to "hard"))).tests[0].clashes
    eq(3, cs.size, "clashes")
    val c0 = cs[0]
    eq("Wall A", c0.a.name, "[0].a.name")
    eq("Wall A copy", c0.b.name, "[0].b.name")
    near(-0.2, c0.distance, "[0].distance")
    near(listOf(2.0, 0.1, 1.5), c0.point, "[0].point")
    box(listOf(0.0, 0.0, 0.0), listOf(4.0, 0.2, 3.0), c0.box, "[0].box")
    eq("$C|$W", c0.key, "[0].key")

    val c1 = cs[1]
    val a = c1.a
    val b = c1.b
    eq("clash", a.model, "[1].a.model")
    eq(36L, a.id, "[1].a.id")
    eq(W, a.guid, "[1].a.guid")
    eq("IFCWALL", a.type, "[1].a.type")
    eq("Wall A", a.name, "[1].a.name")
    eq("Level 1", a.storey, "[1].a.storey")
    eq("clash", b.model, "[1].b.model")
    eq(52L, b.id, "[1].b.id")
    eq(B, b.guid, "[1].b.guid")
    eq("IFCBEAM", b.type, "[1].b.type")
    eq("Beam 1", b.name, "[1].b.name")
    eq("Level 1", b.storey, "[1].b.storey")
    near(-0.2, c1.distance, "[1].distance")
    near(listOf(1.15, 0.1, 2.15), c1.point, "[1].point")
    box(listOf(1.0, 0.0, 2.0), listOf(1.3, 0.2, 2.3), c1.box, "[1].box")
    eq("$B|$W", c1.key, "[1].key")

    val c2 = cs[2]
    eq("Wall A copy", c2.a.name, "[2].a.name")
    eq("Beam 1", c2.b.name, "[2].b.name")
    near(-0.2, c2.distance, "[2].distance")
    eq("$B|$C", c2.key, "[2].key")

    for (c in cs) verify(c.a.id != 68L && c.b.id != 68L, "column #68 clashes: $c")
    pass("hard clash details")
}

// 3
private fun clearance(m: IfcModel) {
    val t = m.clash(listOf(mapOf("kind" to "clearance", "tolerance" to 0.05))).tests[0]
    eq(5L, t.count, "clearance count")
    val rails = t.clashes.filter { "Rail 1" in names(it) }
    for (c in rails) {
        near(0.03, c.distance, "rail distance")
        near(0.215, c.point[1], "rail point y")
        eq(2, c.box.size, "rail box corners")
        near(0.2, c.box[0][1], "rail box min y")
        near(0.23, c.box[1][1], "rail box max y")
    }
    val pairs = rails.map { names(it) }
    eq(2, pairs.size, "rail clashes")
    verify(setOf("Wall A", "Rail 1") in pairs && setOf("Wall A copy", "Rail 1") in pairs, "rail pairs $pairs")

    val memberXWall = { tolerance: Double ->
        m.clash(
            listOf(
                mapOf(
                    "kind" to "clearance", "tolerance" to tolerance,
                    "a" to mapOf("types" to listOf("IfcMember")), "b" to mapOf("types" to listOf("IfcWall")),
                ),
            ),
        )
    }
    eq(0L, memberXWall(0.02).tests[0].count, "clearance 0.02 member x wall count")
    val sel = memberXWall(0.05)
    val st = sel.tests[0]
    eq(2L, st.count, "clearance 0.05 member x wall count")
    eq(3L, sel.elements, "clearance 0.05 member x wall elements")
    val first = st.clashes[0]
    eq("Wall A", first.a.name, "clearance first a.name")
    eq("Rail 1", first.b.name, "clearance first b.name")
    eq("$W|$R", first.key, "clearance first key")
    pass("clearance")
}

// 4
private fun duplicate(m: IfcModel) {
    val t = m.clash(listOf(mapOf("kind" to "duplicate"))).tests[0]
    eq(1L, t.count, "duplicate count")
    eq(3L, t.candidates, "duplicate candidates")
    eq(3L, t.checked, "duplicate checked")
    val c = t.clashes[0]
    eq(setOf("Wall A", "Wall A copy"), names(c), "duplicate names")
    near(0.0, c.distance, "duplicate distance")
    pass("duplicate")
}

// 5
private fun selectionsByType(m: IfcModel) {
    val r = m.clash(
        listOf(
            mapOf(
                "kind" to "hard", "name" to "beam x wall",
                "a" to mapOf("types" to listOf("IfcBeam")), "b" to mapOf("types" to listOf("IfcWall")),
            ),
        ),
    )
    val t = r.tests[0]
    eq(3L, r.elements, "beam x wall elements")
    eq(2L, t.count, "beam x wall count")
    eq("beam x wall", t.test["name"], "beam x wall test.name")
    val pairs = t.clashes.map { names(it) }
    eq(2, pairs.size, "beam x wall clashes")
    verify(setOf("Wall A", "Beam 1") in pairs && setOf("Wall A copy", "Beam 1") in pairs, "beam x wall pairs $pairs")

    val wild = m.clash(
        listOf(mapOf("kind" to "hard", "a" to mapOf("types" to listOf("ifcbe*")), "b" to mapOf("types" to listOf("IfcWall")))),
    )
    eq(2L, wild.tests[0].count, "ifcbe* x wall count")
    pass("selections by type")
}

// 6
private fun selectionsByWhere(m: IfcModel) {
    val r = m.clash(
        listOf(mapOf("kind" to "hard", "a" to mapOf("where" to listOf("name=Beam 1")), "b" to mapOf("types" to listOf("IfcWall")))),
    )
    eq(2L, r.tests[0].count, "where beam x wall count")
    val self = m.clash(listOf(mapOf("kind" to "hard", "a" to mapOf("where" to listOf("name=Beam 1")))))
    eq(1L, self.elements, "where beam alone elements")
    eq(0L, self.tests[0].count, "where beam alone count")
    pass("selections by where")
}

// 7
private fun limit(m: IfcModel) {
    val t = m.clash(listOf(mapOf("kind" to "hard", "limit" to 1))).tests[0]
    eq(3L, t.count, "limit count")
    eq(1L, t.listed, "limit listed")
    eq(1, t.clashes.size, "limit clashes")
    pass("limit")
}

// 8
private fun ignoreSame(m: IfcModel) {
    val t = m.clash(listOf(mapOf("kind" to "hard", "ignore" to mapOf("same" to listOf("type"))))).tests[0]
    eq(2L, t.count, "ignore same count")
    eq(3L, t.candidates, "ignore same candidates")
    eq(2L, t.checked, "ignore same checked")
    for (c in t.clashes) verify(names(c) != setOf("Wall A", "Wall A copy"), "ignore same: walls still clash $c")
    pass("ignore same")
}

// 9
private fun severalTests(m: IfcModel) {
    val ts = m.clash(listOf(mapOf("kind" to "hard", "name" to "first"), mapOf("kind" to "duplicate", "name" to "second"))).tests
    eq(2, ts.size, "several tests")
    eq("first", ts[0].test["name"], "tests[0].name")
    eq(3L, ts[0].count, "tests[0].count")
    eq("second", ts[1].test["name"], "tests[1].name")
    eq(1L, ts[1].count, "tests[1].count")
    pass("several tests in order")
}

// 10
private fun modelName(m: IfcModel) {
    val r = m.clash(listOf(mapOf("kind" to "hard")), name = "site")
    eq(listOf("site"), r.models, "named models")
    val cs = r.tests[0].clashes
    verify(cs.isNotEmpty(), "named: no clashes")
    for (c in cs) {
        eq("site", c.a.model, "named a.model")
        eq("site", c.b.model, "named b.model")
    }
    pass("model name")
}

// 11
private fun staticTwoModels(file: String) {
    val r = IfcModel.clash(
        listOf(mapOf("path" to file, "name" to "arch"), mapOf("path" to file, "name" to "mep")),
        listOf(
            mapOf(
                "kind" to "hard",
                "a" to mapOf("models" to listOf("arch"), "types" to listOf("IfcWall")),
                "b" to mapOf("models" to listOf("mep"), "types" to listOf("IfcBeam")),
            ),
        ),
    )
    eq(listOf("arch", "mep"), r.models, "static models")
    eq(3L, r.elements, "static elements")
    val t = r.tests[0]
    eq(2L, t.count, "static count")
    val c = t.clashes[0]
    eq("arch", c.a.model, "static a.model")
    eq(36L, c.a.id, "static a.id")
    eq("Wall A", c.a.name, "static a.name")
    eq("mep", c.b.model, "static b.model")
    eq(52L, c.b.id, "static b.id")
    eq("Beam 1", c.b.name, "static b.name")
    near(-0.2, c.distance, "static distance")
    eq("$B|$W", c.key, "static key")
    pass("static, two models")
}

// 12
private fun staticPlainPath(file: String) {
    val r = IfcModel.clash(listOf(file), listOf(mapOf("kind" to "duplicate")))
    eq(listOf("clash"), r.models, "plain path models")
    eq(1L, r.tests[0].count, "plain path count")
    pass("static, plain path")
}

// 13
private fun errors(m: IfcModel, file: String) {
    badRequest("unknown kind", "unknown kind \"nope\"") { m.clash(listOf(mapOf("kind" to "nope"))) }
    badRequest("no tests", "no tests given") { m.clash(emptyList()) }
    badRequest("negative tolerance", "tolerance") { m.clash(listOf(mapOf("kind" to "clearance", "tolerance" to -1))) }
    badRequest("bad filter", "bad filter") {
        m.clash(listOf(mapOf("kind" to "hard", "a" to mapOf("where" to listOf("bad filter")))))
    }
    badRequest("same name twice", "two models are named") {
        IfcModel.clash(listOf(mapOf("path" to file), mapOf("path" to file)), listOf(mapOf("kind" to "hard")))
    }
    badRequest("no models", "models") { IfcModel.clash(emptyList(), listOf(mapOf("kind" to "hard"))) }
    val missing = error("missing file") { IfcModel.clash(listOf("$file.missing"), listOf(mapOf("kind" to "hard"))) }
    verify(missing.code != "bad_request", "missing file: expected a code other than bad_request, got ${missing.code}")
    eq(1L, m.clash(listOf(mapOf("kind" to "duplicate"))).tests[0].count, "after errors: duplicate count")
    pass("errors")
}

// 14: typed views (ids are Long, point/box are lists of Double) next to the raw JSON
private fun typedViews(m: IfcModel) {
    val r = m.clash(listOf(mapOf("kind" to "hard")))
    verify(r.json().startsWith("{") && r.has("tests") && r.get("tests") is List<*>, "raw report ${r.json()}")
    val c = r.tests[0].clashes[1]
    val id: Long = c.a.id
    eq(36L, id, "typed a.id")
    verify(c.a.get("id") is Long, "raw a.id: expected a Long, got ${c.a.get("id")}")
    verify(c.get("distance") is Number, "raw distance: expected a number, got ${c.get("distance")}")
    val p: List<Double> = c.point
    eq(3, p.size, "typed point length")
    val bx: List<List<Double>> = c.box
    verify(bx.size == 2 && bx.all { it.size == 3 }, "typed box: expected 2x3, got $bx")
    verify((c.get("point") as? List<*>)?.size == 3, "raw point ${c.get("point")}")
    verify((c.get("box") as? List<*>)?.size == 2, "raw box ${c.get("box")}")
    for (i in 0 until 3) verify(bx[0][i] <= p[i] + EPS && p[i] <= bx[1][i] + EPS, "point inside box, axis $i")
    pass("typed views")
}
