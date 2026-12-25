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
