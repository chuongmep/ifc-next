// ifcnext from Java (JDK 22+): the example used in the docs (ifcnext.org/docs/sdk-java.html).
// javac -d out src/dev/ifcnext/Ifcnext.java src/Example.java
// java --enable-native-access=ALL-UNNAMED -cp out Example <model.ifc>      (IFCNEXT_LIB=<library>)
import dev.ifcnext.Ifcnext;
import dev.ifcnext.Ifcnext.IfcException;

import java.util.List;

public class Example {
    public static void main(String[] args) {
        try (Ifcnext.Model m = Ifcnext.open(args[0])) {         // closed at the end
            // typed helpers; every reply also keeps its JSON text (json(), toString())
            System.out.println("walls: " + m.count(List.of("IfcWall"), null));

            // a lazy stream of typed records: rec.id(), rec.name(), rec.storey(); printed as JSON
            // (closing it frees the native stream early)
            try (var recs = m.elements(List.of("IfcWall", "IfcSlab"), null, List.of("id", "name", "storey"))) {
                for (Ifcnext.ElementRecord rec : recs) System.out.println(rec);
            }

            // group by storey: rows() of keys(), count(), sums(); any other operation by JSON request with m.call(...)
            System.out.println(m.group(List.of("storey"), List.of("IfcWall", "IfcSlab")));

            // errors are IfcException with a machine-readable code
            try {
                m.elements(null, List.of("bad filter"), null);
            } catch (IfcException e) {
                System.out.println("error: " + e.code);
            }
        }
    }
}
