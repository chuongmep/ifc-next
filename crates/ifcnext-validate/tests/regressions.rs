//! Bugs found in review: wrong results, and rules that hung or stopped the program.

mod common;

use ifcnext::Model;
use ifcnext_validate::{evaluate, ids, validate, Formula, Options, Report, RuleSet, Severity, V};
use serde_json::{json, Value as J};

fn model(data: &str) -> Model {
    Model::from_bytes(common::step(data).into_bytes()).unwrap()
}

/// Door #1 with the property `name` = `value` (STEP text) in the set `Set`.
fn door_with(name: &str, value: &str) -> Model {
    model(&format!("#1=IFCDOOR(@,$,'D1',$,$,$,$,'T1',2100.,900.,$,$,$);\n#2=IFCPROPERTYSINGLEVALUE('{name}',$,{value},$);\n#3=IFCPROPERTYSET(@,$,'Set',$,(#2));\n#4=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#1),#3);\n"))
}

fn run(m: &Model, rules: J) -> Report {
    validate(m, &RuleSet::from_json(&rules).unwrap_or_else(|e| panic!("{e}")), &Options::default())
}

fn value(m: &Model, formula: &str) -> Result<V, String> {
    let f = Formula::compile(formula).unwrap_or_else(|e| panic!("{}", e.render(formula)));
    evaluate(m, &f, &["IfcDoor".into()], &[], 1).remove(0).value
}

fn is_true(m: &Model, formula: &str) -> bool {
    value(m, formula) == Ok(V::Bool(true))
}

fn problems(rules: J) -> String {
    RuleSet::from_json(&rules).expect_err("should be refused").to_string()
}

#[test]
fn rounding_up_and_down_keeps_whole_numbers() {
    let m = common::model();
    for (formula, want) in [
        ("round_up(2)", 2.0),
        ("round_up(-2)", -2.0),
        ("round_up(800)", 800.0),
        ("round_up(2.5, 1)", 2.5),
        ("round_up(1.1 * 10)", 11.0),
        ("round_up(0)", 0.0),
        ("round_up(2.001)", 3.0),
        ("round_up(-2.001)", -3.0),
        ("round_up(1234, -2)", 1300.0),
        ("round_down(2)", 2.0),
        ("round_down(0.29 * 100)", 29.0),
        ("round_down(-2.999)", -2.0),
    ] {
        assert_eq!(value(&m, formula), Ok(V::Num(want)), "{formula}");
    }
}

#[test]
fn an_unknown_key_outside_ascii_is_a_problem() {
    let e = problems(json!({"check": "true", "số": 1}));
    assert!(e.contains("unknown key \"số\""), "{e}");
}

#[test]
fn overflow_is_an_error_not_an_infinity_equal_to_everything() {
    let m = common::model();
    for formula in ["[OverallWidth] == 1e200 * 1e200", "5 < 1e308 + 1e308", "-1e308 - 1e308"] {
        let v = value(&m, formula);
        assert!(v.as_ref().is_err_and(|e| e.contains("not a finite number")), "{formula}: {v:?}");
    }
    let r = run(&m, json!([{"types": "IfcDoor", "check": "sum_of(1e308) > 0"}]));
    assert_eq!(r.rules[0].errors, 4, "{}", r.to_json());
    assert!(!ifcnext_validate::value::num_eq(5.0, f64::INFINITY));
    assert_eq!(ifcnext_validate::value::num_cmp(5.0, f64::INFINITY), Some(std::cmp::Ordering::Less));
}

#[test]
fn a_value_that_reads_as_number_and_unit_also_matches_that_text() {
    let check = |step: &str, op: &str, value: &str| {
        let r = run(&door_with("Rating", step), json!([{"types": "IfcDoor", "check": {"property": "Set.Rating", "op": op, "value": value}}]));
        (r.rules[0].passed, r.rules[0].failed, r.rules[0].missing)
    };
    let (pass, fail, missing) = ((1, 0, 0), (0, 1, 0), (0, 0, 1));
    assert_eq!(check("IFCLABEL('30 min')", "equals", "30 min"), pass);
    assert_eq!(check("IFCLABEL('60 min')", "equals", "30 min"), fail);
    assert_eq!(check("IFCLABEL('60 min')", "not equals", "30 min"), pass);
    assert_eq!(check("IFCLABEL('30 min')", "not equals", "30 min"), fail);
    assert_eq!(check("IFCLABEL('12S')", "equals", "12S"), pass);
    assert_eq!(check("IFCLABEL('60 min')", "in list", "30 min; 60 min"), pass);
    assert_eq!(check("$", "equals", "30 min"), missing);
    // a number is still compared in the unit
    assert_eq!(check("IFCLENGTHMEASURE(0.9)", "equals", "900 mm"), pass, "metres, no unit in the model");
    assert_eq!(check("IFCLENGTHMEASURE(0.8)", "equals", "900 mm"), fail);
    // what the element has is shown as it is
    let r = run(&door_with("Rating", "IFCLABEL('60 min')"), json!([{"types": "IfcDoor", "check": {"property": "Set.Rating", "op": "equals", "value": "30 min"}}]));
    assert_eq!(r.rules[0].failures[0].message, "Set.Rating must be 30 min (is 60 min)");
}

#[test]
fn dates_with_a_time_zone() {
    let m = common::model();
    for (date, want) in [
        ("2026-12-13T10:20:30-05:00", true),
        ("2026-12-13T10:20:30+07:00", true),
        ("2026-12-13T10:20:30.5+0700", true),
        ("2026-12-13T10:20+07", true),
        ("2026-12-13T10:20:30Z", true),
        ("2026-12-13T10:20:30+garbage", false),
        ("2026-12-13T10:20:30+", false),
        ("2026-12-13T10:20ZZZ", false),
        ("2026-12-13T10:20:30+25:00", false),
        ("2026-12-13T10:20:30+07:60", false),
        ("2026-12-13T10:20:30+ü0", false),
    ] {
        assert_eq!(value(&m, &format!("is_date('{date}')")), Ok(V::Bool(want)), "{date}");
    }
}

#[test]
fn text_like_a_reference_in_a_list_stays_text() {
    let m = model("#1=IFCDOOR(@,$,'D1',$,$,$,$,'T1',2100.,900.,$,$,$);\n#2=IFCPROPERTYLISTVALUE('Codes',$,(IFCLABEL('#1'),IFCLABEL('A')),$);\n#3=IFCPROPERTYSET(@,$,'Set',$,(#2));\n#4=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#1),#3);\n#5=IFCBSPLINE(((#1,#3),(#3)),(#1,$));\n");
    assert!(is_true(&m, "'#1' in [Set.Codes] and text([Set.Codes]) == '#1, A'"), "{:?}", value(&m, "[Set.Codes]"));
    // references in a list are still elements
    let f = Formula::compile("at([#1], 0)").unwrap();
    assert_eq!(evaluate(&m, &f, &["IfcRelDefinesByProperties".into()], &[], 1).len(), 1);
    let f = Formula::compile("[#0]").unwrap();
    let set = model("#1=IFCMATERIAL('M',$,$);\n#2=IFCMATERIALLIST((#1));\n");
    assert_eq!(evaluate(&set, &f, &["IfcMaterialList".into()], &[], 1)[0].value, Ok(V::list(vec![V::str("M")])));
}

fn ids_width(unit: &str, value: &str) -> Report {
    let m = model(&format!("#1=IFCPROJECT(@,$,'P',$,$,$,$,$,#2);\n#2=IFCUNITASSIGNMENT((#3,#6));\n{unit}\n#7=IFCDOOR(@,$,'D1',$,$,$,$,'T1',2100.,900.,$,$,$);\n#8=IFCPROPERTYSINGLEVALUE('Size',$,{value},$);\n#9=IFCPROPERTYSET(@,$,'Set',$,(#8));\n#10=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#7),#9);\n"));
    let facet = r#"<property dataType="TYPE"><propertySet><simpleValue>Set</simpleValue></propertySet><baseName><simpleValue>Size</simpleValue></baseName><value><xs:restriction base="xs:double"><xs:minInclusive value="4000"/></xs:restriction></value></property>"#
        .replace("TYPE", value.split('(').next().unwrap());
    let xml = format!(
        r#"<ids xmlns="http://standards.buildingsmart.org/IDS" xmlns:xs="http://www.w3.org/2001/XMLSchema"><info><title>T</title></info><specifications><specification name="S" ifcVersion="IFC4"><applicability minOccurs="0"><entity><name><simpleValue>IFCDOOR</simpleValue></name></entity></applicability><requirements>{facet}</requirements></specification></specifications></ids>"#
    );
    validate(&m, &RuleSet::parse(&xml).unwrap(), &Options::default())
}

#[test]
fn ids_measures_in_a_unit_that_cannot_be_converted_are_errors() {
    // one acre is 4047 m2
    let unit = |kind: &str, name: &str| format!("#3=IFCCONVERSIONBASEDUNIT(#4,.{kind}.,'{name}',#5);\n#4=IFCDIMENSIONALEXPONENTS(2,0,0,0,0,0,0);\n#5=IFCMEASUREWITHUNIT(IFCREAL(1.),#6);\n#6=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);");
    let r = ids_width(&unit("AREAUNIT", "ACRE"), "IFCAREAMEASURE(1.)");
    assert_eq!((r.rules[0].passed, r.rules[0].errors), (1, 0), "{}", r.to_text(5));
    let r = ids_width(&unit("TIMEUNIT", "DAY"), "IFCTIMEMEASURE(1.)");
    assert_eq!((r.rules[0].passed, r.rules[0].errors), (1, 0), "{}", r.to_text(5));
    let r = ids_width(&unit("AREAUNIT", "TATAMI"), "IFCAREAMEASURE(5000.)");
    assert_eq!((r.rules[0].passed, r.rules[0].failed, r.rules[0].errors), (0, 0, 1), "{}", r.to_text(5));
    assert!(r.rules[0].failures[0].message.contains("TATAMI"), "{}", r.rules[0].failures[0].message);
}

#[test]
fn keys_of_the_wrong_type_are_problems() {
    for (key, value) in [("scope", json!(["model"])), ("message", json!(5)), ("name", json!(5)), ("description", json!(["a"])), ("tags", json!(5)), ("tags", json!(["a", 1]))] {
        let mut rule = json!({"check": "true"});
        rule[key] = value.clone();
        let e = problems(json!([rule]));
        assert!(e.contains(key), "{key} = {value}: {e}");
    }
    for (key, value) in [("severity", json!(5)), ("name", json!(5)), ("description", json!({}))] {
        let mut set = json!({"rules": ["true"]});
        set[key] = value.clone();
        let e = problems(set);
        assert!(e.contains(key), "{key} = {value}: {e}");
    }
    // null is the same as leaving the key out
    let set = RuleSet::from_json(&json!({"name": null, "severity": null, "rules": [{"check": null, "formula": "true", "name": null, "tags": null, "scope": null, "enabled": null}]})).unwrap();
    assert_eq!((set.rules.len(), set.rules[0].severity), (1, Severity::Error));
}

#[test]
fn two_names_of_the_same_key_are_a_problem() {
    for (a, b) in [("check", "formula"), ("if", "when"), ("types", "entity"), ("where", "filter"), ("severity", "level"), ("enabled", "active"), ("name", "title")] {
        let mut rule = json!({"check": "true"});
        for key in [a, b] {
            rule[key] = if key == "enabled" || key == "active" { json!(true) } else if key == "severity" || key == "level" { json!("info") } else if key == "where" || key == "filter" { json!("name=x") } else { json!("true") };
        }
        let e = problems(json!([rule]));
        assert!(e.contains(&format!("\"{a}\" and \"{b}\"")), "{a} + {b}: {e}");
    }
}

#[test]
fn a_rule_set_with_too_many_large_patterns_is_refused() {
    let e = problems(json!(vec!["[Name] =~ 'a{25000}'"; 200]));
    assert!(e.contains("too large together"), "{e}");
}

/// On a 1 MiB stack, the size Windows gives the main thread.
#[test]
fn a_long_mixed_chain_is_an_error_not_a_stack_overflow() {
    let check = || {
        let chain = "1||1xor ".repeat(8000) + "1";
        let e = Formula::compile(&chain).unwrap_err();
        assert!(e.message.contains("deeper"), "{}", e.message);
    };
    std::thread::Builder::new().stack_size(1 << 20).spawn(check).unwrap().join().unwrap();
}

#[test]
fn a_table_with_too_many_rules_stops_early() {
    let rows: String = (0..ifcnext_validate::rule::MAX_RULES + 5).map(|i| format!("P,exists,r{i}\n")).collect();
    // the broken last row is never reached
    let e = RuleSet::parse(&format!("Property,Predicate,Rule ID\n{rows}P,no such thing,last\n")).unwrap_err().to_string();
    assert!(e.contains("more than 10000 rules") && !e.contains("no such thing"), "{}", &e[..e.len().min(300)]);
}

#[test]
fn relations_list_each_element_once() {
    let m = model("#1=IFCBUILDINGSTOREY(@,$,'L',$,$,$,$,$,.ELEMENT.,0.);\n#2=IFCDOOR(@,$,'D1',$,$,$,$,$,$,$,$,$,$);\n#3=IFCDOOR(@,$,'D2',$,$,$,$,$,$,$,$,$,$);\n#4=IFCRELCONTAINEDINSPATIALSTRUCTURE(@,$,$,$,(#3,#2,#3),#1);\n#5=IFCRELCONTAINEDINSPATIALSTRUCTURE(@,$,$,$,(#2,#3),#1);\n");
    assert_eq!(value(&m, "text([Storey].[Contains])"), Ok(V::str("D2, D1")));
}

/// Two requirements with the codes of a large classification: their checks and
/// the message made from them are longer than a formula a person writes.
#[test]
fn an_ids_with_a_long_enumeration_is_read() {
    let codes: String = (0..4000).map(|i| format!(r#"<xs:enumeration value="Pr_20_{i:04}"/>"#)).collect();
    let facet = format!(r#"<classification><value><xs:restriction base="xs:string">{codes}</xs:restriction></value></classification>"#);
    let xml = format!(
        r#"<ids xmlns="http://standards.buildingsmart.org/IDS" xmlns:xs="http://www.w3.org/2001/XMLSchema"><info><title>T</title></info><specifications><specification name="S" ifcVersion="IFC4"><applicability minOccurs="0"><entity><name><simpleValue>IFCDOOR</simpleValue></name></entity></applicability><requirements>{facet}</requirements></specification></specifications></ids>"#
    );
    assert!(ids::is_ids(&xml));
    let set = RuleSet::parse(&xml).unwrap_or_else(|e| panic!("{}", e.problems[0].message));
    let r = validate(&common::model(), &set, &Options::default());
    assert_eq!((r.rules[0].failed, r.rules[0].errors), (4, 0));
    assert!(r.rules[0].failures[0].message.contains("a classification must be one of Pr_20_0000"), "{}", &r.rules[0].failures[0].message[..200]);
}
