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
 * Creates an IFC file (the Java [Ifcnext.Writer]). Every method writes at once; [finish] (or
 * [close], e.g. the end of `use` / [writer]) completes the file. Lengths are in `units`;
 * `fields` are extra request fields (name, material, type, color, psets, storey, ...; see
 * docs/ABI.md "Writer"), null values dropped. Element-like operations return the JSON reply.
 */
class IfcWriter(
    path: String,
    schema: String = "IFC4",
    units: String = "m",
    options: Map<String, Any?> = emptyMap(),
) : AutoCloseable {
    val w: Ifcnext.Writer = Ifcnext.Writer(path, schema, units, options)

    /** Any writer operation by name; returns the JSON reply. */
    fun call(op: String, fields: Map<String, Any?> = emptyMap()): String = w.call(op, fields)

    fun storey(name: String, elevation: Number = 0, fields: Map<String, Any?> = emptyMap()): Long =
        w.storey(name, elevation.toDouble(), fields)

    /** [color]: listOf(r, g, b[, a]) in 0..1. */
    fun material(name: String, color: List<Number>? = null, fields: Map<String, Any?> = emptyMap()): Long =
        w.material(name, color, fields)

    fun type(ifcClass: String, name: String? = null, fields: Map<String, Any?> = emptyMap()): Long =
        w.type(ifcClass, name, fields)

    /** A triangle mesh (flat x,y,z list, 0-based triangle indices); returns the geometry item. */
    fun mesh(positions: List<Number>, indices: List<Int>, color: List<Number>? = null): Long =
        w.mesh(positions.doubles(), indices.toIntArray(), color)

    /** An extruded profile; [fields]: position, direction, color. Returns the geometry item. */
    fun extrusion(profile: Map<String, Any?>, depth: Number, fields: Map<String, Any?> = emptyMap()): Long =
        w.extrusion(profile, depth.toDouble(), fields)

    fun element(ifcClass: String, fields: Map<String, Any?> = emptyMap()): String = w.element(ifcClass, fields)

    fun opening(host: Long, fields: Map<String, Any?> = emptyMap()): String = w.opening(host, fields)

    fun pset(
        element: Long,
        name: String,
        properties: Map<String, Any?>? = null,
        quantities: Map<String, Any?>? = null,
    ): Long = w.pset(element, name, properties, quantities)

    /** A straight wall; fields "openings" = listOf(mapOf("offset" to .., "width" to .., "height" to .., "sill" to ..)). */
    fun wall(
        start: List<Number>,
        end: List<Number>,
        thickness: Number,
        height: Number,
        fields: Map<String, Any?> = emptyMap(),
    ): String = w.wall(start.doubles(), end.doubles(), thickness.toDouble(), height.toDouble(), fields)

    /** A slab from [rect] = [x0, y0, x1, y1] (or field "outline"); field "class" for IfcRoof, ... */
    fun slab(thickness: Number, rect: List<Number>? = null, fields: Map<String, Any?> = emptyMap()): String =
        w.slab(thickness.toDouble(), rect.doublesOrNull(), fields)

    fun space(height: Number, rect: List<Number>? = null, fields: Map<String, Any?> = emptyMap()): String =
        w.space(height.toDouble(), rect.doublesOrNull(), fields)

    /** Fields "width"/"depth" (rectangle) or "diameter"; "rotation" in degrees. */
    fun column(at: List<Number>, height: Number, fields: Map<String, Any?> = emptyMap()): String =
        w.column(at.doubles(), height.toDouble(), fields)

    fun beam(
        start: List<Number>,
        end: List<Number>,
        width: Number,
        height: Number,
        fields: Map<String, Any?> = emptyMap(),
    ): String = w.beam(start.doubles(), end.doubles(), width.toDouble(), height.toDouble(), fields)

    fun box(ifcClass: String, min: List<Number>, max: List<Number>, fields: Map<String, Any?> = emptyMap()): String =
        w.box(ifcClass, min.doubles(), max.doubles(), fields)

    /** Complete the file; the summary JSON (entities, elements, openings, warnings, ...). Cached. */
    fun finish(): String = w.finish()

    /** Finishes the file if needed, then frees the handle. Idempotent. */
    override fun close() = w.close()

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

/** The first integer field [key] of a JSON text, e.g. jsonLong(summary, "elements"). */
fun jsonLong(json: String, key: String): Long = Ifcnext.jsonLong(json, key)
