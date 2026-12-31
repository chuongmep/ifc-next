# ifcnext-clash

[![crates.io](https://img.shields.io/crates/v/ifcnext-clash.svg)](https://crates.io/crates/ifcnext-clash) [![docs.rs](https://img.shields.io/docsrs/ifcnext-clash)](https://docs.rs/ifcnext-clash) [![license](https://img.shields.io/crates/l/ifcnext-clash.svg)](https://github.com/chuongmep/ifc-next/blob/main/COPYING.LESSER) [![MSRV](https://img.shields.io/crates/msrv/ifcnext-clash.svg)](https://crates.io/crates/ifcnext-clash)

Also included in [`ifcnext`](https://crates.io/crates/ifcnext) as `ifcnext::clash`: one dependency for every part of ifcnext.

Clash detection for IFC models, in one model or across several, in pure Rust.

- **Hard**: the elements' solids overlap by more than a tolerance.
- **Clearance**: they come closer than a tolerance.
- **Duplicate**: same box and volume, within a tolerance.

Each side of a test selects elements by model, type (`*` wildcards) and filters such as
`Pset_WallCommon.IsExternal=true`, `storey=Level 1` or `name~duct`. Ignore rules drop pairs with
the same value of a field, elements related in the model (a door and its wall), or elements of
the same model. Candidates come from a tree of the boxes, then each pair is checked exactly on its
triangles, in parallel.

## Quick start

```toml
[dependencies]
ifcnext = "0.10"
ifcnext-clash = "0.10"
serde_json = "1"
```

```rust
use ifcnext::Model;
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arch = Model::open("architecture.ifc")?;
    let mep = Model::open("mep.ifc")?;
    let tests = ifcnext_clash::tests_from_json(&json!([{
        "name": "ducts through walls",
        "kind": "hard",
        "a": {"models": ["mep"], "types": ["IfcDuctSegment"]},
        "b": {"models": ["arch"], "types": ["IfcWall*"]}
    }]))?;
    let report = ifcnext_clash::run(&[("arch", &arch), ("mep", &mep)], &tests);
    for t in &report.tests {
        println!("{}: {} clashes", t.test.name, t.clashes.len());
    }
    Ok(())
}
```

Coordinates are metres in the models' shared world space.

Part of [ifcnext](https://github.com/chuongmep/ifc-next). Licensed under LGPL-3.0-or-later
(`COPYING.LESSER`, with the GPL it builds on in `COPYING`).
