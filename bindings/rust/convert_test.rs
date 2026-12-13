//! Conversion tests on crates/ifcnext-core/tests/data/wall_opening.ifc (the `ifcnext-convert`
//! crate, the engine behind every SDK's `convert`). Run (bindings/rust/Cargo.toml):
//!   cargo run --manifest-path bindings/rust/Cargo.toml --bin convert_test -- wall_opening.ifc

use ifcnext::convert::{convert_bytes, convert_file, json::formats_json, Activities, ErrorKind, Format, Options, Table};
use ifcnext::Model;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).or_else(|| std::env::var("IFCNEXT_FIXTURE").ok()).unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/ifcnext-core/tests/data/wall_opening.ifc").into());
    let m = Model::open(&path)?;
    let dir = std::env::temp_dir().join(format!("ifcnext-rust-convert-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let out = |n: &str| dir.join(n);

    // 1. a file, the format from the extension
    let r = convert_file(&m, &out("w.csv"), &Options::default())?;
    assert_eq!(r.format, Format::Csv);
    assert_eq!((r.tables[0].name.as_str(), r.tables[0].rows), ("elements", 7));
    assert!(std::fs::read_to_string(out("w.csv"))?.starts_with("id,type,"));

    // 2. bytes
    let o = Options { format: Some(Format::Csv), types: vec!["IfcWall".into()], select: Some(vec!["id".into(), "name".into(), "Pset_WallCommon.FireRating".into()]), ..Options::default() };
    let (data, r) = convert_bytes(&m, &o)?;
    assert_eq!(String::from_utf8(data.clone())?, "id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n");
    assert!(r.files.is_empty());
    assert_eq!(r.bytes, data.len() as u64);
    let (glb, r) = convert_bytes(&m, &Options { format: Some(Format::Glb), ..Options::default() })?;
    assert_eq!(&glb[..4], b"glTF");
    assert_eq!(r.geometry.unwrap().products, 2);
    assert_eq!(convert_bytes(&m, &Options { format: Some(Format::Obj), ..Options::default() }).unwrap_err().kind, ErrorKind::Option);

    // 3. tables and overwrite
    let r = convert_file(&m, &out("w.sqlite"), &Options::default())?;
    assert_eq!(r.tables.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["elements", "properties", "tree", "model"]);
    assert!(std::fs::read(out("w.sqlite"))?.starts_with(b"SQLite format 3\0"));
    assert_eq!(convert_file(&m, &out("w.sqlite"), &Options::default()).unwrap_err().kind, ErrorKind::Exists);
    let r = convert_file(&m, &out("w.sqlite"), &Options { overwrite: true, tables: Some(vec![Table::Elements]), wide: Some(true), ..Options::default() })?;
    assert_eq!(r.tables.len(), 1);
    assert!(r.tables[0].columns > 11);

    // 4. geometry and schedule
    let r = convert_file(&m, &out("w.glb"), &Options { center: true, ..Options::default() })?;
    let g = r.geometry.unwrap();
    assert_eq!((g.products, g.failed.len()), (2, 0));
    assert_eq!(convert_file(&m, &out("w.xer"), &Options::default()).unwrap_err().kind, ErrorKind::Model);
    assert!(!out("w.xer").exists());
    let r = convert_file(&m, &out("w.xer"), &Options { activities: Activities::Elements, ..Options::default() })?;
    assert_eq!(r.tables.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["CALENDAR", "PROJECT", "PROJWBS", "TASK", "TASKPRED"]);

    // 5. formats
    let f = formats_json();
    for n in ["csv", "xlsx", "sqlite", "parquet", "duckdb", "xer", "obj", "glb", "gltf", "usd"] {
        assert!(f.as_array().unwrap().iter().any(|x| x["name"] == n), "{n}");
    }
    std::fs::remove_dir_all(&dir)?;
    println!("convert tests: ok");
    Ok(())
}
