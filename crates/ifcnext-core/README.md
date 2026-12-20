# ifcnext-core

[![crates.io](https://img.shields.io/crates/v/ifcnext-core.svg)](https://crates.io/crates/ifcnext-core) [![docs.rs](https://img.shields.io/docsrs/ifcnext-core)](https://docs.rs/ifcnext-core) [![license](https://img.shields.io/crates/l/ifcnext-core.svg)](https://github.com/chuongmep/ifc-next/blob/main/COPYING.LESSER) [![MSRV](https://img.shields.io/crates/msrv/ifcnext-core.svg)](https://crates.io/crates/ifcnext-core)

**Most users want [`ifcnext`](https://crates.io/crates/ifcnext)**: it re-exports this crate at its
root and adds writing, editing and clash detection. Depend on `ifcnext-core` directly only to keep
the smallest dependency tree.

The core of ifcnext: a fast IFC (ISO 10303-21 / STEP) parser and geometry kernel in pure Rust. It reads IFC2X3, IFC4 and
IFC4X3 files, queries elements, properties, quantities and the spatial tree, and turns products into
triangle meshes (GLB, OBJ, STL).

- **Memory-mapped.** The file is indexed in parallel and entity arguments are decoded lazily, so
  memory stays at about 12 bytes per entity and files larger than RAM still open.
- **Schema-agnostic.** No generated schema code; one model type for every IFC version.
- **Own geometry kernel.** Extrusions, sweeps, breps, tessellations, booleans and openings, with no
  C++ dependencies.

ifcnext is an independent Rust implementation of an IFC toolkit. It is not affiliated with
IfcOpenShell or buildingSMART.

## Quick start

```toml
[dependencies]
ifcnext-core = "0.5"
```

Rust 1.88 or newer.

```rust
use ifcnext_core::query::{group, Query, FieldValue};
use ifcnext_core::Model;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let m = Model::open("house.ifc")?; // memory-mapped; uses house.ifc.ifcx when present
    println!("schema {}, {} entities", m.schema(), m.len());

    let walls = Query { types: vec!["IfcWall".into()], ..Default::default() };
    println!("walls: {}", walls.count(&m)?);

    // stream element records to a closure (return false to stop early)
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
    Ok(())
}
```

To write new IFC files, use the companion crate
[`ifcnext-write`](https://crates.io/crates/ifcnext-write).

## Documentation

- API reference: [docs.rs/ifcnext-core](https://docs.rs/ifcnext-core)
- Rust guide: [site/docs/sdk-rust.html](https://github.com/chuongmep/ifc-next/blob/main/site/docs/sdk-rust.html)
- Design and geometry coverage: [docs/DESIGN.md](https://github.com/chuongmep/ifc-next/blob/main/docs/DESIGN.md)
- The same engine from 12 other languages, a CLI, an HTTP API and an MCP server:
  [github.com/chuongmep/ifc-next](https://github.com/chuongmep/ifc-next)

## License

[LGPL-3.0-or-later](https://github.com/chuongmep/ifc-next/blob/main/COPYING.LESSER). This crate is
linked statically into your program, so if you distribute that program you must also let its users
relink it against a modified ifcnext (LGPL-3.0 section 4d), for example by providing your object
files or source, and ship the license notices. See
[the license section of the main README](https://github.com/chuongmep/ifc-next#license). This is not
legal advice.
