//! ifcnext from Rust: the example used in the docs (ifcnext.org/docs/sdk-rust.html).
//!
//! Rust needs no binding. In Cargo.toml:  ifcnext = { path = "<repo>/crates/ifcnext" }
//! Run: cargo run --manifest-path bindings/rust/Cargo.toml --bin example -- <model.ifc>
use ifcnext::query::{group, Filter, Query, FieldValue};
use ifcnext::Model;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: example <model.ifc>")?;
    let m = Model::open(&path)?; // memory-mapped; uses <file>.ifcx when present

    println!("schema {}, {} entities", m.schema(), m.len());

    let walls = Query { types: vec!["IfcWall".into()], ..Default::default() };
    println!("walls: {}", walls.count(&m)?); // answered from the index

    // element records, streamed to a closure (return false to stop early)
    let q = Query {
        types: vec!["IfcWall".into(), "IfcSlab".into()],
        select: Some(vec!["id".into(), "name".into(), "storey".into()]),
        ..Default::default()
    };
    q.run(&m, |r| {
        let text = |f: &str| r.get(f).map(FieldValue::to_text).unwrap_or_default();
        println!("{} {} {}", r.id, text("name"), text("storey"));
        true
    })?;

    // group by storey and count
    for (keys, count, _sums) in group(&m, &q, &["storey".into()], &[])? {
        println!("{}: {count} elements", keys[0]);
    }

    // errors are ordinary Results
    if let Err(e) = Filter::parse("bad filter") {
        println!("error: {e}");
    }
    Ok(())
}
