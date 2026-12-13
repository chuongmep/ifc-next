// Conversion unit tests on crates/ifcnext-core/tests/data/wall_opening.ifc (see docs/ABI.md, "convert").
// kotlinc -cp ../java/out src/Ifcnext.kt src/ConvertTest.kt -include-runtime -d convert.jar
// java --enable-native-access=ALL-UNNAMED -cp convert.jar;../java/out ConvertTestKt [wall_opening.ifc]
// The fixture is args[0], else IFCNEXT_FIXTURE, else crates/ifcnext-core/tests/data/wall_opening.ifc
// found from the working directory upwards.
import dev.ifcnext.kotlin.*
import java.io.File
import java.nio.file.Files
import kotlin.system.exitProcess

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

private fun head(f: File, n: Int): String = f.readBytes().let { String(it, 0, minOf(n, it.size), Charsets.ISO_8859_1) }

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
    val dir = Files.createTempDirectory("ifcnext-kotlin-convert-").toFile()
    try {
        IfcModel.open(file).use { m ->
            // a file, the format from the extension
            var r = m.convert(File(dir, "w.csv").path)
            eq("csv", r.format, "format")
            eq(listOf("elements"), r.tables.map { it.name }, "tables")
            eq(7L, r.tables[0].rows, "rows")
            eq(1, r.files.size, "files")
            eq("id,type,", head(File(dir, "w.csv"), 8), "CSV header")

            // bytes
            val b = m.convertBytes("csv", mapOf("types" to listOf("IfcWall"), "select" to listOf("id", "name", "Pset_WallCommon.FireRating")))
            eq("id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n", String(b.data(), Charsets.UTF_8), "CSV bytes")
            verify(b.report().files.isEmpty() && b.report().bytes == b.data().size.toLong(), "bytes report")
            val glb = m.convertBytes("glb")
            eq("glTF", String(glb.data(), 0, 4, Charsets.ISO_8859_1), "GLB magic")
            eq(2L, glb.report().geometry?.products, "GLB products")
            eq("bad_request", code { m.convertBytes("obj") }, "obj has no bytes")

            // static, tables, overwrite
            val db = File(dir, "w.sqlite")
            r = IfcModel.convert(file, db.path)
            eq(listOf("elements", "properties", "tree", "model"), r.tables.map { it.name }, "SQLite tables")
            eq("SQLite format 3\u0000", head(db, 16), "SQLite header")
            eq("exists", code { IfcModel.convert(file, db.path) }, "existing file kept")
            r = IfcModel.convert(file, db.path, mapOf("overwrite" to true, "tables" to listOf("elements"), "wide" to true))
            verify(r.tables.size == 1 && r.tables[0].columns > 11, "wide elements")

            // geometry and schedule
            r = m.convert(File(dir, "w.glb").path, mapOf("center" to true))
            verify(r.geometry?.products == 2L && r.geometry?.failed == 0L, "GLB report")
            val xer = File(dir, "w.xer")
            eq("bad_request", code { m.convert(xer.path) }, "no tasks, no XER")
            verify(!xer.exists(), "a failed conversion leaves nothing")
            r = m.convert(xer.path, mapOf("activities" to "elements"))
            eq(listOf("CALENDAR", "PROJECT", "PROJWBS", "TASK", "TASKPRED"), r.tables.map { it.name }, "XER tables")

            // formats
            val fs = IfcModel.convertFormats()
            for (n in listOf("csv", "xlsx", "sqlite", "parquet", "duckdb", "xer", "obj", "glb", "gltf", "usd")) verify(fs.any { it.name == n }, "format $n")
            verify(fs.first { it.name == "obj" }.inMemory == false, "obj is two files")
        }
    } catch (e: AssertionError) {
        System.err.println("FAIL kotlin convert: ${e.message}")
        exitProcess(1)
    } finally {
        dir.deleteRecursively()
    }
    println("PASS kotlin convert")
}
