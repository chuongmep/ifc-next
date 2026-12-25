//! Rules on a model where every answer is known (see `common`).

mod common;

use ifcnext::Model;
use ifcnext_validate::{evaluate, validate, Formula, Options, Outcome, Report, RuleReport, RuleSet, Status, V};
use serde_json::{json, Value as J};

fn run_on(m: &Model, rules: J, o: &Options) -> Report {
    let set = RuleSet::from_json(&rules).unwrap_or_else(|e| panic!("{e}"));
    validate(m, &set, o)
}

fn run(rules: J) -> Report {
    run_on(&common::model(), rules, &Options::default())
}

fn one(rule: J) -> RuleReport {
    run(json!([rule])).rules.remove(0)
}

/// `(passed, failed, missing, errors)`.
fn counts(r: &RuleReport) -> (usize, usize, usize, usize) {
    (r.passed, r.failed, r.missing, r.errors)
}

fn failing_names(r: &RuleReport) -> Vec<String> {
    r.failures.iter().map(|f| f.name.clone().unwrap_or_default()).collect()
}

#[test]
fn regex_naming_rule() {
    let r = one(json!(r"IfcDoor: [Tag] =~ '^D-\d{3}$'"));
    assert_eq!(counts(&r), (3, 0, 1, 0), "D4 has no tag: missing, not passed");
    assert_eq!(r.status, Status::Failed);
    assert_eq!(r.failures[0].name.as_deref(), Some("D4"));
    assert_eq!(r.failures[0].outcome, Outcome::Missing);
    assert_eq!(r.failures[0].values, vec![("[Tag]".to_string(), V::Null)]);
    // the same with flags and the spreadsheet-style spelling
    assert_eq!(counts(&one(json!(r"IfcDoor: matches([Tag], '^d-\d{3}$', 'i')"))), (3, 0, 1, 0));
    assert_eq!(counts(&one(json!(r"IfcDoor: Regex([Tag], '^d-\d{3}$')"))), (3, 0, 1, 0), "Regex() ignores case");
    assert_eq!(counts(&one(json!(r"IfcDoor: [Tag] =~ '^d-\d{3}$'"))), (0, 3, 1, 0), "=~ is case-sensitive");
}

#[test]
fn uniqueness_over_the_scope() {
    let r = one(json!("IfcDoor: is_unique([Tag])"));
    // D4 has no tag: missing, neither unique nor a duplicate
    assert_eq!(counts(&r), (1, 2, 1, 0));
    assert_eq!(failing_names(&r), ["D1", "D3", "D4"]);
    let r = one(json!({"types": "IfcDoor", "check": "count_of([Tag]) == 1", "message": "Tag {[Tag]} used {count_of([Tag])} times"}));
    assert_eq!(r.failures[0].message, "Tag D-001 used 2 times");
    // the scope is the rule's types and where: D3 alone on its own is unique
    let r = one(json!({"types": "IfcDoor", "where": "name!=D1", "check": "is_unique([Tag])"}));
    assert_eq!(counts(&r), (2, 0, 1, 0), "D2, D3 unique; D4 missing");
    // text keys ignore case and outer spaces unless told otherwise; GlobalIds never do
    assert_eq!(counts(&one(json!("IfcWall: is_unique(lower([Name]) & 'x', true)"))), (3, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: is_unique('A' & [Id] % 2)"))), (1, 2, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: count_of(if([Name] == 'W1', 'a', 'A'), true) == 1"))), (1, 2, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: count_of(if([Name] == 'W1', 'a', 'A')) == 3"))), (3, 0, 0, 0));
    assert!(ifcnext_validate::Formula::compile("is_unique([Name], [Tag])").is_err());
    // spreadsheet-style names
    assert_eq!(counts(&one(json!("IfcDoor: IsUnique([Tag]) and CountOf() == 4"))), (1, 2, 1, 0));
}

#[test]
fn aggregates() {
    let r = one(json!("IfcDoor: sum_of([OverallWidth]) == 3600 and min_of([OverallWidth]) == 800 and max_of([OverallWidth]) == 1000 and avg_of([OverallWidth]) == 900"));
    assert_eq!(counts(&r), (4, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcDoor: distinct_of([Tag]) == 2"))), (4, 0, 0, 0), "missing values are not a distinct value");
    assert_eq!(counts(&one(json!("IfcDoor: count_of([Storey]) == 3"))), (3, 1, 0, 0), "three doors on Level 1");
    assert_eq!(counts(&one(json!("IfcDoor: [OverallWidth] <= avg_of([OverallWidth])"))), (3, 1, 0, 0));
}

#[test]
fn host_and_fire_rating() {
    let r = one(json!({
        "types": "IfcDoor",
        "if": "exists([Host])",
        "check": "[Host].[Pset_WallCommon.FireRating] != '' implies rank([Pset_DoorCommon.FireRating], 'EI30,EI60,EI90') >= rank([Host].[Pset_WallCommon.FireRating], 'EI30,EI60,EI90')",
        "message": "{[Name]} ({[Pset_DoorCommon.FireRating]}) in {[Host].[Name]} ({[Host].[Pset_WallCommon.FireRating]})"
    }));
    assert_eq!((r.scope, r.applicable), (4, 2), "D3 and D4 have no host");
    assert_eq!(counts(&r), (1, 1, 0, 0));
    assert_eq!(r.failures[0].message, "D1 (EI30) in W1 (EI60)");
    assert_eq!(counts(&one(json!("IfcWall: count([Fillings]) == 1"))), (2, 1, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: count([Openings]) == count([Fillings])"))), (3, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcOpeningElement: exists([Host]) and is_a([Host], 'IfcWall')"))), (2, 0, 0, 0));
}

#[test]
fn type_properties_and_inheritance() {
    assert_eq!(counts(&one(json!("IfcDoor: [Type].[Identity Data].[Type Mark] == 'DT-1'"))), (3, 0, 1, 0));
    assert_eq!(counts(&one(json!("IfcDoor: [Type Mark] == 'DT-1'"))), (3, 0, 1, 0), "the occurrence inherits its type's properties");
    assert_eq!(counts(&one(json!("IfcDoor: [Type][Type Mark] == 'DT-1'"))), (3, 0, 1, 0), "spreadsheet-style chain");
    assert_eq!(counts(&one(json!("IfcDoorType: count([Occurrences]) == 3"))), (1, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcDoor: [Type_Name] == [Type].[Name]"))), (3, 0, 1, 0));
}

#[test]
fn property_names_with_dots_spaces_and_text_booleans() {
    let r = one(json!({"types": "IfcDoor", "if": "exists([Dims.v2.Width])", "check": "[Dims.v2.Width] == 900 and prop('Dims.v2', 'Width') == 900"}));
    assert_eq!((r.applicable, r.passed), (1, 1));
    let r = one(json!({"types": "IfcDoor", "if": "[Fire Exit]", "check": "[Identity Data].[Mark] == 'M1'"}));
    assert_eq!((r.applicable, r.passed), (2, 2), "Revit Yes/No text is a condition");
    assert_eq!(counts(&one(json!("IfcDoor: [pset_doorcommon.isexternal] == true"))), (1, 0, 3, 0), "case-insensitive fallback");
}

#[test]
fn materials_classification_storeys_spaces() {
    assert_eq!(counts(&one(json!("IfcWall: any([Materials], [Name] =~ '(?i)insul')"))), (1, 2, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: join(map([Materials], [Name]), '+') == 'Concrete+Insulation'"))), (1, 2, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: all([Materials], outer.[Name] == 'W1')"))), (3, 0, 0, 0), "all() of nothing is true");
    assert_eq!(counts(&one(json!("IfcWall: 'Concrete' in [Materials]"))), (1, 2, 0, 0));
    assert_eq!(counts(&one(json!("IfcDoor: [Classification].[Identification] =~ '^Pr_'"))), (3, 0, 1, 0), "from the type");
    assert_eq!(counts(&one(json!("IfcDoor: [Classification] == 'Doors' and [Classification].[Source] == 'Uniclass'"))), (3, 0, 1, 0));
    assert_eq!(counts(&one(json!("IfcWall: [Storey] == 'Level 1' and [Storey].[Elevation] == 0"))), (2, 1, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: [Building] == 'Bldg' and [Site] == 'Site' and [Project] == 'Proj'"))), (3, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcSpace: [Storey] == 'Level 1' and count([Boundaries]) == 1 and [LongName] == 'Office'"))), (1, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: count([Spaces]) == 1"))), (1, 2, 0, 0));
}

#[test]
fn systems_and_ports() {
    assert_eq!(counts(&one(json!("IfcDuctSegment: exists([System]) and [System].[Name] =~ '^SA-'"))), (1, 1, 0, 0), "false and null is false");
    assert_eq!(counts(&one(json!("IfcDuctSegment: [System].[Name] =~ '^SA-'"))), (1, 0, 1, 0));
    let r = one(json!("IfcDuctSegment: count([Ports], count([ConnectedTo]) == 0) == 0"));
    assert_eq!(counts(&r), (1, 1, 0, 0));
    assert_eq!(failing_names(&r), ["Duct2"]);
    assert_eq!(counts(&one(json!("IfcDuctSegment: count([ConnectedTo]) == 1"))), (2, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcDistributionSystem: count([Members]) == 1"))), (1, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcDistributionPort: exists([Parent]) and [FlowDirection] in ('SOURCE', 'SINK')"))), (3, 0, 0, 0));
}

#[test]
fn units_follow_the_project() {
    assert_eq!(counts(&one(json!("IfcDoor: convert([OverallWidth], 'm') <= 0.95"))), (3, 1, 0, 0));
    assert_eq!(counts(&one(json!("IfcDoor: convert([OverallWidth], 'mm', 'in') > 30"))), (4, 0, 0, 0));
    let r = one(json!("IfcDoor: convert([OverallWidth], 'mm', 'kg') > 0"));
    assert_eq!(r.errors, 4);
    assert!(r.failures[0].message.contains("cannot convert length"), "{}", r.failures[0].message);
}

#[test]
fn model_rules() {
    let r = run(json!([
        {"scope": "model", "check": "schema() == 'IFC4' and unit('length') == 'mm'"},
        {"scope": "model", "check": "count(elements('IfcSpace')) >= 2", "message": "only {count(elements('IfcSpace'))} space"},
        {"scope": "model", "check": "count(elements('IfcDoor'), [Tag] is null) == 0"},
    ]));
    assert_eq!(r.rules[0].status, Status::Passed);
    assert_eq!(r.rules[1].status, Status::Failed);
    assert_eq!(r.rules[1].failures[0].message, "only 1 space");
    assert_eq!(r.rules[2].status, Status::Failed);
}

#[test]
fn empty_scopes_and_not_applicable_rules_are_reported() {
    let r = one(json!("IfcWindow: [Name] != ''"));
    assert_eq!((r.status, r.scope), (Status::Empty, 0));
    let r = one(json!({"types": "IfcDoor", "if": "false", "check": "false"}));
    assert_eq!((r.status, r.scope, r.applicable), (Status::NotApplicable, 4, 0));
}

#[test]
fn misspelt_fields_are_reported() {
    let r = one(json!("IfcWall: [Pset_WallCommon.FireRatng] != '' and [Name] != ''"));
    assert_eq!(r.missing, 3);
    assert_eq!(r.fields_without_value, ["Pset_WallCommon.FireRatng"]);
    let r = one(json!({"types": "IfcWall", "if": "[Pset_WallCommon.IsExtrenal]", "check": "true"}));
    assert_eq!(r.fields_without_value, ["Pset_WallCommon.IsExtrenal"]);
    // a use never evaluated (the second argument of coalesce) is not a field without a value
    let r = one(json!("IfcWall: coalesce([Name], [Name], [Nope]) != ''"));
    assert_eq!(r.fields_without_value, ["Nope"]);
}

#[test]
fn null_logic() {
    assert_eq!(counts(&one(json!("IfcWall: [Nope] == 1"))), (0, 0, 3, 0));
    assert_eq!(counts(&one(json!("IfcWall: not ([Nope] == 1)"))), (0, 0, 3, 0), "not null is null");
    assert_eq!(counts(&one(json!("IfcWall: [Nope] == 1 or true"))), (3, 0, 0, 0), "Kleene or");
    assert_eq!(counts(&one(json!("IfcWall: [Nope] == 1 and false"))), (0, 3, 0, 0), "Kleene and");
    assert_eq!(counts(&one(json!("IfcWall: isnull([Nope]) and [Nope] is null and [Nope] == null"))), (3, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: coalesce([Nope], [Pset_WallCommon.FireRating], 'none') != ''"))), (3, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: if([Nope], false, true)"))), (3, 0, 0, 0), "a null condition takes the else branch");
    assert_eq!(counts(&one(json!("IfcWall: if([Name] == 'W1', true)"))), (1, 0, 2, 0), "IF without else gives no value");
}

#[test]
fn evaluation_errors_are_per_element() {
    let r = one(json!("IfcWall: [Name] + 1 > 0"));
    assert_eq!(r.errors, 3);
    assert_eq!(r.status, Status::Error);
    assert!(r.failures[0].message.contains("not a number") && r.failures[0].message.contains("join text with &"), "{}", r.failures[0].message);
    let r = one(json!("IfcWall: [Name]"));
    assert_eq!(r.errors, 3, "a name is not true or false");
    assert!(r.failures[0].message.contains("not true or false"));
    assert_eq!(counts(&one(json!("IfcWall: iferror([Name] / 0, -1) == -1"))), (3, 0, 0, 0));
}

#[test]
fn severities_and_the_verdict() {
    let r = run(json!({"rules": [{"check": "false", "types": "IfcWall", "severity": "warning"}]}));
    assert!(r.ok(), "warnings do not fail the run");
    let r = run(json!(["IfcWall: false"]));
    assert!(!r.ok());
    let s = r.summary();
    assert_eq!(s["error"]["rules_failed"], 1);
    assert_eq!(s["issues"], 3);
    let o = Options { min_severity: Some(ifcnext_validate::Severity::Error), ..Options::default() };
    let r = run_on(&common::model(), json!([{"check": "false", "types": "IfcWall", "severity": "info"}, "IfcDoor: true"]), &o);
    assert_eq!(r.rules.len(), 1);
}

#[test]
fn options_limit_and_select() {
    let m = common::model();
    let o = Options { max_failures: Some(2), ..Options::default() };
    let r = run_on(&m, json!(["IfcDoor: false"]), &o).rules.remove(0);
    assert_eq!((r.failed, r.failures.len(), r.truncated), (4, 2, true));
    assert_eq!(failing_names(&r), ["D1", "D2"], "the lowest ids are kept");
    let o = Options { ids: Some(vec![31, 20]), ..Options::default() };
    let r = run_on(&m, json!(["IfcDoor: false", "IfcWall: false"]), &o);
    assert_eq!((r.rules[0].scope, r.rules[1].scope), (1, 1));
    let o = Options { only: Some(vec!["r02".into()]), no_values: true, ..Options::default() };
    let r = run_on(&m, json!(["IfcDoor: false", "IfcWall: [Name] == 'x'"]), &o);
    assert_eq!(r.rules.len(), 1);
    assert!(r.rules[0].failures[0].values.is_empty());
}

#[test]
fn report_outputs() {
    let r = run(json!([{"id": "D", "types": "IfcDoor", "check": "[Tag] != ''", "message": "=bad, \"quoted\""}]));
    let j = r.to_json();
    assert_eq!(j["ok"], false);
    assert_eq!(j["rules"][0]["failures"][0]["result"], "missing");
    assert_eq!(j["rules"][0]["failures"][0]["type"], "IFCDOOR");
    let csv = r.to_csv();
    assert!(csv.starts_with("rule,severity,id,guid,type,name,result,message\n"));
    assert!(csv.contains(",missing,\"'=bad, \"\"quoted\"\"\""), "{csv}");
    let t = r.to_text(5);
    assert!(t.contains("FAIL error   D") && t.contains("#33 IFCDOOR \"D4\""), "{t}");
}

#[test]
fn evaluate_tries_a_formula() {
    let m = common::model();
    let f = Formula::compile("[OverallWidth] * 2").unwrap();
    let v = evaluate(&m, &f, &["IfcDoor".into()], &[], 2);
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].value, Ok(V::Num(1800.0)));
    assert_eq!(v[1].name.as_deref(), Some("D2"));
    let f = Formula::compile("count(elements('IfcWall'))").unwrap();
    let v = evaluate(&m, &f, &[], &[], 10);
    assert_eq!((v.len(), v[0].id), (1, 0), "a model formula has one value");
    assert_eq!(v[0].value, Ok(V::Num(3.0)));
    let f = Formula::compile("[Host]").unwrap();
    let v = evaluate(&m, &f, &["IfcDoor".into()], &[ifcnext::query::Filter::parse("name=D1").unwrap()], 10);
    assert_eq!(v[0].value, Ok(V::str("W1")), "elements are shown by name");
    let f = Formula::compile("count_of([Tag])").unwrap();
    let v = evaluate(&m, &f, &["IfcDoor".into()], &[], 10);
    assert_eq!(v.iter().map(|e| e.value.clone().unwrap()).collect::<Vec<_>>(), [V::Num(2.0), V::Num(1.0), V::Num(2.0), V::Num(1.0)]);
}

#[test]
fn parallel_runs_match_a_single_thread() {
    // 20 000 doors with marks that repeat: the parallel result must be identical
    let mut data = String::from("#1=IFCPROJECT(@,$,'P',$,$,$,$,$,$);\n#2=IFCBUILDINGSTOREY(@,$,'L1',$,$,$,$,$,.ELEMENT.,0.);\n");
    let n: usize = 20_000;
    for i in 0..n {
        let tag = if i % 7 == 0 { "$".to_string() } else { format!("'D-{:03}'", if i < 15_000 { i % 1300 } else { i }) };
        data.push_str(&format!("#{}=IFCDOOR(@,$,'Door {i}',$,$,$,$,{tag},2100.,{}.,$,$,$);\n", 10 + i, 700 + (i % 5) * 100));
    }
    let ids: Vec<String> = (0..n).map(|i| format!("#{}", 10 + i)).collect();
    data.push_str(&format!("#{}=IFCRELCONTAINEDINSPATIALSTRUCTURE(@,$,$,$,({}),#2);\n", 10 + n, ids.join(",")));
    let m = Model::from_bytes(common::step(&data).into_bytes()).unwrap();
    let rules = json!([
        r"IfcDoor: [Tag] =~ '^D-\d{3}$'",
        "IfcDoor: is_unique([Tag])",
        {"types": "IfcDoor", "if": "[OverallWidth] > 800", "check": "[Storey] == 'L1' and [OverallWidth] <= avg_of([OverallWidth]) + 150", "message": "{[Name]} {[OverallWidth]}"},
    ]);
    let set = RuleSet::from_json(&rules).unwrap();
    let par = validate(&m, &set, &Options::default());
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let seq = pool.install(|| validate(&m, &set, &Options::default()));
    let strip = |r: &Report| {
        let mut j = r.to_json();
        j["ms"] = J::Null;
        j
    };
    assert_eq!(strip(&par), strip(&seq));
    assert_eq!(par.rules[0].missing, n.div_ceil(7));
    assert!(par.rules[1].failed > 0 && par.rules[1].passed > 0);
    let ids: Vec<u64> = par.rules[1].failures.iter().map(|f| f.id).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "failures in id order");
}

#[test]
fn container_is_the_spatial_element_that_contains() {
    // contained elements: their storey
    assert_eq!(counts(&one(json!("IfcDoor: [Container].[Name] in ('Level 1', 'Level 2')"))), (4, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcWall: [Container] == [Storey]"))), (3, 0, 0, 0));
    // spatial elements are aggregated, not contained: [Parent], not [Container]
    assert_eq!(counts(&one(json!("IfcBuilding, IfcSite, IfcSpace: not exists([Container])"))), (3, 0, 0, 0));
    assert_eq!(counts(&one(json!("IfcSpace: [Parent].[Name] == 'Level 1' and [Storey].[Name] == 'Level 1'"))), (1, 0, 0, 0));
}

#[test]
fn geometry_rules_over_every_type_finish() {
    // the geometry kernel is built before the parallel pass: built inside it, a
    // rayon task could wait on itself (seen with location() over walls and ports)
    for _ in 0..5 {
        let r = one(json!("location('z') >= -1e9 or bbox_size('z') >= 0 or true"));
        assert_eq!(r.errors, 0);
    }
}

#[test]
fn named_conditions_in_json() {
    // the fixture's doors: D1 900, D2 800, D3 1000, D4 900 wide (mm); tags D-001, D-002, D-001, none
    let r = one(json!({"types": "IfcDoor", "check": {"property": "OverallWidth", "op": "at least", "value": 900, "unit": "mm"}}));
    assert_eq!(counts(&r), (3, 1, 0, 0));
    assert_eq!(r.failures[0].message, "OverallWidth must be at least 900 mm (is 800 mm)");
    // several conditions: all must hold, the message names the ones that do not
    let r = one(json!({"types": "IfcDoor", "check": [
        {"property": "OverallWidth", "op": "between", "value": "850..950", "unit": "mm"},
        {"property": "Tag", "op": "like", "value": "D-*"}]}));
    assert_eq!(counts(&r), (1, 2, 1, 0));
    let msgs: Vec<&str> = r.failures.iter().map(|f| f.message.as_str()).collect();
    assert!(msgs.contains(&"OverallWidth must be between 850 and 950 mm (is 800 mm)"), "{msgs:?}");
    assert!(msgs.contains(&"OverallWidth must be between 850 and 950 mm (is 1000 mm)"), "{msgs:?}");
    assert!(msgs.contains(&"Tag must look like D-* (missing)"), "{msgs:?}");
    // applicability as conditions, and the storey relation
    let r = one(json!({"types": "IfcDoor", "if": {"property": "@storey.Name", "op": "equals", "value": "level 2"}, "check": {"property": "Tag", "op": "exists"}}));
    // exists() is false, not unknown: D4 fails
    assert_eq!(counts(&r), (0, 1, 0, 0));
    assert_eq!(r.failures[0].message, "Tag is required (missing)");
    // a mistake in a condition is a rule problem, named by its key
    let e = RuleSet::from_json(&json!([{"types": "IfcDoor", "check": {"property": "Tag", "op": "sorta"}}])).unwrap_err().to_string();
    assert!(e.contains("check") && e.contains("unknown predicate \"sorta\""), "{e}");
}

/// Long numbers that differ in the last digit only are not the same.
#[test]
fn long_integers_are_unique_to_the_last_digit() {
    let data = common::DATA.replace("IFCLABEL('EI60')", "IFCINTEGER(9007199254740993)").replace("IFCLABEL('')", "IFCINTEGER(9007199254740992)");
    let m = Model::from_bytes(common::step(&data).into_bytes()).unwrap();
    let r = run_on(&m, json!(["IfcWall: [Pset_WallCommon].[FireRating] is null or is_unique([Pset_WallCommon].[FireRating])"]), &Options::default());
    assert_eq!(r.rules[0].failed, 0, "{:?}", r.rules[0].failures);
}
