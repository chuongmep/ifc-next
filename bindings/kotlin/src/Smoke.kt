// kotlinc -cp ../java/out src/Ifcnext.kt src/Smoke.kt -d out
// java --enable-native-access=ALL-UNNAMED -cp out;../java/out;<kotlin-stdlib.jar> SmokeKt <fixture.ifc>
import dev.ifcnext.kotlin.*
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
    val version = IfcModel.version()
    check(version.abi == 1 && "\"abi\":1" in version.json() && "group" in version.modelOps, "version $version")
    val recs = IfcModel.open(file).use { m ->
        val info = m.info()
        check(info.schema == "IFC4" && info.entities == 69L && info.types["IFCWALL"] == 1L, "info $info")
        check(m.count(types = listOf("IfcWall")) == 1L, "count")
        check("Wall 'A'" in m.get(100), "get")
        val entity = m.getEntity(100)
        check(entity != null && entity.id == 100L && entity.type == "IFCWALL" && entity.args.isNotEmpty(), "getEntity $entity")
        check(m.getEntity(999999) == null, "getEntity missing")
        val recs = m.elements(types = listOf("IfcWall", "IfcSlab"), select = listOf("id", "name")).toList()
        check(
            recs.size == 2 && recs.any { it.id == 100L && it.name == "Wall 'A'" && it.json().startsWith("{\"id\":100,") } &&
                recs.any { it.id == 300L },
            "elements $recs",
        )
        val roots = m.tree()
        val storey = roots[0].children[0].children[0].children[0]
        check(roots.size == 1 && roots[0].type == "IFCPROJECT" && storey.name == "Level 1" &&
            storey.children.map { it.id } == listOf(100L, 300L) && storey.children[1].type == "IFCSLAB", "tree $roots")
        val g = m.group(by = listOf("storey"), types = listOf("IfcWall", "IfcSlab"))
        check(g.by == listOf("storey") && g.rows.size == 1 && g.rows[0].count == 2L && g.rows[0].keys == listOf("Level 1"), "group $g")
        val hard = m.clash(listOf(mapOf("kind" to "hard")))
        check(
            hard.units == "m" && hard.models == listOf("wall_opening") && hard.elements == 2L &&
                hard.tests.size == 1 && hard.tests[0].count == 0L,
            "clash hard $hard",
        )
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
    val dup = IfcModel.clash(
        listOf(mapOf("path" to file, "name" to "a"), mapOf("path" to file, "name" to "b")),
        listOf(mapOf("kind" to "duplicate")),
    )
    check(
        dup.models == listOf("a", "b") && dup.elements == 4L && dup.tests[0].count == 2L && dup.tests[0].test["kind"] == "duplicate",
        "clash duplicate $dup",
    )
    val first = dup.tests[0].clashes[0]
    check(
        first.a.model == "a" && first.b.model == "b" && first.a.guid == "0aS3BCk291UvhgP2a6eflL" &&
            first.key == "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL" && first.distance == 0.0 &&
            first.point.size == 3 && first.box.size == 2,
        "clash first $first",
    )
    println("PASS kotlin: 69 entities, elements=${recs.size}")
    // from memory and from streams: plain and gzip
    val data = java.io.File(file).readBytes()
    val gzipped = java.io.ByteArrayOutputStream().also { o -> java.util.zip.GZIPOutputStream(o).use { it.write(data) } }.toByteArray()
    val opened = listOf(
        IfcModel.openBytes(data, "mem://model.ifc"),
        IfcModel.openBytes(gzipped),
        IfcModel.openStream(java.io.File(file).inputStream(), data.size.toLong()),
        IfcModel.openStream(gzipped.inputStream()),
    )
    for (m in opened) m.use { check(it.count(listOf("IfcWall")) == 1L, "stream count") }
    check(opened[0].description.contains("mem://model.ifc"), "name ${opened[0].description}")
    try {
        IfcModel.openBytes(gzipped.copyOf(gzipped.size / 2))
        check(false, "cut gzip opened")
    } catch (e: IfcException) {
        check(e.code == "ifc", "cut gzip code ${e.code}")
    }
    println("PASS kotlin bytes: ${opened.size} ways")
    writerCheck()
    editorCheck()
    loggingCheck()
}

fun loggingCheck() {
    check(IfcModel.version().staticOps == listOf("version", "create", "edit", "merge", "clash", "convert", "validate", "validate_check", "log", "diagnostics"), "static ops")
    val d = IfcModel.diagnostics()
    check(d.abi == 1 && !d.version.isNullOrEmpty() && d["recent"] is List<*> && d.host == "c-abi" && d.target.pointerWidth >= 32, "diagnostics $d")
    check(IfcModel.diagnostics(recent = 1).recent.size <= 1, "diagnostics recent")
    val before = IfcModel.setLog()
    try {
        val c = IfcModel.setLog(level = "debug")
        check(c.level == "debug" && c.capacity == 500L && c.file == before.file, "setLog $c")
        IfcModel.version()
        val recs = IfcModel.logRecords(c.seq)
        check(recs.any { it.op == "version" } && recs.all { it.seq > c.seq }, "logRecords $recs")
        check(IfcModel.stopLogFile().file == null, "stopLogFile")
    } finally {
        IfcModel.setLog(before.level, before.file, before.stderr)
    }
    check(IfcModel.setLog().level == before.level, "setLog restored")
    try {
        IfcModel.setLog(level = "loud")
        check(false, "bad level accepted")
    } catch (e: IfcException) {
        check(e.code == "bad_request", "setLog error code ${e.code}")
    }
    println("PASS kotlin logging: diagnostics abi=${d.abi}")
}

fun writerCheck() {
    val tmp = System.getProperty("java.io.tmpdir")
    val out = File(tmp, "ifcnext_smoke_writer_kotlin.ifc").path
    var wallResult: ElementResult? = null
    val summary = writer(out, units = "mm") {
        storey("Level 1", 0)
        wallResult = wall(
            listOf(0, 0), listOf(6000, 0), thickness = 200, height = 3000,
            options = WallOptions(
                external = true,
                openings = listOf(
                    WallOpening(offset = 1000, width = 900, height = 2100),
                    WallOpening(offset = 3000, width = 1500, height = 1200, sill = 900),
                ),
            ),
        )
        slab(thickness = 200, rect = listOf(0, 0, 6000, 4000))
    }
    val w = wallResult
    check(w != null && w.id > 0L && w.guid != null && w.openings.size == 2 && w.openings[0].fill != null, "wall $w")
    val openings = summary.openings
    val elements = summary.elements
    check(openings == 2L && elements == 4L && jsonLong(summary.json(), "openings") == 2L, "writer summary $summary")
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
    check(r.summary.elements == 1L && r.results.size == 2, "create $r")
    check(created.exists(), "create wrote no file")
    try {
        IfcWriter.create(File(tmp, "ifcnext_smoke_create_bad_kotlin.ifc").path, listOf(mapOf("op" to "wall", "start" to listOf(0, 0))))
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
        wallId = wall(listOf(0, 0), listOf(5, 0), thickness = 0.2, height = 3, fields = mapOf(
            "name" to "W1", "openings" to listOf(mapOf("offset" to 1, "width" to 0.9, "height" to 2.1)),
        )).id
        slabId = slab(thickness = 0.2, options = SlabOptions(rect = listOf(0, 0, 5, 4)).apply { name = "S1" }).id
    }
    editor(src.path) {
        check("\"kind\":\"editor\"" in description, "editor kind $description")
        val p = setProperty(slabId, "Pset_SlabCommon", "IsExternal", true)
        check(p.element == slabId && p.setId > 0L, "set_property $p")
        val a = setAttribute(slabId, "Name", "Floor")
        check(a.id == slabId && "Name" in a.set, "set_attribute $a")
        check(getEntity(slabId)?.json()?.contains("Floor") == true, "editor getEntity")
        val del = delete(wallId)
        check(del.deleted.isNotEmpty() && "\"deleted\"" in del.json(), "delete $del")
        check(getEntity(wallId) == null, "deleted wall still there")
        wall(listOf(0, 4), listOf(5, 4), thickness = 0.2, height = 3, options = WallOptions().apply { storey = "L1"; name = "W2" })
        val st = status()
        check(st.added > 0L && st.deleted > 0L && st.changed > 0L, "status $st")
        val saved = save(dst.path)
        check(saved.bytes > 0L && saved.entities > 0L, "save $saved")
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
    check(r.has("saved") && r.saved.entities > 0L && r.results.size == 1, "edit $r")
    src.delete()
    dst.delete()
    // a block that throws publishes no (partial) file
    val partial = File(tmp, "ifcnext_smoke_partial_kotlin.ifc")
    partial.delete()
    try {
        writer(partial.path) {
            storey("L1")
            throw IllegalStateException("caller failed mid-export")
        }
    } catch (e: IllegalStateException) {
        // expected
    }
    check(!partial.exists(), "writer {} published a file after an exception")
    println("PASS kotlin editor: edit round trip ok")
}
