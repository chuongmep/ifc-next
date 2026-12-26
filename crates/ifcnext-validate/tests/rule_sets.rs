//! The rule sets shipped in `rules/`: they load, run, and give the known
//! answers on the `common` model and, when it is on disk, on Revit's
//! `RME_basic_sample_project.ifc` (set `IFCNEXT_RME` to its path, or put it
//! in `~/ifc-models/`).

mod common;

use ifcnext::Model;
use ifcnext_validate::{validate, Options, Report, RuleSet, Status};
use std::path::PathBuf;

const SETS: [&str; 5] = ["revit-export-hygiene", "mep-systems", "fire-doors", "iso19650-basic", "basic.ids"];

fn set(name: &str) -> RuleSet {
    let file = if name.contains('.') { name.to_string() } else { format!("{name}.json") };
    let path = format!("{}/rules/{file}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap();
    RuleSet::parse(&text).unwrap_or_else(|e| panic!("{path}:\n{e}"))
}

fn rule<'a>(r: &'a Report, id: &str) -> &'a ifcnext_validate::RuleReport {
    r.rules.iter().find(|x| x.id == id).unwrap_or_else(|| panic!("no rule {id}"))
}

#[test]
fn every_set_loads_and_runs_without_errors() {
    let m = common::model();
    for name in SETS {
        let s = set(name);
        assert!(!s.rules.is_empty() && !s.name.is_empty(), "{name}");
        let r = validate(&m, &s, &Options::default());
        for x in &r.rules {
            assert_eq!(x.errors, 0, "{name} {}: {:?}", x.id, x.failures.first().map(|f| &f.message));
            assert_ne!(x.status, Status::Error, "{name} {}", x.id);
        }
    }
}

#[test]
fn fire_doors_on_the_small_model() {
    let r = validate(&common::model(), &set("fire-doors"), &Options::default());
    // D1 (EI30) sits in W1 (EI60); D2 sits in W2, whose rating is empty
    let f1 = rule(&r, "FIRE-01");
    assert_eq!((f1.applicable, f1.passed), (1, 1));
    let f2 = rule(&r, "FIRE-02");
    assert_eq!((f2.applicable, f2.failed), (1, 1));
    assert_eq!(f2.failures[0].message, "D1 is EI30 in a EI60 wall");
    let f4 = rule(&r, "FIRE-04");
    assert_eq!((f4.applicable, f4.failed), (1, 1), "U = 2.5 > 1.8");
    assert_eq!(f4.failures[0].message, "D1: U = 2.5 W/(m²K), at most 1.8");
}

#[test]
fn mep_on_the_small_model() {
    let r = validate(&common::model(), &set("mep-systems"), &Options::default());
    let m1 = rule(&r, "MEP-01");
    assert_eq!((m1.passed, m1.failed), (1, 1));
    let m2 = rule(&r, "MEP-02");
    assert_eq!((m2.passed, m2.failed), (1, 1));
    assert_eq!(m2.failures[0].message, "1 of 2 ports are not connected");
    assert_eq!(rule(&r, "MEP-03").status, Status::Passed, "SA-01");
}

fn rme() -> Option<Model> {
    let path = std::env::var_os("IFCNEXT_RME").map(PathBuf::from).or_else(|| {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
        Some(PathBuf::from(home).join("ifc-models").join("RME_basic_sample_project.ifc"))
    })?;
    if !path.is_file() {
        eprintln!("skipped: {} is not there", path.display());
        return None;
    }
    Some(Model::open(&path).unwrap())
}

#[test]
fn known_answers_on_the_revit_sample() {
    let Some(m) = rme() else { return };
    let o = Options::default();
    let r = validate(&m, &set("revit-export-hygiene"), &o);
    let mark = rule(&r, "RVT-01");
    assert_eq!((mark.scope, mark.passed, mark.failed), (124, 107, 17), "17 of 124 doors have no Mark");
    assert!(mark.failures.iter().all(|f| f.class == "IFCDOOR"));
    assert_eq!(rule(&r, "RVT-02").status, Status::Passed);
    let guid = rule(&r, "RVT-05");
    assert_eq!((guid.scope, guid.failed), (13707, 0), "GlobalIds differ in case only: still unique");
    assert_eq!(rule(&r, "RVT-07").status, Status::Passed);
    assert_eq!(rule(&r, "RVT-08").status, Status::Passed);

    let r = validate(&m, &set("mep-systems"), &o);
    let sys = rule(&r, "MEP-01");
    assert_eq!((sys.scope, sys.passed, sys.failed), (2285, 1217, 1068));
    let ports = rule(&r, "MEP-02");
    assert_eq!((ports.applicable, ports.failed), (1837, 50));

    let r = validate(&m, &set("fire-doors"), &o);
    assert!(r.rules.iter().all(|x| x.status == Status::NotApplicable), "the sample has no fire ratings");
    assert_eq!(r.summary()["not_applicable"], 4);

    let r = validate(&m, &set("iso19650-basic"), &o);
    let named = rule(&r, "ISO-01");
    assert_eq!((named.passed, named.failed), (1, 2), "building '' and site 'Default'");
    assert_eq!(rule(&r, "ISO-05").status, Status::Empty, "no spaces");
    assert_eq!(rule(&r, "ISO-07").status, Status::Passed);

    // the IDS sample finds the same 17 doors
    let r = validate(&m, &set("basic.ids"), &o);
    let mark = rule(&r, "IDS-03");
    assert_eq!((mark.scope, mark.passed, mark.failed), (124, 107, 17));
    assert_eq!(rule(&r, "IDS-01").status, Status::Passed);
    assert_eq!(rule(&r, "IDS-02").status, Status::Passed);
    assert_eq!(rule(&r, "IDS-02-applies").status, Status::Passed);
    assert_eq!(rule(&r, "IDS-05-applies").status, Status::Failed, "the sample has proxies");
}

/// `examples/validate`: its IDS file and rule set load, run without errors and
/// give the known answers on the sample apartment of `examples/web-embed`.
#[test]
fn the_validate_example_on_the_sample_apartment() {
    let root = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
    let m = Model::open(format!("{root}/web-embed/apartment.ifc")).unwrap();
    let load = |f: &str| {
        let path = format!("{root}/validate/{f}");
        RuleSet::parse(&std::fs::read_to_string(&path).unwrap()).unwrap_or_else(|e| panic!("{path}:\n{e}"))
    };
    let issues = |r: &Report, id: &str| {
        let x = rule(r, id);
        assert_eq!(x.errors, 0, "{id}");
        (x.status, x.failed + x.missing)
    };
    let ids = validate(&m, &load("handover.ids"), &Options::default());
    assert_eq!(issues(&ids, "HO-01"), (Status::Passed, 0));
    assert_eq!(issues(&ids, "HO-02"), (Status::Failed, 3));
    // two 800 mm doors in a model in millimetres, against an IDS bound in metres
    assert_eq!(issues(&ids, "HO-03"), (Status::Failed, 2));
    assert_eq!(rule(&ids, "HO-03").failures[0].message, "attribute OverallWidth must be >= 0.813 m (is 0.8 m)");
    assert_eq!(issues(&ids, "HO-06"), (Status::Passed, 0));
    let health = validate(&m, &load("revit-health.json"), &Options::default());
    for x in &health.rules {
        assert_eq!(x.errors, 0, "{}: {:?}", x.id, x.failures.first().map(|f| &f.message));
    }
    assert_eq!(issues(&health, "RH-01"), (Status::Passed, 0));
    assert_eq!(issues(&health, "RH-02"), (Status::Passed, 0));
    assert_eq!(issues(&health, "RH-10"), (Status::Failed, 2));
    assert_eq!(rule(&health, "RH-10").failures[0].message, "800 mm wide");
    assert_eq!(issues(&health, "RH-12"), (Status::Passed, 0));
}

/// The door and the two windows of this file of buildingSMART are parts of a
/// frame (`IfcElementAssembly`), and only the frame is contained in the storey.
#[test]
fn parts_of_a_frame_are_on_its_storey() {
    let root = format!("{}/../..", env!("CARGO_MANIFEST_DIR"));
    let m = Model::open(format!("{root}/testdata/buildingsmart/ids/Examples/IDS_wooden-windows_IFC.ifc")).unwrap();
    for (file, id, elements) in [("crates/ifcnext-validate/rules/basic.ids", "IDS-02", 1), ("examples/validate/handover.ids", "HO-01", 3)] {
        let r = validate(&m, &RuleSet::parse(&std::fs::read_to_string(format!("{root}/{file}")).unwrap()).unwrap(), &Options::default());
        assert_eq!((rule(&r, id).passed, rule(&r, id).failed), (elements, 0), "{file}");
    }
}

#[test]
fn the_check_table_example_on_the_sample_apartment() {
    let root = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
    let m = Model::open(format!("{root}/web-embed/apartment.ifc")).unwrap();
    // the same checks as a CSV table, an Excel workbook and JSON conditions
    for f in ["checks.csv", "checks.xlsx", "checks.json"] {
        let path = format!("{root}/validate/{f}");
        let set = RuleSet::parse_bytes(&std::fs::read(&path).unwrap()).unwrap_or_else(|e| panic!("{path}:
{e}"));
        assert!(set.name.starts_with("Door, window and wall checks"), "{f}: {}", set.name);
        let r = validate(&m, &set, &Options::default());
        let got: Vec<(&str, Status, usize, usize)> = r.rules.iter().map(|x| (x.id.as_str(), x.status, x.passed, x.failed + x.missing + x.errors)).collect();
        use Status::*;
        assert_eq!(
            got,
            [("CK-01", Failed, 1, 2), ("CK-02", Failed, 0, 3), ("CK-03", Failed, 1, 5), ("CK-04", Failed, 0, 3), ("CK-05", Passed, 3, 0), ("CK-06", Failed, 0, 4), ("CK-07", Passed, 6, 0), ("CK-08", Passed, 3, 0)],
            "{f}"
        );
        assert_eq!(rule(&r, "CK-01").failures[0].message, "OverallWidth must be at least 813 mm (is 800 mm)", "{f}");
        assert_eq!(rule(&r, "CK-04").failures[0].message, "Pset_DoorCommon.FireRating is required (missing)", "{f}");
    }
}

#[test]
fn the_mistakes_example_names_every_mistake() {
    let path = format!("{}/../../examples/validate/mistakes.csv", env!("CARGO_MANIFEST_DIR"));
    let e = RuleSet::parse_bytes(&std::fs::read(&path).unwrap()).unwrap_err().to_string();
    for want in [
        "row 2: unknown column \"Mesage\" (did you mean \"Message\"?)",
        "rule M-01, row 3, Severity: \"high\": use error, warning or info",
        "rule M-01, row 3, Value: \"Door\" is not an IFC class name",
        "rule M-01, row 4, Predicate: unknown predicate \"at leest\" (did you mean \"at least\"?)",
        "rule M-02, row 6, Value: at least needs a number, not \"wide\"",
        "rule M-03, row 8, Unit: unknown unit \"milimeter\" (did you mean \"mm\"?)",
        "rule M-03, row 9, Property: unknown relation @hots (did you mean \"@host\"?)",
        "rule M-04, row 11, Property: the formula does not compile: 1:1: unknown function \"lenn\" (did you mean \"len\"?)",
        "rule M-05, row 12, Logic: \"CHEK\" (did you mean \"CHECK\"?)",
        "rule M-05, row 13, Value: pattern 'D-(\\d+' is not a valid regular expression",
    ] {
        assert!(e.contains(want), "missing {want:?} in
{e}");
    }
    assert_eq!(e.lines().filter(|l| l.starts_with("rule ") || l.starts_with("row ")).count(), 10, "{e}");
}

#[test]
fn a_misspelt_class_or_property_gets_a_hint() {
    let root = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
    let m = Model::open(format!("{root}/web-embed/apartment.ifc")).unwrap();
    let set = RuleSet::parse("IfcDor: exists([Name])
IfcDoor: [OverallWidht] > 0").unwrap();
    let r = validate(&m, &set, &Options::default());
    assert_eq!(r.rules[0].status, Status::Empty);
    assert_eq!(r.rules[0].hints, ["the model has no IFCDOR (did you mean \"IFCDOOR\"?)"]);
    assert!(r.rules[1].hints.iter().any(|h| h.contains("did you mean")), "{:?} / {:?}", r.rules[1].hints, r.rules[1].fields_without_value);
    assert!(r.to_text(5).contains("note: the model has no IFCDOR"), "{}", r.to_text(5));
}

#[test]
fn broken_workbooks_are_errors_never_panics() {
    let path = format!("{}/../../examples/validate/checks.xlsx", env!("CARGO_MANIFEST_DIR"));
    let good = std::fs::read(&path).unwrap();
    // cut short anywhere
    for n in (0..good.len()).step_by(97) {
        let _ = RuleSet::parse_bytes(&good[..n]);
    }
    // a byte changed anywhere
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..3000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let mut b = good.clone();
        let i = (x as usize) % b.len();
        b[i] = b[i].wrapping_add((x >> 32) as u8 | 1);
        let _ = RuleSet::parse_bytes(&b);
    }
    let e = RuleSet::parse_bytes(&good[..good.len() / 2]).unwrap_err().to_string();
    assert!(e.contains("workbook"), "{e}");
}

/// The same MEP model in IFC2X3 and IFC4: rules naming IFC4 classes
/// (`IfcDuctSegment`) reach the IFC2X3 occurrences typed for them
/// (`IfcFlowSegment` with `IfcDuctSegmentType`), so both give the same answers.
#[test]
fn mep_systems_agree_on_ifc2x3_and_ifc4() {
    let open = |f: &str| Model::open(format!("{}/../ifcnext-core/tests/data/{f}.ifc", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let (old, new) = (open("mep_ifc2x3"), open("mep_ifc4"));
    let answers = |r: &Report| r.rules.iter().map(|x| (x.id.clone(), x.status, x.scope, x.applicable, x.passed, x.failed, x.failures.iter().map(|f| f.id).collect::<Vec<_>>())).collect::<Vec<_>>();
    let s = set("mep-systems");
    let (a, b) = (validate(&old, &s, &Options::default()), validate(&new, &s, &Options::default()));
    assert_eq!(answers(&a), answers(&b));
    assert_eq!(a.elements, b.elements);
    // the cable tray is in no system
    assert_eq!(rule(&a, "MEP-01").failures.iter().map(|f| (f.id, f.class.as_str())).collect::<Vec<_>>(), [(140, "IFCFLOWSEGMENT")]);
    assert_eq!((rule(&a, "MEP-02").scope, rule(&a, "MEP-02").applicable), (4, 3));
    // in formulas too: is_a and elements()
    let f = RuleSet::parse("IfcDuctSegment: is_a('IfcDuctSegment') and not(is_a('IfcPipeSegment')) and count(elements('IfcDuctSegment, IfcDuctFitting')) == 3").unwrap();
    for m in [&old, &new] {
        let r = validate(m, &f, &Options::default());
        assert_eq!((r.rules[0].scope, r.rules[0].passed), (2, 2), "{}: {:?}", m.schema(), r.rules[0].failures.first().map(|x| &x.message));
    }
}
