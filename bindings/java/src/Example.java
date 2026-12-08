// ifcnext from Java (JDK 22+): the example used in the docs (site/docs/sdk-java.html).
// javac -d out src/dev/ifcnext/Ifcnext.java src/Example.java
// java --enable-native-access=ALL-UNNAMED -cp out Example <model.ifc>      (IFCNEXT_LIB=<library>)
import dev.ifcnext.Ifcnext;
import dev.ifcnext.Ifcnext.IfcException;

import java.util.List;

public class Example {
    public static void main(String[] args) {
        try (Ifcnext.Model m = Ifcnext.open(args[0])) {         // closed at the end
            // typed helpers; results are JSON text for Jackson / Gson / org.json
            System.out.println("walls: " + m.count(List.of("IfcWall"), null));

            // a lazy stream of JSON records (closing it frees the native stream early)
            try (var recs = m.elements(List.of("IfcWall", "IfcSlab"), null, List.of("id", "name", "storey"))) {
                for (String rec : recs) System.out.println(rec);
            }

            // any operation by JSON request
            System.out.println(m.call("{\"op\":\"group\",\"types\":[\"IfcWall\",\"IfcSlab\"],\"by\":[\"storey\"]}"));

            // errors are IfcException with a machine-readable code
            try {
                m.elements(null, List.of("bad filter"), null);
            } catch (IfcException e) {
                System.out.println("error: " + e.code);
            }
        }
    }
}
