let tests: [[String: Any]] = [
    ["name": "beam in wall", "kind": "hard", "a": ["types": ["IfcBeam"]], "b": ["types": ["IfcWall"]]],
    ["name": "rail near wall", "kind": "clearance", "tolerance": 0.05,
     "a": ["types": ["IfcMember"]], "b": ["types": ["IfcWall"]]],
]
let report = try m.clash(tests: tests)
for t in report.tests {
    print("\(t.test["name"] as? String ?? ""): \(t.count) clashes")
    for c in t.clashes { print("  \(c.a.name) x \(c.b.name), distance \(c.distance) m") }
}
