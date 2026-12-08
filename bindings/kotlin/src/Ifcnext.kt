// ifcnext for Kotlin/JVM: idiomatic sugar over the Java FFM binding (bindings/java).
//
//   IfcModel.open("model.ifc").use { m ->
//       println(m.count(types = listOf("IfcWall")))
//       m.elements(types = listOf("IfcWall")).forEach(::println)   // Sequence<String> of JSON
//   }
//
//   val summary = writer("flat.ifc", units = "mm") {                     // IfcWriter, closed at the end
//       storey("Level 1")
//       wall(listOf(0, 0), listOf(6000, 0), thickness = 200, height = 3000, fields = mapOf("external" to true))
//       slab(thickness = 200, rect = listOf(0, 0, 6000, 4000))
//   }                                       // or IfcWriter.create(path, listOf(mapOf("op" to "storey", ...)))
//
//   editor("flat.ifc") {                                                  // IfcEditor, closed at the end
//       setProperty(slabId, "Pset_SlabCommon", "IsExternal", true)
//       delete(wallId)
//       save("flat-edited.ifc")                 // no path: in place; or IfcEditor.edit(path, ops)
//   }
//
// Needs JDK 22+ at runtime and --enable-native-access=ALL-UNNAMED. JSON stays text;
// decode with kotlinx.serialization / Moshi / Jackson as you prefer.
package dev.ifcnext.kotlin

import dev.ifcnext.Ifcnext

typealias IfcException = Ifcnext.IfcException

class IfcModel private constructor(private val m: Ifcnext.Model) : AutoCloseable by m {
    val description: String get() = m.description

    fun info(): String = m.info()
    fun count(types: List<String>? = null, where: List<String>? = null): Long = m.count(types, where)
    fun get(vararg ids: Long): String = m.get(*ids)

    /** Lazy records; the native stream is closed when the sequence is exhausted. */
    fun elements(
        types: List<String>? = null,
        where: List<String>? = null,
        select: List<String>? = null,
        limit: Int? = null,
    ): Sequence<String> {
        val r = if (limit == null) m.elements(types, where, select) else m.elements(types, where, select, limit)
        return (r as Iterable<String>).asSequence()
    }

    /** Generic escape hatch: any operation by JSON request. */
    fun call(request: String): String = m.call(request)
    fun stream(request: String): Sequence<String> = (m.stream(request) as Iterable<String>).asSequence()

    companion object {
        fun open(path: String) = IfcModel(Ifcnext.open(path))
        fun version(): String = Ifcnext.version()
    }
}

private fun List<Number>.doubles(): DoubleArray = DoubleArray(size) { this[it].toDouble() }
private fun List<Number>?.doublesOrNull(): DoubleArray? = this?.doubles()

/**
 * The building operations shared by [IfcWriter] and [IfcEditor] (the Java [Ifcnext.Building]).
 * Lengths are in the file's units; `fields` are extra request fields (name, material, type,
 * color, psets, storey, ...; see docs/ABI.md "Writer"), null values dropped. Element-like
 * operations return the JSON reply.
 */
abstract class IfcBuilding(protected val b: Ifcnext.Building) : AutoCloseable {
    val description: String get() = b.description

    /** Any writer operation by name; returns the JSON reply. */
    fun call(op: String, fields: Map<String, Any?> = emptyMap()): String = b.call(op, fields)

    fun storey(name: String, elevation: Number = 0, fields: Map<String, Any?> = emptyMap()): Long =
        b.storey(name, elevation.toDouble(), fields)

    /** [color]: listOf(r, g, b[, a]) in 0..1. */
    fun material(name: String, color: List<Number>? = null, fields: Map<String, Any?> = emptyMap()): Long =
        b.material(name, color, fields)

    fun type(ifcClass: String, name: String? = null, fields: Map<String, Any?> = emptyMap()): Long =
        b.type(ifcClass, name, fields)

    /** A triangle mesh (flat x,y,z list, 0-based triangle indices); returns the geometry item. */
    fun mesh(positions: List<Number>, indices: List<Int>, color: List<Number>? = null): Long =
        b.mesh(positions.doubles(), indices.toIntArray(), color)

    /** An extruded profile; [fields]: position, direction, color. Returns the geometry item. */
    fun extrusion(profile: Map<String, Any?>, depth: Number, fields: Map<String, Any?> = emptyMap()): Long =
        b.extrusion(profile, depth.toDouble(), fields)

    fun element(ifcClass: String, fields: Map<String, Any?> = emptyMap()): String = b.element(ifcClass, fields)

    fun opening(host: Long, fields: Map<String, Any?> = emptyMap()): String = b.opening(host, fields)

    fun pset(
        element: Long,
        name: String,
        properties: Map<String, Any?>? = null,
        quantities: Map<String, Any?>? = null,
    ): Long = b.pset(element, name, properties, quantities)

    /** A straight wall; fields "openings" = listOf(mapOf("offset" to .., "width" to .., "height" to .., "sill" to ..)). */
    fun wall(
        start: List<Number>,
        end: List<Number>,
        thickness: Number,
        height: Number,
        fields: Map<String, Any?> = emptyMap(),
    ): String = b.wall(start.doubles(), end.doubles(), thickness.toDouble(), height.toDouble(), fields)

    /** A slab from [rect] = [x0, y0, x1, y1] (or field "outline"); field "class" for IfcRoof, ... */
    fun slab(thickness: Number, rect: List<Number>? = null, fields: Map<String, Any?> = emptyMap()): String =
        b.slab(thickness.toDouble(), rect.doublesOrNull(), fields)

    fun space(height: Number, rect: List<Number>? = null, fields: Map<String, Any?> = emptyMap()): String =
        b.space(height.toDouble(), rect.doublesOrNull(), fields)

    /** Fields "width"/"depth" (rectangle) or "diameter"; "rotation" in degrees. */
    fun column(at: List<Number>, height: Number, fields: Map<String, Any?> = emptyMap()): String =
        b.column(at.doubles(), height.toDouble(), fields)

    fun beam(
        start: List<Number>,
        end: List<Number>,
        width: Number,
        height: Number,
        fields: Map<String, Any?> = emptyMap(),
    ): String = b.beam(start.doubles(), end.doubles(), width.toDouble(), height.toDouble(), fields)

    fun box(ifcClass: String, min: List<Number>, max: List<Number>, fields: Map<String, Any?> = emptyMap()): String =
        b.box(ifcClass, min.doubles(), max.doubles(), fields)

    /** Frees the handle (a writer finishes its file first). Idempotent. */
    override fun close() = b.close()
}

/**
 * Creates an IFC file (the Java [Ifcnext.Writer]). Every method writes at once; [finish] (or
 * [close], e.g. the end of `use` / [writer]) completes the file. Lengths are in `units`.
 */
class IfcWriter(
    path: String,
    schema: String = "IFC4",
    units: String = "m",
    options: Map<String, Any?> = emptyMap(),
) : IfcBuilding(Ifcnext.Writer(path, schema, units, options)) {
    val w: Ifcnext.Writer get() = b as Ifcnext.Writer

    /** Complete the file; the summary JSON (entities, elements, openings, warnings, ...). Cached. */
    fun finish(): String = w.finish()

    companion object {
        /**
         * Write a whole file in one call: [ops] like mapOf("op" to "wall", ...), [options] the
         * writer options. Returns {"summary", "results", "path"}; the file appears only if every
         * operation succeeded, else throws [IfcException] ("bad_request", "ops[i] (op): ...").
         */
        fun create(path: String, ops: List<Map<String, Any?>>, options: Map<String, Any?> = emptyMap()): String =
            Ifcnext.create(path, ops, options)
    }
}

/** Write an IFC file: `writer("flat.ifc", units = "mm") { storey("Level 1"); wall(...) }`; returns the summary JSON. */
fun writer(
    path: String,
    schema: String = "IFC4",
    units: String = "m",
    options: Map<String, Any?> = emptyMap(),
    block: IfcWriter.() -> Unit,
): String = IfcWriter(path, schema, units, options).use { it.block(); it.finish() }

/**
 * Edits an existing IFC file (the Java [Ifcnext.Editor]): change attributes, properties and
 * quantities, delete elements, add new ones with the building operations (storey-local
 * coordinates, in the file's units). Nothing is written until [save]. Elements are ids (Long) or
 * GlobalIds (String); a null value clears an attribute or removes a property. Replies are JSON.
 */
class IfcEditor(path: String) : IfcBuilding(Ifcnext.Editor(path)) {
    val e: Ifcnext.Editor get() = b as Ifcnext.Editor

    fun setAttribute(id: Long, attribute: String, value: Any?): String = e.setAttribute(id, attribute, value)
    fun setAttributes(id: Long, attributes: Map<String, Any?>): String = e.setAttributes(id, attributes)

    fun setProperty(element: Any, pset: String, name: String, value: Any?): String = e.setProperty(element, pset, name, value)
    fun setProperties(element: Any, pset: String, properties: Map<String, Any?>): String =
        e.setProperties(element, pset, properties)

    /** [kind]: length, area, volume, count, weight, time; null infers it from the name. */
    fun setQuantity(element: Any, qto: String, name: String, value: Number, kind: String? = null): String =
        e.setQuantity(element, qto, name, value.toDouble(), kind)
    fun setQuantities(element: Any, qto: String, quantities: Map<String, Any?>): String =
        e.setQuantities(element, qto, quantities)

    /** Deletes elements with what only they use: {"deleted":[ids], ...}. */
    fun delete(vararg ids: Any): String = e.delete(*ids)
    fun get(vararg ids: Long): String = e.get(*ids)
    fun status(): String = e.status()

    /** Writes the edits to [path] (null: in place, atomically); an existing path needs [overwrite]. */
    fun save(path: String? = null, overwrite: Boolean = false): String = e.save(path, overwrite)

    companion object {
        /**
         * Edit a file in one call: [ops] run in order and are saved to [output] (null: in place)
         * only if all succeed, else throws [IfcException] ("ops[i] (op): ..."). Returns
         * {"path", "saved", "results"}.
         */
        fun edit(path: String, ops: List<Map<String, Any?>>, output: String? = null, overwrite: Boolean = false): String =
            Ifcnext.edit(path, ops, output, overwrite)
    }
}

/** Edit an IFC file: `editor("flat.ifc") { setProperty(...); save() }`; returns the block's result. */
fun <T> editor(path: String, block: IfcEditor.() -> T): T = IfcEditor(path).use { it.block() }

/** The first integer field [key] of a JSON text, e.g. jsonLong(summary, "elements"). */
fun jsonLong(json: String, key: String): Long = Ifcnext.jsonLong(json, key)
