// Clash unit tests on crates/ifcnext-core/tests/data/clash.ifc (see docs/ABI.md, "clash").
// swift run -Xlinker -L<dir with the library> ClashTest [clash.ifc]
// The fixture is the first argument, else IFCNEXT_CLASH_FIXTURE, else the repo's
// crates/ifcnext-core/tests/data/clash.ifc (found from this source file).
import Foundation
import Ifcnext

let W = "1imbKJ$rbU8vnC6J$fTCGl" // Wall A, #36
let C = "0o_W5bz5zHfQHZwkLdRPL2" // Wall A copy, #44
let B = "01GrTtnQ5V0f7ZzvXeFVBS" // Beam 1, #52
let R = "3lK0iS1APSpRN6RGjhSvyT" // Rail 1, #60
let eps = 1e-6
var cases = 0

func fail(_ what: String) -> Never {
    FileHandle.standardError.write("FAIL swift clash: \(what)\n".data(using: .utf8)!)
    exit(1)
}

func verify(_ ok: Bool, _ what: @autoclosure () -> String) {
    if !ok { fail(what()) }
}

func eq<T: Equatable>(_ want: T, _ got: T, _ what: String) {
    if want != got { fail("\(what): expected \(want), got \(got)") }
}

func near(_ want: Double, _ got: Double, _ what: String) {
    if abs(want - got) > eps { fail("\(what): expected \(want), got \(got)") }
}

func near(_ want: [Double], _ got: [Double], _ what: String) {
    if got.count != want.count { fail("\(what): expected \(want), got \(got)") }
    for i in want.indices { near(want[i], got[i], "\(what)[\(i)]") }
}

func box(_ min: [Double], _ max: [Double], _ got: [[Double]], _ what: String) {
    eq(2, got.count, "\(what) corners")
    near(min, got[0], "\(what) min")
    near(max, got[1], "\(what) max")
}

/// A JSON number (NSNumber on Darwin, NSNumber or a Swift number on Linux) as a Double.
func num(_ v: Any?) -> Double? {
    if let n = v as? NSNumber { return n.doubleValue }
    if let d = v as? Double { return d }
    if let i = v as? Int { return Double(i) }
    if let i = v as? Int64 { return Double(i) }
    return nil
}

/// A JSON boolean as a Bool.
func flag(_ v: Any?) -> Bool? {
    if let b = v as? Bool { return b }
    if let n = v as? NSNumber { return n.boolValue }
    return nil
}

func names(_ c: Clash) -> Set<String> { Set([c.a.name, c.b.name]) }

func pass(_ name: String) {
    cases += 1
    print("ok \(cases) \(name)")
}

/// Runs `body`, which must throw an `IfcError`; returns it.
func expectError(_ what: String, _ body: () throws -> Void) -> IfcError {
    do {
        try body()
    } catch let e as IfcError {
        return e
    } catch {
        fail("\(what): expected an IfcError, got \(error)")
    }
    fail("\(what): expected an IfcError, got none")
}

func badRequest(_ what: String, _ contains: String, _ body: () throws -> Void) {
    let e = expectError(what, body)
    eq("bad_request", e.code, "\(what) code")
    verify(e.message.contains(contains), "\(what): expected the message to contain \(contains), got \(e.message)")
}

func fixture() -> String {
    let args = CommandLine.arguments
    if args.count > 1, !args[1].isEmpty { return args[1] }
    if let env = ProcessInfo.processInfo.environment["IFCNEXT_CLASH_FIXTURE"], !env.isEmpty { return env }
    // this file is bindings/swift/Sources/ClashTest/main.swift
    var root = URL(fileURLWithPath: #filePath)
    for _ in 0..<5 { root = root.deletingLastPathComponent() }
    return root.appendingPathComponent("crates/ifcnext-core/tests/data/clash.ifc").path
}

// 1
func reportShape(_ m: Model) throws {
    let r = try m.clash(tests: [["kind": "hard"]])
    eq("m", r.units, "units")
    eq(["clash"], r.models, "models")
    eq(5, r.elements, "elements")
    eq(60, r.triangles, "triangles")
    verify(r.errors.isEmpty, "errors: expected none, got \(r.errors)")
    verify(r.meshMs >= 0, "mesh_ms: expected >= 0, got \(r.meshMs)")
    eq(1, r.tests.count, "tests")
    let t = r.tests[0]
    let test = t.test
    eq("hard", test["kind"] as? String, "test.kind")
    eq("hard", test["name"] as? String, "test.name")
    guard let tolerance = num(test["tolerance"]) else { fail("test.tolerance: \(String(describing: test["tolerance"]))") }
    near(0.001, tolerance, "test.tolerance")
    eq(10000, num(test["limit"]), "test.limit")
    if let b = test["b"], !(b is NSNull) { fail("test.b: expected null, got \(b)") }
    guard let ignore = test["ignore"] as? [String: Any] else { fail("test.ignore: \(String(describing: test["ignore"]))") }
    eq(true, flag(ignore["related"]), "test.ignore.related")
    eq(false, flag(ignore["same_model"]), "test.ignore.same_model")
    eq(3, t.count, "count")
    eq(3, t.listed, "listed")
    eq(3, t.candidates, "candidates")
    eq(3, t.checked, "checked")
    verify(t.ms >= 0, "ms: expected >= 0, got \(t.ms)")
    pass("report shape")
}

// 2
func hardDetails(_ m: Model) throws {
    let cs = try m.clash(tests: [["kind": "hard"]]).tests[0].clashes
    eq(3, cs.count, "clashes")
    let c0 = cs[0]
    eq("Wall A", c0.a.name, "[0].a.name")
    eq("Wall A copy", c0.b.name, "[0].b.name")
    near(-0.2, c0.distance, "[0].distance")
    near([2, 0.1, 1.5], c0.point, "[0].point")
    box([0, 0, 0], [4, 0.2, 3], c0.box, "[0].box")
    eq("\(C)|\(W)", c0.key, "[0].key")

    let c1 = cs[1]
    let a = c1.a, b = c1.b
    eq("clash", a.model, "[1].a.model")
    eq(36, a.id, "[1].a.id")
    eq(W, a.guid, "[1].a.guid")
    eq("IFCWALL", a.type, "[1].a.type")
    eq("Wall A", a.name, "[1].a.name")
    eq("Level 1", a.storey, "[1].a.storey")
    eq("clash", b.model, "[1].b.model")
    eq(52, b.id, "[1].b.id")
    eq(B, b.guid, "[1].b.guid")
    eq("IFCBEAM", b.type, "[1].b.type")
    eq("Beam 1", b.name, "[1].b.name")
    eq("Level 1", b.storey, "[1].b.storey")
    near(-0.2, c1.distance, "[1].distance")
    near([1.15, 0.1, 2.15], c1.point, "[1].point")
    box([1, 0, 2], [1.3, 0.2, 2.3], c1.box, "[1].box")
    eq("\(B)|\(W)", c1.key, "[1].key")

    let c2 = cs[2]
    eq("Wall A copy", c2.a.name, "[2].a.name")
    eq("Beam 1", c2.b.name, "[2].b.name")
    near(-0.2, c2.distance, "[2].distance")
    eq("\(B)|\(C)", c2.key, "[2].key")

    for c in cs { verify(c.a.id != 68 && c.b.id != 68, "column #68 clashes: \(c)") }
    pass("hard clash details")
}

// 3
func clearance(_ m: Model) throws {
    let t = try m.clash(tests: [["kind": "clearance", "tolerance": 0.05]]).tests[0]
    eq(5, t.count, "clearance count")
    let rails = t.clashes.filter { names($0).contains("Rail 1") }
    for c in rails {
        near(0.03, c.distance, "rail distance")
        eq(3, c.point.count, "rail point")
        near(0.215, c.point[1], "rail point y")
        eq(2, c.box.count, "rail box corners")
        near(0.2, c.box[0][1], "rail box min y")
        near(0.23, c.box[1][1], "rail box max y")
    }
    let pairs = rails.map { names($0) }
    eq(2, pairs.count, "rail clashes")
    verify(pairs.contains(Set(["Wall A", "Rail 1"])) && pairs.contains(Set(["Wall A copy", "Rail 1"])), "rail pairs \(pairs)")

    func memberXWall(_ tolerance: Double) throws -> ClashReport {
        try m.clash(tests: [["kind": "clearance", "tolerance": tolerance,
                             "a": ["types": ["IfcMember"]], "b": ["types": ["IfcWall"]]]])
    }
    let tight = try memberXWall(0.02)
    eq(0, tight.tests[0].count, "clearance 0.02 member x wall count")
    let sel = try memberXWall(0.05)
    let st = sel.tests[0]
    eq(2, st.count, "clearance 0.05 member x wall count")
    eq(3, sel.elements, "clearance 0.05 member x wall elements")
    verify(!st.clashes.isEmpty, "clearance 0.05 member x wall: no clashes listed")
    let first = st.clashes[0]
    eq("Wall A", first.a.name, "clearance first a.name")
    eq("Rail 1", first.b.name, "clearance first b.name")
    eq("\(W)|\(R)", first.key, "clearance first key")
    pass("clearance")
}

// 4
func duplicate(_ m: Model) throws {
    let t = try m.clash(tests: [["kind": "duplicate"]]).tests[0]
    eq(1, t.count, "duplicate count")
    eq(3, t.candidates, "duplicate candidates")
    eq(3, t.checked, "duplicate checked")
    eq(1, t.clashes.count, "duplicate clashes")
    let c = t.clashes[0]
    eq(Set(["Wall A", "Wall A copy"]), names(c), "duplicate names")
    near(0, c.distance, "duplicate distance")
    pass("duplicate")
}

// 5
func selectionsByType(_ m: Model) throws {
    let r = try m.clash(tests: [["kind": "hard", "name": "beam x wall",
                                 "a": ["types": ["IfcBeam"]], "b": ["types": ["IfcWall"]]]])
    let t = r.tests[0]
    eq(3, r.elements, "beam x wall elements")
    eq(2, t.count, "beam x wall count")
    eq("beam x wall", t.test["name"] as? String, "beam x wall test.name")
    let pairs = t.clashes.map { names($0) }
    eq(2, pairs.count, "beam x wall clashes")
    verify(pairs.contains(Set(["Wall A", "Beam 1"])) && pairs.contains(Set(["Wall A copy", "Beam 1"])), "beam x wall pairs \(pairs)")

    let wild = try m.clash(tests: [["kind": "hard", "a": ["types": ["ifcbe*"]], "b": ["types": ["IfcWall"]]]])
    eq(2, wild.tests[0].count, "ifcbe* x wall count")
    pass("selections by type")
}

// 6
func selectionsByWhere(_ m: Model) throws {
    let r = try m.clash(tests: [["kind": "hard", "a": ["where": ["name=Beam 1"]], "b": ["types": ["IfcWall"]]]])
    eq(2, r.tests[0].count, "where beam x wall count")
    let alone = try m.clash(tests: [["kind": "hard", "a": ["where": ["name=Beam 1"]]]])
    eq(1, alone.elements, "where beam alone elements")
    eq(0, alone.tests[0].count, "where beam alone count")
    pass("selections by where")
}

// 7
func limit(_ m: Model) throws {
    let t = try m.clash(tests: [["kind": "hard", "limit": 1]]).tests[0]
    eq(3, t.count, "limit count")
    eq(1, t.listed, "limit listed")
    eq(1, t.clashes.count, "limit clashes")
    pass("limit")
}

// 8
func ignoreSame(_ m: Model) throws {
    let t = try m.clash(tests: [["kind": "hard", "ignore": ["same": ["type"]]]]).tests[0]
    eq(2, t.count, "ignore same count")
    eq(3, t.candidates, "ignore same candidates")
    eq(2, t.checked, "ignore same checked")
    for c in t.clashes { verify(names(c) != Set(["Wall A", "Wall A copy"]), "ignore same: walls still clash \(c)") }
    pass("ignore same")
}

// 9
func severalTests(_ m: Model) throws {
    let ts = try m.clash(tests: [["kind": "hard", "name": "first"], ["kind": "duplicate", "name": "second"]]).tests
    eq(2, ts.count, "several tests")
    eq("first", ts[0].test["name"] as? String, "tests[0].name")
    eq(3, ts[0].count, "tests[0].count")
    eq("second", ts[1].test["name"] as? String, "tests[1].name")
    eq(1, ts[1].count, "tests[1].count")
    pass("several tests in order")
}

// 10
func modelName(_ m: Model) throws {
    let r = try m.clash(tests: [["kind": "hard"]], name: "site")
    eq(["site"], r.models, "named models")
    let cs = r.tests[0].clashes
    verify(!cs.isEmpty, "named: no clashes")
    for c in cs {
        eq("site", c.a.model, "named a.model")
        eq("site", c.b.model, "named b.model")
    }
    pass("model name")
}

// 11
func staticTwoModels(_ file: String) throws {
    let r = try Ifcnext.clash(models: [["path": file, "name": "arch"], ["path": file, "name": "mep"]],
                              tests: [["kind": "hard",
                                       "a": ["models": ["arch"], "types": ["IfcWall"]],
                                       "b": ["models": ["mep"], "types": ["IfcBeam"]]]])
    eq(["arch", "mep"], r.models, "static models")
    eq(3, r.elements, "static elements")
    let t = r.tests[0]
    eq(2, t.count, "static count")
    verify(!t.clashes.isEmpty, "static: no clashes listed")
    let c = t.clashes[0]
    eq("arch", c.a.model, "static a.model")
    eq(36, c.a.id, "static a.id")
    eq("Wall A", c.a.name, "static a.name")
    eq("mep", c.b.model, "static b.model")
    eq(52, c.b.id, "static b.id")
    eq("Beam 1", c.b.name, "static b.name")
    near(-0.2, c.distance, "static distance")
    eq("\(B)|\(W)", c.key, "static key")
    pass("static, two models")
}

// 12
func staticPlainPath(_ file: String) throws {
    let r = try Ifcnext.clash(models: [file], tests: [["kind": "duplicate"]])
    eq(["clash"], r.models, "plain path models")
    eq(1, r.tests[0].count, "plain path count")
    pass("static, plain path")
}

// 13
func errors(_ m: Model, _ file: String) throws {
    badRequest("unknown kind", "unknown kind \"nope\"") { _ = try m.clash(tests: [["kind": "nope"]]) }
    badRequest("no tests", "no tests given") { _ = try m.clash(tests: []) }
    badRequest("negative tolerance", "tolerance") { _ = try m.clash(tests: [["kind": "clearance", "tolerance": -1]]) }
    badRequest("bad filter", "bad filter") { _ = try m.clash(tests: [["kind": "hard", "a": ["where": ["bad filter"]]]]) }
    badRequest("same name twice", "two models are named") {
        _ = try Ifcnext.clash(models: [["path": file], ["path": file]], tests: [["kind": "hard"]])
    }
    badRequest("no models", "models") { _ = try Ifcnext.clash(models: [], tests: [["kind": "hard"]]) }
    let missing = expectError("missing file") { _ = try Ifcnext.clash(models: [file + ".missing"], tests: [["kind": "hard"]]) }
    verify(missing.code != "bad_request", "missing file: expected a code other than bad_request, got \(missing.code)")
    let after = try m.clash(tests: [["kind": "duplicate"]])
    eq(1, after.tests[0].count, "after errors: duplicate count")
    pass("errors")
}

// 14: typed views (ids are Int64, point/box are [Double]/[[Double]]) next to the raw JSON
func typedViews(_ m: Model) throws {
    let r = try m.clash(tests: [["kind": "hard"]])
    verify((r["tests"] as? [Any]) != nil, "raw report \(r)")
    let c = r.tests[0].clashes[1]
    let id: Int64 = c.a.id
    eq(36, id, "typed a.id")
    eq(36, num(c.a["id"]), "raw a.id")
    verify(num(c["distance"]) != nil, "raw distance: expected a number")
    let p: [Double] = c.point
    eq(3, p.count, "typed point length")
    let bx: [[Double]] = c.box
    verify(bx.count == 2 && bx.allSatisfy { $0.count == 3 }, "typed box: expected 2x3, got \(bx)")
    eq(3, (c["point"] as? [Any])?.count, "raw point")
    eq(2, (c["box"] as? [Any])?.count, "raw box")
    for i in 0..<3 { verify(bx[0][i] <= p[i] + eps && p[i] <= bx[1][i] + eps, "point inside box, axis \(i)") }
    pass("typed views")
}

let file = fixture()
do {
    let m = try Model(path: file)
    try reportShape(m)
    try hardDetails(m)
    try clearance(m)
    try duplicate(m)
    try selectionsByType(m)
    try selectionsByWhere(m)
    try limit(m)
    try ignoreSame(m)
    try severalTests(m)
    try modelName(m)
    try staticTwoModels(file)
    try staticPlainPath(file)
    try errors(m, file)
    try typedViews(m)
    m.close()
} catch {
    fail("unexpected error: \(error)")
}
print("PASS swift clash: \(cases) cases")
