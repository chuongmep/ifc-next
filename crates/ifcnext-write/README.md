# ifcnext-write

[![crates.io](https://img.shields.io/crates/v/ifcnext-write.svg)](https://crates.io/crates/ifcnext-write) [![docs.rs](https://img.shields.io/docsrs/ifcnext-write)](https://docs.rs/ifcnext-write) [![license](https://img.shields.io/crates/l/ifcnext-write.svg)](https://github.com/chuongmep/ifc-next/blob/main/COPYING.LESSER) [![MSRV](https://img.shields.io/crates/msrv/ifcnext-write.svg)](https://crates.io/crates/ifcnext-write)

Also included in [`ifcnext`](https://crates.io/crates/ifcnext) as `ifcnext::write`: one dependency for every part of ifcnext.

A streaming IFC2X3 / IFC4 / IFC4X3 STEP writer in pure Rust. Host applications hand over what they know
(storeys, elements with placements, triangle meshes or profile extrusions, types, materials,
property sets and quantities) and every entity is written as soon as it is added, so memory stays
bounded even for very large models.

Geometry is written as `IfcTriangulatedFaceSet` (IFC4, IFC4X3) or `IfcFacetedBrep` /
`IfcShellBasedSurfaceModel` (IFC2X3), and as `IfcExtrudedAreaSolid` when a profile is given.

ifcnext is an independent Rust implementation of an IFC toolkit. It is not affiliated with
IfcOpenShell or buildingSMART.

## Quick start

```toml
[dependencies]
ifcnext-write = "0.6"
```

Rust 1.88 or newer.

```rust
use ifcnext_write::*;

fn main() -> Result<(), ifcnext_write::Error> {
    let mut w = Writer::create("out.ifc", Options::default())?;
    let l1 = w.add_storey(&StoreyDef { name: "Level 1".into(), elevation: 0.0, ..Default::default() })?;
    let body = w.add_extrusion(&Extrusion::rectangle(4.0, 0.2, 3.0))?;
    w.add_element(&ElementDef {
        class: "IfcWall".into(),
        name: Some("W1".into()),
        storey: Some(l1),
        items: vec![body],
        ..Default::default()
    })?;
    w.finish()?;
    Ok(())
}
```

The `json` feature adds a small JSON operation protocol over the writer (storeys, materials,
types, meshes, extrusions, elements, openings, property sets). The `ifcnext write` command and the
C ABI `writer.*` operations speak it.

## Documentation

- API reference: [docs.rs/ifcnext-write](https://docs.rs/ifcnext-write)
- Guide: [Create IFC files](https://github.com/chuongmep/ifc-next/blob/main/site/docs/create-ifc.html)
- To read, query and mesh IFC files, use [`ifcnext`](https://crates.io/crates/ifcnext).
- Project home: [github.com/chuongmep/ifc-next](https://github.com/chuongmep/ifc-next)

## License

[LGPL-3.0-or-later](https://github.com/chuongmep/ifc-next/blob/main/COPYING.LESSER). This crate is
linked statically into your program, so if you distribute that program you must also let its users
relink it against a modified version of this crate (LGPL-3.0 section 4d) and ship the license
notices. See [the license section of the main README](https://github.com/chuongmep/ifc-next#license).
This is not legal advice.
