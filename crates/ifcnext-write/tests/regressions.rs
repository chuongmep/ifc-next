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
fn a_non_ascii_colour_is_refused_not_a_panic() {
    use ifcnext_write::json::color;
    // 7 bytes, but 'é' is two of them: slicing by bytes would split it
    for bad in ["#aébcd", "#ébcdef", "#12345é", "#+fffff", "#zzzzzz"] {
        assert!(color(&json!(bad)).is_err(), "{bad}");
    }
    assert_eq!(color(&json!("#FF0000")).unwrap(), Some([1.0, 0.0, 0.0, 1.0]));
    let mut buf = Vec::new();
    let mut s = session(&mut buf);
    assert!(s.call("material", &json!({"name": "M", "color": "#aébcd"}), &[]).unwrap_err().0.contains("bad colour"));
    assert_eq!(s.failed(), None);
    s.call("finish", &json!({}), &[]).unwrap();
}

#[test]
fn a_polygon_point_with_a_non_number_is_refused() {
    use ifcnext_write::json::extrusion;
    for pts in [json!([[0, 0], [1, "x", 2], [0, 1]]), json!([[0, 0], [1, null], [0, 1]]), json!([[0, 0], [1, 0, 0], [0, 1]])] {
        let e = extrusion(&json!({"profile": {"type": "polygon", "points": pts}, "depth": 1})).unwrap_err();
        assert!(e.0.contains("polygon points must be [[x,y],...]"), "{e:?}");
    }
    let hole = json!([[0.1, 0.1], [0.2, "y"], [0.1, 0.2]]);
    assert!(extrusion(&json!({"profile": {"type": "polygon", "points": [[0, 0], [1, 0], [0, 1]], "holes": [hole]}, "depth": 1})).is_err());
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
