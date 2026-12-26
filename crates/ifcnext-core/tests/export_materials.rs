//! Export material tables: colours that quantise to the same 8-bit RGBA
//! share one material (OBJ material names carry 8 bits per channel).

use ifcnext_core::export::{write_glb, write_obj, ExportOptions};
use ifcnext_core::geom::{Part, Shape};
use ifcnext_core::math::{v3, Transform};
use ifcnext_core::mesh::Mesh;

fn shape(colors: &[[f32; 4]]) -> Shape {
    Shape {
        id: 1,
        guid: String::new(),
        ty: "IFCWALL".into(),
        name: String::new(),
        placement: Transform::IDENTITY,
        parts: colors.iter().map(|c| Part { mesh: Mesh::cuboid(v3(0., 0., 0.), v3(1., 1., 1.)), color: Some(*c), ..Part::default() }).collect(),
        warnings: vec![],
    }
}

#[test]
fn near_identical_colours_share_one_obj_material() {
    let s = shape(&[[0.5, 0.5, 0.5, 1.0], [0.5001, 0.5, 0.5, 1.0], [0.2, 0.5, 0.5, 1.0]]);
    let (mut obj, mut mtl) = (vec![], vec![]);
    write_obj(&[s], &ExportOptions::default(), &mut obj, &mut mtl, "m.mtl").unwrap();
    let mtl = String::from_utf8(mtl).unwrap();
    let names: Vec<&str> = mtl.lines().filter(|l| l.starts_with("newmtl ")).collect();
    assert_eq!(names, ["newmtl m808080ff", "newmtl m338080ff"], "{mtl}");
    let obj = String::from_utf8(obj).unwrap();
    assert_eq!(obj.lines().filter(|l| *l == "usemtl m808080ff").count(), 2);
}

#[test]
fn near_identical_colours_share_one_glb_material_and_primitive() {
    let s = shape(&[[0.5, 0.5, 0.5, 1.0], [0.5001, 0.5, 0.5, 1.0], [0.2, 0.5, 0.5, 1.0]]);
    let mut glb = vec![];
    write_glb(&[s], &ExportOptions::default(), &mut glb).unwrap();
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let json = std::str::from_utf8(&glb[20..20 + len]).unwrap();
    assert_eq!(json.matches("baseColorFactor").count(), 2, "{json}");
    assert_eq!(json.matches("\"material\":").count(), 2, "{json}");
}

/// OBJ is text: a plate of 0.1 m at map coordinates keeps its thickness.
#[test]
fn obj_keeps_the_micrometre_far_from_the_origin() {
    let mut s = shape(&[[0.5, 0.5, 0.5, 1.0]]);
    s.parts[0].mesh = Mesh::cuboid(v3(0., 0., 0.), v3(0.1, 0.01, 1.0 / 3.0));
    let xyz = |s: &Shape| -> Vec<[f64; 3]> {
        let (mut obj, mut mtl) = (vec![], vec![]);
        write_obj(std::slice::from_ref(s), &ExportOptions::default(), &mut obj, &mut mtl, "m.mtl").unwrap();
        let text = String::from_utf8(obj).unwrap();
        text.lines().filter_map(|l| l.strip_prefix("v ")).map(|l| l.split(' ').map(|n| n.parse().unwrap()).collect::<Vec<f64>>().try_into().unwrap()).collect()
    };
    let near = xyz(&s);
    assert!(near.iter().any(|p| p[2] == 0.33333334), "near the origin the numbers are the shortest of 32 bits: {near:?}");
    let origin = [659064.934, 5299450.462, -561.7];
    s.placement = Transform::translate(v3(origin[0], origin[1], origin[2]));
    for (n, f) in near.iter().zip(xyz(&s)) {
        for i in 0..3 {
            assert!((f[i] - origin[i] - n[i]).abs() < 1.5e-6, "{n:?} {f:?}");
        }
    }
}
