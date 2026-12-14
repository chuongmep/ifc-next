//! Validation tests on crates/ifcnext-core/tests/data/wall_opening.ifc (the `ifcnext-validate`
//! crate, the engine behind every SDK's `validate`). Run (bindings/rust/Cargo.toml):
//!   cargo run --manifest-path bindings/rust/Cargo.toml --bin validate_test -- wall_opening.ifc
//!
//! The fixture: Wall 'A' (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.

use ifcnext::validate::{check_formula, evaluate, function_names, validate, Formula, Options, Outcome, RuleSet, Status, V};
use ifcnext::Model;
use serde_json::json;

fn rules() -> serde_json::Value {
    json!([
        r"IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\d+$'",
        {"id": "T", "types": "IfcWall", "check": "[Tag] is not null", "message": "{[Name]} has no tag"},
    ])
}

fn formula(src: &str) -> Formula {
    Formula::compile(src).unwrap_or_else(|e| panic!("{}", e.render(src)))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).or_else(|| std::env::var("IFCNEXT_FIXTURE").ok()).unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/ifcnext-core/tests/data/wall_opening.ifc").into());
    let m = Model::open(&path)?;
    let set = RuleSet::from_json(&rules())?;

    // 1. rules pass and fail
    let r = validate(&m, &set, &Options::default());
    assert!(!r.ok());
    assert_eq!(r.rules[0].status, Status::Passed);
    let t = &r.rules[1];
    assert_eq!((t.id.as_str(), t.status, t.failed), ("T", Status::Failed, 1));
    let f = &t.failures[0];
    assert_eq!((f.id, f.class.as_str(), f.outcome), (100, "IFCWALL", Outcome::Fail));
    assert_eq!(f.message, "Wall 'A' has no tag");
    // the same in the JSON report every SDK gets
    let j = r.to_json();
    assert_eq!(j["ok"], false);
    assert_eq!(j["rules"][1]["failures"][0]["id"], 100);
    assert_eq!(j["rules"][1]["failures"][0]["type"], "IFCWALL");
    assert_eq!(j["rules"][1]["failures"][0]["result"], "fail");

    // 2. text rule sets and options
    let r = validate(&m, &RuleSet::parse("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1")?, &Options::default());
    assert!(r.ok());
    assert_eq!(r.rules.len(), 2);
    let named = RuleSet::from_json(&json!({"name": "set", "rules": rules()}))?;
    let o = Options { max_failures: Some(0), only: Some(vec!["T".into()]), ..Options::default() };
    let r = validate(&m, &named, &o);
    assert_eq!(r.name, "set");
    assert_eq!(r.rules.len(), 1);
    assert_eq!((r.rules[0].failed, r.rules[0].failures.len()), (1, 0));
    // the options as the C ABI takes them
    let o = Options::from_json(&json!({"max_failures": 0, "only": ["T"]}))?;
    assert_eq!(validate(&m, &named, &o).rules.len(), 1);
    assert!(validate(&m, &set, &Options::default()).to_csv().starts_with("rule,severity,id,guid,type,name,result,message\n"));
    let warn = RuleSet::from_json(&json!([{"types": "IfcWall", "check": "false", "severity": "warning"}]))?;
    assert!(validate(&m, &warn, &Options::default()).ok());

    // 3. evaluate
    let walls = ["IfcWall".to_string()];
    let v = evaluate(&m, &formula("upper([Name])"), &walls, &[], 100);
    assert_eq!(v[0].value, Ok(V::str("WALL 'A'")));
    assert_eq!(v[0].id, 100);
    let v = evaluate(&m, &formula("count(elements('IfcWall'))"), &[], &[], 100);
    assert_eq!(v[0].id, 0);
    assert_eq!(v[0].value.as_ref().map(V::to_json), Ok(json!(1)));
    let v = evaluate(&m, &formula("[Name] + 1"), &walls, &[], 100);
    assert!(v[0].value.as_ref().unwrap_err().contains("not a number"), "{:?}", v[0].value);

    // 4. errors and check_formula
    assert!(RuleSet::from_json(&json!(["IfcWall: [Name] =="])).is_err());
    assert_eq!(check_formula("[A] > 1").unwrap(), vec!["A".to_string()]);
    let p = check_formula("lenn(1)").unwrap_err();
    assert!(p.message.contains("did you mean \"len\""), "{}", p.message);
    assert!(function_names().contains(&"regex_replace"));

    // 5. a file, opened for the run
    let r = validate(&Model::open(&path)?, &set, &Options::default());
    assert_eq!(r.rules[1].failed, 1);

    println!("validate tests: ok");
    Ok(())
}
