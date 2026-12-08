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

    let tmp = FileManager.default.temporaryDirectory
    let out = tmp.appendingPathComponent("ifcnext_smoke_writer_swift.ifc").path
    let w = try Writer(path: out, units: "mm")
    _ = try w.storey("Level 1", elevation: 0)
    let openings: [[String: Any]] = [
        ["offset": 1000, "width": 900, "height": 2100],
        ["offset": 3000, "width": 1500, "height": 1200, "sill": 900],
    ]
    _ = try w.wall(start: [0, 0], end: [6000, 0], thickness: 200, height: 3000,
                   fields: ["external": true, "openings": openings])
    _ = try w.slab(thickness: 200, fields: ["rect": [0, 0, 6000, 4000]])
    let summary = try w.finish()
    let nOpenings = (summary["openings"] as? NSNumber)?.intValue ?? -1
    let nElements = (summary["elements"] as? NSNumber)?.intValue ?? -1
    check(nOpenings == 2 && nElements == 4, "writer summary \(summary)")
    w.close()
    let written = try Model(path: out)
    check(try written.count(types: ["IfcDoor", "IfcWindow"]) == 2, "writer doors+windows")
    written.close()

    let created = try Ifcnext.create(path: tmp.appendingPathComponent("ifcnext_smoke_create_swift.ifc").path,
                                     ops: [["op": "storey", "name": "L1"],
                                           ["op": "slab", "rect": [0, 0, 4, 3], "thickness": 0.2]])
    check(((created["summary"] as? [String: Any])?["elements"] as? NSNumber)?.intValue == 1, "create \(created)")
    do {
        _ = try Ifcnext.create(path: tmp.appendingPathComponent("ifcnext_smoke_create_swift.ifc").path,
                               ops: [["op": "wall", "start": [0, 0]]])
        check(false, "bad create accepted")
    } catch let e as IfcError {
        check(e.code == "bad_request" && e.message.contains("ops[0] (wall)"), "create error \(e)")
    }
    print("PASS swift writer: \(nElements) elements, \(nOpenings) openings")

    // editor: create -> edit (property, rename, delete, add wall) -> save elsewhere -> reopen
    let src = tmp.appendingPathComponent("ifcnext_smoke_edit_swift.ifc").path
    let dst = tmp.appendingPathComponent("ifcnext_smoke_edited_swift.ifc").path
    try? FileManager.default.removeItem(atPath: dst)
    let made = try Ifcnext.create(path: src, ops: [
        ["op": "storey", "name": "L1"],
        ["op": "wall", "name": "W1", "start": [0, 0], "end": [5, 0], "thickness": 0.2, "height": 3,
         "openings": [["offset": 1, "width": 0.9, "height": 2.1]]],
        ["op": "slab", "name": "S1", "rect": [0, 0, 5, 4], "thickness": 0.2],
    ])
    let results = made["results"] as? [[String: Any]] ?? []
    let wallID = (results[1]["id"] as? NSNumber)?.int64Value ?? 0
    let slabID = (results[2]["id"] as? NSNumber)?.int64Value ?? 0
    let e = try Editor(path: src)
    check((e.description as? [String: Any])?["kind"] as? String == "editor", "editor kind")
    try e.setProperty(slabID, pset: "Pset_SlabCommon", "IsExternal", true)
    try e.setAttribute(slabID, "Name", "Floor")
    let del = try e.delete([wallID])
    check((del["deleted"] as? [Any])?.count == 3, "delete \(del)")
    _ = try e.wall(start: [0, 4], end: [5, 4], thickness: 0.2, height: 3, fields: ["storey": "L1", "name": "W2"])
    try e.save(dst)
    do {
        try e.save(dst)
        check(false, "save over an existing file accepted")
    } catch let x as IfcError {
        check(x.code == "exists", "save exists \(x)")
    }
    e.close()
    let edited = try Model(path: dst)
    check(try edited.count(types: ["IfcDoor", "IfcOpeningElement"]) == 0, "edited: door gone")
    check(try edited.count(types: ["IfcSlab"], where: ["name=Floor", "Pset_SlabCommon.IsExternal=true"]) == 1, "edited: slab")
    check(try edited.count(types: ["IfcWall"], where: ["name=W2"]) == 1, "edited: new wall")
    edited.close()
    let r = try Ifcnext.edit(path: dst, ops: [["op": "set_attribute", "id": slabID, "attribute": "Name", "value": "Deck"]])
    check(r["saved"] != nil, "edit \(r)")
    try? FileManager.default.removeItem(atPath: src)
    try? FileManager.default.removeItem(atPath: dst)
    print("PASS swift editor: edit round trip ok")
} catch {
    check(false, "\(error)")
}
