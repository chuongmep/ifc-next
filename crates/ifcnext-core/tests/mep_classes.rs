//! IFC4 MEP classes in IFC2X3 models. IFC2X3 has no IfcDuctSegment, IfcPipeSegment,
//! ...: such an element is a generic occurrence (IfcFlowSegment, IfcFlowFitting,
//! ...) whose type object tells what it is (IfcDuctSegmentType). The two fixtures
//! hold the same model, with the same entity ids, in IFC2X3 and in IFC4, so a query
//! for an IFC4 class must select the same elements in both.

use ifcnext_core::query::{group, Filter, Query};
use ifcnext_core::Model;

fn open(name: &str) -> Model {
    Model::open(format!("{}/tests/data/{name}.ifc", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn query(types: &[&str], filters: &[&str]) -> Query {
    Query { types: types.iter().map(|t| t.to_string()).collect(), filters: filters.iter().map(|f| Filter::parse(f).unwrap()).collect(), ..Query::default() }
}

fn ids(m: &Model, q: &Query) -> Vec<u64> {
    let mut v = vec![];
    q.run(m, |r| {
        v.push(r.id);
        true
    })
    .unwrap();
    v
}

#[test]
fn ifc4_classes_select_the_same_elements_in_both_schemas() {
    let (old, new) = (open("mep_ifc2x3"), open("mep_ifc4"));
    assert_eq!((old.schema().as_str(), new.schema().as_str()), ("IFC2X3", "IFC4"));
    for (class, want) in [
        ("IfcDuctSegment", vec![100, 110]),
        ("ifcductsegment", vec![100, 110]),
        ("IfcDuctFitting", vec![120]),
        ("IfcPipeSegment", vec![130]),
        ("IfcCableCarrierSegment", vec![140]),
        ("IfcAirTerminal", vec![150]),
        ("IfcDuctSegment,IfcPipeSegment", vec![100, 110, 130]),
    ] {
        let q = query(&class.split(',').collect::<Vec<_>>(), &[]);
        for m in [&old, &new] {
            assert_eq!(ids(m, &q), want, "{class} in {}", m.schema());
            assert_eq!(q.count(m).unwrap(), want.len(), "count of {class} in {}", m.schema());
        }
    }
}

#[test]
fn globs_reach_the_stand_ins_too() {
    let (old, new) = (open("mep_ifc2x3"), open("mep_ifc4"));
    // the elements, and the type objects the glob also names
    let q = query(&["IfcDuct*"], &[]);
    assert_eq!(ids(&old, &q), ids(&new, &q));
    assert_eq!(ids(&old, &q), vec![100, 110, 120, 200, 201]);
}

#[test]
fn an_untyped_or_differently_typed_occurrence_is_not_a_stand_in() {
    let m = open("mep_ifc2x3");
    // #160 is an IfcFlowSegment without a type, #130 and #140 are typed as pipe and tray
    assert_eq!(ids(&m, &query(&["IfcDuctSegment"], &[])), vec![100, 110]);
    // the generic class itself still selects every occurrence of it, once
    assert_eq!(ids(&m, &query(&["IfcFlowSegment"], &[])), vec![100, 110, 130, 140, 160]);
    assert_eq!(ids(&m, &query(&["IfcFlowSegment", "IfcDuctSegment"], &[])), vec![100, 110, 130, 140, 160]);
    assert_eq!(query(&["IfcFlowSegment", "IfcDuctSegment"], &[]).count(&m).unwrap(), 5);
}

#[test]
fn filters_and_groups_see_the_stand_ins() {
    let m = open("mep_ifc2x3");
    assert_eq!(ids(&m, &query(&["IfcDuctSegment"], &["name~duct 2"])), vec![110]);
    assert_eq!(query(&["IfcDuctSegment"], &["storey=Level 1"]).count(&m).unwrap(), 2);
    // grouping by type: the elements are what the file says they are
    let rows = group(&m, &query(&["IfcDuctSegment", "IfcAirTerminal"], &[]), &["type".into()], &[]).unwrap();
    let rows: Vec<(Vec<String>, usize)> = rows.into_iter().map(|r| (r.0, r.1)).collect();
    assert_eq!(rows, vec![(vec!["IFCFLOWSEGMENT".to_string()], 2), (vec!["IFCFLOWTERMINAL".to_string()], 1)]);
    let mut limited = query(&["IfcDuctSegment"], &[]);
    limited.limit = Some(1);
    assert_eq!(limited.count(&m).unwrap(), 1);
}

#[test]
fn ifc4_models_are_left_alone() {
    let m = open("mep_ifc4");
    // #160 is a plain IfcFlowSegment in IFC4 too: no stand-ins outside IFC2X3
    assert_eq!(ids(&m, &query(&["IfcFlowSegment"], &[])), vec![160]);
    assert!(query(&["IfcDuctSegment"], &[]).stand_ins(&m).is_empty());
}

#[test]
fn stand_ins_say_which_class_they_were_counted_for() {
    let m = open("mep_ifc2x3");
    let found = query(&["IfcDuctSegment", "IfcAirTerminal", "IfcWall"], &[]).stand_ins(&m);
    assert_eq!(found.class_of(100), Some("IFCDUCTSEGMENT"));
    assert_eq!(found.class_of(150), Some("IFCAIRTERMINAL"));
    assert_eq!(found.class_of(130), None, "a pipe was not asked for");
    assert_eq!(found.len(), 3);
    assert_eq!(found.summary(), vec![("IFCDUCTSEGMENT", "IFCFLOWSEGMENT", "IFCDUCTSEGMENTTYPE", 2), ("IFCAIRTERMINAL", "IFCFLOWTERMINAL", "IFCAIRTERMINALTYPE", 1)]);
}
