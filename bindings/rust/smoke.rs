//! Rust needs no binding: use the `ifcnext` crate directly (same engine the C ABI wraps).
//!
//! In a Cargo project:  ifcnext = { path = "<repo>/crates/ifcnext" }
//! Run (bindings/rust/Cargo.toml):
//!   cargo run --manifest-path bindings/rust/Cargo.toml --bin smoke -- model.ifc
use ifcnext::query::{Filter, Query};
use ifcnext::Model;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: smoke <fixture.ifc>")?;
    let m = Model::open(&path)?; // ifcnext::Error on failure

    // info
    assert_eq!(m.schema(), "IFC4");
    assert_eq!(m.len(), 69);
    // count (index only, no decoding)
    let walls = Query { types: vec!["IfcWall".into()], filters: vec![], select: None, limit: None };
    assert_eq!(walls.count(&m)?, 1);
    // get
    let wall = m.get(100).ok_or("no #100")?;
    assert_eq!(wall.type_name(), "IFCWALL");
    assert_eq!(wall.args()?[2].as_str().as_deref(), Some("Wall 'A'"));
    // elements: the same flat records the `elements` op streams
    let q = Query { types: vec!["IfcWall".into(), "IfcSlab".into()], filters: vec![], select: Some(vec!["id".into(), "name".into()]), limit: None };
    let mut ids = vec![];
    q.run(&m, |r| {
        ids.push(r.id);
        true // keep going
    })?;
    ids.sort();
    assert_eq!(ids, [100, 300]);
    // errors
    assert!(Filter::parse("bad").is_err());
    assert!(Model::open(format!("{path}.missing")).is_err());

    println!("PASS rust: {} entities, elements={:?}", m.len(), ids);

    // from memory and from any reader (an HTTP body, an S3 stream, ...)
    let data = std::fs::read(&path)?;
    let from_bytes = Model::from_bytes(data.clone())?;
    let from_reader = Model::from_reader(std::io::Cursor::new(&data))?;
    for s in [&from_bytes, &from_reader] {
        assert_eq!(walls.count(s)?, 1);
        assert_eq!(s.get(100).ok_or("no #100")?.args()?[2].as_str().as_deref(), Some("Wall 'A'"));
    }
    assert!(Model::from_bytes(b"not an ifc".to_vec()).is_err());
    println!("PASS rust bytes: from_bytes, from_reader");

    // clash detection (the `clash` op): the model on its own, then two copies together
    let tests = ifcnext::clash::tests_from_json(&serde_json::json!([{"kind": "hard"}]))?;
    let r = ifcnext::clash::run(&[("wall_opening", &m)], &tests);
    assert_eq!((r.items.len(), r.tests.len(), r.tests[0].clashes.len()), (2, 1, 0));
    let tests = ifcnext::clash::tests_from_json(&serde_json::json!([{"kind": "duplicate"}]))?;
    let j = ifcnext::clash::run(&[("a", &m), ("b", &from_bytes)], &tests).to_json();
    assert_eq!(j["models"], serde_json::json!(["a", "b"]));
    assert_eq!(j["tests"][0]["count"], 2);
    assert_eq!(j["tests"][0]["clashes"][0]["key"], "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL");
    println!("PASS rust clash: hard 0, duplicate 2");

    // writer: build an IFC from JSON operations (the same language as the
    // `create` op, `ifcnext create` and the MCP ifc_create tool), then reread it
    let out = std::env::temp_dir().join("ifcnext_smoke_writer_rust.ifc");
    let spec = serde_json::json!({
        "units": "mm",
        "ops": [
            {"op": "storey", "name": "Level 1"},
            {"op": "wall", "start": [0, 0], "end": [6000, 0], "thickness": 200, "height": 3000,
             "openings": [{"offset": 1000, "width": 900, "height": 2100},
                          {"offset": 3500, "width": 1200, "height": 1200, "sill": 900}]},
            {"op": "slab", "rect": [0, 0, 6000, 4000], "thickness": 200}
        ]
    });
    let done = ifcnext::write::json::build(std::fs::File::create(&out)?, &spec)?;
    assert_eq!(done["summary"]["elements"], 4);
    assert_eq!(done["summary"]["openings"], 2);
    let r = Model::open(&out)?;
    let fills = Query { types: vec!["IfcDoor".into(), "IfcWindow".into()], filters: vec![], select: None, limit: None };
    assert_eq!(fills.count(&r)?, 2);
    drop(r);
    std::fs::remove_file(&out)?;
    let bad = serde_json::json!({"ops": [{"op": "wall", "start": [0, 0]}]});
    let err = ifcnext::write::json::build(std::io::sink(), &bad).unwrap_err();
    assert!(err.to_string().contains("ops[0] (wall)"), "{err}");

    println!("PASS rust writer: 4 elements, 2 openings");

    // editor (crate ifcnext-edit): create -> edit (property, rename, delete,
    // add wall) -> save to a new path -> reopen
    use serde_json::json;
    let src = std::env::temp_dir().join("ifcnext_smoke_edit_rust.ifc");
    let dst = std::env::temp_dir().join("ifcnext_smoke_edited_rust.ifc");
    let _ = std::fs::remove_file(&dst);
    let made = ifcnext::write::json::build(std::fs::File::create(&src)?, &json!({"ops": [
        {"op": "storey", "name": "L1"},
        {"op": "wall", "name": "W1", "start": [0, 0], "end": [5, 0], "thickness": 0.2, "height": 3,
         "openings": [{"offset": 1, "width": 0.9, "height": 2.1}]},
        {"op": "slab", "name": "S1", "rect": [0, 0, 5, 4], "thickness": 0.2}
    ]}))?;
    let wall_id = made["results"][1]["id"].as_u64().ok_or("no wall id")?;
    let slab_id = made["results"][2]["id"].as_u64().ok_or("no slab id")?;
    {
        let mut e = ifcnext::edit::Editor::open(&src)?;
        e.set_properties(slab_id, "Pset_SlabCommon", &[("IsExternal".into(), json!(true))])?;
        e.set_attribute(slab_id, &json!("Name"), &json!("Floor"))?;
        let deleted = e.delete(&[wall_id])?;
        assert_eq!(deleted.elements.len(), 3, "{deleted:?}"); // wall, opening, door
        // building operations and the JSON ops go through call (as in the C ABI)
        e.call("wall", &json!({"storey": "L1", "name": "W2", "start": [0, 4], "end": [5, 4], "thickness": 0.2, "height": 3}), &[])?;
        assert!(!e.contains(wall_id));
        e.save(Some(&dst))?;
    }
    let r = Model::open(&dst)?;
    let count = |types: &[&str], filters: &[&str]| -> Result<u64, Box<dyn std::error::Error>> {
        let q = Query {
            types: types.iter().map(|t| t.to_string()).collect(),
            filters: filters.iter().map(|f| Filter::parse(f)).collect::<Result<_, _>>()?,
            select: None,
            limit: None,
        };
        Ok(q.count(&r)? as u64)
    };
    assert_eq!(count(&["IfcDoor", "IfcOpeningElement"], &[])?, 0);
    assert_eq!(count(&["IfcSlab"], &["name=Floor", "Pset_SlabCommon.IsExternal=true"])?, 1);
    assert_eq!(count(&["IfcWall"], &["name=W2"])?, 1);
    drop(r);
    // the static form: ops run in order, saved only if all succeed
    let done = ifcnext::edit::json::edit(&dst, None, &json!({"ops": [{"op": "set_attribute", "id": slab_id, "attribute": "Name", "value": "Deck"}]}))?;
    assert!(done.get("saved").is_some(), "{done}");
    let bad = ifcnext::edit::json::edit(&dst, None, &json!({"ops": [{"op": "delete_element", "id": 999999}]})).unwrap_err();
    assert!(bad.to_string().contains("ops[0] (delete_element)"), "{bad}");
    std::fs::remove_file(&src)?;
    std::fs::remove_file(&dst)?;
    println!("PASS rust editor: edit round trip ok");
    Ok(())
}
