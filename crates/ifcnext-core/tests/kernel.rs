//! End-to-end tests on hand-written IFC files with analytically known results.

use ifcnext_core::export::{self, ExportOptions};
use ifcnext_core::geom::{Kernel, Settings, Shape};
use ifcnext_core::math::v3;
use ifcnext_core::{meta, Model};
use std::f64::consts::PI;

fn load(name: &str) -> Model {
    Model::open(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn shape(shapes: &[Shape], id: u64) -> &Shape {
    shapes.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("no shape for #{id}"))
}

fn volume(k: &Kernel, shapes: &[Shape], id: u64) -> f64 {
    shape(shapes, id).world_mesh(k.length_unit).volume()
}

fn approx(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-12)
}

#[test]
fn wall_with_opening() {
    let m = load("wall_opening.ifc");
    let k = Kernel::new(&m, Settings::default());
    assert_eq!(k.length_unit, 1e-3);
    let (shapes, errors) = k.shapes();
    assert!(errors.is_empty(), "{errors:?}");
    // the opening and spatial elements are not output
    let ids: Vec<u64> = shapes.iter().map(|s| s.id).collect();
    assert_eq!(ids, vec![100, 300]);

    let wall = shape(&shapes, 100);
    assert_eq!(wall.ty, "IFCWALL");
    assert_eq!(wall.name, "Wall 'A'");
    assert_eq!(wall.guid, "0aS3BCk291UvhgP2a6eflL");
    assert!(wall.warnings.is_empty(), "{:?}", wall.warnings);
    let mut wm = wall.world_mesh(k.length_unit);
    assert!(approx(wm.volume(), 2.2, 1e-9), "wall volume {}", wm.volume());
    wm.weld(1e-6);
    assert!(wm.is_closed(), "wall with hole must stay watertight");
    let (lo, hi) = wm.bbox().unwrap();
    assert!((lo - v3(0.8, 2.0, 0.0)).len() < 1e-9 && (hi - v3(1.0, 6.0, 3.0)).len() < 1e-9, "{lo:?} {hi:?}");
    assert_eq!(wall.parts[0].color, Some([1.0, 0.0, 0.0, 0.75]));

    // slab extruded downwards keeps a positive volume, coloured by material
    let slab = shape(&shapes, 300);
    assert!(approx(volume(&k, &shapes, 300), 6.25, 1e-9));
    assert_eq!(slab.parts[0].color, Some([0.0, 0.0, 1.0, 1.0]));

    // without openings the wall is a full box
    let k2 = Kernel::new(&m, Settings { openings: false, ..Settings::default() });
    let (s2, _) = k2.shapes();
    assert!(approx(volume(&k2, &s2, 100), 2.4, 1e-9));

    // include filter
    let k3 = Kernel::new(&m, Settings { include: vec!["IfcSlab".into()], ..Settings::default() });
    assert_eq!(k3.products(), vec![300]);
    // explicitly including openings
    let k4 = Kernel::new(&m, Settings { include: vec!["IfcOpeningElement".into()], ..Settings::default() });
    assert_eq!(k4.products(), vec![200]);
}

#[test]
fn geometry_coverage() {
    let m = load("geometry.ifc");
    let k = Kernel::new(&m, Settings::default());
    let (shapes, errors) = k.shapes();
    assert!(errors.is_empty(), "{errors:?}");
    for s in &shapes {
        assert!(s.warnings.is_empty(), "#{} {:?}", s.id, s.warnings);
    }
    // polygon/circle area ratio of `n` segments: 24, or more to stay within 1 mm
    let ratio = |n: f64| n / (2.0 * PI) * (2.0 * PI / n).sin();
    let (small, poly) = (ratio(24.0), ratio(72.0)); // radius 0.1 and 1 m
    let cases: &[(u64, f64, f64)] = &[
        (100, (2.0 * 0.2 * 0.02 + 0.26 * 0.01) * 3.0, 1e-9), // I-shape column
        (200, 8.0, 1e-9),                                    // mapped, scale 2
        (213, 1.0, 1e-9),                                    // mapped, translated
        (216, 3.0, 1e-9),                                    // mapped, mirrored non-uniform
        (300, 1.0, 1e-9),                                    // inverted faceted brep repaired
        (400, 8.0, 1e-9),                                    // triangulated face set
        (500, 27.0, 1e-9),                                   // polygonal face set + PnIndex
        (600, PI * 3.0 / 2.0, 0.02),                         // half revolution
        (700, PI * 0.01 * 4.0 * small, 1e-6),                // swept disk, mitred joint
        (800, 4.0, 1e-9),                                    // half-space clipping
        (900, 7.0, 1e-9),                                    // polygonal bounded half space
        (1000, 1.5, 1e-9),                                   // CSG union
        (1100, 4.0 / 3.0 * PI, 0.05),                        // sphere
        (1200, PI * poly, 1e-6),                             // composite curve half disk
        (1300, PI * poly, 1e-6),                             // degree trims in radian model
        (1400, PI, 0.02),                                    // indexed poly curve arc
        (1500, PI * (poly - 0.25 * ratio(52.0)), 1e-6),      // hollow circle
        (1600, 0.0019, 1e-9),                                // mirrored L profile
        (1700, PI * poly, 1e-6),                             // advanced brep cylinder
    ];
    for &(id, expect, tol) in cases {
        let v = volume(&k, &shapes, id);
        assert!(approx(v, expect, tol), "#{id}: volume {v} expected {expect}");
    }
    // every solid is watertight
    for s in &shapes {
        let mut w = s.world_mesh(1.0);
        w.weld(1e-7);
        assert!(w.is_closed(), "#{} {} is not closed", s.id, s.name);
    }
    // the axis representation of the column was ignored: bbox is the profile
    let (lo, hi) = shape(&shapes, 100).world_mesh(1.0).bbox().unwrap();
    assert!((lo - v3(9.9, -0.15, 0.0)).len() < 1e-9 && (hi - v3(10.1, 0.15, 3.0)).len() < 1e-9);
    // mirrored mapped item lies at negative y
    let (lo, hi) = shape(&shapes, 216).world_mesh(1.0).bbox().unwrap();
    assert!((lo - v3(0., -1., 0.)).len() < 1e-9 && (hi - v3(1., 0., 3.)).len() < 1e-9);
}

#[test]
fn imperial_units_and_degrees() {
    let m = load("ifc2x3_feet.ifc");
    assert_eq!(m.schema(), "IFC2X3");
    let k = Kernel::new(&m, Settings::default());
    assert!((k.length_unit - 0.3048).abs() < 1e-12);
    assert!((k.angle_unit - PI / 180.0).abs() < 1e-12);
    let (shapes, errors) = k.shapes();
    assert!(errors.is_empty(), "{errors:?}");
    let ft3 = 0.3048f64.powi(3);
    assert!(approx(volume(&k, &shapes, 100), 1000.0 * ft3, 1e-9));
    assert!(approx(volume(&k, &shapes, 200), PI * 3.0 / 4.0 * ft3, 0.02));
}

#[test]
fn segments_setting_controls_tessellation() {
    let m = load("geometry.ifc");
    let tris = |segs| {
        let k = Kernel::new(&m, Settings { segments: segs, chord_tolerance: 0.0, include: vec!["IfcPipeSegment".into()], ..Settings::default() });
        k.shapes().0[0].triangle_count()
    };
    assert!(tris(64) > tris(12) * 4);
}

#[test]
fn spatial_tree_and_properties() {
    let m = load("wall_opening.ifc");
    let roots = meta::spatial_tree(&m);
    assert_eq!(roots.len(), 1);
    let p = &roots[0];
    assert_eq!(p.name, "Demo École");
    assert_eq!(p.count(), 6);
    let storey = &p.children[0].children[0].children[0];
    assert_eq!(storey.ty, "IFCBUILDINGSTOREY");
    assert_eq!(storey.children.iter().map(|c| c.id).collect::<Vec<_>>(), vec![100, 300]);
    let mut text = String::new();
    p.render(&mut text, 0);
    assert!(text.contains("  IFCSITE #30 \"Site\""));
    assert!(p.to_json().starts_with(r#"{"id":1,"type":"IFCPROJECT","name":"Demo École""#));

    let idx = meta::pset_index(&m);
    let j = meta::properties_json(&m, &idx, 100);
    assert_eq!(j, r#"{"Pset_WallCommon":{"IsExternal":true,"FireRating":"REI60"},"Qto_WallBaseQuantities":{"Length":4000}}"#);
    assert_eq!(meta::properties_json(&m, &idx, 300), "{}");
}

#[test]
fn exporters() {
    let m = load("wall_opening.ifc");
    let k = Kernel::new(&m, Settings::default());
    let (shapes, _) = k.shapes();
    let tris: usize = shapes.iter().map(|s| s.triangle_count()).sum();
    let opts = ExportOptions { scale: k.length_unit, ..Default::default() };

    let mut stl = Vec::new();
    export::write_stl(&shapes, &opts, &mut stl).unwrap();
    assert_eq!(stl.len(), 84 + 50 * tris);
    assert_eq!(u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize, tris);

    let (mut obj, mut mtl) = (Vec::new(), Vec::new());
    export::write_obj(&shapes, &opts, &mut obj, &mut mtl, "x.mtl").unwrap();
    let obj = String::from_utf8(obj).unwrap();
    let mtl = String::from_utf8(mtl).unwrap();
    assert_eq!(obj.lines().filter(|l| l.starts_with("f ")).count(), tris);
    assert!(obj.contains("g 0aS3BCk291UvhgP2a6eflL"));
    assert!(mtl.contains("Kd 1 0 0") && mtl.contains("d 0.75"));
    // OBJ indices are 1-based and in range
    let nv = obj.lines().filter(|l| l.starts_with("v ")).count();
    assert!(obj.lines().filter(|l| l.starts_with("f ")).flat_map(|l| l[2..].split(' ').map(|x| x.parse::<usize>().unwrap())).all(|i| i >= 1 && i <= nv));

    let mut glb = Vec::new();
    export::write_glb(&shapes, &ExportOptions { y_up: true, ..opts.clone() }, &mut glb).unwrap();
    assert_eq!(&glb[0..4], b"glTF");
    assert_eq!(u32::from_le_bytes(glb[8..12].try_into().unwrap()) as usize, glb.len());
    let jl = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    assert_eq!(&glb[16..20], b"JSON");
    let json = std::str::from_utf8(&glb[20..20 + jl]).unwrap();
    assert!(json.contains(r#""name":"0aS3BCk291UvhgP2a6eflL""#));
    assert!(json.contains(r#""alphaMode":"BLEND""#));
    assert_eq!(&glb[20 + jl + 4..20 + jl + 8], b"BIN\0");
    assert_eq!(jl % 4, 0);

    // empty export is still a valid GLB
    let mut empty = Vec::new();
    export::write_glb(&[], &opts, &mut empty).unwrap();
    assert_eq!(u32::from_le_bytes(empty[8..12].try_into().unwrap()) as usize, empty.len());

    // centring
    let c = export::center(&shapes, k.length_unit);
    assert!(c.len() > 0.0);
}

#[test]
fn broken_file_is_reported() {
    let m = load("broken.ifc");
    assert_eq!(m.duplicates, vec![1]);
    assert!(m.args(3).is_err());
    assert!(!m.contains(99));
}
