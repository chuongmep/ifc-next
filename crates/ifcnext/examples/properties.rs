//! Properties of the walls of a model: values only, then with their units.
//! The same code is on the crate's page (README.md).
//!
//!     cargo run -p ifcnext --example properties -- model.ifc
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
