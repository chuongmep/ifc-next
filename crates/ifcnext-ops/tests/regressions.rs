//! Regression tests for the writer / create / editor operations.

use ifcnext_ops::ops::{edit, write};
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ifcnext_ops_reg_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn leftovers(d: &Path) -> Vec<String> {
    std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tmp")).collect()
}

fn ops() -> Json {
    json!([{"op": "storey", "name": "L1"}, {"op": "slab", "rect": [0, 0, 4, 3], "thickness": 0.2}])
}

#[test]
fn a_finish_that_cannot_rename_is_a_failure() {
    let d = dir("finish");
    let target = d.join("adir.ifc");
    std::fs::create_dir_all(&target).unwrap();
    let w = write::new(&json!({"path": target.to_string_lossy()})).unwrap();
    w.call("storey", &json!({"name": "L1"}), &[]).unwrap();
    let e1 = w.call("finish", &json!({}), &[]).unwrap_err();
    assert_eq!(e1.code, "io", "{}", e1.message);
    let st: Json = serde_json::from_slice(&w.call("status", &json!({}), &[]).unwrap().json).unwrap();
    assert!(st["failed"].is_string(), "{st}");
    let e2 = w.call("finish", &json!({}), &[]).unwrap_err();
    assert_eq!((e2.code, e2.message.clone()), (e1.code, e1.message.clone()), "the same error again");
    drop(w);
    assert!(target.is_dir());
    assert!(leftovers(&d).is_empty(), "{:?}", leftovers(&d));
}

#[test]
fn writer_new_can_refuse_an_existing_file() {
    let d = dir("writer_exists");
    let p = d.join("keep.ifc");
    std::fs::write(&p, "precious").unwrap();
    let w = write::new(&json!({"path": p.to_string_lossy(), "overwrite": false})).unwrap();
    w.call("storey", &json!({"name": "L1"}), &[]).unwrap();
    assert_eq!(w.call("finish", &json!({}), &[]).unwrap_err().code, "exists");
    drop(w);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "precious");
    // the default (documented): finish replaces the file
    let w = write::new(&json!({"path": p.to_string_lossy()})).unwrap();
    w.call("finish", &json!({}), &[]).unwrap();
    assert!(std::fs::read_to_string(&p).unwrap().starts_with("ISO-10303-21;"));
    assert!(leftovers(&d).is_empty());
}

#[test]
fn concurrent_creates_without_overwrite_make_one_file() {
    let d = dir("create_race");
    let p = d.join("one.ifc");
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let p = p.clone();
            std::thread::spawn(move || write::create_at(&p, &json!({"ops": ops()}), false))
        })
        .collect();
    let res: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(res.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(res.iter().filter_map(|r| r.as_ref().err()).all(|e| e.code == "exists"));
    assert!(leftovers(&d).is_empty(), "{:?}", leftovers(&d));
}

#[test]
fn a_bad_mesh_in_create_leaves_nothing() {
    let d = dir("create_mesh");
    let p = d.join("m.ifc");
    let spec = json!({"ops": [{"op": "storey", "name": "L1"}, {"op": "element", "class": "IfcWall", "meshes": [5]}]});
    let e = write::create_at(&p, &spec, true).unwrap_err();
    assert_eq!(e.code, "bad_request", "{}", e.message);
    assert!(!p.exists());
    assert!(leftovers(&d).is_empty(), "{:?}", leftovers(&d));
    // and a writer object survives it
    let w = write::new(&json!({"path": p.to_string_lossy()})).unwrap();
    w.call("storey", &json!({"name": "L1"}), &[]).unwrap();
    assert!(w.call("element", &json!({"class": "IfcWall", "meshes": [5]}), &[]).is_err());
    w.call("finish", &json!({}), &[]).unwrap();
    assert!(p.exists());
}

#[test]
fn edit_refuses_bad_attribute_names_with_bad_request() {
    let d = dir("edit_attr");
    let p = d.join("m.ifc");
    write::create_at(&p, &json!({"ops": ops()}), true).unwrap();
    let e = edit::edit_at(&p, None, &json!({"ops": [{"op": "set_attribute", "id": 1, "attribute": "ObjectType", "value": "x"}]}), false).unwrap_err();
    assert_eq!(e.code, "bad_request", "{}", e.message);
    assert!(e.message.contains("has no attribute"), "{}", e.message);
    // the output exists check
    let out = d.join("out.ifc");
    std::fs::write(&out, "precious").unwrap();
    let e = edit::edit_at(&p, Some(&out), &json!({"ops": []}), false).unwrap_err();
    assert_eq!(e.code, "exists");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "precious");
}

#[test]
fn the_code_of_an_error_does_not_depend_on_its_place_or_words() {
    let d = dir("codes");
    let p = d.join("m.ifc");
    write::create_at(&p, &json!({"ops": ops()}), true).unwrap();
    let code = |op: Json| edit::edit_at(&p, None, &json!({"ops": [op]}), false).unwrap_err().code;
    assert_eq!(code(json!({"op": "set_attribute", "id": "0000000000000000000000", "attribute": "Name", "value": "x"})), "not_found", "in a list of operations");
    assert_eq!(code(json!({"op": "delete_element", "id": 99999})), "not_found");
    assert_eq!(code(json!({"op": "set_attribute", "id": 1, "attribute": 99, "value": "x"})), "bad_request", "\"attribute 99 does not exist\" is no missing object");
}

#[test]
fn a_refused_delete_is_a_bad_request_not_io() {
    let d = dir("refused_delete");
    let p = d.join("m.ifc");
    write::create_at(&p, &json!({"ops": ops()}), true).unwrap();
    let text = std::fs::read_to_string(&p).unwrap();
    let slab = text.lines().find(|l| l.contains("=IFCSLAB(")).unwrap();
    let slab: u64 = slab[1..slab.find('=').unwrap()].parse().unwrap();
    std::fs::write(&p, text.replacen("DATA;\n", &format!("DATA;\n#9999=IFCSOMETHING(#{slab});\n"), 1)).unwrap();
    let ed = edit::open(&json!({"path": p.to_string_lossy()})).unwrap();
    let e = ed.call("delete_element", &json!({"id": slab}), &[]).unwrap_err();
    assert!(e.message.starts_with("cannot delete"), "{}", e.message);
    assert_eq!(e.code, "bad_request");
}

#[test]
fn validate_and_clash_honour_max_bytes() {
    use ifcnext_ops::ops::{clash, validate};
    let d = dir("max_bytes");
    let p = d.join("m.ifc");
    write::create_at(&p, &json!({"ops": ops()}), true).unwrap();
    let path = p.to_string_lossy();
    let rules = json!([{"name": "slabs", "types": "IfcSlab", "formula": "name <> \"\""}]);
    let e = validate::run_file(&json!({"path": path, "rules": rules, "max_bytes": 100})).unwrap_err();
    assert_eq!(e.code, "too_large", "{}", e.message);
    let tests = json!([{"kind": "hard"}]);
    let e = clash::run_files(&json!({"models": [path], "tests": tests, "max_bytes": 100})).unwrap_err();
    assert_eq!(e.code, "too_large", "{}", e.message);
    clash::run_files(&json!({"models": [path], "tests": tests})).unwrap();
}
