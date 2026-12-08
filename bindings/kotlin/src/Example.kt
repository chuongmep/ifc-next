// ifcnext from Kotlin/JVM (JDK 22+): the example used in the docs (site/docs/sdk-kotlin.html).
// kotlinc -cp ../java/out src/Ifcnext.kt src/Example.kt -d out
// java --enable-native-access=ALL-UNNAMED -cp "out;../java/out;<kotlin-stdlib.jar>" ExampleKt <model.ifc>
import dev.ifcnext.kotlin.IfcException
import dev.ifcnext.kotlin.IfcModel

fun main(args: Array<String>) {
    IfcModel.open(args[0]).use { m ->                    // closed at the end
        println("walls: ${m.count(types = listOf("IfcWall"))}")

        // a lazy Sequence of JSON records (decode with kotlinx.serialization, Moshi, ...)
        m.elements(types = listOf("IfcWall", "IfcSlab"), select = listOf("id", "name", "storey"))
            .forEach(::println)

        // any operation by JSON request
        println(m.call("""{"op":"group","types":["IfcWall","IfcSlab"],"by":["storey"]}"""))

        // errors are IfcException with a machine-readable code
        try {
            m.elements(where = listOf("bad filter"))
        } catch (e: IfcException) {
            println("error: ${e.code}")
        }
    }
}
