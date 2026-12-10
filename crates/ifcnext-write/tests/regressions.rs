//! Regression tests for writer bugs.

use ifcnext_write::json::{options, Session};
use serde_json::json;

fn session(buf: &mut Vec<u8>) -> Session<&mut Vec<u8>> {
    Session::new(buf, options(&json!({"seed": "s", "timestamp": 0})).unwrap()).unwrap()
}

#[test]
fn a_mesh_that_is_not_an_object_is_refused() {
    let mut buf = Vec::new();
    let mut s = session(&mut buf);
    s.call("storey", &json!({"name": "L1"}), &[]).unwrap();
    for meshes in [json!([5]), json!(["x"]), json!([[1, 2]])] {
        let e = s.call("element", &json!({"class": "IfcWall", "meshes": meshes}), &[]).unwrap_err();
        assert!(e.0.contains("mesh must be an object"), "{e:?}");
    }
    assert!(s.call("element", &json!({"class": "IfcWall", "mesh": 5}), &[]).is_err());
    assert_eq!(s.failed(), None, "refused before anything was written");
    s.call("finish", &json!({}), &[]).unwrap();
}

#[test]
fn bad_value_types_are_refused_before_writing() {
    let mut buf = Vec::new();
    let mut s = session(&mut buf);
    s.call("storey", &json!({"name": "L1"}), &[]).unwrap();
    let bad = json!({"P": {"A": {"type": "bad type", "value": 1}}});
    assert!(s.call("type", &json!({"class": "IfcWall", "name": "WT", "key": "T1", "psets": bad}), &[]).is_err());
    assert!(s.call("wall", &json!({"start": [0, 0], "end": [1, 0], "thickness": 0.2, "height": 3, "key": "W1", "psets": bad}), &[]).is_err());
    assert!(s.call("pset", &json!({"element": "building", "name": "P", "properties": {"A": {"type": "IfcLabel x", "value": "v"}}}), &[]).is_err());
    assert_eq!(s.failed(), None);
    // the keys were not used up: the corrected requests succeed
    s.call("type", &json!({"class": "IfcWall", "name": "WT", "key": "T1", "psets": {"P": {"A": 1}}}), &[]).unwrap();
    s.call("wall", &json!({"start": [0, 0], "end": [1, 0], "thickness": 0.2, "height": 3, "key": "W1"}), &[]).unwrap();
    s.call("finish", &json!({}), &[]).unwrap();
}

#[test]
fn a_refused_type_does_not_use_up_its_global_id() {
    let mut buf = Vec::new();
    let mut s = session(&mut buf);
    let g = "1aS3BCk291UvhgP2a6eflL";
    // refused after the GlobalId was checked: an unknown material id
    assert!(s.call("type", &json!({"class": "IfcWall", "name": "WT", "guid": g, "material": 12345}), &[]).is_err());
    assert!(s.call("type", &json!({"class": "IfcWall", "name": "WT", "key": "T1", "material": 12345}), &[]).is_err());
    assert_eq!(s.failed(), None);
    s.call("type", &json!({"class": "IfcWall", "name": "WT", "guid": g}), &[]).unwrap();
    s.call("type", &json!({"class": "IfcWall", "name": "WT2", "key": "T1"}), &[]).unwrap();
    s.call("finish", &json!({}), &[]).unwrap();
}
