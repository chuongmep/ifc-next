// ifcnext from Swift: the example used in the docs (ifcnext.org/docs/sdk-swift.html).
// swift run -Xlinker -L<dir with the library> Example <model.ifc>
import Foundation
import Ifcnext

do {
    let m = try Model(path: CommandLine.arguments[1])
    defer { m.close() }

    let info = try m.info()
    print("schema \(info.schema ?? ""), \(info.entities) entities")

    print("walls: \(try m.count(types: ["IfcWall"]))")   // answered from the index

    // elements: a lazy sequence of typed records; each item is a Result, so a mid-stream error surfaces per record
    for item in try m.elements(types: ["IfcWall", "IfcSlab"], select: ["id", "name", "storey"]) {
        let r = try item.get()
        print("\(r.id ?? 0) \(r.name ?? "") \(r.storey ?? "")")
    }

    // group by storey and count
    let g = try m.group(by: ["storey"], types: ["IfcWall", "IfcSlab"])
    for row in g.rows {
        let key: String? = row.keys.first ?? nil
        print("\(key ?? ""): \(row.count) elements")
    }

    // errors are IfcError with a machine-readable code
    do { _ = try m.elements(where: ["bad filter"]) } catch let e as IfcError { print("error: \(e.code)") }
} catch {
    print(error)
    exit(1)
}
