//! `info` with `points`: where points of a model are on the map.

use ifcnext_ops::ops::{edit, model, write};
use serde_json::{json, Value as Json};

#[test]
fn points_of_a_model_are_put_on_the_map() {
    let dir = std::env::temp_dir().join(format!("ifcnext_map_points_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("house.ifc").to_string_lossy().into_owned();
    write::create(&json!({"path": path, "overwrite": true, "units": "mm", "ops": [{"op": "storey", "name": "L1"}, {"op": "slab", "rect": [0, 0, 4000, 3000], "thickness": 200}]})).unwrap();
    let info = |req: Json| -> Result<Json, String> {
        let m = model::open(&json!({"path": path})).unwrap();
        m.call("info", &req, &[]).map(|o| serde_json::from_slice(&o.json).unwrap()).map_err(|e| format!("{}: {}", e.code, e.message))
    };
    let e = info(json!({"points": [[0, 0, 0]]})).unwrap_err();
    assert!(e.contains("does not say where the model is"), "{e}");
    edit::edit(&json!({"path": path, "ops": [{"op": "set_map_position", "crs": "EPSG:25832", "east": 691000.5, "north": 5334000.25, "height": 512, "rotation": 90}]})).unwrap();
    // metres in the model, whatever its unit; its x axis points north
    let expected = json!([[691000.5, 5334000.25, 512.0], [690998.5, 5334001.25, 515.0]]);
    let r = info(json!({"points": [[0, 0, 0], [1, 2, 3]]})).unwrap();
    assert_eq!(r["map_position"]["points"], expected);
    assert_eq!(r["map_position"]["rotation"], 90.0);
    assert_eq!(info(json!({"points": "0,0,0; 1,2,3"})).unwrap()["map_position"]["points"], expected);
    assert!(info(json!({})).unwrap()["map_position"].get("points").is_none());
    for bad in [json!("1,2"), json!([[1, 2]]), json!([1, 2, 3]), json!("a,b,c"), json!(5)] {
        assert!(info(json!({"points": bad})).unwrap_err().contains("points must be a list"));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
