//! Clash detection tests on crates/ifcnext-core/tests/data/clash.ifc (the `ifcnext-clash` crate,
//! the engine behind every SDK's `clash`). Run (bindings/rust/Cargo.toml):
//!   cargo run --manifest-path bindings/rust/Cargo.toml --bin clash_test -- clash.ifc
//!
//! The fixture: Wall A and its copy (same box), Beam 1 through both walls, Rail 1 3 cm
//! from the walls, Column far touching nothing.
use ifcnext::Model;
use ifcnext::clash::{clash_key, run, tests_from_json, Report};
use serde_json::{json, Value as Json};

const W: &str = "1imbKJ$rbU8vnC6J$fTCGl";
const C: &str = "0o_W5bz5zHfQHZwkLdRPL2";
const B: &str = "01GrTtnQ5V0f7ZzvXeFVBS";
const R: &str = "3lK0iS1APSpRN6RGjhSvyT";

type Res = Result<(), Box<dyn std::error::Error>>;

fn check(m: &Model, name: &str, tests: Json) -> Result<Json, String> {
    let tests = tests_from_json(&tests)?;
    Ok(run(&[(name, m)], &tests).to_json())
}

fn close(a: &Json, b: f64) -> bool {
    a.as_f64().is_some_and(|a| (a - b).abs() < 1e-6)
}

fn pts(v: &Json) -> Vec<f64> {
    v.as_array().map(|a| a.iter().filter_map(Json::as_f64).collect()).unwrap_or_default()
}

fn names(c: &Json) -> [String; 2] {
    let mut n = [c["a"]["name"].as_str().unwrap_or("").to_string(), c["b"]["name"].as_str().unwrap_or("").to_string()];
    n.sort();
    n
}

fn key(x: &str, y: &str) -> String {
    if x < y { format!("{x}|{y}") } else { format!("{y}|{x}") }
}

fn main() -> Res {
    let path = std::env::args().nth(1).or_else(|| std::env::var("IFCNEXT_CLASH_FIXTURE").ok()).unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/ifcnext-core/tests/data/clash.ifc").into());
    let m = Model::open(&path)?;
    let mut cases = 0;

    // 1. the report's shape
    let r = check(&m, "clash", json!([{"kind": "hard"}]))?;
    assert_eq!(r["units"], "m");
    assert_eq!(r["models"], json!(["clash"]));
    assert_eq!((r["elements"].as_u64(), r["triangles"].as_u64()), (Some(5), Some(60)));
    assert_eq!(r["errors"], json!([]));
    let t = &r["tests"][0];
    assert_eq!(r["tests"].as_array().map(Vec::len), Some(1));
    assert_eq!((&t["test"]["kind"], &t["test"]["name"], &t["test"]["limit"]), (&json!("hard"), &json!("hard"), &json!(10000)));
    assert!(close(&t["test"]["tolerance"], 0.001) && t["test"]["b"].is_null());
    assert_eq!((&t["test"]["ignore"]["related"], &t["test"]["ignore"]["same_model"]), (&json!(true), &json!(false)));
    assert_eq!([&t["count"], &t["listed"], &t["candidates"], &t["checked"]], [&json!(3); 4]);
    assert!(t["ms"].as_f64().is_some_and(|x| x >= 0.0) && r["mesh_ms"].as_f64().is_some_and(|x| x >= 0.0));
    cases += 1;

    // 2. the hard clashes, in order
    let c = &t["clashes"];
    assert_eq!(names(&c[0]), ["Wall A", "Wall A copy"]);
    assert!(close(&c[0]["distance"], -0.2));
    assert_eq!(pts(&c[0]["point"]), [2.0, 0.1, 1.5]);
    assert_eq!((pts(&c[0]["box"][0]), pts(&c[0]["box"][1])), (vec![0.0, 0.0, 0.0], vec![4.0, 0.2, 3.0]));
    assert_eq!(c[0]["key"], key(C, W));
    assert_eq!(c[1]["a"], json!({"model": "clash", "id": 36, "guid": W, "type": "IFCWALL", "name": "Wall A", "storey": "Level 1"}));
    assert_eq!(c[1]["b"], json!({"model": "clash", "id": 52, "guid": B, "type": "IFCBEAM", "name": "Beam 1", "storey": "Level 1"}));
    assert!(close(&c[1]["distance"], -0.2));
    assert_eq!(pts(&c[1]["point"]), [1.15, 0.1, 2.15]);
    assert_eq!((pts(&c[1]["box"][0]), pts(&c[1]["box"][1])), (vec![1.0, 0.0, 2.0], vec![1.3, 0.2, 2.3]));
    assert_eq!(c[1]["key"], key(B, W));
    assert_eq!(names(&c[2]), ["Beam 1", "Wall A copy"]);
    assert_eq!(c[2]["key"], key(B, C));
    assert!(c.as_array().unwrap().iter().all(|c| c["a"]["id"] != 68 && c["b"]["id"] != 68), "the column clashes with nothing");
    cases += 1;

    // 3. clearance: the rail's 3 cm gap
    let r = check(&m, "clash", json!([{"kind": "clearance", "tolerance": 0.05}]))?;
    let t = &r["tests"][0];
    assert_eq!(t["count"], 5);
    let rail: Vec<&Json> = t["clashes"].as_array().unwrap().iter().filter(|c| names(c).contains(&"Rail 1".to_string())).collect();
    assert_eq!(rail.len(), 2);
    for c in &rail {
        assert!(close(&c["distance"], 0.03) && close(&c["point"][1], 0.215));
        assert!(close(&c["box"][0][1], 0.2) && close(&c["box"][1][1], 0.23));
    }
    let sel = |tol: f64| json!([{"kind": "clearance", "tolerance": tol, "a": {"types": ["IfcMember"]}, "b": {"types": ["IfcWall"]}}]);
    assert_eq!(check(&m, "clash", sel(0.02))?["tests"][0]["count"], 0);
    let r = check(&m, "clash", sel(0.05))?;
    assert_eq!((&r["elements"], &r["tests"][0]["count"]), (&json!(3), &json!(2)));
    assert_eq!(names(&r["tests"][0]["clashes"][0]), ["Rail 1", "Wall A"]);
    assert_eq!(r["tests"][0]["clashes"][0]["key"], key(W, R));
    cases += 1;

    // 4. duplicates
    let r = check(&m, "clash", json!([{"kind": "duplicate"}]))?;
    let t = &r["tests"][0];
    assert_eq!([&t["count"], &t["candidates"], &t["checked"]], [&json!(1), &json!(3), &json!(3)]);
    assert_eq!(names(&t["clashes"][0]), ["Wall A", "Wall A copy"]);
    assert!(close(&t["clashes"][0]["distance"], 0.0));
    cases += 1;

    // 5. selections by type, with wildcards and any case
    let r = check(&m, "clash", json!([{"kind": "hard", "name": "beam x wall", "a": {"types": ["IfcBeam"]}, "b": {"types": ["IfcWall"]}}]))?;
    assert_eq!((&r["elements"], &r["tests"][0]["count"], &r["tests"][0]["test"]["name"]), (&json!(3), &json!(2), &json!("beam x wall")));
    let pairs: Vec<[String; 2]> = r["tests"][0]["clashes"].as_array().unwrap().iter().map(names).collect();
    assert_eq!(pairs, [["Beam 1", "Wall A"], ["Beam 1", "Wall A copy"]].map(|p| p.map(String::from)));
    assert_eq!(check(&m, "clash", json!([{"kind": "hard", "a": {"types": ["ifcbe*"]}, "b": {"types": ["IfcWall"]}}]))?["tests"][0]["count"], 2);
    cases += 1;

    // 6. selections by property filter; without b, a is checked against itself
    assert_eq!(check(&m, "clash", json!([{"kind": "hard", "a": {"where": ["name=Beam 1"]}, "b": {"types": ["IfcWall"]}}]))?["tests"][0]["count"], 2);
    let r = check(&m, "clash", json!([{"kind": "hard", "a": {"where": ["name=Beam 1"]}}]))?;
    assert_eq!((&r["elements"], &r["tests"][0]["count"]), (&json!(1), &json!(0)));
    cases += 1;

    // 7. limit: everything counted, only the first listed
    let t = &check(&m, "clash", json!([{"kind": "hard", "limit": 1}]))?["tests"][0];
    assert_eq!((&t["count"], &t["listed"], t["clashes"].as_array().map(Vec::len)), (&json!(3), &json!(1), Some(1)));
    cases += 1;

    // 8. ignore pairs that share a field
    let t = &check(&m, "clash", json!([{"kind": "hard", "ignore": {"same": ["type"]}}]))?["tests"][0];
    assert_eq!([&t["count"], &t["candidates"], &t["checked"]], [&json!(2), &json!(3), &json!(2)]);
    assert!(t["clashes"].as_array().unwrap().iter().all(|c| names(c) != ["Wall A", "Wall A copy"]));
    cases += 1;

    // 9. several tests, in order
    let r = check(&m, "clash", json!([{"kind": "hard", "name": "first"}, {"kind": "duplicate", "name": "second"}]))?;
    assert_eq!((&r["tests"][0]["test"]["name"], &r["tests"][0]["count"]), (&json!("first"), &json!(3)));
    assert_eq!((&r["tests"][1]["test"]["name"], &r["tests"][1]["count"]), (&json!("second"), &json!(1)));
    cases += 1;

    // 10. the model's name in the report
    let r = check(&m, "site", json!([{"kind": "hard"}]))?;
    assert_eq!(r["models"], json!(["site"]));
    assert!(r["tests"][0]["clashes"].as_array().unwrap().iter().all(|c| c["a"]["model"] == "site" && c["b"]["model"] == "site"));
    cases += 1;

    // 11. two models: the same file as "arch" and "mep"
    let mep = Model::open(&path)?;
    let tests = tests_from_json(&json!([{"kind": "hard", "a": {"models": ["arch"], "types": ["IfcWall"]}, "b": {"models": ["mep"], "types": ["IfcBeam"]}}]))?;
    let rep: Report = run(&[("arch", &m), ("mep", &mep)], &tests);
    let r = rep.to_json();
    assert_eq!((&r["models"], &r["elements"], &r["tests"][0]["count"]), (&json!(["arch", "mep"]), &json!(3), &json!(2)));
    let c = &r["tests"][0]["clashes"][0];
    assert_eq!((&c["a"]["model"], &c["a"]["id"], &c["a"]["name"]), (&json!("arch"), &json!(36), &json!("Wall A")));
    assert_eq!((&c["b"]["model"], &c["b"]["id"], &c["b"]["name"]), (&json!("mep"), &json!(52), &json!("Beam 1")));
    assert!(close(&c["distance"], -0.2));
    assert_eq!(c["key"], key(B, W));
    // the key comes from the GlobalIds, so it is the same in any run or model
    let first = &rep.tests[0].clashes[0];
    assert_eq!(clash_key(&rep.items[first.a], &rep.items[first.b]), key(B, W));
    cases += 1;

    // 13. bad tests are refused with a message (12, the static op, is an SDK case)
    let err = |t: Json| tests_from_json(&t).err().unwrap_or_default();
    assert!(err(json!([{"kind": "nope"}])).contains("unknown kind \"nope\""));
    assert!(err(json!([])).contains("no tests given"));
    assert!(err(json!([{"kind": "clearance", "tolerance": -1}])).contains("tolerance"));
    assert!(err(json!([{"kind": "hard", "a": {"where": ["bad filter"]}}])).contains("bad filter"));
    assert_eq!(check(&m, "clash", json!([{"kind": "duplicate"}]))?["tests"][0]["count"], 1);
    cases += 1;

    println!("PASS rust clash: {cases} cases");
    Ok(())
}
