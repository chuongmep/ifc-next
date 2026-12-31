//! `ifcnext` — a fast IFC (BIM) toolkit in pure Rust, in one crate.
//!
//! Read, query and mesh IFC2X3, IFC4 and IFC4X3 files, write new ones, edit existing
//! ones of any size, find clashes and convert models to other formats. Everything of the core
//! ([`ifcnext-core`](https://docs.rs/ifcnext-core)) is at the root of this crate
//! ([`Model`], [`query`], [`geom`], [`export`], ...); the other parts are modules,
//! each behind a feature that is on by default:
//!
//! | Module | Feature | Crate |
//! |---|---|---|
//! | `write` | `write` | [`ifcnext-write`](https://docs.rs/ifcnext-write): new IFC files |
//! | `edit` | `edit` | [`ifcnext-edit`](https://docs.rs/ifcnext-edit): edit existing files |
//! | `clash` | `clash` | [`ifcnext-clash`](https://docs.rs/ifcnext-clash): clash detection |
//! | `convert` | `convert` | [`ifcnext-convert`](https://docs.rs/ifcnext-convert): CSV, Excel, SQLite, Parquet, DuckDB, XER, OBJ, STL, glTF, USD |
//! | `validate` | `validate` | [`ifcnext-validate`](https://docs.rs/ifcnext-validate): data checks with rules and IDS |
//!
//! `ifcnext = { version = "0.10", default-features = false }` keeps only the reader.
//!
//! # Read and query
//!
//! ```no_run
//! use ifcnext::query::Query;
//! use ifcnext::Model;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let m = Model::open("house.ifc")?; // memory-mapped: files larger than RAM open too
//! let walls = Query { types: vec!["IfcWall".into()], ..Default::default() };
//! println!("{} walls in a {} model", walls.count(&m)?, m.schema());
//! # Ok(())
//! # }
//! ```
//!
//! # Properties, with and without units
//!
//! Select `"Pset.Property"` fields: each value is a [`query::FieldValue`] in the project's units.
//! [`meta::field_units`] gives the unit of each field that has one (the project's unit for
//! that kind of value: a value with a unit of its own is converted to it). The whole program is
//! `examples/properties.rs`.
//!
//! ```no_run
//! use ifcnext::query::{Query, FieldValue};
//! use ifcnext::{meta, units::Units, Model};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let m = Model::open("model.ifc")?;
//! let fields = vec!["Pset_WallCommon.FireRating".to_string(), "Qto_WallBaseQuantities.Length".to_string()];
//! let unit: std::collections::HashMap<String, String> = meta::field_units(&m, &Units::of(&m), &fields).into_iter().collect();
//!
//! let q = Query { types: vec!["IfcWall".into()], select: Some(fields.clone()), ..Default::default() };
//! q.run(&m, |r| {
//!     for f in &fields {
//!         let value = r.get(f).map(FieldValue::to_text).unwrap_or_default(); // "4000": value only
//!         let with_unit = format!("{value} {}", unit.get(f).map_or("", String::as_str)); // "4000 mm"
//!         println!("{f} = {}", with_unit.trim_end());
//!     }
//!     true
//! })?;
//! # Ok(())
//! # }
//! ```
//!
//! # Write a new file
//!
//! ```no_run
//! # #[cfg(feature = "write")]
//! # fn main() -> Result<(), ifcnext::write::Error> {
//! use ifcnext::write::*;
//!
//! let mut w = Writer::create("out.ifc", Options::default())?;
//! let l1 = w.add_storey(&StoreyDef { name: "Level 1".into(), elevation: 0.0, ..Default::default() })?;
//! let body = w.add_extrusion(&Extrusion::rectangle(4.0, 0.2, 3.0))?;
//! w.add_element(&ElementDef { class: "IfcWall".into(), storey: Some(l1), items: vec![body], ..Default::default() })?;
//! w.finish()?;
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "write"))]
//! # fn main() {}
//! ```
//!
//! # Edit an existing file
//!
//! ```no_run
//! # #[cfg(feature = "edit")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use ifcnext::edit::Editor;
//! use serde_json::json;
//!
//! let mut e = Editor::open("model.ifc")?;
//! e.set_properties(51, "Pset_WallCommon", &[("FireRating".to_string(), json!("REI60"))])?;
//! e.save(Some(std::path::Path::new("edited.ifc")))?;
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "edit"))]
//! # fn main() {}
//! ```
//!
//! # Find clashes
//!
//! ```no_run
//! # #[cfg(feature = "clash")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use serde_json::json;
//!
//! let m = ifcnext::Model::open("house.ifc")?;
//! let tests = ifcnext::clash::tests_from_json(&json!({"kind": "hard", "a": {"types": ["IfcWall"]}, "b": {"types": ["IfcDuct*"]}}))?;
//! let report = ifcnext::clash::run(&[("house", &m)], &tests);
//! println!("{} clashes", report.tests[0].clashes.len());
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "clash"))]
//! # fn main() {}
//! ```
//!
//! # Convert
//!
//! ```no_run
//! # #[cfg(feature = "convert")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use ifcnext::convert::{convert_file, Options};
//!
//! let m = ifcnext::Model::open("house.ifc")?;
//! convert_file(&m, "house.xlsx".as_ref(), &Options::default())?;
//! let walls = Options { types: vec!["IfcWall*".into()], ..Options::default() };
//! let report = convert_file(&m, "walls.parquet".as_ref(), &walls)?;
//! println!("{} rows", report.tables[0].rows);
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "convert"))]
//! # fn main() {}
//! ```
//!
//! # Validate
//!
//! ```no_run
//! # #[cfg(feature = "validate")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use ifcnext::validate::{validate, Options, RuleSet};
//!
//! let m = ifcnext::Model::open("house.ifc")?;
//! let rules = RuleSet::parse(r"IfcDoor: [Tag] =~ '^D-\d{3}$' and is_unique([Tag])")?;
//! let report = validate(&m, &rules, &Options::default());
//! println!("{}", report.to_text(10));
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "validate"))]
//! # fn main() {}
//! ```
#![warn(missing_docs)]

#[doc(inline)]
pub use ifcnext_core::*;

/// Create new IFC2X3, IFC4 and IFC4X3 files: the streaming writer and the JSON building
/// operations (the [`ifcnext-write`](https://docs.rs/ifcnext-write) crate).
#[cfg(feature = "write")]
pub use ifcnext_write as write;

/// Edit existing IFC files of any size (the
/// [`ifcnext-edit`](https://docs.rs/ifcnext-edit) crate).
#[cfg(feature = "edit")]
pub use ifcnext_edit as edit;

/// Clash detection: hard, clearance and duplicate tests (the
/// [`ifcnext-clash`](https://docs.rs/ifcnext-clash) crate).
#[cfg(feature = "clash")]
pub use ifcnext_clash as clash;

/// Convert models to tables (CSV, Excel, SQLite, Parquet, DuckDB), a
/// Primavera P6 schedule (XER) or 3D (OBJ, STL, glTF / GLB, USD) (the
/// [`ifcnext-convert`](https://docs.rs/ifcnext-convert) crate).
#[cfg(feature = "convert")]
pub use ifcnext_convert as convert;

/// Rule-based data checks: formulas over attributes, properties and
/// relations, with regular expressions (the
/// [`ifcnext-validate`](https://docs.rs/ifcnext-validate) crate).
#[cfg(feature = "validate")]
pub use ifcnext_validate as validate;
