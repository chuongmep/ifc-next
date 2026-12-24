# ifcnext

[![crates.io](https://img.shields.io/crates/v/ifcnext.svg)](https://crates.io/crates/ifcnext) [![docs.rs](https://img.shields.io/docsrs/ifcnext)](https://docs.rs/ifcnext) [![license](https://img.shields.io/crates/l/ifcnext.svg)](https://github.com/chuongmep/ifc-next/blob/main/COPYING.LESSER) [![MSRV](https://img.shields.io/crates/msrv/ifcnext.svg)](https://crates.io/crates/ifcnext)

A fast IFC (ISO 10303-21 / STEP) toolkit in pure Rust, in one crate. It reads IFC2X3, IFC4 and
IFC4X3 files, queries elements, properties, quantities and the spatial tree, turns products into
triangle meshes (GLB, OBJ, STL), writes new files, edits existing ones of any size and finds
clashes.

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
ifcnext = "0.6"
```

Rust 1.88 or newer.

```rust
use ifcnext::query::{group, Query, FieldValue};
use ifcnext::Model;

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

## Properties, with and without units

Select properties as `"Pset.Property"` fields: each value comes back as a `FieldValue` (number, text,
boolean), in the file's units. `meta::field_units` says what each field measures in: the unit
named on the property, else the project's unit for that kind of value.

```rust
use ifcnext::query::{Filter, Query, FieldValue};
use ifcnext::{meta, units::Units, Model};
use std::collections::HashMap;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "model.ifc".into());
    let m = Model::open(path)?;
    let fields: Vec<String> = ["Pset_WallCommon.IsExternal", "Pset_WallCommon.FireRating", "Qto_WallBaseQuantities.Length"]
        .map(String::from)
        .into();

    // 1. Property values, without units: select "Pset.Property" fields
    let walls = Query {
        types: vec!["IfcWall".into()],
        select: Some([vec!["name".into()], fields.clone()].concat()),
        ..Default::default()
    };
    walls.run(&m, |r| {
        let text = |f: &str| r.get(f).map(FieldValue::to_text).unwrap_or_default();
        println!("{}: {}", text("name"), fields.iter().map(|f| text(f)).collect::<Vec<_>>().join(", "));
        true
    })?;

    // 2. The same values with their units: the unit named on the property,
    //    else the project's unit for that kind of value (text and booleans have none)
    let units = Units::of(&m);
    let unit: HashMap<String, String> = meta::field_units(&m, &units, &fields).into_iter().collect();
    walls.run(&m, |r| {
        for f in &fields {
            let v = r.get(f).map(FieldValue::to_text).unwrap_or_default();
            let u = unit.get(f).map_or("", String::as_str);
            println!("{}", format!("  {f} = {v} {u}").trim_end());
        }
        true
    })?;
    println!("project units: {:?}", units.symbol("LENGTHUNIT"));

    // 3. Every property of one element ("props"), with units
    let one = Query { types: vec!["IfcWall".into()], select: Some(vec!["name".into(), "props".into()]), limit: Some(1), ..Default::default() };
    one.run(&m, |r| {
        let names: Vec<String> = r.props.iter().map(|(set, p, _)| format!("{set}.{p}")).collect();
        let unit: HashMap<String, String> = meta::field_units(&m, &units, &names).into_iter().collect();
        for ((set, p, v), name) in r.props.iter().zip(&names) {
            let u = unit.get(name).map_or("", String::as_str);
            println!("{}", format!("{set}.{p} = {} {u}", v.to_text()).trim_end());
        }
        true
    })?;

    // 4. Filter by property
    let external = Query {
        types: vec!["IfcWall".into()],
        filters: vec![Filter::parse("Pset_WallCommon.IsExternal=true")?, Filter::parse("Qto_WallBaseQuantities.Length>3000")?],
        ..Default::default()
    };
    println!("external walls longer than 3 m: {}", external.count(&m)?);
    Ok(())
}
```

On a model with one wall it prints:

```text
Wall 'A': true, REI60, 4000
  Pset_WallCommon.IsExternal = true
  Pset_WallCommon.FireRating = REI60
  Qto_WallBaseQuantities.Length = 4000 mm
project units: Some("mm")
Pset_WallCommon.IsExternal = true
Pset_WallCommon.FireRating = REI60
Qto_WallBaseQuantities.Length = 4000 mm
external walls longer than 3 m: 1
```

Run it: `cargo run -p ifcnext --example properties -- model.ifc` in a checkout of the repository.


## One crate, every part

Everything is on by default. The core (reader, queries, geometry) is at the root of the crate,
the other parts are modules behind features:

| Module | Feature | What | Also published as |
|---|---|---|---|
| `ifcnext::*` | always | reader, queries, geometry, export | [`ifcnext-core`](https://crates.io/crates/ifcnext-core) |
| `ifcnext::write` | `write` | new IFC2X3, IFC4 and IFC4X3 files | [`ifcnext-write`](https://crates.io/crates/ifcnext-write) |
| `ifcnext::edit` | `edit` | edit existing files of any size | [`ifcnext-edit`](https://crates.io/crates/ifcnext-edit) |
| `ifcnext::clash` | `clash` | hard, clearance and duplicate clashes | [`ifcnext-clash`](https://crates.io/crates/ifcnext-clash) |
| `ifcnext::convert` | `convert` | tables, P6 schedules, OBJ, STL, glTF, USD | [`ifcnext-convert`](https://crates.io/crates/ifcnext-convert) |
| `ifcnext::validate` | `validate` | data checks: rules and IDS | [`ifcnext-validate`](https://crates.io/crates/ifcnext-validate) |

Only the reader: `ifcnext = { version = "0.6", default-features = false }`. The command line,
HTTP API and MCP server: `cargo install ifcnext-cli`.

```rust
use ifcnext::write::*;

fn main() -> Result<(), ifcnext::write::Error> {
    let mut w = Writer::create("out.ifc", Options::default())?;
    let l1 = w.add_storey(&StoreyDef { name: "Level 1".into(), elevation: 0.0, ..Default::default() })?;
    let body = w.add_extrusion(&Extrusion::rectangle(4.0, 0.2, 3.0))?;
    w.add_element(&ElementDef { class: "IfcWall".into(), storey: Some(l1), items: vec![body], ..Default::default() })?;
    w.finish()
}
```

Editing (`ifcnext::edit::Editor`), clash detection (`ifcnext::clash::run`), conversion
(`ifcnext::convert::convert_file`) and data checks (`ifcnext::validate::validate`) are shown in the
[API reference](https://docs.rs/ifcnext).

## Documentation

- API reference: [docs.rs/ifcnext](https://docs.rs/ifcnext)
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
