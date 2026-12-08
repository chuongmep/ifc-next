//! Rust needs no binding: use the `ifcnext` crate directly (same engine the C ABI wraps).
//!
//! In a Cargo project:  ifcnext = { path = "<repo>/crates/ifcnext" }
//! This file is compiled standalone by bindings/test_all.ps1:
//!   cargo build -p ifcnext
//!   rustc --edition 2021 smoke.rs --extern ifcnext=target/debug/libifcnext.rlib -L target/debug/deps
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
    Ok(())
}
