// Validation unit tests on crates/ifcnext-core/tests/data/wall_opening.ifc (see docs/ABI.md, "validate"):
// Wall 'A' (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
// swift run -Xlinker -L<dir with the library> ValidateTest [wall_opening.ifc]
// The fixture is the first argument, else IFCNEXT_FIXTURE, else the repo's
// crates/ifcnext-core/tests/data/wall_opening.ifc (found from this source file).
import Foundation
import Ifcnext

func fail(_ what: String) -> Never {
    FileHandle.standardError.write("FAIL swift validate: \(what)\n".data(using: .utf8)!)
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

/// A JSON number (NSNumber on Darwin, NSNumber or a Swift number on Linux) as an Int64.
func num(_ v: Any?) -> Int64? {
    if let n = v as? NSNumber { return n.int64Value }
    if let i = v as? Int { return Int64(i) }
    if let i = v as? Int64 { return i }
    if let d = v as? Double { return Int64(d) }
    return nil
}

func fixture() -> String {
    let args = CommandLine.arguments
    if args.count > 1, !args[1].isEmpty { return args[1] }
    if let env = ProcessInfo.processInfo.environment["IFCNEXT_FIXTURE"], !env.isEmpty { return env }
    // this file is bindings/swift/Sources/ValidateTest/main.swift
    var root = URL(fileURLWithPath: #filePath)
    for _ in 0..<5 { root = root.deletingLastPathComponent() }
    return root.appendingPathComponent("crates/ifcnext-core/tests/data/wall_opening.ifc").path
}

let RULES: [Any] = [
    #"IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\d+$'"#,
    ["id": "T", "types": "IfcWall", "check": "[Tag] is not null", "message": "{[Name]} has no tag"],
]

let file = fixture()

do {
    let m = try Model(path: file)
    defer { m.close() }

    // rules that pass and fail
    var r = try m.validate(RULES)
    verify(!r.ok, "not ok")
    eq("passed", r.rules[0].status, "rule 0 status")
    let t = r.rules[1]
    eq("T", t.id, "rule id")
    eq("failed", t.status, "rule 1 status")
    eq(1, t.failed, "rule 1 failed")
    let f = t.failures[0]
    eq(100, f.id, "failure id")
    eq("IFCWALL", f.type ?? "", "failure type")
    eq("fail", f.result, "failure result")
    eq("Wall 'A' has no tag", f.message, "failure message")

    // text rule sets and options
    r = try m.validate("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1")
    verify(r.ok, "text rules ok")
    eq(2, r.rules.count, "text rules")
    let ruleSet: [String: Any] = ["name": "set", "rules": RULES]
    r = try m.validate(ruleSet, options: ["max_failures": 0, "only": ["T"]])
    eq("set", r.name, "rule set name")
    eq(1, r.rules.count, "only T")
    eq(1, r.rules[0].failed, "failed counted")
    verify(r.rules[0].failures.isEmpty, "no failures listed")
    r = try m.validate(RULES, options: ["format": "csv"])
    verify((r.text ?? "").hasPrefix("rule,severity,id,guid,type,name,result,message\n"), "CSV header: \(r.text ?? "nil")")
    let warning = try m.validate([["types": "IfcWall", "check": "false", "severity": "warning"]])
    verify(warning.ok, "a warning is ok")

    // evaluate
    var v = try m.evaluate("upper([Name])", types: ["IfcWall"])
    eq("WALL 'A'", v[0].value as? String ?? "", "upper name")
    eq(100, v[0].id, "evaluate id")
    v = try m.evaluate("count(elements('IfcWall'))")
    eq(0, v[0].id, "model formula id")
    eq(1, num(v[0].value) ?? -1, "model formula value")
    let err = try m.evaluate("[Name] + 1", types: ["IfcWall"])[0].error ?? ""
    verify(err.contains("not a number"), "evaluate error: \(err)")

    // errors and formula checks
    eq("bad_request", code { _ = try m.validate(["IfcWall: [Name] =="]) }, "rule that does not compile")
    var c = try checkFormula("[A] > 1")
    verify(c.ok, "formula ok")
    eq(["A"], c.fields, "formula fields")
    c = try checkFormula("lenn(1)")
    verify(!c.ok, "formula not ok")
    verify(c.problem?.message.contains("did you mean \"len\"") == true, "did you mean: \(c)")
    let all = try checkFormula()
    verify(all.functions.contains("regex_replace"), "functions")

    // without keeping the model open
    let s = try validate(path: file, rules: RULES)
    eq(1, s.rules[1].failed, "static validate")
} catch {
    fail("\(error)")
}
print("PASS swift validate")
