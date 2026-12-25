use serde_json::json;

let tests = ifcnext::clash::tests_from_json(&json!([
    {"name": "beam in wall", "kind": "hard", "a": {"types": ["IfcBeam"]}, "b": {"types": ["IfcWall"]}},
    {"name": "rail near wall", "kind": "clearance", "tolerance": 0.05,
     "a": {"types": ["IfcMember"]}, "b": {"types": ["IfcWall"]}}
]))?;
let report = ifcnext::clash::run(&[("model", &m)], &tests);
for t in &report.tests {
    println!("{}: {} clashes", t.test.name, t.clashes.len() + t.dropped);
    for c in &t.clashes {
        let (a, b) = (&report.items[c.a], &report.items[c.b]);
        println!("  {} x {}, distance {} m", a.name, b.name, (c.distance * 1e6).round() / 1e6);
    }
}
