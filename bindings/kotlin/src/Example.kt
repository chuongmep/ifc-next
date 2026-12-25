// ifcnext from Kotlin/JVM (JDK 22+): the example used in the docs (ifcnext.org/docs/sdk-kotlin.html).
// kotlinc -cp ../java/out src/Ifcnext.kt src/Example.kt -d out
// java --enable-native-access=ALL-UNNAMED -cp "out;../java/out;<kotlin-stdlib.jar>" ExampleKt <model.ifc>
import dev.ifcnext.kotlin.IfcException
import dev.ifcnext.kotlin.IfcModel

fun main(args: Array<String>) {
    IfcModel.open(args[0]).use { m ->                    // closed at the end
        println("walls: ${m.count(types = listOf("IfcWall"))}")

        // a lazy Sequence of typed records (it.id, it.name, it.storey; printed as JSON)
        m.elements(types = listOf("IfcWall", "IfcSlab"), select = listOf("id", "name", "storey"))
            .forEach(::println)

        // group by storey: rows of keys, count, sums; any other operation by JSON request with m.call(...)
        println(m.group(by = listOf("storey"), types = listOf("IfcWall", "IfcSlab")))

        // errors are IfcException with a machine-readable code
        try {
            m.elements(where = listOf("bad filter"))
        } catch (e: IfcException) {
            println("error: ${e.code}")
        }
    }
}
