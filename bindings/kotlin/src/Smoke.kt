// kotlinc -cp ../java/out src/Ifcnext.kt src/Smoke.kt -d out
// java --enable-native-access=ALL-UNNAMED -cp out;../java/out;<kotlin-stdlib.jar> SmokeKt <fixture.ifc>
import dev.ifcnext.kotlin.IfcEditor
import dev.ifcnext.kotlin.IfcException
import dev.ifcnext.kotlin.IfcModel
import dev.ifcnext.kotlin.IfcWriter
import dev.ifcnext.kotlin.editor
import dev.ifcnext.kotlin.jsonLong
import dev.ifcnext.kotlin.writer
import java.io.File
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
    writerCheck()
    editorCheck()
}

fun writerCheck() {
    val tmp = System.getProperty("java.io.tmpdir")
    val out = File(tmp, "ifcnext_smoke_writer_kotlin.ifc").path
    val summary = writer(out, units = "mm") {
        storey("Level 1", 0)
        wall(
            listOf(0, 0), listOf(6000, 0), thickness = 200, height = 3000,
            fields = mapOf(
                "external" to true,
                "openings" to listOf(
                    mapOf("offset" to 1000, "width" to 900, "height" to 2100),
                    mapOf("offset" to 3000, "width" to 1500, "height" to 1200, "sill" to 900),
                ),
            ),
        )
        slab(thickness = 200, rect = listOf(0, 0, 6000, 4000))
    }
    val openings = jsonLong(summary, "openings")
    val elements = jsonLong(summary, "elements")
    check(openings == 2L && elements == 4L, "writer summary $summary")
    IfcModel.open(out).use { m ->
        check(m.count(types = listOf("IfcDoor", "IfcWindow")) == 2L, "writer reopen ${m.info()}")
    }

    val created = File(tmp, "ifcnext_smoke_create_kotlin.ifc")
    created.delete()
    val r = IfcWriter.create(
        created.path,
        listOf(
            mapOf("op" to "storey", "name" to "L1"),
            mapOf("op" to "slab", "rect" to listOf(0, 0, 4, 3), "thickness" to 0.2),
        ),
    )
    val at = r.indexOf("\"summary\":")
    check(at >= 0 && jsonLong(r.substring(at), "elements") == 1L, "create $r")
    check(created.exists(), "create wrote no file")
    try {
        IfcWriter.create(created.path, listOf(mapOf("op" to "wall", "start" to listOf(0, 0))))
        check(false, "create accepted a wall without end")
    } catch (e: IfcException) {
        check(e.code == "bad_request" && "ops[0] (wall)" in (e.message ?: ""), "create error ${e.message}")
    }
    println("PASS kotlin writer: $elements elements, $openings openings")
}

fun editorCheck() {
    val tmp = System.getProperty("java.io.tmpdir")
    val src = File(tmp, "ifcnext_smoke_edit_kotlin.ifc")
    val dst = File(tmp, "ifcnext_smoke_edited_kotlin.ifc")
    dst.delete()
    var wallId = 0L
    var slabId = 0L
    writer(src.path) {
        storey("L1")
        wallId = jsonLong(
            wall(listOf(0, 0), listOf(5, 0), thickness = 0.2, height = 3, fields = mapOf(
                "name" to "W1", "openings" to listOf(mapOf("offset" to 1, "width" to 0.9, "height" to 2.1)),
            )),
            "id",
        )
        slabId = jsonLong(slab(thickness = 0.2, rect = listOf(0, 0, 5, 4), fields = mapOf("name" to "S1")), "id")
    }
    editor(src.path) {
        check("\"kind\":\"editor\"" in description, "editor kind $description")
        setProperty(slabId, "Pset_SlabCommon", "IsExternal", true)
        setAttribute(slabId, "Name", "Floor")
        check("\"deleted\"" in delete(wallId), "delete")
        wall(listOf(0, 4), listOf(5, 4), thickness = 0.2, height = 3, fields = mapOf("storey" to "L1", "name" to "W2"))
        save(dst.path)
        try {
            save(dst.path)
            check(false, "save over an existing file accepted")
        } catch (e: IfcException) {
            check(e.code == "exists", "save exists ${e.code}")
        }
    }
    IfcModel.open(dst.path).use { m ->
        check(m.count(types = listOf("IfcDoor", "IfcOpeningElement")) == 0L, "edited: door gone")
        check(m.count(listOf("IfcSlab"), listOf("name=Floor", "Pset_SlabCommon.IsExternal=true")) == 1L, "edited: slab")
        check(m.count(listOf("IfcWall"), listOf("name=W2")) == 1L, "edited: new wall")
    }
    val r = IfcEditor.edit(dst.path, listOf(mapOf("op" to "set_attribute", "id" to slabId, "attribute" to "Name", "value" to "Deck")))
    check("\"saved\"" in r, "edit $r")
    src.delete()
    dst.delete()
    println("PASS kotlin editor: edit round trip ok")
}
