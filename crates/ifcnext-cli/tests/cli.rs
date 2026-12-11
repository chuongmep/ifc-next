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
    // ... also when its name contains "pipe" (it used to pass for a closed stdout)
    assert_eq!(run(&["info", "no-pipeline.ifc"]).status.code(), Some(2));
}

fn json(o: &Output) -> serde_json::Value {
    serde_json::from_str(&stdout(o)).unwrap_or_else(|e| panic!("{e}: {}", stdout(o)))
}

#[test]
fn elements_for_agents() {
    let f = data("wall_opening.ifc");
    // full records as NDJSON
    let o = run(&["-f", "ndjson", "elements", &f, "--type", "IfcWall"]);
    assert!(o.status.success());
    let rec: serde_json::Value = serde_json::from_str(stdout(&o).lines().next().unwrap()).unwrap();
    assert_eq!(rec["id"], 100);
    assert_eq!(rec["name"], "Wall 'A'");
    assert_eq!(rec["storey"], "Level 1");
    assert_eq!(rec["props"]["Pset_WallCommon"]["FireRating"], "REI60");
    // filter + select as a JSON array
    let o = run(&["-f", "json", "elements", &f, "-w", "Pset_WallCommon.IsExternal=true", "-s", "id,name,Pset_WallCommon.FireRating"]);
    assert_eq!(json(&o), serde_json::json!([{"id": 100, "name": "Wall 'A'", "Pset_WallCommon.FireRating": "REI60"}]));
    // CSV
    let o = run(&["-f", "csv", "elements", &f, "--type", "IfcWall,IfcSlab", "-s", "id,type,storey"]);
    assert_eq!(stdout(&o), "id,type,storey\n100,IFCWALL,Level 1\n300,IFCSLAB,Level 1\n");
    // grouping and counting
    // grouping: rows of the `group` operation, printed as flat records
    let o = run(&["-f", "json", "elements", &f, "--type", "IfcWall,IfcSlab,IfcOpeningElement", "-g", "storey,type"]);
    let g = json(&o);
    assert_eq!(g.as_array().unwrap().len(), 3, "{g}");
    assert!(g.as_array().unwrap().contains(&serde_json::json!({"storey": "Level 1", "type": "IFCWALL", "count": 1})), "{g}");
    let o = run(&["-f", "ndjson", "elements", &f, "--type", "IfcWall,IfcSlab", "-g", "storey"]);
    assert_eq!(stdout(&o), "{\"count\":2,\"storey\":\"Level 1\"}\n");
    let o = run(&["-f", "csv", "elements", &f, "--type", "IfcWall,IfcSlab", "-g", "storey"]);
    assert_eq!(stdout(&o), "storey,count\nLevel 1,2\n");
    let o = run(&["-f", "json", "elements", &f, "--count", "-w", "name~wall"]);
    assert_eq!(json(&o), serde_json::json!({"count": 1}));
    // no match -> exit 1, bad filter -> exit 2 with a JSON error on stderr
    assert_eq!(run(&["elements", &f, "-w", "name=nothing"]).status.code(), Some(1));
    let bad = run(&["-f", "json", "elements", &f, "-w", "oops"]);
    assert_eq!(bad.status.code(), Some(2));
    let e: serde_json::Value = serde_json::from_str(String::from_utf8_lossy(&bad.stderr).trim()).unwrap();
    assert_eq!(e["error"]["code"], "bad_input");
}

#[test]
fn machine_formats_and_describe() {
    let f = data("wall_opening.ifc");
    let i = json(&run(&["-f", "json", "info", &f, "--top", "0"]));
    assert_eq!(i["schema"], "IFC4", "the ABI shape: one schema name");
    assert_eq!(i["schemas"][0], "IFC4");
    assert_eq!(i["units"]["length_m"], 0.001);
    assert!(i["types"]["IFCWALL"].as_u64() == Some(1));
    let v = json(&run(&["-f", "json", "validate", &data("broken.ifc")]));
    assert_eq!(v["valid"], false);
    assert_eq!(v["problem_count"], 3);
    let t = json(&run(&["-f", "json", "tree", &f]));
    assert_eq!(t[0]["type"], "IFCPROJECT");
    let q = run(&["-f", "ndjson", "query", &f, "IfcProperty*"]);
    assert_eq!(stdout(&q).lines().count(), 3);
    let d = json(&run(&["describe"]));
    let names: Vec<&str> = d["commands"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    for c in ["info", "validate", "index", "query", "elements", "tree", "props", "convert", "describe"] {
        assert!(names.contains(&c), "{c} missing from describe");
    }
    assert!(d["record_fields"].as_array().unwrap().iter().any(|x| x == "storey"));
    // missing file is a JSON io error
    let o = run(&["-f", "json", "info", "does-not-exist.ifc"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("\"code\":\"io\""), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn saved_index_is_used() {
    let src = tmp("indexed.ifc");
    std::fs::copy(data("wall_opening.ifc"), &src).unwrap();
    let o = run(&["-f", "json", "index", src.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let j = json(&o);
    assert!(j["index_bytes"].as_u64().unwrap() > 0);
    let i = json(&run(&["-f", "json", "info", src.to_str().unwrap()]));
    assert_eq!(i["index"]["saved"], true);
    let direct = stdout(&run(&["-f", "ndjson", "elements", src.to_str().unwrap()]));
    let rescanned = stdout(&run(&["--no-index", "-f", "ndjson", "elements", src.to_str().unwrap()]));
    assert_eq!(direct, rescanned);
}

#[test]
fn glb_is_split_when_large() {
    let out = tmp("split.glb");
    let o = run(&["-f", "json", "convert", &data("geometry.ifc"), out.to_str().unwrap(), "--glb-split-mb", "0"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let j = json(&o);
    let files = j["files"].as_array().unwrap();
    assert!(files.len() > 1, "{j}");
    for f in files {
        let b = std::fs::read(f.as_str().unwrap()).unwrap();
        assert_eq!(&b[..4], b"glTF");
        assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize, b.len());
    }
}

#[test]
fn create_from_spec() {
    let spec = tmp("house.json");
    std::fs::write(
        &spec,
        r#"{"units": "mm", "project": "House", "ops": [
            {"op": "storey", "name": "L1", "elevation": 0},
            {"op": "wall", "start": [0, 0], "end": [5000, 0], "thickness": 200, "height": 3000,
             "openings": [{"offset": 1000, "width": 900, "height": 2100}]},
            {"op": "slab", "rect": [0, 0, 5000, 4000], "thickness": 200}
        ]}"#,
    )
    .unwrap();
    let out = tmp("house.ifc");
    let o = run(&["create", spec.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(stdout(&o).contains("3 elements, 1 openings"), "{}", stdout(&o));
    let v = run(&["validate", out.to_str().unwrap()]);
    assert!(v.status.success(), "{}", stdout(&v));
    let o = run(&["-f", "json", "elements", out.to_str().unwrap(), "-t", "IfcDoor", "--count"]);
    assert!(stdout(&o).contains('1'), "{}", stdout(&o));
    // an existing output is kept unless --overwrite
    let before = std::fs::read(&out).unwrap();
    let o = run(&["create", spec.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("exists"), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(std::fs::read(&out).unwrap(), before);
    let o = run(&["create", spec.to_str().unwrap(), "-o", out.to_str().unwrap(), "--overwrite"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // errors name the operation and leave no file
    std::fs::write(&spec, r#"{"ops": [{"op": "slab", "thickness": 0.2}]}"#).unwrap();
    let bad = tmp("bad.ifc");
    let o = run(&["create", spec.to_str().unwrap(), "-o", bad.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("ops[0] (slab)"), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!bad.exists());
}

/// The read commands run the shared operations: same data shapes as the ABI.
#[test]
fn read_commands_match_the_operations() {
    use ifcnext_ops::ops::model;
    let f = data("wall_opening.ifc");
    let m = ifcnext::Model::open(&f).unwrap();
    let cli = json(&run(&["--no-index", "-f", "json", "info", &f, "--top", "0"]));
    let op = model::info(&m, &serde_json::json!({}));
    for (k, v) in op.as_object().unwrap() {
        assert_eq!(&cli[k], v, "info.{k}");
    }
    let req = serde_json::json!({"types": ["IfcWall", "IfcSlab"], "by": ["storey", "type"]});
    let cli = json(&run(&["-f", "json", "elements", &f, "-t", "IfcWall,IfcSlab", "-g", "storey,type"]));
    let rows: Vec<serde_json::Value> = model::group(&m, &req).unwrap()["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| serde_json::json!({"storey": r["keys"][0], "type": r["keys"][1], "count": r["count"]}))
        .collect();
    assert_eq!(cli, serde_json::Value::Array(rows));
    let cli = json(&run(&["-f", "json", "elements", &f, "-t", "IfcWall,IfcSlab", "--count"]));
    assert_eq!(cli, model::count(&m, &req).unwrap());
    // `query --json` records are those of the `get` operation
    let cli = stdout(&run(&["-f", "ndjson", "query", &f, "#100", "#401"]));
    let get: serde_json::Value = serde_json::from_str(&model::get(&m, &serde_json::json!({"ids": [100, 401]})).unwrap()).unwrap();
    let lines: Vec<serde_json::Value> = cli.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(serde_json::Value::Array(lines), get);
}
