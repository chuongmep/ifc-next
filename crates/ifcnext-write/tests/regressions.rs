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
        assert!(e.message.contains("mesh must be an object"), "{e:?}");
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
    assert!(s.call("material", &json!({"name": "M", "color": "#aébcd"}), &[]).unwrap_err().message.contains("bad colour"));
    assert_eq!(s.failed(), None);
    s.call("finish", &json!({}), &[]).unwrap();
}

#[test]
fn a_polygon_point_with_a_non_number_is_refused() {
    use ifcnext_write::json::extrusion;
    for pts in [json!([[0, 0], [1, "x", 2], [0, 1]]), json!([[0, 0], [1, null], [0, 1]]), json!([[0, 0], [1, 0, 0], [0, 1]])] {
        let e = extrusion(&json!({"profile": {"type": "polygon", "points": pts}, "depth": 1})).unwrap_err();
        assert!(e.message.contains("polygon points must be [[x,y],...]"), "{e:?}");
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
        assert!(e.message.contains("#999"), "{field}: {e:?}");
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

#[test]
fn a_space_has_no_openings_and_fills_none() {
    let mut buf = Vec::new();
    let mut s = session(&mut buf);
    s.call("storey", &json!({"name": "L1"}), &[]).unwrap();
    let solid = json!([{"profile": {"type": "rectangle", "x": 1, "y": 1}, "depth": 1}]);
    let space = s.call("space", &json!({"rect": [0, 0, 4, 4], "height": 3}), &[]).unwrap()["id"].as_u64().unwrap();
    let wall = json!({"start": [0, 0], "end": [4, 0], "thickness": 0.2, "height": 3});
    let host = s.call("wall", &wall, &[]).unwrap()["id"].as_u64().unwrap();
    for (op, req) in [
        ("opening", json!({"host": space, "extrusions": solid})),
        ("opening", json!({"host": host, "extrusions": solid, "fill": space})),
        ("opening", json!({"host": host, "extrusions": solid, "fill": {"class": "IfcSpace"}})),
        ("element", json!({"class": "IfcSpace", "extrusions": solid, "openings": [{"extrusions": solid}]})),
    ] {
        assert!(s.call(op, &req, &[]).is_err(), "{op} {req}");
    }
    assert_eq!(s.failed(), None, "refused before anything was written");
    // a property set on a space is fine
    s.call("pset", &json!({"element": space, "name": "P", "properties": {"A": 1}}), &[]).unwrap();
    s.call("finish", &json!({}), &[]).unwrap();
    drop(s);
    let text = String::from_utf8(buf).unwrap();
    assert!(!text.contains("IFCRELVOIDSELEMENT") && !text.contains("IFCRELFILLSELEMENT"));
}

#[test]
fn a_list_argument_that_is_not_a_list_is_refused() {
    let mut buf = Vec::new();
    let mut s = session(&mut buf);
    s.call("storey", &json!({"name": "L1"}), &[]).unwrap();
    let with = |base: &serde_json::Value, key: &str, value: serde_json::Value| {
        let mut req = base.clone();
        req[key] = value;
        req
    };
    let wall = json!({"start": [0, 0], "end": [4, 0], "thickness": 0.2, "height": 3});
    let element = json!({"class": "IfcWall"});
    let polygon = |holes: serde_json::Value| json!({"profile": {"type": "polygon", "points": [[0, 0], [1, 0], [0, 1]], "holes": holes}, "depth": 1});
    for (op, req) in [
        ("wall", with(&wall, "openings", json!({"offset": 1, "width": 1, "height": 2}))),
        ("wall", with(&wall, "extrusions", json!({}))),
        ("wall", with(&wall, "psets", json!("Pset_WallCommon"))),
        ("wall", with(&wall, "quantities", json!([]))),
        ("element", with(&element, "meshes", json!({}))),
        ("element", with(&element, "extrusions", json!("x"))),
        ("extrusion", polygon(json!({"points": []}))),
    ] {
        let e = s.call(op, &req, &[]).unwrap_err();
        assert!(e.message.contains("must be an"), "{op} {req}: {e}");
    }
    assert_eq!(s.failed(), None);
    s.call("wall", &with(&wall, "openings", json!(null)), &[]).unwrap();
    s.call("extrusion", &polygon(json!(null)), &[]).unwrap();
    s.call("finish", &json!({}), &[]).unwrap();
}

#[test]
fn a_typed_value_must_fit_its_type() {
    let mut buf = Vec::new();
    let mut s = session(&mut buf);
    for (ty, value) in [
        ("IfcLengthMeasure", json!("2.5")),
        ("IfcLengthMeasure", json!(true)),
        ("IfcInteger", json!("2")),
        ("IfcLabel", json!(5)),
        ("IfcText", json!(true)),
        ("IfcBoolean", json!(1)),
        ("LogicaL", json!("UNKNOWN")),
    ] {
        let e = s.call("pset", &json!({"element": "building", "name": "P", "properties": {"A": {"type": ty, "value": value}}}), &[]).unwrap_err();
        assert!(e.message.contains("needs"), "{ty} {value}: {e}");
    }
    assert_eq!(s.failed(), None);
    let good = json!({
        "A": {"type": "IfcLengthMeasure", "value": 2}, "B": {"type": "IfcDescriptiveMeasure", "value": "x"}, "C": {"type": "IfcLogical", "value": true},
        "D": {"type": "IfcSomethingElse", "value": "y"}, "E": {"type": "IfcCountMeasure", "value": 3},
    });
    s.call("pset", &json!({"element": "building", "name": "P", "properties": good}), &[]).unwrap();
    s.call("finish", &json!({}), &[]).unwrap();
    drop(s);
    let text = String::from_utf8(buf).unwrap();
    for value in ["IFCLENGTHMEASURE(2.)", "IFCDESCRIPTIVEMEASURE('x')", "IFCLOGICAL(.T.)", "IFCSOMETHINGELSE('y')", "IFCCOUNTMEASURE(3.)"] {
        assert!(text.contains(value), "{value}");
    }
}

#[test]
fn a_storey_without_a_name_is_always_a_new_one() {
    let mut buf = Vec::new();
    let mut s = session(&mut buf);
    let first = s.call("storey", &json!({"name": "Level 2"}), &[]).unwrap();
    let second = s.call("storey", &json!({}), &[]).unwrap();
    assert!(second.get("existing").is_none() && first["id"] != second["id"], "{second}");
    s.call("finish", &json!({}), &[]).unwrap();
    drop(s);
    assert!(String::from_utf8(buf).unwrap().contains("'Level 3'"));
}

/// A disk that is full after this many bytes.
struct FullDisk(usize);

impl std::io::Write for FullDisk {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.0 {
            return Err(std::io::Error::other("no space left"));
        }
        self.0 -= bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_write_error_in_an_operation_is_told_from_a_refused_request() {
    use ifcnext_write::{json::build, ErrorKind};
    // more than the writer buffers, so that the disk fails inside the operation
    let long = "x".repeat(3 << 20);
    let spec = json!({"ops": [{"op": "storey", "name": "L1"}, {"op": "material", "name": long}]});
    let e = build(FullDisk(100), &spec).unwrap_err();
    assert!(e.kind == ErrorKind::Io && e.message.starts_with("ops[1] (material): io: "), "{e}");
    let e = build(FullDisk(100), &json!({"ops": [{"op": "wall"}]})).unwrap_err();
    assert!(e.kind == ErrorKind::Refused && e.message.starts_with("ops[0] (wall): "), "{e}");
}

/// What `create` says of one operation, and the file.
fn created(schema: &str, op: serde_json::Value) -> (Vec<String>, String) {
    let mut buf = Vec::new();
    let summary = ifcnext_write::json::build(&mut buf, &json!({"schema": schema, "ops": [op]})).unwrap();
    (summary["summary"]["warnings"].as_array().into_iter().flatten().map(|w| w.as_str().unwrap().to_string()).collect(), String::from_utf8(buf).unwrap())
}

#[test]
fn a_class_the_schema_has_is_not_said_to_be_missing() {
    let of = |schema: &str, class: &str| created(schema, json!({"op": "box", "class": class, "name": "B", "min": [0, 0, 0], "max": [1, 1, 1]})).0.join(" ");
    for (schema, class) in [("IFC4", "IfcVoidingFeature"), ("IFC4", "IfcProjectionElement"), ("IFC4X3", "IfcEarthworksCut")] {
        let said = of(schema, class);
        assert!(said.contains("is a class of") && !said.contains("has no class"), "{class}: {said}");
    }
    assert!(of("IFC4", "IfcBearing").contains("IFC4 has no class \"IfcBearing\""));
    // classes with a rule that the file cannot meet
    for (schema, class, plain) in [("IFC4", "IfcWallStandardCase", "IfcWall"), ("IFC2X3", "IfcWallStandardCase", "IfcWall"), ("IFC4", "IfcBeamStandardCase", "IfcBeam"), ("IFC4", "IfcSlabElementedCase", "IfcSlab")] {
        let said = of(schema, class);
        assert!(said.contains(&format!("the file breaks a rule of {schema}: {plain} has no such rule")), "{class}: {said}");
    }
    assert_eq!(of("IFC4X3", "IfcSlab") + &of("IFC4", "IfcDoorStandardCase"), "");
}

#[test]
fn line_breaks_in_a_text_are_said() {
    let (said, text) = created("IFC4", json!({"op": "box", "name": "A", "description": "one\ntwo", "min": [0, 0, 0], "max": [1, 1, 1]}));
    assert_eq!(said, ["box: line breaks and tabs in a text are written as spaces: \"one\\ntwo\""]);
    assert!(text.contains("'one two'"));
}
