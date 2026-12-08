import Foundation
import Ifcnext

func check(_ ok: Bool, _ what: String) {
    if !ok { FileHandle.standardError.write("FAIL \(what)\n".data(using: .utf8)!); exit(1) }
}

let file = CommandLine.arguments[1]
do {
    let v = try Ifcnext.call("version") as? [String: Any]
    check((v?["abi"] as? NSNumber)?.intValue == 1, "version")
    let m = try Model(path: file)
    let info = try m.info()
    check(info["schema"] as? String == "IFC4" && (info["entities"] as? NSNumber)?.intValue == 69, "info")
    check(try m.count(types: ["IfcWall"]) == 1, "count")
    let wall = try m.get([100]).first as? [String: Any]
    check(wall?["type"] as? String == "IFCWALL" && (wall?["args"] as? [Any])?[2] as? String == "Wall 'A'", "get")
    var ids: [Int] = []
    for r in try m.elements(types: ["IfcWall", "IfcSlab"], select: ["id", "name"]) {
        ids.append(((try r.get() as? [String: Any])?["id"] as? NSNumber)?.intValue ?? -1)
    }
    check(ids.sorted() == [100, 300], "elements \(ids)")
    do { _ = try m.elements(where: ["bad"]); check(false, "bad filter accepted") }
    catch let e as IfcError { check(e.code == "bad_request", "error code \(e.code)") }
    m.close()
    do { _ = try Model(path: file + ".missing"); check(false, "missing file opened") }
    catch let e as IfcError { check(e.code == "io" || e.code == "ifc", "open error \(e.code)") }
    print("PASS swift: 69 entities, elements=\(ids.sorted())")
} catch {
    check(false, "\(error)")
}
