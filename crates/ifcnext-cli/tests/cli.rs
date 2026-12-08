//! Runs the real `ifcnext` binary against the library's test fixtures.

use std::path::PathBuf;
use std::process::{Command, Output};

fn data(name: &str) -> String {
    format!("{}/../ifcnext/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(args).output().expect("run ifcnext")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ifcnext-cli-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

#[test]
fn info() {
    let o = run(&["info", &data("wall_opening.ifc"), "--top", "0"]);
    assert!(o.status.success());
    let s = stdout(&o);
    assert!(s.contains("schema        IFC4"));
    assert!(s.contains("length unit   0.001 m"));
    assert!(s.contains("IFCWALL"));
}

#[test]
fn validate() {
    assert!(run(&["validate", &data("geometry.ifc")]).status.success());
    let bad = run(&["validate", &data("broken.ifc")]);
    assert_eq!(bad.status.code(), Some(1));
    let s = stdout(&bad);
    assert!(s.contains("duplicate id #1"), "{s}");
    assert!(s.contains("dangling reference #99"), "{s}");
    assert!(s.contains("3 problem(s)"), "{s}");
}

#[test]
fn query() {
    let o = run(&["query", &data("wall_opening.ifc"), "#114", "IfcSlab"]);
    assert!(o.status.success());
    assert_eq!(stdout(&o), "#114=IFCCOLOURRGB($,1.,0.,0.);\n#300=IFCSLAB('0dS3BCk291UvhgP2a6eflL',$,'Slab',$,$,#301,#310,$,.FLOOR.);\n");
    let j = run(&["query", &data("wall_opening.ifc"), "--json", "401"]);
    assert_eq!(stdout(&j).trim(), r#"{"id":401,"type":"IFCPROPERTYSINGLEVALUE","args":["IsExternal",null,true,null]}"#);
    assert_eq!(run(&["query", &data("wall_opening.ifc"), "#999"]).status.code(), Some(1));
}

#[test]
fn tree_and_props() {
    let t = stdout(&run(&["tree", &data("wall_opening.ifc")]));
    assert!(t.starts_with("IFCPROJECT #1 \"Demo École\"\n  IFCSITE #30"), "{t}");
    assert!(t.contains("        IFCWALL #100 \"Wall 'A'\""));
    let p = stdout(&run(&["props", &data("wall_opening.ifc"), "--id", "100"]));
    assert!(p.contains(r#""FireRating":"REI60""#), "{p}");
}

#[test]
fn convert_all_formats() {
    for ext in ["glb", "obj", "stl"] {
        let out = tmp(&format!("wall.{ext}"));
        let o = run(&["convert", &data("wall_opening.ifc"), out.to_str().unwrap(), "--center"]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("2 products") && err.contains("0 failed"), "{err}");
        assert!(std::fs::metadata(&out).unwrap().len() > 100);
    }
    assert!(tmp("wall.mtl").exists());
    let o = run(&["-j", "2", "convert", &data("geometry.ifc"), tmp("g.glb").to_str().unwrap(), "--exclude", "IfcColumn", "--segments", "12"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("18 products") && err.contains("0 failed"), "{err}");
    // unsupported format
    assert_eq!(run(&["convert", &data("geometry.ifc"), "x.dae"]).status.code(), Some(2));
    // missing file
    assert_eq!(run(&["info", "does-not-exist.ifc"]).status.code(), Some(2));
}
