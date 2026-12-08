// ifcnext from Swift: the example used in the docs (site/docs/sdk-swift.html).
// swift run -Xlinker -L<dir with the library> Example <model.ifc>
import Foundation
import Ifcnext

do {
    let m = try Model(path: CommandLine.arguments[1])
    defer { m.close() }

    let info = try m.info()
    print("schema \(info["schema"] ?? ""), \(info["entities"] ?? 0) entities")

    print("walls: \(try m.count(types: ["IfcWall"]))")   // answered from the index

    // elements: a lazy sequence; each item is a Result, so a mid-stream error surfaces per record
    for item in try m.elements(types: ["IfcWall", "IfcSlab"], select: ["id", "name", "storey"]) {
        let r = try item.get() as? [String: Any] ?? [:]
        print("\(r["id"] ?? "") \(r["name"] ?? "") \(r["storey"] ?? "")")
    }

    // any operation by name: group by storey and count
    let g = try m.call("group", ["types": ["IfcWall", "IfcSlab"], "by": ["storey"]]) as? [String: Any]
    for row in g?["rows"] as? [[String: Any]] ?? [] {
        print("\((row["keys"] as? [Any])?.first ?? ""): \(row["count"] ?? 0) elements")
    }

    // errors are IfcError with a machine-readable code
    do { _ = try m.elements(where: ["bad filter"]) } catch let e as IfcError { print("error: \(e.code)") }
} catch {
    print(error)
    exit(1)
}
