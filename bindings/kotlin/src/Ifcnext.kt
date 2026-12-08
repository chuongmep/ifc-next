// ifcnext for Kotlin/JVM: idiomatic sugar over the Java FFM binding (bindings/java).
//
//   IfcModel.open("model.ifc").use { m ->
//       println(m.count(types = listOf("IfcWall")))
//       m.elements(types = listOf("IfcWall")).forEach(::println)   // Sequence<String> of JSON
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
