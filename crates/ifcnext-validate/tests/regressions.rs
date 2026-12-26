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

/// What each predicate asks and shows, in the message of the failure on a door 900 mm wide.
#[test]
fn every_predicate_says_what_it_asks() {
    let m = common::model();
    for (condition, want) in [
        (json!({"property": "Nope", "op": "exists"}), "Nope is required (missing)"),
        (json!({"property": "Name", "op": "not exists"}), "Name must be empty"),
        (json!({"property": "OverallWidth", "op": "greater than", "value": 900, "unit": "mm"}), "OverallWidth must be more than 900 mm (is 900 mm)"),
        (json!({"property": "OverallWidth", "op": "at least", "value": "0.95 m", "tolerance": 0.01}), "OverallWidth must be at least 0.95 m (± 0.01 m) (is 0.9 m)"),
        (json!({"property": "OverallWidth", "op": "less than", "value": 900}), "OverallWidth must be less than 900 (is 900)"),
        (json!({"property": "OverallWidth", "op": "at most", "value": 800}), "OverallWidth must be at most 800 (is 900)"),
        (json!({"property": "OverallWidth", "op": "between", "value": "1..2", "unit": "m"}), "OverallWidth must be between 1 and 2 m (is 0.9 m)"),
        (json!({"property": "OverallWidth", "op": "equals", "value": "800 mm"}), "OverallWidth must be 800 mm (is 900 mm)"),
        (json!({"property": "OverallWidth", "op": "not in list", "value": [900, 800]}), "OverallWidth must not be one of 900, 800 (is 900)"),
        (json!({"property": "Pset_DoorCommon.IsExternal", "op": "equals", "value": "no"}), "Pset_DoorCommon.IsExternal must be no (is true)"),
        (json!({"property": "Name", "op": "in list", "value": "D8; D9"}), "Name must be one of 'D8', 'D9' (is D1)"),
        (json!({"property": "Name", "op": "not contains", "value": "d"}), "Name must not contain 'd' (is D1)"),
        (json!({"property": "Name", "op": "starts with", "value": "W"}), "Name must start with 'W' (is D1)"),
        (json!({"property": "Name", "op": "ends with", "value": "9"}), "Name must end with '9' (is D1)"),
        (json!({"property": "Name", "op": "matches", "value": "W\\d"}), "Name must match W\\d (is D1)"),
        (json!({"property": "Name", "op": "like", "value": "W*"}), "Name must look like W* (is D1)"),
        (json!({"property": "Name", "op": "equals property", "value": "@host.Name"}), "Name must equal @host.Name (is D1)"),
        (json!({"property": "OverallHeight", "op": "unique"}), "OverallHeight must be unique (is 2100)"),
        (json!({"op": "formula", "value": "[OverallWidth] > 900"}), "[OverallWidth] > 900"),
        (json!({"property": "@materials.Name", "op": "equals", "value": "Wood"}), "@materials.Name must be 'Wood'"),
    ] {
        let r = run(&m, json!([{"types": "IfcDoor", "check": condition}]));
        assert_eq!(r.rules[0].failures.first().map(|f| f.message.as_str()), Some(want), "{condition}");
    }
}

#[test]
fn the_problems_of_a_rule_come_in_the_order_of_its_keys() {
    let e = problems(json!([{
        "tags": 5, "enabled": "yes", "message": "}", "check": "1 +", "if": {"property": "A", "op": "at least", "value": "x"}, "where": "nonsense",
        "types": 5, "scope": "model", "severity": "fatal", "name": 5, "id": "A", "chek": 1,
    }]));
    let places: Vec<&str> = e.lines().filter_map(|l| l.strip_prefix("rule A, ")?.split(':').next()).collect();
    assert_eq!(places, ["chek", "name", "severity", "types", "where", "if", "check", "message", "tags", "enabled", "scope"], "{e}");
}

#[test]
fn a_rule_of_a_table_is_reported_once_per_mistake() {
    let e = RuleSet::parse(
        "Rule ID;Severity;Enabled;Logic;Property;Predicate;Value\n\
         A;error;maybe;CHECK;OverallWidth;at least;0,8\n\
         A;info;;AND;OverallWidth;at most;1,2,3\n\
         B;;;WHERE;Class;in list;Door;;extra\n\
         B;;;WHERE;Class;in list;Door, IfcWall\n\
         ;;;AND;;;5\n\
         C;;;WHERE;Class;equals;'IfcDoor'\n\
         A;;;CHECK;Class;equals;IfcDoor\n",
    )
    .unwrap_err()
    .to_string();
    let want = "rule A, row 2, Enabled: \"maybe\": use true or false\n\
        rule A, row 3, Severity: \"info\" differs from \"error\" above in the same rule: give it once, on the rule's first row\n\
        rule A, row 3, Value: at most needs a number, not \"1,2,3\" (write the decimal mark as a point: 0.8)\n\
        row 4: 9 cells, the header has 7: a value right of the last column (a comma in a value? put the value in quotes)\n\
        rule B, row 5, Value: \"Door\" is not an IFC class name (IfcDoor, IfcWall*, ...) (did you mean \"IfcDoor\"?)\n\
        rule B, row 6: the row has no Property and no Predicate: fill them in (Property: OverallWidth, Predicate: at least)\n\
        rule A, row 8, Rule ID: this rule id is used above: the rows of a rule follow one another (or leave the Rule ID empty to continue the rule above)\n\
        rule A, row 8, Logic: the class chooses the elements: make this row a WHERE row (CHECK Class ... is not a check)\n\
        rule C, row 7: the rule has no CHECK row: add one (CHECK, OverallWidth, at least, 813, mm)";
    assert_eq!(e, want);
}

#[test]
fn ids_values_of_every_measure_are_compared_in_si_units() {
    // the property at least 4000 in SI units
    let passes = |unit: &str, value: &str| {
        let r = ids_width(unit, value);
        assert_eq!(r.rules[0].errors, 0, "{}", r.to_text(5));
        r.rules[0].passed == 1
    };
    let si = |kind: &str, prefix: &str, name: &str| format!("#3=IFCSIUNIT(*,.{kind}.,{prefix},.{name}.);\n#6=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);");
    for (kind, name, measure) in [
        ("POWERUNIT", "WATT", "IFCPOWERMEASURE"),
        ("PRESSUREUNIT", "PASCAL", "IFCPRESSUREMEASURE"),
        ("FORCEUNIT", "NEWTON", "IFCFORCEMEASURE"),
        ("ENERGYUNIT", "JOULE", "IFCENERGYMEASURE"),
        ("FREQUENCYUNIT", "HERTZ", "IFCFREQUENCYMEASURE"),
        ("ELECTRICVOLTAGEUNIT", "VOLT", "IFCELECTRICVOLTAGEMEASURE"),
    ] {
        assert!(passes(&si(kind, ".KILO.", name), &format!("{measure}(5.)")), "5000 {name}");
        assert!(!passes(&si(kind, ".KILO.", name), &format!("{measure}(3.)")), "3000 {name}");
        assert!(!passes(&si(kind, "$", name), &format!("{measure}(5.)")), "5 {name}");
        assert!(!passes(&si(kind, ".MILLI.", name), &format!("{measure}(5000.)")), "5 {name}");
    }
    // °C to kelvin: an offset, not a factor
    let celsius = si("THERMODYNAMICTEMPERATUREUNIT", "$", "DEGREE_CELSIUS");
    assert!(passes(&celsius, "IFCTHERMODYNAMICTEMPERATUREMEASURE(3726.9)") && !passes(&celsius, "IFCTHERMODYNAMICTEMPERATUREMEASURE(3726.8)"), "4000 K is 3726.85 °C");
    // a derived unit: kN/m
    let per_metre = "#3=IFCDERIVEDUNIT((#11,#12),.LINEARFORCEUNIT.,$);\n#11=IFCDERIVEDUNITELEMENT(#13,1);\n#12=IFCDERIVEDUNITELEMENT(#14,-1);\n#13=IFCSIUNIT(*,.FORCEUNIT.,.KILO.,.NEWTON.);\n#14=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#6=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);";
    assert!(passes(per_metre, "IFCLINEARFORCEMEASURE(5.)") && !passes(per_metre, "IFCLINEARFORCEMEASURE(3.)"));
    // a unit only the file defines: psi
    let psi = "#3=IFCCONVERSIONBASEDUNIT($,.PRESSUREUNIT.,'PSI',#11);\n#11=IFCMEASUREWITHUNIT(IFCPRESSUREMEASURE(6894.757),#12);\n#12=IFCSIUNIT(*,.PRESSUREUNIT.,$,.PASCAL.);\n#6=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);";
    assert!(passes(psi, "IFCPRESSUREMEASURE(1.)") && !passes(psi, "IFCPRESSUREMEASURE(0.5)"));
    // no such unit in the project: taken as SI
    assert!(passes("#3=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#6=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);", "IFCPOWERMEASURE(5000.)"));
    // the failure says both units
    let r = ids_width(&si("POWERUNIT", ".KILO.", "WATT"), "IFCPOWERMEASURE(3.)");
    assert_eq!(r.rules[0].failures[0].message, "Set.Size (IFCPOWERMEASURE) must be >= 4000 W (is 3 kW)");
}

#[test]
fn ids_angles_in_degrees_keep_all_their_digits() {
    // files round the size of a degree; 230000 degrees are 4014.26 rad
    let degree = |size: &str| format!("#3=IFCCONVERSIONBASEDUNIT($,.PLANEANGLEUNIT.,'DEGREE',#11);\n#11=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE({size}),#12);\n#12=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n#6=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);");
    // 4000 rad are 229183.118 degrees
    for size in ["0.0174532925199433", "0.01745"] {
        let r = |x: &str| ids_width(&degree(size), &format!("IFCPLANEANGLEMEASURE({x})")).rules[0].passed;
        assert_eq!((r("229183.12"), r("229183.")), (1, 0), "{size}");
    }
}

/// Door #1 with one property (or quantity) in a model in millimetres and square metres;
/// #20 to #27 are units a property may name.
fn door_in_mm(property: &str) -> Model {
    let set = if property.starts_with("IFCQUANTITY") { "IFCELEMENTQUANTITY(@,$,'Set',$,$,(#2))" } else { "IFCPROPERTYSET(@,$,'Set',$,(#2))" };
    model(&format!(
        "#1=IFCDOOR(@,$,'D1',$,$,$,$,'T1',2100.,900.,$,$,$);\n#2={property};\n#3={set};\n#4=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#1),#3);\n\
         #10=IFCPROJECT(@,$,'P',$,$,$,$,$,#11);\n#11=IFCUNITASSIGNMENT((#12,#13));\n#12=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#13=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);\n\
         #20=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#21=IFCCONVERSIONBASEDUNIT($,.LENGTHUNIT.,'FOOT',#22);\n#22=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(0.3048),#20);\n#23=IFCSIUNIT(*,.AREAUNIT.,.MILLI.,.SQUARE_METRE.);\n\
         #24=IFCSIUNIT(*,.POWERUNIT.,.KILO.,.WATT.);\n#25=IFCCONTEXTDEPENDENTUNIT($,.LENGTHUNIT.,'SHAKU');\n"
    ))
}

#[test]
fn a_property_with_its_own_unit_is_read_in_the_units_of_the_project() {
    let num = |property: &str| match value(&door_in_mm(property), "[Set.P]") {
        Ok(V::Num(x)) => x,
        other => panic!("{property}: {other:?}"),
    };
    assert_eq!(num("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(2.3),#20)"), 2300.0);
    assert_eq!(num("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(3000.),$)"), 3000.0);
    assert_eq!(num("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(3000.),#12)"), 3000.0);
    assert!((num("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(10.),#21)") - 3048.0).abs() < 1e-9);
    assert_eq!(num("IFCQUANTITYLENGTH('P',$,#20,3.,$)"), 3000.0);
    assert_eq!(num("IFCQUANTITYAREA('P',$,#23,2500000.,$)"), 2.5);
    assert_eq!(num("IFCPROPERTYSINGLEVALUE('P',$,IFCPOWERMEASURE(1.5),#24)"), 1500.0, "the project has no unit of power: SI");
    assert_eq!(num("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(4.),#25)"), 4.0, "nobody knows how long a unit is: as it is");
    let list = |v: &[f64]| Ok(V::list(v.iter().map(|x| V::Num(*x)).collect()));
    assert_eq!(value(&door_in_mm("IFCPROPERTYLISTVALUE('P',$,(IFCLENGTHMEASURE(1.),IFCLENGTHMEASURE(2.)),#20)"), "[Set.P]"), list(&[1000.0, 2000.0]));
    assert_eq!(value(&door_in_mm("IFCPROPERTYBOUNDEDVALUE('P',$,IFCLENGTHMEASURE(2.),IFCLENGTHMEASURE(1.),#20,$)"), "[Set.P]"), list(&[1000.0, 2000.0]));

    assert_eq!(value(&door_in_mm("IFCPROPERTYBOUNDEDVALUE('P',$,IFCLENGTHMEASURE(3.),IFCLENGTHMEASURE(1.),#20,IFCLENGTHMEASURE(2.))"), "[Set.P]"), list(&[1000.0, 3000.0, 2000.0]));

    // a check with a unit, and convert()
    let m = door_in_mm("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(3.),#20)");
    let r = run(&m, json!([{"types": "IfcDoor", "check": {"property": "Set.P", "op": "at least", "value": 2.5, "unit": "m"}}]));
    assert_eq!(r.rules[0].passed, 1, "{}", r.to_text(5));
    assert_eq!(value(&m, "convert([Set.P], 'm')"), Ok(V::Num(3.0)));
}

#[test]
fn ids_reads_a_property_in_its_own_unit() {
    // the length is 3 m
    let check = |property: &str| {
        let xml = r#"<ids xmlns="http://standards.buildingsmart.org/IDS" xmlns:xs="http://www.w3.org/2001/XMLSchema"><info><title>T</title></info><specifications><specification name="S" ifcVersion="IFC4"><applicability minOccurs="0"><entity><name><simpleValue>IFCDOOR</simpleValue></name></entity></applicability><requirements><property dataType="IFCLENGTHMEASURE"><propertySet><simpleValue>Set</simpleValue></propertySet><baseName><simpleValue>P</simpleValue></baseName><value><simpleValue>3</simpleValue></value></property></requirements></specification></specifications></ids>"#;
        let r = validate(&door_in_mm(property), &RuleSet::parse(xml).unwrap(), &Options::default());
        (r.rules[0].passed, r.rules[0].errors, r.rules[0].failures.first().map(|f| f.message.clone()).unwrap_or_default())
    };
    let pass = (1, 0, String::new());
    assert_eq!(check("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(3.),#20)"), pass);
    assert_eq!(check("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(3000.),$)"), pass);
    assert_eq!(check("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(9.84251968503937),#21)"), pass);
    assert_eq!(check("IFCQUANTITYLENGTH('P',$,#20,3.,$)"), pass);
    assert_eq!(check("IFCPROPERTYLISTVALUE('P',$,(IFCLENGTHMEASURE(1.),IFCLENGTHMEASURE(3.)),#20)"), pass);
    assert_eq!(check("IFCPROPERTYBOUNDEDVALUE('P',$,IFCLENGTHMEASURE(3.),IFCLENGTHMEASURE(1.),#20,$)"), pass);
    assert_eq!(check("IFCPROPERTYTABLEVALUE('P',$,(IFCREAL(1.)),(IFCLENGTHMEASURE(3.)),$,$,#20,$)"), pass);
    // the unit of an enumerated value is that of its enumeration
    assert_eq!(check("IFCPROPERTYENUMERATEDVALUE('P',$,(IFCLENGTHMEASURE(3.)),#900);\n#900=IFCPROPERTYENUMERATION('Lengths',(IFCLENGTHMEASURE(1.),IFCLENGTHMEASURE(3.)),#20)"), pass);
    let (passed, errors, message) = check("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(3000.),#20)");
    assert_eq!((passed, errors, message.as_str()), (0, 0, "Set.P (IFCLENGTHMEASURE) must be '3' (is 3000 m)"), "3 km is not 3 m");
    let (passed, errors, message) = check("IFCPROPERTYSINGLEVALUE('P',$,IFCLENGTHMEASURE(3.),#25)");
    assert_eq!((passed, errors), (0, 1), "{message}");
}

#[test]
fn the_set_point_of_a_bounded_value_is_read() {
    let bounded = |values: &str| {
        model(&format!("#1=IFCDOOR(@,$,'D1',$,$,$,$,'T1',2100.,900.,$,$,$);\n#2=IFCPROPERTYBOUNDEDVALUE('Range',$,{values});\n#3=IFCPROPERTYSET(@,$,'Set',$,(#2));\n#4=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#1),#3);\n"))
    };
    let list = |v: &[Option<f64>]| Ok(V::list(v.iter().map(|x| x.map_or(V::Null, V::Num)).collect()));
    assert_eq!(value(&bounded("IFCREAL(3.),IFCREAL(1.),$,IFCREAL(2.)"), "[Set.Range]"), list(&[Some(1.0), Some(3.0), Some(2.0)]));
    assert_eq!(value(&bounded("IFCREAL(3.),IFCREAL(1.),$,$"), "[Set.Range]"), list(&[Some(1.0), Some(3.0)]));
    // IFC2X3: no such attribute
    assert_eq!(value(&bounded("IFCREAL(3.),IFCREAL(1.),$"), "[Set.Range]"), list(&[Some(1.0), Some(3.0)]));
}

/// `convert(x, 'kg')` went by the name of the project's unit: a US ton of 907 kg counted as
/// 1000 kg, and a unit with a name of its own (`US_FT`, `Mg`) was an error.
#[test]
fn convert_goes_by_the_definition_of_the_unit() {
    let model = |unit: &str| {
        let text = format!(
            "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1=IFCPROJECT('0000000000000000000001',$,'p',$,$,$,$,$,#2);\n#2=IFCUNITASSIGNMENT((#9));\n\
             #3=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);\n#4=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#5=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n{unit}\n\
             #10=IFCDOOR('0000000000000000000010',$,'D',$,$,$,$,$,$,$,$,$,$);\nENDSEC;\nEND-ISO-10303-21;\n"
        );
        Model::from_bytes(text.into_bytes()).unwrap()
    };
    let based = |kind: &str, name: &str, value: &str, base: u32| format!("#8=IFCMEASUREWITHUNIT({value},#{base});\n#9=IFCCONVERSIONBASEDUNIT($,.{kind}.,'{name}',#8);");
    let cases = [
        (based("MASSUNIT", "TON", "IFCMASSMEASURE(907.18474)", 3), "convert(2, 'kg')", 1814.36948),
        (based("MASSUNIT", "TON", "IFCMASSMEASURE(1000.)", 3), "convert(2, 'kg')", 2000.0),
        ("#9=IFCSIUNIT(*,.MASSUNIT.,.MEGA.,.GRAM.);".into(), "convert(2, 'kg')", 2000.0),
        (based("LENGTHUNIT", "US_FT", "IFCLENGTHMEASURE(0.3048)", 4), "convert(10, 'm')", 3.048),
        // the name has more digits than the file
        (based("PLANEANGLEUNIT", "DEGREE", "IFCPLANEANGLEMEASURE(0.01745)", 5), "convert(180, 'rad')", std::f64::consts::PI),
        // no unit in the project: SI
        (based("LENGTHUNIT", "US_FT", "IFCLENGTHMEASURE(0.3048)", 4), "convert(2, 'g')", 2000.0),
        // both units given: the project's does not matter
        (based("MASSUNIT", "TON", "IFCMASSMEASURE(907.18474)", 3), "convert(2, 't', 'kg')", 2000.0),
    ];
    for (unit, formula, want) in cases {
        match value(&model(&unit), formula) {
            Ok(V::Num(x)) => assert!((x / want - 1.0).abs() < 1e-12, "{formula} with {unit}: {x}, not {want}"),
            other => panic!("{formula} with {unit}: {other:?}"),
        }
    }
}
