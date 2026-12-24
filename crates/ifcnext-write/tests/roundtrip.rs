//! Write IFC files, read them back with the `ifcnext` reader and check that
//! everything survived: structure, counts, property sets, geometry.

use ifcnext::geom::{Kernel, Settings};
use ifcnext::{meta, Model, Value};
use ifcnext_write::*;

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("ifcnext-write-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

/// The same checks as `ifcnext validate`: every entity parses, ids are
/// unique, every reference resolves.
fn problems(m: &Model) -> Vec<String> {
    fn walk(v: &Value, m: &Model, id: u64, out: &mut Vec<String>) {
        match v {
            Value::Ref(r) if !m.contains(*r) => out.push(format!("#{id}: dangling reference #{r}")),
            Value::List(l) => l.iter().for_each(|x| walk(x, m, id, out)),
            Value::Typed(_, x) => walk(x, m, id, out),
            _ => {}
        }
    }
    let mut out: Vec<String> = m.duplicates.iter().map(|d| format!("duplicate #{d}")).collect();
    for e in m.iter() {
        match e.args() {
            Err(er) => out.push(er.0),
            Ok(a) => a.iter().for_each(|v| walk(v, m, e.id(), &mut out)),
        }
    }
    out
}

fn cube(size: f64) -> (Vec<f64>, Vec<u32>) {
    let s = size;
    let p = vec![0., 0., 0., s, 0., 0., s, s, 0., 0., s, 0., 0., 0., s, s, 0., s, s, s, s, 0., s, s];
    let i = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
    (p, i)
}

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6 * b.abs().max(1.0)
}

/// Build a small building through the public API.
fn build(path: &std::path::Path, schema: Schema, unit: LengthUnit) -> Summary {
    let k = 1.0 / unit.metres(); // metres → model units
    let mut w = Writer::create(path, Options { schema, length_unit: unit, project: "Round trip".into(), seed: Some("rt".into()), ..Options::default() }).unwrap();
    let l0 = w.add_storey(&StoreyDef { name: "Ground".into(), elevation: 0.0, ..Default::default() }).unwrap();
    let l1 = w.add_storey(&StoreyDef { name: "First".into(), elevation: 3.0 * k, ..Default::default() }).unwrap();
    let concrete = w.add_material("Concrete", Some([0.6, 0.6, 0.6, 1.0]), Some("Concrete")).unwrap();
    let wall_type = w
        .add_type(&TypeDef {
            class: "IfcWall".into(),
            name: Some("Basic 200".into()),
            predefined_type: Some("STANDARD".into()),
            material: Some(concrete),
            psets: vec![PropertySet { name: "Pset_WallCommon".into(), properties: vec![("LoadBearing".into(), PropValue::Bool(true))] }],
            ..Default::default()
        })
        .unwrap();
    // wall: 4 x 0.2 x 3 m extrusion on the first floor, rotated 90°
    let body = w.add_extrusion(&Extrusion::rectangle(4.0 * k, 0.2 * k, 3.0 * k)).unwrap();
    w.add_element(&ElementDef {
        class: "IfcWall".into(),
        name: Some("Wall École".into()),
        key: Some("wall-1".into()),
        storey: Some(l1),
        placement: Placement { origin: [10.0 * k, 0.0, 3.0 * k], x_axis: [0.0, 1.0, 0.0], z_axis: [0.0, 0.0, 1.0] },
        items: vec![body],
        type_id: Some(wall_type),
        material: Some(concrete),
        psets: vec![PropertySet {
            name: "Pset_WallCommon".into(),
            properties: vec![("IsExternal".into(), PropValue::Bool(true)), ("FireRating".into(), PropValue::text("REI60"))],
        }],
        quantities: vec![QuantitySet { name: "Qto_WallBaseQuantities".into(), quantities: vec![("Length".into(), QuantityKind::Length, 4.0 * k), ("NetVolume".into(), QuantityKind::Volume, 2.4)] }],
        ..Default::default()
    })
    .unwrap();
    // door: 1 m cube mesh at the ground floor, coloured
    let (p, i) = cube(1.0 * k);
    let m = w.add_mesh(&Mesh { positions: &p, indices: &i, color: Some([0.5, 0.3, 0.1, 1.0]) }).unwrap();
    let door = w
        .add_element(&ElementDef {
            class: "IfcDoor".into(),
            name: Some("D1".into()),
            storey: Some(l0),
            placement: Placement::at([1.0 * k, 2.0 * k, 0.0]),
            items: vec![m],
            overall_height: Some(2.1 * k),
            overall_width: Some(0.9 * k),
            ..Default::default()
        })
        .unwrap();
    w.add_pset(door, &PropertySet { name: "Custom".into(), properties: vec![("Count".into(), PropValue::Integer(7))] }).unwrap();
    // shared item: a second copy of the cube, unknown class
    w.add_element(&ElementDef { class: "IfcGizmo".into(), name: Some("G".into()), storey: Some(l0), placement: Placement::at([5.0 * k, 0.0, 0.0]), items: vec![m], ..Default::default() }).unwrap();
    // a space and an element without storey (contained in the building)
    w.add_element(&ElementDef { class: "IfcSpace".into(), name: Some("101".into()), long_name: Some("Office".into()), storey: Some(l0), ..Default::default() }).unwrap();
    let (p2, i2) = cube(0.5 * k);
    let m2 = w.add_mesh(&Mesh { positions: &p2, indices: &i2, color: None }).unwrap();
    w.add_element(&ElementDef { class: "IfcFurniture".into(), name: Some("Desk".into()), items: vec![m2], ..Default::default() }).unwrap();
    w.finish().unwrap()
}

fn check(schema: Schema, unit: LengthUnit) {
    let path = tmp(&format!("rt-{}-{unit:?}.ifc", schema.name()));
    let sum = build(&path, schema, unit);
    assert_eq!(sum.elements, 4);
    assert_eq!(sum.spaces, 1);
    assert_eq!(sum.storeys, 2);
    assert_eq!(sum.warnings.len(), 1, "{:?}", sum.warnings); // IfcGizmo

    let m = Model::open(&path).unwrap();
    assert_eq!(m.schema(), schema.name());
    assert!(problems(&m).is_empty(), "{:?}", problems(&m));
    assert_eq!(m.len() as u64, sum.entities);
    assert_eq!(m.count_of("IFCWALL"), 1);
    assert_eq!(m.count_of("IFCDOOR"), 1);
    assert_eq!(m.count_of("IFCBUILDINGELEMENTPROXY"), 1);
    assert_eq!(m.count_of("IFCSPACE"), 1);
    assert_eq!(m.count_of("IFCBUILDINGSTOREY"), 2);
    assert_eq!(m.count_of(if schema != Schema::Ifc2x3 { "IFCFURNITURE" } else { "IFCFURNISHINGELEMENT" }), 1);
    assert_eq!(m.count_of(if schema != Schema::Ifc2x3 { "IFCTRIANGULATEDFACESET" } else { "IFCFACETEDBREP" }), 2);

    // GlobalIds: valid and unique
    let mut guids = std::collections::HashSet::new();
    for e in m.iter() {
        if let Ok(a) = e.args() {
            if let Some(g) = a.first().and_then(|v| v.as_str()) {
                if g.len() == 22 {
                    assert!(guid::is_valid(&g), "{g}");
                    assert!(guids.insert(g.to_string()), "duplicate GlobalId {g}");
                }
            }
        }
    }
    let wall = m.by_type("IFCWALL").next().unwrap();
    assert_eq!(wall.args().unwrap()[0].as_str().unwrap(), guid::from_key("wall-1"));
    assert_eq!(wall.args().unwrap()[2].as_str().unwrap(), "Wall École");

    // spatial tree: project / site / building / storeys / elements
    let tree = meta::spatial_tree(&m);
    let mut s = String::new();
    tree[0].render(&mut s, 0);
    assert!(s.starts_with("IFCPROJECT"), "{s}");
    assert!(s.contains("IFCBUILDINGSTOREY") && s.contains("\"Ground\"") && s.contains("\"First\""), "{s}");
    assert!(s.contains("\"Wall École\"") && s.contains("\"D1\"") && s.contains("\"101\"") && s.contains("\"Desk\""), "{s}");
    assert_eq!(tree[0].count(), 1 + 1 + 1 + 2 + 5, "{s}");

    // property sets (occurrence and inherited from the type) and quantities
    let idx = meta::pset_index(&m);
    let props = meta::properties_json(&m, &idx, wall.id());
    let v: serde_json::Value = serde_json::from_str(&props).unwrap();
    assert_eq!(v["Pset_WallCommon"]["IsExternal"], true, "{props}");
    assert_eq!(v["Pset_WallCommon"]["FireRating"], "REI60");
    assert_eq!(v["Pset_WallCommon"]["LoadBearing"], true, "type pset inherited: {props}");
    assert!(props.contains("Qto_WallBaseQuantities"), "{props}");
    let door = m.by_type("IFCDOOR").next().unwrap();
    let dp = meta::properties_json(&m, &idx, door.id());
    assert!(dp.contains(r#""Count":7"#), "{dp}");

    // geometry: tessellate everything, check world positions and volumes
    let k = Kernel::new(&m, Settings::default());
    assert!(approx(k.length_unit, unit.metres()), "{} vs {}", k.length_unit, unit.metres());
    let (shapes, errors) = k.shapes();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(shapes.len(), 4, "wall, door, proxy, desk");
    let get = |name: &str| shapes.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no shape {name}"));
    let mut wm = get("Wall École").world_mesh(k.length_unit);
    assert!(approx(wm.volume(), 2.4), "wall volume {}", wm.volume());
    let (lo, hi) = wm.bbox().unwrap();
    // rotated 90°: 4 m along +Y from (10,0), 0.2 m towards -X, z 3..6
    assert!(approx(lo.x, 9.8) && approx(hi.x, 10.0) && approx(lo.y, 0.0) && approx(hi.y, 4.0) && approx(lo.z, 3.0) && approx(hi.z, 6.0), "{lo:?} {hi:?}");
    wm.weld(1e-6);
    assert!(wm.is_closed());
    let dm = get("D1").world_mesh(k.length_unit);
    assert!(approx(dm.volume(), 1.0), "door volume {}", dm.volume());
    let (lo, _) = dm.bbox().unwrap();
    assert!(approx(lo.x, 1.0) && approx(lo.y, 2.0) && approx(lo.z, 0.0), "{lo:?}");
    assert_eq!(get("D1").parts[0].color.map(|c| (c[0] * 10.0).round()), Some(5.0));
    let gm = get("G").world_mesh(k.length_unit);
    assert!(approx(gm.bbox().unwrap().0.x, 5.0));
    assert!(approx(get("Desk").world_mesh(k.length_unit).volume(), 0.125));
}

#[test]
fn ifc4_metres() {
    check(Schema::Ifc4, LengthUnit::Metre);
}

#[test]
fn ifc4_millimetres() {
    check(Schema::Ifc4, LengthUnit::Millimetre);
}

#[test]
fn ifc4_feet() {
    check(Schema::Ifc4, LengthUnit::Foot);
}

#[test]
fn ifc4x3_metres() {
    check(Schema::Ifc4x3, LengthUnit::Metre);
}

#[test]
fn ifc2x3_metres() {
    check(Schema::Ifc2x3, LengthUnit::Metre);
}

#[test]
fn ifc2x3_millimetres() {
    check(Schema::Ifc2x3, LengthUnit::Millimetre);
}

/// Many elements stream straight to disk; memory is the per-element id lists.
#[test]
fn many_elements_stream() {
    let path = tmp("many.ifc");
    let mut w = Writer::create(&path, Options::default()).unwrap();
    let l = w.add_storey(&StoreyDef { name: "L".into(), ..Default::default() }).unwrap();
    let (p, i) = cube(0.5);
    let n = 20_000;
    for k in 0..n {
        let item = w.add_mesh(&Mesh { positions: &p, indices: &i, color: None }).unwrap();
        w.add_element(&ElementDef { class: "IfcColumn".into(), storey: Some(l), placement: Placement::at([k as f64, 0.0, 0.0]), items: vec![item], ..Default::default() }).unwrap();
    }
    let sum = w.finish().unwrap();
    assert_eq!(sum.elements, n);
    let m = Model::open(&path).unwrap();
    assert_eq!(m.count_of("IFCCOLUMN"), n as usize);
    assert!(problems(&m).is_empty());
    let k = Kernel::new(&m, Settings::default());
    let (shapes, errors) = k.shapes();
    assert!(errors.is_empty());
    assert_eq!(shapes.len(), n as usize);
}

/// A small apartment through the JSON building operations (`wall` with door
/// and window openings, `slab`, `space`, `column`, `beam`, `box`), read back
/// with the reader: relationships, quantities and the subtracted openings.
fn apartment(schema: &str, units: &str) -> (std::path::PathBuf, serde_json::Value) {
    use serde_json::json;
    let k = if units == "mm" { 1000.0 } else { 1.0 };
    let s = |x: f64| x * k;
    let spec = json!({
        "schema": schema, "units": units, "project": "Apartment", "seed": "apt", "timestamp": 0,
        "ops": [
            {"op": "storey", "name": "L1", "elevation": s(3.0)},
            {"op": "material", "name": "Brick", "color": "#EDE6DA"},
            {"op": "slab", "name": "Floor", "rect": [0, 0, s(8.0), s(6.0)], "thickness": s(0.2), "material": "Brick"},
            {"op": "wall", "name": "South", "start": [0, s(0.1)], "end": [s(8.0), s(0.1)], "thickness": s(0.2), "height": s(3.0),
             "external": true, "material": "Brick",
             "openings": [{"offset": s(1.0), "width": s(0.9), "height": s(2.1), "name": "D1"},
                          {"offset": s(3.0), "width": s(1.5), "height": s(1.2), "sill": s(0.9), "name": "W1"}]},
            {"op": "wall", "name": "Partition", "start": [s(5.0), s(0.2)], "end": [s(5.0), s(5.8)], "thickness": s(0.1), "height": s(3.0),
             "openings": [{"offset": s(1.0), "width": s(0.8), "height": s(2.0), "kind": "opening"}]},
            {"op": "space", "name": "P01", "long_name": "Living", "rect": [s(0.2), s(0.2), s(4.95), s(5.8)], "height": s(3.0)},
            {"op": "column", "name": "C1", "at": [s(7.5), s(5.5)], "width": s(0.3), "height": s(3.0)},
            {"op": "beam", "name": "B1", "start": [0, s(6.0), s(3.0)], "end": [s(8.0), s(6.0), s(3.0)], "width": s(0.2), "height": s(0.4), "justify": "top"},
            {"op": "box", "class": "IfcFurniture", "name": "Bed", "min": [s(5.8), s(3.6), 0], "max": [s(7.4), s(5.6), s(0.45)]}
        ]
    });
    let path = tmp(&format!("apartment-{schema}-{units}.ifc"));
    let out = json::build(std::fs::File::create(&path).unwrap(), &spec).unwrap();
    (path, out)
}

fn check_apartment(schema: &str, units: &str) {
    let (path, out) = apartment(schema, units);
    let sum = &out["summary"];
    assert_eq!(sum["openings"], 3, "{out}");
    assert_eq!(sum["elements"], 8, "slab, 2 walls, door, window, column, beam, bed: {out}");
    assert_eq!(sum["spaces"], 1);
    assert_eq!(out["results"].as_array().unwrap().len(), 9);
    let south = &out["results"][3];
    assert_eq!(south["openings"][0]["fill"]["guid"].as_str().unwrap().len(), 22, "{south}");

    let m = Model::open(&path).unwrap();
    assert!(problems(&m).is_empty(), "{:?}", problems(&m));
    assert_eq!(m.count_of("IFCOPENINGELEMENT"), 3);
    assert_eq!(m.count_of("IFCRELVOIDSELEMENT"), 3);
    assert_eq!(m.count_of("IFCRELFILLSELEMENT"), 2);
    assert_eq!(m.count_of("IFCDOOR"), 1);
    assert_eq!(m.count_of("IFCWINDOW"), 1);
    assert_eq!(m.count_of("IFCCOLUMN"), 1);
    assert_eq!(m.count_of("IFCBEAM"), 1);
    assert_eq!(m.count_of(if schema != "IFC2X3" { "IFCFURNITURE" } else { "IFCFURNISHINGELEMENT" }), 1);

    // quantities (areas in m², whatever the length unit)
    let idx = meta::pset_index(&m);
    let wall = m.by_type("IFCWALL").find(|w| w.args().unwrap()[2].as_str().as_deref() == Some("South")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&meta::properties_json(&m, &idx, wall.id())).unwrap();
    let q = &v["Qto_WallBaseQuantities"];
    assert!(approx(q["GrossSideArea"].as_f64().unwrap(), 24.0), "{v}");
    assert!(approx(q["NetSideArea"].as_f64().unwrap(), 24.0 - 0.9 * 2.1 - 1.5 * 1.2), "{v}");
    assert!(approx(q["NetVolume"].as_f64().unwrap(), (24.0 - 0.9 * 2.1 - 1.5 * 1.2) * 0.2), "{v}");
    assert_eq!(v["Pset_WallCommon"]["IsExternal"], true);

    // geometry: the openings are subtracted from the walls
    let vol = |openings: bool| {
        let k = Kernel::new(&m, Settings { openings, ..Settings::default() });
        let (shapes, errors) = k.shapes();
        assert!(errors.is_empty(), "{errors:?}");
        let get = |n: &str| shapes.iter().find(|s| s.name == n).unwrap_or_else(|| panic!("no shape {n}")).world_mesh(k.length_unit);
        let south = get("South");
        let (lo, hi) = south.bbox().unwrap();
        // storey at 3 m: the wall stands from 3 to 6 m, along y = 0..0.2
        assert!(approx(lo.z, 3.0) && approx(hi.z, 6.0) && approx(lo.y, 0.0) && approx(hi.y, 0.2), "{lo:?} {hi:?}");
        let bed = get("Bed").bbox().unwrap();
        assert!(approx(bed.0.z, 3.0) && approx(bed.1.z, 3.45), "{bed:?}");
        let beam = get("B1").bbox().unwrap();
        assert!(approx(beam.1.z, 6.0) && approx(beam.0.z, 5.6), "beam top at 6 m: {beam:?}");
        (south.volume(), get("Partition").volume())
    };
    let (full_s, full_p) = vol(false);
    let (cut_s, cut_p) = vol(true);
    assert!(approx(full_s, 8.0 * 3.0 * 0.2), "{full_s}");
    assert!(approx(cut_s, (24.0 - 0.9 * 2.1 - 1.5 * 1.2) * 0.2), "south wall with openings: {cut_s}");
    assert!(approx(full_p - cut_p, 0.8 * 2.0 * 0.1), "partition opening: {full_p} {cut_p}");
}

#[test]
fn apartment_ifc4_mm() {
    check_apartment("IFC4", "mm");
}

#[test]
fn apartment_ifc4_m() {
    check_apartment("IFC4", "m");
}

#[test]
fn apartment_ifc2x3_mm() {
    check_apartment("IFC2X3", "mm");
}

#[test]
fn build_errors_name_the_operation() {
    let e = json::build(Vec::new(), &serde_json::json!({"ops": [{"op": "storey", "name": "L1"}, {"op": "wall", "start": [0, 0]}]})).unwrap_err();
    assert!(e.message.starts_with("ops[1] (wall): "), "{}", e.message);
    assert!(json::build(Vec::new(), &serde_json::json!({})).unwrap_err().message.contains("ops"));
}
