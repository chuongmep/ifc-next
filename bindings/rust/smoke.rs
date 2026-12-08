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
    let done = ifcnext_write::json::build(std::fs::File::create(&out)?, &spec)?;
    assert_eq!(done["summary"]["elements"], 4);
    assert_eq!(done["summary"]["openings"], 2);
    let r = Model::open(&out)?;
    let fills = Query { types: vec!["IfcDoor".into(), "IfcWindow".into()], filters: vec![], select: None, limit: None };
    assert_eq!(fills.count(&r)?, 2);
    drop(r);
    std::fs::remove_file(&out)?;
    let bad = serde_json::json!({"ops": [{"op": "wall", "start": [0, 0]}]});
    let err = ifcnext_write::json::build(std::io::sink(), &bad).unwrap_err();
    assert!(err.to_string().contains("ops[0] (wall)"), "{err}");

    println!("PASS rust writer: 4 elements, 2 openings");
    Ok(())
}
