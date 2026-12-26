// Conversion unit tests on crates/ifcnext-core/tests/data/wall_opening.ifc (see docs/ABI.md, "convert").
// swift run -Xlinker -L<dir with the library> ConvertTest [wall_opening.ifc]
// The fixture is the first argument, else IFCNEXT_FIXTURE, else the repo's
// crates/ifcnext-core/tests/data/wall_opening.ifc (found from this source file).
import Foundation
import Ifcnext

func fail(_ what: String) -> Never {
    FileHandle.standardError.write("FAIL swift convert: \(what)\n".data(using: .utf8)!)
    exit(1)
}

func verify(_ ok: Bool, _ what: @autoclosure () -> String) {
    if !ok { fail(what()) }
}

func eq<T: Equatable>(_ want: T, _ got: T, _ what: String) {
    if want != got { fail("\(what): expected \(want), got \(got)") }
}

func code(_ f: () throws -> Void) -> String {
    do {
        try f()
    } catch let e as IfcError {
        return e.code
    } catch {
        return "\(error)"
    }
    return ""
}

func head(_ path: String, _ n: Int) -> Data {
    (FileManager.default.contents(atPath: path) ?? Data()).prefix(n)
}

func fixture() -> String {
    let args = CommandLine.arguments
    if args.count > 1, !args[1].isEmpty { return args[1] }
    if let env = ProcessInfo.processInfo.environment["IFCNEXT_FIXTURE"], !env.isEmpty { return env }
    // this file is bindings/swift/Sources/ConvertTest/main.swift
    var root = URL(fileURLWithPath: #filePath)
    for _ in 0..<5 { root = root.deletingLastPathComponent() }
    return root.appendingPathComponent("crates/ifcnext-core/tests/data/wall_opening.ifc").path
}

let file = fixture()
let dir = FileManager.default.temporaryDirectory.appendingPathComponent("ifcnext-swift-convert-\(ProcessInfo.processInfo.processIdentifier)")
try? FileManager.default.removeItem(at: dir)
try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
func out(_ name: String) -> String { dir.appendingPathComponent(name).path }

do {
    let m = try Model(path: file)
    defer { m.close() }

    // a file, the format from the extension
    var r = try m.convert(out("w.csv"))
    eq("csv", r.format, "format")
    eq(["elements"], r.tables.map { $0.name }, "tables")
    eq(7, r.tables[0].rows, "rows")
    eq(1, r.files.count, "files")
    eq(Data("id,type,".utf8), head(out("w.csv"), 8), "CSV header")

    // bytes
    let b = try m.convertBytes("csv", options: ["types": ["IfcWall"], "select": ["id", "name", "Pset_WallCommon.FireRating"]])
    eq("id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n", String(decoding: b.data, as: UTF8.self), "CSV bytes")
    verify(b.report.files.isEmpty && b.report.bytes == b.data.count, "bytes report")
    // an optional value is unwrapped, nil leaves the option out (no crash in JSONSerialization)
    let center: Bool? = true, yUp: Bool? = nil
    _ = try m.convertBytes("glb", options: ["center": center as Any, "y_up": yUp as Any])
    let glb = try m.convertBytes("glb")
    eq(Data("glTF".utf8), glb.data.prefix(4), "GLB magic")
    eq(2, glb.report.geometry?.products ?? -1, "GLB products")
    eq("bad_request", code { _ = try m.convertBytes("obj") }, "obj has no bytes")

    // static, tables, overwrite
    r = try convert(path: file, output: out("w.sqlite"))
    eq(["elements", "properties", "tree", "model"], r.tables.map { $0.name }, "SQLite tables")
    eq(Data("SQLite format 3\u{0}".utf8), head(out("w.sqlite"), 16), "SQLite header")
    eq("exists", code { _ = try convert(path: file, output: out("w.sqlite")) }, "existing file kept")
    r = try convert(path: file, output: out("w.sqlite"), options: ["overwrite": true, "tables": ["elements"], "wide": true])
    verify(r.tables.count == 1 && r.tables[0].columns > 12, "wide elements")

    // geometry and schedule
    r = try m.convert(out("w.glb"), options: ["center": true])
    verify(r.geometry?.products == 2 && r.geometry?.failed == 0, "GLB report")
    eq("bad_request", code { _ = try m.convert(out("w.xer")) }, "no tasks, no XER")
    verify(!FileManager.default.fileExists(atPath: out("w.xer")), "a failed conversion leaves nothing")
    r = try m.convert(out("w.xer"), options: ["activities": "elements"])
    eq(["CALENDAR", "PROJECT", "PROJWBS", "TASK", "TASKPRED"], r.tables.map { $0.name }, "XER tables")

    // formats
    let fs = try convertFormats()
    for n in ["csv", "xlsx", "sqlite", "parquet", "duckdb", "xer", "obj", "glb", "gltf", "usd"] { verify(fs.contains { $0.name == n }, "format \(n)") }
    verify(fs.first { $0.name == "obj" }?.inMemory == false, "obj is two files")
} catch {
    fail("\(error)")
}
try? FileManager.default.removeItem(at: dir)
print("PASS swift convert")
