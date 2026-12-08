// kotlinc -cp ../java/out src/Ifcnext.kt src/Smoke.kt -d out
// java --enable-native-access=ALL-UNNAMED -cp out;../java/out;<kotlin-stdlib.jar> SmokeKt <fixture.ifc>
import dev.ifcnext.kotlin.IfcException
import dev.ifcnext.kotlin.IfcModel
import kotlin.system.exitProcess

fun check(ok: Boolean, what: String) {
    if (!ok) {
        System.err.println("FAIL $what")
        exitProcess(1)
    }
}

fun main(args: Array<String>) {
    val file = args[0]
    check("\"abi\":1" in IfcModel.version(), "version")
    val recs = IfcModel.open(file).use { m ->
        val info = m.info()
        check("\"schema\":\"IFC4\"" in info && "\"entities\":69" in info, "info $info")
        check(m.count(types = listOf("IfcWall")) == 1L, "count")
        check("Wall 'A'" in m.get(100), "get")
        val recs = m.elements(types = listOf("IfcWall", "IfcSlab"), select = listOf("id", "name")).toList()
        check(recs.size == 2 && recs.any { it.startsWith("{\"id\":100,") } && recs.any { it.startsWith("{\"id\":300,") }, "elements $recs")
        try {
            m.elements(where = listOf("bad"))
            check(false, "bad filter accepted")
        } catch (e: IfcException) {
            check(e.code == "bad_request", "error code ${e.code}")
        }
        recs
    }
    try {
        IfcModel.open("$file.missing")
        check(false, "missing file opened")
    } catch (e: IfcException) {
        check(e.code == "io" || e.code == "ifc", "open error ${e.code}")
    }
    println("PASS kotlin: 69 entities, elements=${recs.size}")
}
