//! The IDS files buildingSMART publishes (`testdata/buildingsmart`): the
//! conformance suite, the examples and the files of the IDS audit tool.
//!
//! What ifcnext does not do yet is listed by name. The lists must match
//! exactly: a fix has to take its files off the list, and a file that stops
//! working fails the test.

use ifcnext::Model;
use ifcnext_validate::{validate, Options, RuleSet};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/buildingsmart")
}

/// Every `.ids` file below `folder`, sorted, as a path relative to it with `/`.
fn ids_files(folder: &Path) -> Vec<String> {
    fn walk(at: &Path, base: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(at).unwrap_or_else(|e| panic!("{}: {e}", at.display())) {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, base, out);
            } else if path.extension().is_some_and(|x| x == "ids") {
                let parts: Vec<_> = path.strip_prefix(base).unwrap().iter().map(|p| p.to_str().unwrap()).collect();
                out.push(parts.join("/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(folder, folder, &mut out);
    out.sort();
    out
}

fn read(path: &Path) -> Result<RuleSet, String> {
    RuleSet::parse_bytes(&std::fs::read(path).unwrap()).map_err(|e| e.to_string())
}

/// The files of `folder` that ifcnext refuses to read.
fn refused(folder: &Path) -> Vec<String> {
    ids_files(folder).into_iter().filter(|f| read(&folder.join(f)).is_err()).collect()
}

/// `invalid` cases that fail on their model, as they must, but are not
/// reported as a mistake of the IDS.
const INVALID_BUT_READ: &[&str] = &[
    // IfcInventory has no PredefinedType in IFC2X3, one of the versions the file names
    "partof/invalid-a_group_predefined_type_must_match_exactly_1_2.ids",
];

#[test]
fn conformance_suite() {
    let folder = root().join("ids/Tests");
    let files = ids_files(&folder);
    assert_eq!(files.len(), 334);
    let mut wrong = Vec::new();
    let mut invalid_but_read = Vec::new();
    for f in &files {
        let ids = folder.join(f);
        let expected = f.rsplit('/').next().unwrap().split('-').next().unwrap();
        let result = match read(&ids) {
            Err(_) => "invalid",
            Ok(rules) => {
                let model = Model::open(ids.with_extension("ifc")).unwrap();
                if validate(&model, &rules, &Options::default()).ok() { "pass" } else { "fail" }
            }
        };
        if (expected, result) == ("invalid", "fail") {
            invalid_but_read.push(f.as_str());
        } else if result != expected {
            wrong.push(format!("{f}: {result}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), files.len(), wrong.join("\n"));
    assert_eq!(invalid_but_read, INVALID_BUT_READ);
}

#[test]
fn examples() {
    let folder = root().join("ids/Examples");
    assert_eq!(ids_files(&folder).len(), 12);
    // half of them have an `xs:annotation` in a restriction
    assert_eq!(refused(&folder), [""; 0]);

    // the one example with a model; IfcTester 0.9.0 finds the same elements
    let model = Model::open(folder.join("IDS_wooden-windows_IFC.ifc")).unwrap();
    let rules = read(&folder.join("IDS_wooden-windows.ids")).unwrap();
    let report = validate(&model, &rules, &Options::default());
    let counts: Vec<_> = report.rules.iter().filter(|r| !r.id.ends_with("-applies")).map(|r| (r.id.as_str(), r.passed, r.applicable)).collect();
    assert_eq!(counts, [("S01", 0, 6), ("S02", 0, 6), ("S03", 1, 1), ("S04", 1, 2), ("S05", 1, 1), ("S06", 1, 1)]);
}

const VALID_REFUSED: &[&str] = &[
    // the attribute is written `name`: only the structure of this file is valid
    "IDS_aachen_example.ids",
    // `IfcDoor` is not in upper case: the audit tool reports it too
    "Restriction/enumeration.ids",
    // known defects: a pattern on a boolean, bounds on dates, times and durations
    "RichFile.ids",
    // the same, and values for lists, selects and booleans that no model can meet
    "RichFileAttribute_Ifc2x3.ids",
    "RichFileAttribute_Ifc4.ids",
    "RichFileAttribute_Ifc4x3.ids",
];

/// Mistakes the audit tool reports and ifcnext does not.
const INVALID_READ: &[&str] = &[
    "EntityImpossible.ids",
    "InvalidAttributeCardinality.ids",
    "InvalidClassification.ids",
    "InvalidClassificationImplication.ids",
    "InvalidCustomPsetBecauseOfPrefix.ids",
    "InvalidEmptyRequirements.ids",
    "InvalidIfcEntityPredefinedType.ids",
    "InvalidIfcPartOf.ids",
    "InvalidIfcPartOfType.ids",
    "InvalidIfcPropertyForType.ids",
    "InvalidIfcPropertyInPset.ids",
    "InvalidIfcVersion.ids",
    "InvalidMaterialCardinality.ids",
    "InvalidMeasureForStandardPsetProperty.ids",
    "InvalidPropertyCardinality.ids",
    "InvalidRestriction.ids",
    "InvalidSchemaLocation.ids",
    "xsdFailure.ids",
];

#[test]
fn audit_tool_files() {
    let folder = root().join("ids-audit-tool");
    // the files from its issues, valid or not: read or refused, never a panic
    assert_eq!(ids_files(&folder).len(), 80);
    refused(&folder);
    assert_eq!(refused(&folder.join("ValidFiles")), VALID_REFUSED);
    let invalid = folder.join("InvalidFiles");
    let refused = refused(&invalid);
    let read: Vec<String> = ids_files(&invalid).into_iter().filter(|f| !refused.contains(f)).collect();
    assert_eq!(read, INVALID_READ);
}
