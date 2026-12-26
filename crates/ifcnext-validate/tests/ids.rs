//! IDS import: specifications as rules, on the model of `common`.

mod common;

use ifcnext_validate::{ids, validate, Options, Report, RuleReport, RuleSet};

fn doc(specs: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ids xmlns="http://standards.buildingsmart.org/IDS" xmlns:xs="http://www.w3.org/2001/XMLSchema">
  <info><title>Test IDS</title></info>
  <specifications>{specs}</specifications>
</ids>"#
    )
}

fn spec(app: &str, req: &str) -> String {
    format!(r#"<specification name="S" ifcVersion="IFC4" identifier="S1"><applicability minOccurs="0" maxOccurs="unbounded">{app}</applicability><requirements>{req}</requirements></specification>"#)
}

fn run(xml: &str) -> Report {
    let set = RuleSet::parse(xml).unwrap_or_else(|e| panic!("{e}\n{}", ids::to_json(xml).map(|j| j.to_string()).unwrap_or_default()));
    validate(&common::model(), &set, &Options::default())
}

fn rule(app: &str, req: &str) -> RuleReport {
    run(&doc(&spec(app, req))).rules.remove(0)
}

/// `(applicable, passed, failed + missing)`.
fn counts(r: &RuleReport) -> (usize, usize, usize) {
    (r.applicable, r.passed, r.failed + r.missing)
}

fn names(r: &RuleReport) -> Vec<String> {
    let mut v: Vec<String> = r.failures.iter().map(|f| f.name.clone().unwrap_or_default()).collect();
    v.sort();
    v
}

const DOOR: &str = "<entity><name><simpleValue>IFCDOOR</simpleValue></name></entity>";
const WALL: &str = "<entity><name><simpleValue>IFCWALL</simpleValue></name></entity>";

#[test]
fn recognised_and_named() {
    let xml = doc(&spec(DOOR, ""));
    assert!(ids::is_ids(&xml));
    assert!(!ids::is_ids("[Name] < 'x'"));
    let set = RuleSet::parse(&xml).unwrap();
    assert_eq!(set.name, "Test IDS");
    assert_eq!(set.rules[0].id, "S1");
    // no requirements: every door passes
    assert_eq!(counts(&run(&xml).rules[0]), (4, 4, 0));
}

#[test]
fn attribute_facet() {
    let tag = |card: &str, value: &str| rule(DOOR, &format!(r#"<attribute cardinality="{card}"><name><simpleValue>Tag</simpleValue></name>{value}</attribute>"#));
    let r = tag("required", "");
    assert_eq!(counts(&r), (4, 3, 1));
    assert_eq!(names(&r), ["D4"]);
    let r = tag("required", "<value><simpleValue>D-001</simpleValue></value>");
    assert_eq!(names(&r), ["D2", "D4"]);
    let r = tag("optional", "<value><simpleValue>D-001</simpleValue></value>");
    assert_eq!(names(&r), ["D2"], "an optional value may be missing");
    let r = tag("prohibited", "");
    assert_eq!(names(&r), ["D1", "D2", "D3"]);
    // a pattern, as XSD reads it: the whole value
    let r = tag("required", r#"<value><xs:restriction base="xs:string"><xs:pattern value="D-00[12]"/></xs:restriction></value>"#);
    assert_eq!(names(&r), ["D4"]);
    let r = tag("required", r#"<value><xs:restriction base="xs:string"><xs:pattern value="D-0"/></xs:restriction></value>"#);
    assert_eq!(names(&r), ["D1", "D2", "D3", "D4"], "patterns are anchored");
    // numbers with bounds; an attribute name is never a property
    let w = |lo: &str| rule(DOOR, &format!(r#"<attribute><name><simpleValue>OverallWidth</simpleValue></name><value><xs:restriction base="xs:double"><xs:minInclusive value="{lo}"/></xs:restriction></value></attribute>"#));
    assert_eq!(names(&w("0.9")), ["D2"]);
    assert_eq!(names(&w("1")), ["D1", "D2", "D4"]);
    // failures say what was required and what the element has, in SI units
    let r = w("0.95");
    let msg: Vec<&str> = r.failures.iter().map(|f| f.message.as_str()).collect();
    assert!(msg.contains(&"attribute OverallWidth must be >= 0.95 m (is 0.9 m)"), "{msg:?}");
    assert_eq!(tag("required", "").failures[0].message, "attribute Tag is required (missing)");
    let r = rule(DOOR, "<attribute><name><simpleValue>OverallWidth</simpleValue></name><value><simpleValue>0.9</simpleValue></value></attribute>");
    assert_eq!(names(&r), ["D2", "D3"]);
    let r = rule(DOOR, r#"<attribute><name><simpleValue>Name</simpleValue></name><value><xs:restriction><xs:enumeration value="D1"/><xs:enumeration value="D3"/></xs:restriction></value></attribute>"#);
    assert_eq!(names(&r), ["D2", "D4"]);
    let r = rule(DOOR, r#"<attribute><name><simpleValue>Name</simpleValue></name><value><xs:restriction><xs:minLength value="3"/></xs:restriction></value></attribute>"#);
    assert_eq!(counts(&r), (4, 0, 4));
}

#[test]
fn property_facet() {
    let p = |set: &str, name: &str, card: &str, value: &str| {
        rule(WALL, &format!(r#"<property cardinality="{card}" dataType="IFCLABEL"><propertySet><simpleValue>{set}</simpleValue></propertySet><baseName><simpleValue>{name}</simpleValue></baseName>{value}</property>"#))
    };
    assert_eq!(names(&p("Pset_WallCommon", "FireRating", "required", "")), ["W2", "W3"], "W2's rating is blank");
    assert_eq!(names(&p("Pset_WallCommon", "FireRating", "required", "<value><simpleValue>EI60</simpleValue></value>")), ["W2", "W3"]);
    assert_eq!(names(&p("Pset_WallCommon", "FireRating", "required", "<value><simpleValue>EI90</simpleValue></value>")), ["W1", "W2", "W3"]);
    assert_eq!(names(&p("Pset_WallCommon", "FireRating", "optional", "<value><simpleValue>EI90</simpleValue></value>")), ["W1"]);
    // IsExternal is an IfcBoolean: as a label it is not there
    let b = |card: &str, ty: &str, value: &str| {
        rule(WALL, &format!(r#"<property cardinality="{card}" dataType="{ty}"><propertySet><simpleValue>Pset_WallCommon</simpleValue></propertySet><baseName><simpleValue>IsExternal</simpleValue></baseName>{value}</property>"#))
    };
    assert_eq!(names(&b("required", "IFCBOOLEAN", "<value><simpleValue>true</simpleValue></value>")), ["W2", "W3"]);
    let pattern = |p: &str| format!(r#"<value><xs:restriction base="xs:boolean"><xs:pattern value="{p}"/></xs:restriction></value>"#);
    assert_eq!(names(&b("optional", "IFCBOOLEAN", &pattern("true|false"))), Vec::<String>::new());
    assert_eq!(names(&b("optional", "IFCBOOLEAN", &pattern("f.*"))), ["W1"]);
    assert_eq!(names(&b("required", "IFCLABEL", "")), ["W1", "W2", "W3"]);
    assert_eq!(names(&b("prohibited", "IFCBOOLEAN", "")), ["W1"]);
    assert_eq!(names(&p("Pset_WallCommon", "IsExternal", "prohibited", "")), Vec::<String>::new(), "no IsExternal label");
    // names as patterns: every property they match must pass
    let r = rule(WALL, r#"<property><propertySet><xs:restriction><xs:pattern value="Pset_.*"/></xs:restriction></propertySet><baseName><xs:restriction><xs:enumeration value="FireRating"/><xs:enumeration value="Mark"/></xs:restriction></baseName><value><xs:restriction><xs:pattern value="EI.*"/></xs:restriction></value></property>"#);
    assert_eq!(names(&r), ["W2", "W3"]);
    // a property of the type object counts for its occurrences
    let r = rule(DOOR, "<property><propertySet><simpleValue>Identity Data</simpleValue></propertySet><baseName><simpleValue>Type Mark</simpleValue></baseName></property>");
    assert_eq!(names(&r), ["D4"]);
    // numbers within a tolerance; a set whose name has a dot
    let r = rule(DOOR, r#"<property dataType="IFCLENGTHMEASURE"><propertySet><simpleValue>Dims.v2</simpleValue></propertySet><baseName><simpleValue>Width</simpleValue></baseName><value><simpleValue>0.9000001</simpleValue></value></property>"#);
    assert_eq!(names(&r), ["D2", "D3", "D4"]);
    let r = rule(DOOR, r#"<property dataType="IFCTHERMALTRANSMITTANCEMEASURE"><propertySet><simpleValue>Pset_DoorCommon</simpleValue></propertySet><baseName><simpleValue>ThermalTransmittance</simpleValue></baseName><value><xs:restriction base="xs:double"><xs:maxExclusive value="2"/></xs:restriction></value></property>"#);
    assert_eq!(names(&r), ["D1", "D2", "D3", "D4"]);
}

/// The IDS schema allows notes in a restriction, on it and on its values.
#[test]
fn annotations_in_a_restriction() {
    let note = "<xs:annotation><xs:documentation>why</xs:documentation></xs:annotation>";
    let value = format!(r#"<value><xs:restriction base="xs:string">{note}<xs:enumeration value="T1">{note}</xs:enumeration></xs:restriction></value>"#);
    let tag = |value: &str| counts(&rule(DOOR, &format!("<attribute><name><simpleValue>Tag</simpleValue></name>{value}</attribute>")));
    assert_eq!(tag(&value), tag(&value.replace(note, "")));
}

/// Bounds on what IFC holds as text: dates, times and durations.
#[test]
fn bounds_on_dates_times_and_durations() {
    let data = "\
#1=IFCBUILDINGELEMENTPROXY(@,$,'A',$,$,$,$,$,$);
#2=IFCPROPERTYSET(@,$,'Handover',$,(#3,#4,#5,#6));
#3=IFCPROPERTYSINGLEVALUE('Day',$,IFCDATE('2024-06-30'),$);
#4=IFCPROPERTYSINGLEVALUE('At',$,IFCDATETIME('2024-06-30T18:00:00'),$);
#5=IFCPROPERTYSINGLEVALUE('Opens',$,IFCTIME('07:30:00'),$);
#6=IFCPROPERTYSINGLEVALUE('Warranty',$,IFCDURATION('P2Y'),$);
#7=IFCRELDEFINESBYPROPERTIES(@,$,$,$,(#1),#2);
";
    let model = ifcnext::Model::from_bytes(common::step(data).into_bytes()).unwrap();
    let set = |name: &str, ty: &str, base: &str, bound: &str| {
        let value = format!(r#"<value><xs:restriction base="xs:{base}">{bound}</xs:restriction></value>"#);
        let property = format!(r#"<property dataType="{ty}"><propertySet><simpleValue>Handover</simpleValue></propertySet><baseName><simpleValue>{name}</simpleValue></baseName>{value}</property>"#);
        RuleSet::parse(&doc(&spec("<entity><name><simpleValue>IFCBUILDINGELEMENTPROXY</simpleValue></name></entity>", &property)))
    };
    let cases = [
        ("Day", "IFCDATE", "date", r#"<xs:minInclusive value="2024-06-30"/>"#, true),
        ("Day", "IFCDATE", "date", r#"<xs:minExclusive value="2024-06-30"/>"#, false),
        ("Day", "IFCDATE", "date", r#"<xs:minInclusive value="2024-01-01"/><xs:maxExclusive value="2024-06-01"/>"#, false),
        ("At", "IFCDATETIME", "dateTime", r#"<xs:maxInclusive value="2024-06-30T18:00:00"/>"#, true),
        ("At", "IFCDATETIME", "dateTime", r#"<xs:maxInclusive value="2024-06-30T17:59:59"/>"#, false),
        ("Opens", "IFCTIME", "time", r#"<xs:minInclusive value="07:00:00"/><xs:maxInclusive value="08:00:00"/>"#, true),
        ("Opens", "IFCTIME", "time", r#"<xs:minInclusive value="08:00:00"/>"#, false),
        ("Warranty", "IFCDURATION", "duration", r#"<xs:minInclusive value="P18M"/>"#, true),
        ("Warranty", "IFCDURATION", "duration", r#"<xs:minInclusive value="P5Y"/>"#, false),
    ];
    for (name, ty, base, bound, passes) in cases {
        let report = validate(&model, &set(name, ty, base, bound).unwrap(), &Options::default());
        assert_eq!(report.ok(), passes, "{name} {bound}: {}", report.to_text(3));
    }
    for (name, ty, base, bound, why) in [
        ("Day", "IFCDATE", "date", r#"<xs:minInclusive value="31.12.2024"/>"#, "is not a date (write 2024-12-31)"),
        ("Day", "IFCREAL", "date", r#"<xs:minInclusive value="2024-12-31"/>"#, "not a range of xs:date"),
        ("Day", "IFCREAL", "double", r#"<xs:minInclusive value="2024-12-31"/>"#, "is not a number"),
        // no text is both: every element would fail
        ("At", "IFCDATETIME", "date", r#"<xs:minInclusive value="2024-01-01"/>"#, "IFCDATETIME must be a date and time (write 2024-12-31T18:30:00), not a range of xs:date"),
        ("Day", "IFCDATE", "dateTime", r#"<xs:minInclusive value="2024-01-01T00:00:00"/>"#, "IFCDATE must be a date (write 2024-12-31), not a range of xs:dateTime"),
        ("Day", "IFCDATE", "integer", r#"<xs:minInclusive value="2024"/>"#, "not a range of xs:integer"),
    ] {
        let error = set(name, ty, base, bound).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
    }
    // the same for attributes, with a class and without
    for class in ["<entity><name><simpleValue>IFCWORKSCHEDULE</simpleValue></name></entity>", ""] {
        let start = |base: &str, bound: &str| {
            let value = format!(r#"<value><xs:restriction base="xs:{base}"><xs:minInclusive value="{bound}"/></xs:restriction></value>"#);
            RuleSet::parse(&doc(&spec(class, &format!("<attribute><name><simpleValue>StartTime</simpleValue></name>{value}</attribute>"))))
        };
        assert!(start("dateTime", "2024-01-01T00:00:00").is_ok());
        assert!(start("date", "2024-01-01").unwrap_err().to_string().contains("not a range of xs:date"));
    }
}

#[test]
fn applicability_filters() {
    // only doors with a Pset_DoorCommon: D1
    let app = format!("{DOOR}<property><propertySet><simpleValue>Pset_DoorCommon</simpleValue></propertySet><baseName><simpleValue>IsExternal</simpleValue></baseName><value><simpleValue>true</simpleValue></value></property>");
    let r = rule(&app, "<attribute><name><simpleValue>Tag</simpleValue></name></attribute>");
    assert_eq!(counts(&r), (1, 1, 0));
    // several entity names, and a predefined type
    let r = rule(r#"<entity><name><xs:restriction><xs:enumeration value="IFCDOOR"/><xs:enumeration value="IFCWALL"/></xs:restriction></name></entity>"#, "");
    assert_eq!(r.applicable, 7);
    let r = rule("<entity><name><simpleValue>IFCDISTRIBUTIONSYSTEM</simpleValue></name><predefinedType><simpleValue>SUPPLYAIR</simpleValue></predefinedType></entity>", "");
    assert_eq!(r.applicable, 1);
    // an occurrence without its own predefined type takes its type's
    let r = rule("<entity><name><simpleValue>IFCDOOR</simpleValue></name><predefinedType><simpleValue>DOOR</simpleValue></predefinedType></entity>", "");
    assert_eq!(r.applicable, 3, "D1-D3 have the type, D4 none");
}

#[test]
fn classification_material_part_of() {
    let r = rule(DOOR, "<classification><value><simpleValue>Pr_20_93</simpleValue></value><system><simpleValue>Uniclass</simpleValue></system></classification>");
    assert_eq!(names(&r), ["D4"], "from the type");
    let r = rule(DOOR, "<classification><system><simpleValue>OmniClass</simpleValue></system></classification>");
    assert_eq!(counts(&r), (4, 0, 4));
    let r = rule(WALL, "<material><value><simpleValue>Insulation</simpleValue></value></material>");
    assert_eq!(names(&r), ["W2", "W3"]);
    let r = rule(WALL, "<material/>");
    assert_eq!(names(&r), ["W2", "W3"]);
    let r = rule(WALL, r#"<material cardinality="prohibited"/>"#);
    assert_eq!(names(&r), ["W1"]);
    // optional with a value: no material passes, a material must match
    let r = rule(WALL, r#"<material cardinality="optional"><value><simpleValue>Insulation</simpleValue></value></material>"#);
    assert_eq!(counts(&r), (3, 3, 0));
    let r = rule(WALL, r#"<material cardinality="optional"><value><simpleValue>Steel</simpleValue></value></material>"#);
    assert_eq!(names(&r), ["W1"]);
    let r = rule(DOOR, r#"<classification cardinality="optional"><system><simpleValue>Uniclass</simpleValue></system></classification>"#);
    assert_eq!(counts(&r), (4, 4, 0));
    let r = rule(DOOR, r#"<partOf relation="IFCRELCONTAINEDINSPATIALSTRUCTURE"><entity><name><simpleValue>IFCBUILDINGSTOREY</simpleValue></name></entity></partOf>"#);
    assert_eq!(counts(&r), (4, 4, 0));
    let r = rule(DOOR, r#"<partOf relation="IFCRELFILLSELEMENT"><entity><name><simpleValue>IFCWALL</simpleValue></name></entity></partOf>"#);
    assert_eq!(names(&r), ["D3", "D4"]);
    let r = rule("<entity><name><simpleValue>IFCDUCTSEGMENT</simpleValue></name></entity>", r#"<partOf relation="IFCRELASSIGNSTOGROUP"><entity><name><simpleValue>IFCDISTRIBUTIONSYSTEM</simpleValue></name></entity></partOf>"#);
    assert_eq!(names(&r), ["Duct2"]);
    let r = rule("<entity><name><simpleValue>IFCSPACE</simpleValue></name></entity>", r#"<partOf relation="IFCRELAGGREGATES"><entity><name><simpleValue>IFCBUILDINGSTOREY</simpleValue></name></entity></partOf>"#);
    assert_eq!(counts(&r), (1, 1, 0));
}

/// A relation given is the only one followed: a chair contained in a space is
/// not contained in the storey the space is part of, and a panel not in the
/// storey that contains its curtain wall.
#[test]
fn containment_follows_no_other_relation() {
    let data = "\
#1=IFCBUILDINGSTOREY('1aS3BCk291UvhgP2a6eflL',$,'L1',$,$,$,$,$,$,$);
#2=IFCSPACE('2aS3BCk291UvhgP2a6eflL',$,'R1',$,$,$,$,$,$,$,$);
#3=IFCFURNITURE('3aS3BCk291UvhgP2a6eflL',$,'chair',$,$,$,$,$,$);
#4=IFCCURTAINWALL('4aS3BCk291UvhgP2a6eflL',$,'CW',$,$,$,$,$,$);
#5=IFCPLATE('5aS3BCk291UvhgP2a6eflL',$,'panel',$,$,$,$,$,$);
#6=IFCRELAGGREGATES('6aS3BCk291UvhgP2a6eflL',$,$,$,#1,(#2));
#7=IFCRELAGGREGATES('7aS3BCk291UvhgP2a6eflL',$,$,$,#4,(#5));
#8=IFCRELCONTAINEDINSPATIALSTRUCTURE('8aS3BCk291UvhgP2a6eflL',$,$,$,(#3),#2);
#9=IFCRELCONTAINEDINSPATIALSTRUCTURE('9aS3BCk291UvhgP2a6eflL',$,$,$,(#4),#1);
";
    let model = ifcnext::Model::from_bytes(common::step(data).into_bytes()).unwrap();
    let passes = |class: &str, relation: &str, whole: &str| {
        let entity = |c: &str| format!("<entity><name><simpleValue>{c}</simpleValue></name></entity>");
        let xml = doc(&spec(&entity(class), &format!("<partOf {relation}>{}</partOf>", entity(whole))));
        let report = validate(&model, &RuleSet::parse(&xml).unwrap(), &Options::default());
        assert_eq!(report.rules[0].applicable, 1);
        report.rules[0].passed == 1
    };
    let contained = r#"relation="IFCRELCONTAINEDINSPATIALSTRUCTURE""#;
    assert!(passes("IFCFURNITURE", contained, "IFCSPACE"));
    assert!(passes("IFCCURTAINWALL", contained, "IFCBUILDINGSTOREY"));
    for class in ["IFCFURNITURE", "IFCSPACE", "IFCPLATE"] {
        assert!(!passes(class, contained, "IFCBUILDINGSTOREY"), "{class}");
        assert!(passes(class, "", "IFCBUILDINGSTOREY"), "{class}: every relation");
    }
}

#[test]
fn specification_cardinality() {
    let s = |min: &str, max: &str, ent: &str| {
        let xml = doc(&format!(r#"<specification name="S" ifcVersion="IFC4" identifier="S1"><applicability minOccurs="{min}" maxOccurs="{max}"><entity><name><simpleValue>{ent}</simpleValue></name></entity></applicability><requirements/></specification>"#));
        let r = run(&xml);
        (r.rules.len(), r.rules.last().unwrap().failed)
    };
    assert_eq!(s("0", "unbounded", "IFCDOOR"), (1, 0));
    assert_eq!(s("1", "unbounded", "IFCDOOR"), (2, 0));
    assert_eq!(s("1", "unbounded", "IFCBEAM"), (2, 1), "a required specification nothing matches fails");
    assert_eq!(s("0", "0", "IFCDOOR"), (2, 1), "a prohibited specification something matches fails");
    assert_eq!(s("0", "0", "IFCBEAM"), (2, 0));
}

#[test]
fn errors_name_the_specification() {
    for (xml, part) in [
        ("<notids/>", "not <ids>"),
        ("<ids", "not an IDS file"),
        (&doc("") as &str, "no <specification>"),
        (&doc(&spec(DOOR, "<attribute><name><xs:restriction><xs:pattern value='T[.*'/></xs:restriction></name></attribute>")), "not a valid regular expression"),
        (&doc(&spec("<entity><name><simpleValue>IfcDoor</simpleValue></name></entity>", "")), "upper case, IFCDOOR"),
        (&doc(&spec("<entity><name><simpleValue>IFCDOR</simpleValue></name></entity>", "")), "did you mean IFCDOOR"),
        (&doc(&spec(DOOR, "<attribute><name><simpleValue>Tag</simpleValue></name><value><xs:restriction><xs:minInclusive value='4,2'/></xs:restriction></value></attribute>")), "not a number"),
        (&doc(&spec(DOOR, r#"<attribute cardinality="sometimes"><name><simpleValue>Tag</simpleValue></name></attribute>"#)), "cardinality"),
        (&doc(&spec(DOOR, "<frobnicate/>")), "unknown facet"),
        (&doc(&spec(DOOR, r#"<partOf relation="IFCRELSEQUENCE"/>"#)), "is not one of"),
    ] {
        let e = RuleSet::parse(xml).err().unwrap_or_else(|| panic!("{xml} should fail")).to_string();
        assert!(e.contains(part), "{e:?} lacks {part:?}");
    }
}

/// What no model could ever meet is a mistake in the IDS, not a failure of the model.
#[test]
fn impossible_specifications_are_refused() {
    let attribute = |name: &str, value: &str| format!("<attribute><name><simpleValue>{name}</simpleValue></name>{value}</attribute>");
    let property = |set: &str, name: &str, ty: &str, value: &str| {
        format!("<property dataType='{ty}'><propertySet><simpleValue>{set}</simpleValue></propertySet><baseName><simpleValue>{name}</simpleValue></baseName><value><simpleValue>{value}</simpleValue></value></property>")
    };
    let is = |v: &str| format!("<value><simpleValue>{v}</simpleValue></value>");
    let pattern = "<value><xs:restriction><xs:pattern value='.*'/></xs:restriction></value>";
    for (requirement, part) in [
        (attribute("", ""), "empty <name>"),
        (property("", "A", "IFCLABEL", "1"), "empty <propertySet>"),
        (property("Set", " ", "IFCLABEL", "1"), "empty <baseName>"),
        (property("Set", "A", "IFCLABLE", "1"), "no type of IFC"),
        (property("Set", "A", "IFCINTEGER", "42.0"), "whole number"),
        (property("Set", "A", "IFCREAL", "42,3"), "write 4.2"),
        (property("Set", "A", "IFCBOOLEAN", "FALSE"), "lower case"),
        (attribute("ActingRole", ""), "no attribute ActingRole of IFCDOOR"),
        (attribute("ContainedInStructure", ""), "derived or inverse"),
        (attribute("OverallHeight", &is("2,1")), "write 4.2"),
        (attribute("OverallHeight", pattern), "does not apply to numbers"),
        (property("Set", "A", "IFCBOOLEAN", "x").replace("<value><simpleValue>x</simpleValue></value>", "<value><xs:restriction><xs:pattern value='TRUE|FALSE'/></xs:restriction></value>"), "neither true nor false"),
        (attribute("OwnerHistory", &is("me")), "cannot be checked"),
        ("<entity><name><simpleValue>IFCWALL</simpleValue></name></entity>".into(), "a subclass does not count"),
    ] {
        let e = RuleSet::parse(&doc(&spec(DOOR, &requirement))).err().unwrap_or_else(|| panic!("{requirement} should fail")).to_string();
        assert!(e.contains(part), "{e:?} lacks {part:?}");
    }
    let prohibited = spec(DOOR, "<material/>").replace(r#"maxOccurs="unbounded""#, r#"maxOccurs="0""#);
    let e = RuleSet::parse(&doc(&prohibited)).expect_err("a prohibited specification with requirements").to_string();
    assert!(e.contains("cannot have requirements"), "{e}");
}

/// Mistakes that do not stop the check are notes of the rule and of its
/// report, and change no result.
#[test]
fn mistakes_that_do_not_stop_the_check_are_notes() {
    let entity = |c: &str, more: &str| format!("<entity><name><simpleValue>{c}</simpleValue></name>{more}</entity>");
    let property = |set: &str, name: &str, ty: &str| format!("<property {ty}><propertySet><simpleValue>{set}</simpleValue></propertySet><baseName><simpleValue>{name}</simpleValue></baseName></property>");
    let predefined = "<predefinedType><simpleValue>solidwall</simpleValue></predefinedType>";
    let hints = |xml: &str| RuleSet::parse(xml).unwrap().rules.remove(0).hints;
    let cases = [
        (entity("IFCWALL", ""), property("Pset_WallCommon", "FireRatting", ""), "Pset_WallCommon has no FireRatting (did you mean \"FireRating\"?) in IFC4"),
        (entity("IFCWALL", ""), property("Pset_DoorCommon", "FireRating", ""), "Pset_DoorCommon is not for IFCWALL, but for IFCDOOR"),
        (entity("IFCWALL", ""), property("Pset_Mine", "A", ""), "Pset_Mine is no standard set of IFC4: Pset_ and Qto_ are reserved for them"),
        (entity("IFCWALL", ""), property("Pset_WallCommon", "IsExternal", r#"dataType="IFCLABEL""#), "Pset_WallCommon.IsExternal is an IFCBOOLEAN, not an IFCLABEL"),
        (entity("IFCWALL", ""), property("Qto_WallBaseQuantities", "Height", r#"dataType="IFCAREAMEASURE""#), "Qto_WallBaseQuantities.Height is an IFCLENGTHMEASURE, not an IFCAREAMEASURE"),
        (entity("IFCREINFORCINGBAR", ""), property("Pset_ReinforcingBarCommon", "BendingParameters", r#"dataType="IFCVALUE""#), "the dataType IFCVALUE is a choice of types: write the one the values have, such as IFCLABEL"),
        (entity("IFCWALL", predefined), String::new(), "IFCWALL has no PredefinedType solidwall in IFC4 (did you mean SOLIDWALL?): only a user-defined type can match"),
        (entity("IFCBRIDGE", ""), String::new(), "there is no class IFCBRIDGE in IFC4"),
        (entity("IFCBUILDINGELEMENT", ""), String::new(), "IFCBUILDINGELEMENT is abstract: no element has this class, and a subclass does not count"),
        (entity("IFCWALL", ""), format!(r#"<partOf relation="IFCRELASSIGNSTOGROUP">{}</partOf>"#, entity("IFCDOOR", "")), "nothing can be part of IFCDOOR through IFCRELASSIGNSTOGROUP"),
        (
            entity("IFCWALL", ""),
            r#"<material><value><xs:restriction base="xs:string"><xs:pattern value="^C[0-9]+$"/></xs:restriction></value></material>"#.into(),
            "the pattern ^C[0-9]+$ matches the characters ^ and $ themselves: a pattern of IDS always is for the whole value, so leave them out",
        ),
        (entity("IFCWALL", ""), r#"<material cardinality="optional"/>"#.into(), "the optional material has no value to check"),
        (entity("IFCWALL", ""), r#"<material maxOccurs="0"/>"#.into(), "maxOccurs=\"0\" of <material> is not read: IDS 1.0 has cardinality=\"required\", \"optional\" or \"prohibited\""),
    ];
    for (applicability, requirement, note) in cases {
        assert_eq!(hints(&doc(&spec(&applicability, &requirement))), [note]);
    }

    let xml = doc(&spec(WALL, &property("Pset_WallCommon", "FireRating", "")));
    assert_eq!(hints(&xml), [""; 0]);
    // one version of the file is enough
    let bridge = doc(&spec(&entity("IFCBRIDGE", ""), ""));
    assert_eq!(hints(&bridge.replace("\"IFC4\"", "\"IFC2X3 IFC4 IFC4X3_ADD2\"")), [""; 0]);
    for (from, to, note) in [
        ("ifcVersion=\"IFC4\"", "ifcVersion=\"IFC5\"", "ifcVersion \"IFC5\" is not IFC2X3, IFC4 or IFC4X3_ADD2"),
        ("ifcVersion=\"IFC4\"", "", "ifcVersion is missing"),
        ("minOccurs=\"0\"", "minOccurs=\"2\"", "minOccurs=\"2\" is read as \"1\""),
    ] {
        let xml = xml.replace(from, to);
        let found = hints(&xml);
        assert!(found.len() == 1 && found[0].starts_with(note), "{found:?}");
        // the note is in the report, and the result is the same
        let report = run(&xml);
        assert_eq!((counts(&report.rules[0]), &report.rules[0].hints), ((3, 1, 2), &found));
    }
}

#[test]
fn quotes_in_values_are_safe() {
    let r = rule(DOOR, "<attribute><name><simpleValue>Name</simpleValue></name><value><simpleValue>it's</simpleValue></value></attribute>");
    assert_eq!(counts(&r), (4, 0, 4));
    let r = rule(DOOR, r#"<attribute><name><simpleValue>Name</simpleValue></name><value><xs:restriction><xs:pattern value="D[0-9]'?"/></xs:restriction></value></attribute>"#);
    assert_eq!(counts(&r), (4, 4, 0));
}

#[test]
fn backslashes_in_values() {
    // a value ending in a backslash, and one with a backslash before a quote
    for v in [r"EI\", r"a\'b", r"C:\dir"] {
        let xml = doc(&spec(DOOR, &format!("<attribute><name><simpleValue>Name</simpleValue></name><value><simpleValue>{v}</simpleValue></value></attribute>")));
        let r = run(&xml).rules.remove(0);
        assert_eq!(counts(&r), (4, 0, 4), "{v}");
    }
    let r = rule(DOOR, r#"<attribute><name><simpleValue>Tag</simpleValue></name><value><xs:restriction><xs:pattern value="D-\d{3}"/></xs:restriction></value></attribute>"#);
    assert_eq!(names(&r), ["D4"]);
}

#[test]
fn cardinality_of_several_entities() {
    let s = |min: &str, max: &str| {
        let xml = doc(&format!(r#"<specification name="S" ifcVersion="IFC4" identifier="S1"><applicability minOccurs="{min}" maxOccurs="{max}"><entity><name><xs:restriction><xs:enumeration value="IFCDOOR"/><xs:enumeration value="IFCWALL"/></xs:restriction></name></entity></applicability><requirements/></specification>"#));
        run(&xml).rules.last().unwrap().failed
    };
    assert_eq!(s("1", "unbounded"), 0, "7 doors and walls match");
    assert_eq!(s("0", "0"), 1);
}

#[test]
fn values_are_in_si_units() {
    // the model is in millimetres; IDS lengths are metres, with IDS's tolerance
    let r = rule(DOOR, r#"<attribute><name><simpleValue>OverallWidth</simpleValue></name><value><xs:restriction base="xs:double"><xs:minInclusive value="0.85"/><xs:maxInclusive value="0.95"/></xs:restriction></value></attribute>"#);
    assert_eq!(names(&r), ["D2", "D3"]);
    let r = rule(DOOR, r#"<property dataType="IFCLENGTHMEASURE"><propertySet><simpleValue>Dims.v2</simpleValue></propertySet><baseName><simpleValue>Width</simpleValue></baseName><value><simpleValue>0.900001</simpleValue></value></property>"#);
    assert_eq!(names(&r), ["D2", "D3", "D4"], "within 1e-6 relative + 1e-6");
    let r = rule(DOOR, r#"<property dataType="IFCLENGTHMEASURE"><propertySet><simpleValue>Dims.v2</simpleValue></propertySet><baseName><simpleValue>Width</simpleValue></baseName><value><simpleValue>900</simpleValue></value></property>"#);
    assert_eq!(names(&r), ["D1", "D2", "D3", "D4"], "900 m is not 900 mm");
}

/// Each facet in words, in the message of the failure on the first wall.
#[test]
fn every_facet_says_what_it_asks() {
    let s = |v: &str| format!("<simpleValue>{v}</simpleValue>");
    let name = |v: &str| format!("<name>{}</name>", s(v));
    for (facet, want) in [
        (format!("<entity>{}<predefinedType>{}</predefinedType></entity>", name("IFCWALL"), s("SOLIDWALL")), "the class IFCWALL with PredefinedType 'SOLIDWALL' is required"),
        (format!("<attribute>{}<value>{}</value></attribute>", name("Name"), s("X")), "attribute Name must be 'X' (is W1)"),
        (format!(r#"<attribute cardinality="prohibited">{}</attribute>"#, name("Name")), "attribute Name is not allowed (is W1)"),
        (
            format!(r#"<property cardinality="optional" dataType="IFCLABEL"><propertySet>{}</propertySet><baseName>{}</baseName><value>{}</value></property>"#, s("Pset_WallCommon"), s("FireRating"), s("EI90")),
            "Pset_WallCommon.FireRating (IFCLABEL), when given, must be 'EI90' (is EI60)",
        ),
        (format!("<classification><system>{}</system></classification>", s("Uniclass")), "a classification from 'Uniclass' is required"),
        (format!("<material><value>{}</value></material>", s("Wood")), "a material must be 'Wood'"),
        (format!(r#"<partOf relation="IFCRELNESTS"><entity>{}</entity></partOf>"#, name("IFCWALL")), "part of IFCWALL (IFCRELNESTS) is required"),
    ] {
        assert_eq!(rule(WALL, &facet).failures[0].message, want, "{facet}");
    }
}
