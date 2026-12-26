//! The quantities the writer states are those of the shape it writes.

use ifcnext::geom::{Kernel, Settings};
use ifcnext::query::{FieldValue, Query};
use ifcnext::Model;
use ifcnext_ops::ops::write;
use serde_json::{json, Value as Json};

/// The file that `spec` describes.
fn created(name: &str, spec: Json) -> Model {
    let path = std::env::temp_dir().join(format!("ifcnext_ops_quantities_{name}_{}.ifc", std::process::id()));
    let mut spec = spec;
    spec["path"] = json!(path.to_string_lossy());
    spec["overwrite"] = json!(true);
    let r = write::create(&spec).unwrap();
    assert_eq!(r["summary"]["warnings"], json!([]));
    let m = Model::from_bytes(std::fs::read(&path).unwrap()).unwrap();
    std::fs::remove_file(&path).unwrap();
    m
}

/// Volume of the shape of element `id`, in m³.
fn volume(k: &Kernel, id: u64) -> f64 {
    let shape = k.shape(id).unwrap().unwrap();
    let unit = k.length_unit;
    let tetrahedra = shape.parts.iter().map(|p| {
        let v = &p.mesh.pos;
        p.mesh.tri.iter().map(|t| v[t[0] as usize].dot(v[t[1] as usize].cross(v[t[2] as usize]))).sum::<f64>()
    });
    tetrahedra.sum::<f64>() / 6.0 * unit * unit * unit
}

#[test]
fn stated_and_real_volumes_agree() {
    // openings that share a part, holes that share a part and reach over the edge, extensions
    let m = created(
        "volumes",
        json!({"units": "mm", "ops": [
            {"op": "storey", "name": "L1"},
            {"op": "wall", "name": "extended", "start": [0, 0], "end": [5000, 0], "thickness": 300, "height": 3000, "extend_start": 150, "extend_end": 150},
            {"op": "wall", "name": "trimmed", "start": [0, 1000], "end": [5000, 1000], "thickness": 300, "height": 3000, "extend_start": -500, "extend_end": 100},
            {"op": "wall", "name": "openings", "start": [0, 2000], "end": [5000, 2000], "thickness": 300, "height": 3000, "openings": [
                {"offset": 1000, "width": 1000, "height": 2100}, {"offset": 1500, "width": 1500, "height": 1200, "sill": 900}, {"offset": 4000, "width": 500, "height": 500, "sill": 1000}]},
            {"op": "slab", "name": "holes", "rect": [0, 0, 5000, 4000], "thickness": 200, "holes": [
                [[1000, 1000], [2000, 1000], [2000, 2000], [1000, 2000]], [[1500, 1500], [3000, 1500], [3000, 2500], [1500, 2500]], [[4500, 1000], [5500, 1000], [5500, 2000], [4500, 2000]]]},
        ]}),
    );
    let k = Kernel::new(&m, Settings::default());
    let mut seen = 0;
    for (types, field, expected) in [("IfcWall", "Qto_WallBaseQuantities.NetVolume", vec![4.77, 4.14, 4.5 - 0.3 * (2.1 + 1.8 - 0.6 + 0.25)]), ("IfcSlab", "Qto_SlabBaseQuantities.NetVolume", vec![0.2 * (20.0 - 1.0 - 1.5 + 0.25 - 0.5)])] {
        let mut expected = expected.into_iter();
        Query { types: vec![types.into()], select: Some(vec!["name".into(), field.into()]), ..Query::default() }
            .run(&m, |r| {
                let stated = r.get(field).and_then(FieldValue::as_num).unwrap();
                let (real, expected) = (volume(&k, r.id), expected.next().unwrap());
                assert!((stated - expected).abs() < 1e-6 && (real - expected).abs() < 1e-6, "{:?}: {stated} m³ stated, {real} m³ in the shape, {expected} m³ expected", r.get("name"));
                seen += 1;
                true
            })
            .unwrap();
    }
    assert_eq!(seen, 4);
}

#[test]
fn a_seed_may_be_a_number() {
    let guid = |seed: Json| {
        let m = created("seed", json!({"seed": seed, "ops": [{"op": "storey", "name": "L1"}, {"op": "box", "min": [0, 0, 0], "max": [1, 1, 1]}]}));
        let mut guid = String::new();
        Query { types: vec!["IfcBuildingElementProxy".into()], ..Query::default() }.run(&m, |r| { guid = r.get("guid").unwrap().to_text(); true }).unwrap();
        guid
    };
    let number = guid(json!(2026));
    assert_eq!(number, guid(json!(2026)));
    assert_eq!(number, guid(json!("2026")));
    assert_ne!(number, guid(json!(2027)));
    let e = write::create(&json!({"path": "x.ifc", "seed": [1], "ops": []})).unwrap_err();
    assert!(e.message.contains("seed must be text or a number"), "{}", e.message);
}
