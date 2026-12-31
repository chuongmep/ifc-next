//! `ifcnext write`: glTF / GLB / OBJ + sidecar → IFC, checked by reading the
//! result back with the same binary (validate, elements, convert).

mod common;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn data(name: &str) -> String {
    format!("{}/../ifcnext-core/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn run(args: &[&str]) -> Output {
    common::ifcnext().args(args).output().expect("run ifcnext")
}

fn ok(args: &[&str]) -> String {
    let o = run(args);
    assert!(o.status.success(), "{args:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn tmp(name: &str) -> PathBuf {
    // Windows reuses process ids: wipe a folder left by an earlier run once, or
    // `create` without --overwrite trips on its old outputs
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let d = DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("ifcnext-cli-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    });
    d.join(name)
}

fn p(b: &Path) -> &str {
    b.to_str().unwrap()
}

fn b64(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            s.push(if k <= c.len() { T[(n >> (18 - 6 * k)) as usize & 63] as char } else { '=' });
        }
    }
    s
}

fn records(out: &str) -> Vec<Value> {
    out.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

/// A hand-made glTF (data URI, TRS nodes, a shared mesh, a scaled parent).
fn gltf() -> String {
    let pos: [f32; 24] = [0., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0., 0., 0., 1., 1., 0., 1., 1., 1., 1., 0., 1., 1.];
    // glTF is Y-up: these indices make an outward-facing unit cube either way
    let idx: [u16; 36] = [0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
    let mut bin = vec![];
    pos.iter().for_each(|x| bin.extend_from_slice(&x.to_le_bytes()));
    idx.iter().for_each(|x| bin.extend_from_slice(&x.to_le_bytes()));
    json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 1, 2]}],
        "nodes": [
            {"name": "Wall A", "mesh": 0, "translation": [10, 0, 0], "extras": {"Mark": "W-01", "ifc": {"tag": "T1"}}},
            {"name": "Door 1", "mesh": 0, "translation": [0, 3, 0], "rotation": [0, std::f64::consts::FRAC_1_SQRT_2, 0, std::f64::consts::FRAC_1_SQRT_2]},
            {"name": "Group", "scale": [2, 2, 2], "children": [3]},
            {"name": "Scaled box", "mesh": 0}
        ],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1, "material": 0}]}],
        "materials": [{"name": "Brick", "pbrMetallicRoughness": {"baseColorFactor": [0.8, 0.3, 0.2, 1.0]}}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 8, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5123, "count": 36, "type": "SCALAR"}
        ],
        "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": 96}, {"buffer": 0, "byteOffset": 96, "byteLength": 72}],
        "buffers": [{"byteLength": bin.len(), "uri": format!("data:application/octet-stream;base64,{}", b64(&bin))}]
    })
    .to_string()
}

#[test]
fn gltf_with_sidecar() {
    let src = tmp("scene.gltf");
    std::fs::write(&src, gltf()).unwrap();
    let meta = tmp("scene.json");
    std::fs::write(
        &meta,
        json!({
            "schema": "IFC4", "units": "mm", "project": "Sidecar test", "seed": "cli",
            "storeys": [{"name": "Ground", "elevation": 0}, {"name": "First", "elevation": 3000}],
            "types": [{"class": "IfcWall", "name": "Brick wall", "psets": {"Pset_WallCommon": {"LoadBearing": true}}}],
            "elements": [
                {"match": "Wall*", "class": "IfcWall", "type": "Brick wall", "psets": {"Pset_WallCommon": {"IsExternal": true}},
                 "quantities": {"Qto_WallBaseQuantities": {"Length": 1000}}},
                {"match": "Door*", "class": "IfcDoor", "storey": "First"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let out = tmp("scene.ifc");
    let s = ok(&["--format", "json", "write", p(&src), p(&out), "--meta", p(&meta)]);
    let v: Value = serde_json::from_str(&s).unwrap();
    assert_eq!(v["elements"], 3, "{v}");
    assert_eq!(v["storeys"], 2);
    assert_eq!(v["items"], 2, "the shared mesh is written once for the two rigid nodes: {v}");
    assert!(ok(&["validate", p(&out)]).contains("0 problem(s)"));

    let els = records(&ok(&["-f", "ndjson", "elements", p(&out), "-t", "IfcWall,IfcDoor,IfcBuildingElementProxy", "-s", "type,name,storey,tag,material,type_name,Pset_WallCommon.IsExternal,Pset_WallCommon.LoadBearing,Extras.Mark"]));
    let get = |n: &str| els.iter().find(|r| r["name"] == n).unwrap_or_else(|| panic!("{n} in {els:?}")).clone();
    let wall = get("Wall A");
    assert_eq!(wall["type"], "IFCWALL");
    assert_eq!(wall["storey"], "Ground");
    assert_eq!(wall["tag"], "T1");
    assert_eq!(wall["material"], "Brick");
    assert_eq!(wall["type_name"], "Brick wall");
    assert_eq!(wall["Pset_WallCommon.IsExternal"], true);
    assert_eq!(wall["Pset_WallCommon.LoadBearing"], true);
    assert_eq!(wall["Extras.Mark"], "W-01");
    assert_eq!(get("Door 1")["type"], "IFCDOOR");
    assert_eq!(get("Door 1")["storey"], "First");
    assert_eq!(get("Scaled box")["type"], "IFCBUILDINGELEMENTPROXY");

    // geometry: glTF Y-up metres → IFC Z-up millimetres
    let obj = tmp("scene_back.obj");
    let err = String::from_utf8_lossy(&run(&["convert", p(&out), p(&obj)]).stderr).into_owned();
    assert!(err.contains("3 products") && err.contains("0 failed"), "{err}");
    let text = std::fs::read_to_string(&obj).unwrap();
    let verts: Vec<[f64; 3]> = text.lines().filter(|l| l.starts_with("v ")).map(|l| {
        let v: Vec<f64> = l[2..].split_whitespace().map(|x| x.parse().unwrap()).collect();
        [v[0], v[1], v[2]]
    }).collect();
    // OBJ output is in metres, Z-up: the wall cube spans x 10..11, y -1..0, z 0..1;
    // the 2x scaled box reaches 2 m; the door is lifted to z 3..4
    let has = |f: &dyn Fn(&[f64; 3]) -> bool| verts.iter().any(f);
    assert!(has(&|v| (v[0] - 11.0).abs() < 1e-4 && (v[1] + 1.0).abs() < 1e-4 && (v[2] - 1.0).abs() < 1e-4), "wall corner");
    assert!(has(&|v| (v[0] - 2.0).abs() < 1e-4 && (v[1] + 2.0).abs() < 1e-4 && (v[2] - 2.0).abs() < 1e-4), "scaled box corner");
    assert!(has(&|v| (v[2] - 4.0).abs() < 1e-4), "door top");
    assert!(verts.iter().all(|v| v[2] > -1e-4), "Z-up: nothing below ground");
}

#[test]
fn glb_round_trip_keeps_classes_names_and_guids() {
    let glb = tmp("geom.glb");
    let o = run(&["convert", &data("wall_opening.ifc"), p(&glb)]);
    assert!(o.status.success());
    let out = tmp("geom_rt.ifc");
    let s = ok(&["write", p(&glb), p(&out), "--schema", "IFC2X3"]);
    assert!(s.contains("2 elements"), "{s}");
    assert!(ok(&["validate", p(&out)]).contains("0 problem(s)"));
    let els = records(&ok(&["-f", "ndjson", "elements", p(&out), "-t", "IfcWall,IfcSlab", "-s", "type,guid,name"]));
    assert_eq!(els.len(), 2, "{els:?}");
    assert!(els.iter().any(|r| r["type"] == "IFCWALL" && r["guid"] == "0aS3BCk291UvhgP2a6eflL" && r["name"] == "Wall 'A'"), "{els:?}");
    assert!(els.iter().any(|r| r["type"] == "IFCSLAB" && r["guid"] == "0dS3BCk291UvhgP2a6eflL"), "{els:?}");
    assert!(std::fs::read_to_string(&out).unwrap().contains("FILE_SCHEMA(('IFC2X3'))"));
    let err = String::from_utf8_lossy(&run(&["convert", p(&out), p(&tmp("again.glb"))]).stderr).into_owned();
    assert!(err.contains("2 products") && err.contains("0 failed"), "{err}");
}

#[test]
fn obj_input() {
    let obj = tmp("two.obj");
    std::fs::write(tmp("two.mtl"), "newmtl red\nKd 1 0 0\nd 0.5\n").unwrap();
    std::fs::write(
        &obj,
        "mtllib two.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\no Floor\nusemtl red\nf 1 2 3 4\no Roof\nv 0 0 3\nv 1 0 3\nv 1 1 3\nf -3 -2 -1\n",
    )
    .unwrap();
    let out = tmp("two.ifc");
    let s = ok(&["write", p(&obj), p(&out), "--up", "z", "--class", "IfcSlab"]);
    assert!(s.contains("2 elements"), "{s}");
    assert!(ok(&["validate", p(&out)]).contains("0 problem(s)"));
    let els = records(&ok(&["-f", "ndjson", "elements", p(&out), "-t", "IfcSlab", "-s", "name,material"]));
    assert_eq!(els.len(), 2);
    assert!(els.iter().any(|r| r["name"] == "Floor" && r["material"] == "red"));
    assert!(std::fs::read_to_string(&out).unwrap().contains("IFCSURFACESTYLERENDERING(#") );
}

#[test]
fn a_file_that_is_read_is_not_written_over() {
    let d = tmp("own_input");
    std::fs::create_dir_all(&d).unwrap();
    let file = |name: &str, bytes: &[u8]| {
        std::fs::write(d.join(name), bytes).unwrap();
        d.join(name)
    };
    let obj = file("a.obj", b"mtllib a.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl Red\nf 1 2 3\n");
    let mtl = file("a.mtl", b"newmtl Red\nKd 1 0 0\n");
    let meta = file("meta.json", b"{}");
    let mut bin = vec![];
    [0f32, 0., 0., 1., 0., 0., 0., 1., 0.].iter().for_each(|x| bin.extend_from_slice(&x.to_le_bytes()));
    let buffer = file("a.bin", &bin);
    let doc = json!({
        "asset": {"version": "2.0"}, "nodes": [{"name": "T", "mesh": 0}], "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
        "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}], "bufferViews": [{"buffer": 0, "byteLength": 36}],
        "buffers": [{"uri": "a.bin", "byteLength": 36}],
    });
    let gltf = file("a.gltf", doc.to_string().as_bytes());
    for (input, output) in [(&obj, &obj), (&obj, &mtl), (&obj, &meta), (&gltf, &gltf), (&gltf, &buffer)] {
        let before = std::fs::read(output).unwrap();
        let o = run(&["write", p(input), p(output), "--meta", p(&meta)]);
        assert_eq!(o.status.code(), Some(2), "{output:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("is the input: write the output to another file"), "{o:?}");
        assert_eq!(std::fs::read(output).unwrap(), before, "{output:?}");
    }
    // an older result is replaced, as before
    let out = file("old.ifc", b"old");
    for input in [&obj, &gltf] {
        ok(&["write", p(input), p(&out), "--meta", p(&meta)]);
        ok(&["validate", p(&out)]);
    }
}

/// The sum of the triangles of `ifc`, in m².
fn surface(ifc: &Path) -> f64 {
    let obj = ifc.with_extension("out.obj");
    ok(&["convert", p(ifc), p(&obj)]);
    let text = std::fs::read_to_string(obj).unwrap();
    let numbers = |l: &str| -> Vec<f64> { l.split_whitespace().skip(1).map(|w| w.split('/').next().unwrap().parse().unwrap()).collect() };
    let v: Vec<Vec<f64>> = text.lines().filter(|l| l.starts_with("v ")).map(numbers).collect();
    let area = |f: Vec<f64>| {
        let c: Vec<&Vec<f64>> = f.iter().map(|i| &v[*i as usize - 1]).collect();
        let e = |k: usize| [c[k][0] - c[0][0], c[k][1] - c[0][1], c[k][2] - c[0][2]];
        let (a, b) = (e(1), e(2));
        (0..3).map(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]).map(|x| x * x).sum::<f64>().sqrt() / 2.0
    };
    text.lines().filter(|l| l.starts_with("f ")).map(|l| area(numbers(l))).sum()
}

#[test]
fn obj_faces_may_be_concave() {
    // an arrow head from either side, one from another first corner, and an L
    for (name, points, area) in [
        ("arrow", vec![[0, 0], [4, 0], [4, 4], [2, 1], [0, 4]], 10.0),
        ("turned", vec![[0, 4], [2, 1], [4, 4], [4, 0], [0, 0]], 10.0),
        ("dart", vec![[4, 0], [0, 4], [1, 0], [0, -4]], 12.0),
        ("l", vec![[3, 1], [1, 1], [1, 3], [0, 3], [0, 0], [3, 0]], 5.0),
    ] {
        let obj = tmp(&format!("concave_{name}.obj"));
        let mut text = String::new();
        points.iter().for_each(|[x, y]| text += &format!("v {x} {y} 0\n"));
        text += &format!("f {}\n", (1..=points.len()).map(|i| i.to_string()).collect::<Vec<_>>().join(" "));
        std::fs::write(&obj, text).unwrap();
        let out = obj.with_extension("ifc");
        ok(&["write", p(&obj), p(&out)]);
        assert!((surface(&out) - area).abs() < 1e-6, "{name}: {}", surface(&out));
    }
}

#[test]
fn obj_text_of_other_programs() {
    let obj = tmp("other.obj");
    // Latin-1, a face over two lines, no material file
    std::fs::write(&obj, b"mtllib gone.mtl\no T\xfcr\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 \\\n 3 4\nf 1 x 3\n").unwrap();
    let out = tmp("other.ifc");
    let o = run(&["write", p(&obj), p(&out)]);
    assert!(String::from_utf8_lossy(&o.stderr).contains("other.obj:9: bad face"), "{o:?}");
    let text = std::fs::read(&obj).unwrap();
    std::fs::write(&obj, &text[..text.len() - b"f 1 x 3\n".len()]).unwrap();
    let said = ok(&["write", p(&obj), p(&out)]);
    assert!(said.contains("is not UTF-8: its names are read as Latin-1") && said.contains("gone.mtl cannot be read"), "{said}");
    assert!(said.contains("2 triangles"), "{said}");
    assert!(ok(&["elements", p(&out)]).contains("T\u{fc}r"));
}

#[test]
fn a_sidecar_that_does_nothing_is_said() {
    let (obj, meta, out) = (tmp("side.obj"), tmp("side.json"), tmp("side.ifc"));
    std::fs::write(&obj, "o Wall 1\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
    let with = |v: Value| {
        std::fs::write(&meta, v.to_string()).unwrap();
        run(&["write", p(&obj), p(&out), "--meta", p(&meta)])
    };
    let said = |v: Value| String::from_utf8(with(v).stdout).unwrap();
    assert!(said(json!({"elments": []})).contains("warning: --meta: \"elments\" is not known and was ignored. Did you mean elements?"));
    let two = said(json!({"_note": "x", "elements": [{"match": "Wall*", "class": "IfcWall"}, {"match": "Dor*", "class": "IfcDoor"}]}));
    assert!(two.contains("warning: --meta: elements[1]: no object has a name like \"Dor*\"") && !two.contains("elements[0]") && !two.contains("_note"), "{two}");
    let o = with(json!({"elements": {"match": "*"}}));
    assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains("\"elements\" is a list"), "{o:?}");
    std::fs::write(&obj, "o Nothing\nv 0 0 0\n").unwrap();
    assert!(said(json!({})).contains("has no object with faces"));
}

#[test]
fn write_errors() {
    assert_eq!(run(&["write", "x.dae", p(&tmp("x.ifc"))]).status.code(), Some(2));
    assert_eq!(run(&["write", "missing.glb", p(&tmp("x.ifc"))]).status.code(), Some(2));
    let bad = tmp("bad.obj");
    std::fs::write(&bad, "v 0 0 0\nf 1 2 3\n").unwrap();
    let o = run(&["-f", "json", "write", p(&bad), p(&tmp("bad.ifc"))]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("out of range"));
    let side = tmp("bad.json");
    std::fs::write(&side, r#"{"schema":"IFC9"}"#).unwrap();
    std::fs::write(tmp("ok.obj"), "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
    let o = run(&["write", p(&tmp("ok.obj")), p(&tmp("ok.ifc")), "--meta", p(&side)]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("unsupported schema"));
}

/// `ifcnext create`, then `ifcnext edit` (to a new file and in place), then
/// `ifcnext validate` and `ifcnext elements` on the result.
#[test]
fn edit_command() {
    let spec = tmp("edit_house.json");
    std::fs::write(&spec, json!({"units": "mm", "ops": [
        {"op": "storey", "name": "Level 1"},
        {"op": "wall", "name": "W1", "start": [0, 0], "end": [5000, 0], "thickness": 200, "height": 3000, "openings": [{"offset": 1000, "width": 900, "height": 2100}]},
        {"op": "slab", "name": "S1", "rect": [0, 0, 5000, 4000], "thickness": 200}]}).to_string()).unwrap();
    let src = tmp("edit_house.ifc");
    ok(&["create", p(&spec), "-o", p(&src)]);
    let recs: Value = serde_json::from_str(&ok(&["elements", p(&src), "-t", "IfcWall,IfcSlab", "-s", "id,name", "--format", "json"])).unwrap();
    let id = |name: &str| recs.as_array().unwrap().iter().find(|r| r["name"] == name).unwrap()["id"].as_u64().unwrap();
    let ops = tmp("edit_ops.json");
    std::fs::write(&ops, json!([
        {"op": "set_attribute", "id": id("S1"), "attribute": "Name", "value": "Floor"},
        {"op": "set_property", "element": id("S1"), "pset": "Pset_SlabCommon", "name": "LoadBearing", "value": true},
        {"op": "delete_element", "id": id("W1")},
        {"op": "column", "storey": "Level 1", "name": "C1", "at": [500, 500], "width": 300, "height": 3000}
    ]).to_string()).unwrap();
    let out = tmp("edit_house_out.ifc");
    let _ = std::fs::remove_file(&out);
    let text = ok(&["edit", p(&src), p(&ops), "-o", p(&out)]);
    assert!(text.starts_with("wrote ") && text.contains("4 operation(s)"), "{text}");
    assert!(ok(&["validate", p(&out)]).contains(" 0 problem(s)"));
    let recs: Value = serde_json::from_str(&ok(&["elements", p(&out), "-s", "type,name,storey,Pset_SlabCommon.LoadBearing", "--format", "json"])).unwrap();
    let names: Vec<&str> = recs.as_array().unwrap().iter().filter_map(|r| r["name"].as_str()).collect();
    assert!(names.contains(&"Floor") && names.contains(&"C1") && !names.contains(&"W1"), "{recs}");
    assert!(recs.to_string().contains("\"Pset_SlabCommon.LoadBearing\":true"), "{recs}");
    // the output exists now: replacing it needs --overwrite
    let o = run(&["edit", p(&src), p(&ops), "-o", p(&out)]);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("exists"));
    // in place, from stdin; a failing op leaves the file alone
    let before = std::fs::read(&src).unwrap();
    let mut child = common::ifcnext().args(["edit", p(&src), "-"]).stdin(std::process::Stdio::piped()).output_with(r#"[{"op":"delete_element","id":99999}]"#);
    assert!(!child.status.success());
    assert_eq!(std::fs::read(&src).unwrap(), before);
    child = common::ifcnext().args(["--format", "json", "edit", p(&src), "-"]).stdin(std::process::Stdio::piped()).output_with(&json!({"ops": [{"op": "set_attribute", "id": id("W1"), "attribute": "Tag", "value": "T-1"}]}).to_string());
    assert!(child.status.success(), "{}", String::from_utf8_lossy(&child.stderr));
    let v: Value = serde_json::from_slice(&child.stdout).unwrap();
    assert_eq!(v["saved"]["changed"], 1);
    assert!(std::fs::read_to_string(&src).unwrap().contains("'T-1'"));
}

trait OutputWith {
    fn output_with(&mut self, input: &str) -> Output;
}
impl OutputWith for Command {
    fn output_with(&mut self, input: &str) -> Output {
        use std::io::Write;
        let mut c = self.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        c.wait_with_output().unwrap()
    }
}

/// L9: hostile glTF accessors and buffer URIs are input errors (exit 2), not
/// panics, aborts or reads of other files.
#[test]
fn hostile_gltf_is_refused() {
    let write = |name: &str, doc: Value| -> (Option<i32>, String) {
        let src = tmp(name);
        std::fs::write(&src, doc.to_string()).unwrap();
        let o = run(&["write", p(&src), p(&tmp(&format!("{name}.ifc")))]);
        (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    let scene = |accessors: Value, views: Value, buffers: Value| {
        json!({"asset": {"version": "2.0"}, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
               "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
               "accessors": accessors, "bufferViews": views, "buffers": buffers})
    };
    let bin = format!("data:application/octet-stream;base64,{}", b64(&[0u8; 36]));
    let one_buffer = json!([{"byteLength": 36, "uri": bin}]);
    let view = json!([{"buffer": 0, "byteOffset": 0, "byteLength": 36}]);
    let cases = [
        // 4e18 zero vertices (no bufferView): was a multi-exabyte allocation
        ("zeros.gltf", scene(json!([{"count": 4_000_000_000_000_000_000u64, "type": "VEC3", "componentType": 5126}]), json!([]), json!([]))),
        // count * stride overflows usize
        ("overflow.gltf", scene(json!([{"bufferView": 0, "count": u64::MAX, "type": "VEC3", "componentType": 5126}]), view.clone(), one_buffer.clone())),
        // more vertices than the buffer holds: refused before allocating
        ("past.gltf", scene(json!([{"bufferView": 0, "count": 1_000_000_000_000u64, "type": "VEC3", "componentType": 5126}]), view.clone(), one_buffer.clone())),
        ("offset.gltf", scene(json!([{"bufferView": 0, "byteOffset": u64::MAX, "count": 1, "type": "VEC3", "componentType": 5126}]), view.clone(), one_buffer.clone())),
        // a stride of 0 would repeat one vertex forever
        ("stride.gltf", scene(json!([{"bufferView": 0, "count": 1_000_000_000_000u64, "type": "VEC3", "componentType": 5126}]), json!([{"buffer": 0, "byteLength": 36, "byteStride": 0}]), one_buffer.clone())),
    ];
    for (name, doc) in cases {
        let (code, err) = write(name, doc);
        assert_eq!(code, Some(2), "{name}: {err}");
        assert!(!err.contains("panick") && !err.contains("memory allocation"), "{name}: {err}");
    }
    // buffer files must stay inside the glTF's folder
    let secret = tmp("secret.bin");
    std::fs::write(&secret, [0u8; 36]).unwrap();
    let abs = std::fs::canonicalize(&secret).unwrap().to_string_lossy().trim_start_matches(r"\?\").to_string();
    let accessor = json!([{"bufferView": 0, "count": 3, "type": "VEC3", "componentType": 5126}]);
    for uri in ["../secret.bin", "sub/../../secret.bin", abs.as_str(), "/etc/passwd", "file:///etc/passwd"] {
        let (code, err) = write("uri.gltf", scene(accessor.clone(), view.clone(), json!([{"byteLength": 36, "uri": uri}])));
        assert_eq!(code, Some(2), "{uri}: {err}");
        assert!(err.contains("only a relative path inside the file's folder"), "{uri}: {err}");
    }
    // a relative file next to the glTF is still read
    std::fs::write(tmp("mesh.bin"), [0u8; 36]).unwrap();
    let (code, err) = write("rel.gltf", scene(accessor, view, json!([{"byteLength": 36, "uri": "mesh.bin"}])));
    assert!(!err.contains("only a relative path"), "{err}");
    assert!(code == Some(0) || code == Some(2), "{err}");
}

#[test]
fn mirrored_nodes_keep_their_outside() {
    let mut scene: Value = serde_json::from_str(&gltf()).unwrap();
    scene["scenes"] = json!([{"nodes": [0, 1, 2]}]);
    scene["nodes"] = json!([
        {"name": "Mirrored", "mesh": 0, "scale": [-1, 1, 1]},
        {"name": "Mirrored twice", "mesh": 0, "scale": [-1, 1, -2]},
        {"name": "Group", "scale": [1, -3, 1], "children": [3]},
        {"name": "Mirrored by its group", "mesh": 0}
    ]);
    let src = tmp("mirrored.gltf");
    std::fs::write(&src, scene.to_string()).unwrap();
    let (out, obj) = (tmp("mirrored.ifc"), tmp("mirrored.obj"));
    ok(&["write", p(&src), p(&out)]);
    assert!(run(&["convert", p(&out), p(&obj)]).status.success());

    // the signed volume is positive when the faces look out
    let (mut points, mut volumes) = (vec![], vec![]);
    for line in std::fs::read_to_string(&obj).unwrap().lines() {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("g") => volumes.push(0.0),
            Some("v") => points.push(words.map(|w| w.parse::<f64>().unwrap()).collect::<Vec<_>>()),
            Some("f") => {
                let c: Vec<&Vec<f64>> = words.map(|w| &points[w.split('/').next().unwrap().parse::<usize>().unwrap() - 1]).collect();
                let (a, b, c) = (c[0], c[1], c[2]);
                let det = a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
                *volumes.last_mut().unwrap() += det / 6.0;
            }
            _ => {}
        }
    }
    volumes.sort_by(f64::total_cmp);
    assert_eq!(volumes.iter().map(|v| v.round()).collect::<Vec<_>>(), [1.0, 2.0, 3.0], "{volumes:?}");
}
