import Foundation
import Ifcnext

func check(_ ok: Bool, _ what: String) {
    if !ok { FileHandle.standardError.write("FAIL \(what)\n".data(using: .utf8)!); exit(1) }
}

let file = CommandLine.arguments[1]
do {
    let v = try Ifcnext.call("version") as? [String: Any]
    check((v?["abi"] as? NSNumber)?.intValue == 1, "version")
    let typedVersion = try Ifcnext.version()
    check(typedVersion.abi == 1 && typedVersion.objects.contains("open"), "typed version \(typedVersion)")
    let m = try Model(path: file)
    let info = try m.info()
    check(info["schema"] as? String == "IFC4" && (info["entities"] as? NSNumber)?.intValue == 69, "info")
    check(info.schema == "IFC4" && info.entities == 69 && info.types["IFCWALL"] == 1, "typed info \(info)")
    check(try m.count(types: ["IfcWall"]) == 1, "count")
    let wall = try m.get([100]).first as? [String: Any]
    check(wall?["type"] as? String == "IFCWALL" && (wall?["args"] as? [Any])?[2] as? String == "Wall 'A'", "get")
    let entity = try m.getEntity(100)
    check(entity?.id == 100 && entity?.type == "IFCWALL" && entity?.args[2] as? String == "Wall 'A'", "getEntity")
    var ids: [Int] = []
    for r in try m.elements(types: ["IfcWall", "IfcSlab"], select: ["id", "name"]) {
        let rec = try r.get()
        check(rec.name != nil && rec["id"] != nil, "element record \(rec)")
        ids.append(Int(rec.id ?? -1))
    }
    check(ids.sorted() == [100, 300], "elements \(ids)")
    let roots = try m.tree()
    let storey = roots[0].children[0].children[0].children[0]
    check(roots.count == 1 && roots[0].type == "IFCPROJECT" && storey.name == "Level 1" &&
          storey.children.map { $0.id } == [100, 300] && storey.children[1].type == "IFCSLAB", "tree \(roots)")
    let g = try m.group(by: ["storey"], types: ["IfcWall", "IfcSlab"])
    check(g.by == ["storey"] && g.rows.count == 1 && g.rows[0].count == 2 && g.rows[0].keys == ["Level 1"], "group \(g)")
    let cr = try m.clash(tests: [["kind": "hard"]])
    check(cr.units == "m" && cr.models == ["wall_opening"] && cr.elements == 2 && cr.tests.count == 1 && cr.tests[0].count == 0,
          "clash \(cr)")
    let pair = try Ifcnext.clash(models: [["path": file, "name": "a"], ["path": file, "name": "b"]], tests: [["kind": "duplicate"]])
    check(pair.models == ["a", "b"] && pair.elements == 4 && pair.tests.count == 1 && pair.tests[0].count == 2
          && !pair.tests[0].clashes.isEmpty, "static clash \(pair)")
    if let c = pair.tests[0].clashes.first {
        check(c.a.model == "a" && c.b.model == "b" && c.a.guid == "0aS3BCk291UvhgP2a6eflL"
              && c.key == "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL" && c.distance == 0, "static clash pair \(c)")
    }
    do { _ = try m.elements(where: ["bad"]); check(false, "bad filter accepted") }
    catch let e as IfcError { check(e.code == "bad_request", "error code \(e.code)") }
    m.close()
    do { _ = try Model(path: file + ".missing"); check(false, "missing file opened") }
    catch let e as IfcError { check(e.code == "io" || e.code == "ifc", "open error \(e.code)") }
    print("PASS swift: 69 entities, elements=\(ids.sorted())")

    // from memory, a stream and pieces
    let data = try Data(contentsOf: URL(fileURLWithPath: file))
    let opened = [
        try Model.open(bytes: data, name: "mem://model.ifc"),
        try Model.open(stream: InputStream(data: data), size: data.count),
        try Model.open(pieces: stride(from: 0, to: data.count, by: 7).map { data.subdata(in: $0..<min($0 + 7, data.count)) }),
    ]
    for s in opened {
        check(try s.count(types: ["IfcWall"]) == 1, "stream count")
        s.close()
    }
    check(String(describing: opened[0].description).contains("mem://model.ifc"), "name \(String(describing: opened[0].description))")
    do { _ = try Model.open(bytes: Data("not an ifc".utf8)); check(false, "garbage opened") }
    catch let e as IfcError { check(e.code == "ifc", "garbage code \(e.code)") }
    print("PASS swift bytes: \(opened.count) ways")

    let tmp = FileManager.default.temporaryDirectory
    let out = tmp.appendingPathComponent("ifcnext_smoke_writer_swift.ifc").path
    let w = try Writer(path: out, units: "mm")
    _ = try w.storey("Level 1", elevation: 0)
    let openings = [
        WallOpening(offset: 1000, width: 900, height: 2100),
        WallOpening(offset: 3000, width: 1500, height: 1200, sill: 900),
    ]
    let typedWall = try w.wall(start: [0, 0], end: [6000, 0], thickness: 200, height: 3000,
                               options: WallOptions(external: true, openings: openings))
    check(typedWall.id > 0 && typedWall.guid != nil && typedWall.openings.count == 2
          && typedWall.openings[0].fill != nil, "typed wall \(typedWall)")
    try w.slab(thickness: 200, options: SlabOptions(rect: [0, 0, 6000, 4000]))
    let summary = try w.finish()
    let nOpenings = (summary["openings"] as? NSNumber)?.intValue ?? -1
    let nElements = summary.elements
    check(nOpenings == 2 && nElements == 4 && summary.openings == 2, "writer summary \(summary)")
    try w.close()
    let written = try Model(path: out)
    check(try written.count(types: ["IfcDoor", "IfcWindow"]) == 2, "writer doors+windows")
    written.close()

    try? FileManager.default.removeItem(atPath: tmp.appendingPathComponent("ifcnext_smoke_create_swift.ifc").path)
    let created = try Ifcnext.create(path: tmp.appendingPathComponent("ifcnext_smoke_create_swift.ifc").path,
                                     ops: [["op": "storey", "name": "L1"],
                                           ["op": "slab", "rect": [0, 0, 4, 3], "thickness": 0.2]])
    check(((created["summary"] as? [String: Any])?["elements"] as? NSNumber)?.intValue == 1, "create \(created)")
    check(created.summary.elements == 1 && created.results.count == 2, "typed create \(created)")
    do {
        _ = try Ifcnext.create(path: tmp.appendingPathComponent("ifcnext_smoke_create_bad_swift.ifc").path,
                               ops: [["op": "wall", "start": [0, 0]]])
        check(false, "bad create accepted")
    } catch let e as IfcError {
        check(e.code == "bad_request" && e.message.contains("ops[0] (wall)"), "create error \(e)")
    }
    // NaN is not JSON: an error, not the end of the app
    for bad in [Double.nan, Double.infinity] {
        do {
            _ = try Ifcnext.create(path: tmp.appendingPathComponent("ifcnext_smoke_create_nan_swift.ifc").path,
                                   ops: [["op": "wall", "start": [0, 0], "end": [bad, 0], "thickness": 0.2, "height": 3]])
            check(false, "\(bad) accepted")
        } catch let e as IfcError {
            check(e.code == "bad_request" && e.message.hasPrefix("create: "), "\(bad) error \(e)")
        }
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
    check(try e.getEntity(slabID)?.type == "IFCSLAB", "editor getEntity")
    let del = try e.delete([wallID])
    check((del["deleted"] as? [Any])?.count == 3 && del.deleted.count == 3, "delete \(del)")
    check(try e.getEntity(wallID) == nil, "editor getEntity deleted")
    check(try e.status().deleted > 0, "editor status")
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
    check(r["saved"] != nil && r.saved != nil, "edit \(r)")
    try? FileManager.default.removeItem(atPath: src)
    try? FileManager.default.removeItem(atPath: dst)
    print("PASS swift editor: edit round trip ok")

    // logging and the diagnostics report
    check(try Ifcnext.version().staticOps == ["version", "create", "edit", "merge", "clash", "convert", "validate", "validate_check", "log", "diagnostics"], "static ops")
    let d = try Ifcnext.diagnostics()
    check(d.abi == 1 && !(d.version ?? "").isEmpty && d["recent"] is [Any] && d.host == "c-abi" && d.target.pointerWidth >= 32,
          "diagnostics \(d)")
    check(try Ifcnext.diagnostics(recent: 1).recent.count <= 1, "diagnostics recent")
    let before = try Ifcnext.setLog()
    let c = try Ifcnext.setLog(level: "debug")
    check(c.level == "debug" && c.capacity == 500 && c.file == before.file, "setLog \(c)")
    _ = try Ifcnext.version()
    let recs = try Ifcnext.logRecords(since: c.seq)
    check(recs.contains { $0.op == "version" } && recs.allSatisfy { $0.seq > c.seq }, "logRecords \(recs)")
    check(try Ifcnext.stopLogFile().file == nil, "stopLogFile")
    _ = try Ifcnext.setLog(level: before.level, file: before.file, stderr: before.stderr)
    check(try Ifcnext.setLog().level == before.level, "setLog restored")
    do {
        _ = try Ifcnext.setLog(level: "loud")
        check(false, "bad level accepted")
    } catch let err as IfcError {
        check(err.code == "bad_request", "setLog error code \(err.code)")
    }
    print("PASS swift logging: diagnostics abi=\(d.abi)")
} catch {
    check(false, "\(error)")
}
