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

#[test]
fn an_element_with_a_bad_id_does_not_fail_the_session() {
    let mut buf = Vec::new();
    let mut s = session(&mut buf);
    s.call("storey", &json!({"name": "L1"}), &[]).unwrap();
    let ex = json!([{"profile": {"type": "rectangle", "x": 1, "y": 1}, "depth": 1}]);
    for (field, v) in [("storey", json!(999)), ("type", json!(999)), ("material", json!(999)), ("items", json!([999]))] {
        let mut req = json!({"class": "IfcWall", "extrusions": ex, "key": "W1"});
        req[field] = v;
        let e = s.call("element", &req, &[]).unwrap_err();
        assert!(e.0.contains("#999"), "{field}: {e:?}");
        assert_eq!(s.failed(), None, "{field}: refused before anything was written");
    }
    // a placement not finite relative to its storey, a bad second extrusion
    // or mesh, a bad opening or fill: refused too
    s.call("storey", &json!({"name": "Deep", "elevation": -1.7e308}), &[]).unwrap();
    let before = s.call("status", &json!({}), &[]).unwrap()["entities"].clone();
    for req in [
        json!({"class": "IfcWall", "extrusions": ex, "storey": "Deep", "placement": {"origin": [0, 0, 1.7e308]}}),
        json!({"class": "IfcWall", "extrusions": [ex[0], {"profile": {"type": "rectangle", "x": 1, "y": 1}, "depth": 1, "direction": [0, 0, 0]}]}),
        json!({"class": "IfcWall", "extrusions": [ex[0], {"profile": {"type": "polygon", "points": [[0, 0], [1, 0], [1, 1]], "holes": [[[0, 0]]]}, "depth": 1}]}),
        json!({"class": "IfcWall", "extrusions": ex, "openings": [{"extrusions": ex, "fill": 999}]}),
        json!({"class": "IfcWall", "extrusions": ex, "openings": [{"extrusions": ex, "fill": {"class": "IfcDoor", "storey": 999}}]}),
        json!({"class": "IfcWall", "extrusions": ex, "openings": [{"name": "no geometry"}]}),
        json!({"class": "IfcWall", "meshes": [{"positions": [0, 0, 0, 1, 0, 0, 0, 1, 0], "indices": [0, 1, 2]}, {"positions": [0, 0, 0], "indices": [0, 0, 5]}]}),
    ] {
        assert!(s.call("element", &req, &[]).is_err(), "{req}");
        assert_eq!(s.failed(), None, "{req}");
    }
    assert!(s.call("extrusion", &json!({"profile": {"type": "rectangle", "x": 1, "y": 1}, "depth": 1, "direction": [0, 0, 0]}), &[]).is_err());
    assert!(s.call("wall", &json!({"start": [0, 0], "end": [1, 0], "thickness": 0.2, "height": 3, "type": 999}), &[]).is_err());
    assert!(s.call("opening", &json!({"host": 999, "extrusions": ex}), &[]).is_err());
    assert_eq!(s.failed(), None);
    assert_eq!(s.call("status", &json!({}), &[]).unwrap()["entities"], before, "nothing was written");
    // the key was not used up and the session goes on
    let w = s.call("element", &json!({"class": "IfcWall", "extrusions": ex, "key": "W1", "openings": [{"extrusions": ex, "fill": {"class": "IfcDoor", "extrusions": ex}}]}), &[]).unwrap();
    assert!(w["openings"][0]["fill"]["id"].is_u64(), "{w}");
    s.call("finish", &json!({}), &[]).unwrap();
    drop(s);
    let out = String::from_utf8(buf).unwrap();
    assert_eq!(out.matches("IFCWALL(").count(), 1);
    assert_eq!(out.matches("IFCDOOR(").count(), 1);
}

#[test]
fn create_keeps_the_old_file_until_finish() {
    use ifcnext_write::{Options, Writer};
    let dir = std::env::temp_dir().join(format!("ifcnext_write_create_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.ifc");
    let tmp_files = || std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count();
    std::fs::write(&path, "old").unwrap();
    // dropped without finishing: the old file stays, no temporary file is left
    {
        let w = Writer::create(&path, Options::default()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old", "not truncated while writing");
        assert_eq!(tmp_files(), 1);
        drop(w);
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
    assert_eq!(tmp_files(), 0);
    // finished: replaced by the whole new file
    let w = Writer::create(&path, Options::default()).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
    w.finish().unwrap();
    let s = std::fs::read_to_string(&path).unwrap();
    assert!(s.starts_with("ISO-10303-21;") && s.ends_with("END-ISO-10303-21;\n"), "{s}");
    assert_eq!(tmp_files(), 0);
    // a folder that does not exist is still refused at once
    assert!(Writer::create(dir.join("missing").join("x.ifc"), Options::default()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
