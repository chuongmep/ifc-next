//! Regression tests for transformation-operator defaults (IfcBaseAxis),
//! parameter trims on polylines and indexed poly curves, and cyclic mapped
//! representations. Small inline IFC files.

use ifcnext_core::geom::{Kernel, Settings};
use ifcnext_core::math::V3;
use ifcnext_core::mesh::Mesh;
use ifcnext_core::Model;

const HEADER: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPROJECT('1xS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,(#20),#10);
#10=IFCUNITASSIGNMENT((#11,#12));
#11=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#12=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);
#31=IFCLOCALPLACEMENT($,#21);
";

fn model(data: &str) -> Model {
    Model::from_bytes(format!("{HEADER}{data}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap()
}

/// Product proxy `#id` with a body made of the item `#item`.
fn proxy(id: u64, item: u64) -> String {
    format!(
        "#{id}=IFCBUILDINGELEMENTPROXY('{:022}',$,'p{id}',$,$,#31,#{},$,$);\n#{}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{}));\n#{}=IFCSHAPEREPRESENTATION(#25,'Body','X',(#{item}));\n",
        id,
        id + 1,
        id + 1,
        id + 2,
        id + 2
    )
}

fn item(m: &Model, id: u64) -> Mesh {
    let k = Kernel::new(m, Settings::default());
    let mut mesh = k.item_mesh(id).unwrap_or_else(|e| panic!("#{id}: {e:?}"));
    mesh.weld(1e-9);
    mesh
}

fn near(a: V3, b: [f64; 3], tol: f64) -> bool {
    (a.x - b[0]).abs() <= tol && (a.y - b[1]).abs() <= tol && (a.z - b[2]).abs() <= tol
}

fn assert_box(m: &Mesh, lo: [f64; 3], hi: [f64; 3], tol: f64, what: &str) {
    let (l, h) = m.bbox().unwrap_or_else(|| panic!("{what}: empty mesh"));
    assert!(near(l, lo, tol) && near(h, hi, tol), "{what}: bbox {l:?} .. {h:?}, want {lo:?} .. {hi:?}");
}

fn assert_solid(m: &Mesh, volume: f64, what: &str) {
    assert!(m.is_closed(), "{what}: not watertight");
    assert!((m.volume() - volume).abs() <= 1e-6 * volume.max(1.0), "{what}: volume {} (want {volume}, outward)", m.volume());
}

// ------------------------------------------------ transformation operators

/// A 1 x 2 x 3 block placed through IfcMappedItem with the operator `op`
/// (an entity `#9=...`, which may use directions #50..#59).
fn mapped_block(op: &str) -> Model {
    model(&format!(
        "#40=IFCAXIS2PLACEMENT3D(#22,$,$);
#41=IFCBLOCK(#40,1.,2.,3.);
#42=IFCSHAPEREPRESENTATION(#25,'Body','CSG',(#41));
#43=IFCREPRESENTATIONMAP(#40,#42);
#44=IFCMAPPEDITEM(#43,#9);
#50=IFCDIRECTION((-1.,0.,0.));
#51=IFCDIRECTION((0.,0.,-1.));
#52=IFCDIRECTION((0.,-1.));
#53=IFCDIRECTION((0.,1.));
#54=IFCDIRECTION((1.,0.));
#55=IFCCARTESIANPOINT((0.,0.));
#56=IFCDIRECTION((0.,-1.,0.));
{op}
{}",
        proxy(100, 44)
    ))
}

#[test]
fn operator_3d_missing_axis2_keeps_mirror_of_axis1() {
    // IfcSecondProjAxis: y = (0,1,0) with no x part: a mirror in x, not a half turn
    let m = mapped_block("#9=IFCCARTESIANTRANSFORMATIONOPERATOR3D(#50,$,#22,1.,$);");
    let mesh = item(&m, 44);
    assert_box(&mesh, [-1., 0., 0.], [0., 2., 3.], 1e-9, "Axis1 = -x");
    assert_solid(&mesh, 6.0, "Axis1 = -x");
}

#[test]
fn operator_3d_only_axis3_mirrors() {
    // z = -z, x = (1,0,0), y = (0,1,0): left-handed
    let m = mapped_block("#9=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,1.,#51);");
    let mesh = item(&m, 44);
    assert_box(&mesh, [0., 0., -3.], [1., 2., 0.], 1e-9, "Axis3 = -z");
    assert_solid(&mesh, 6.0, "Axis3 = -z");
}

#[test]
fn operator_3d_explicit_axes_unchanged() {
    // Axis2 given as -y: a mirror in y
    let m = mapped_block("#9=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,#56,#22,1.,$);");
    let mesh = item(&m, 44);
    assert_box(&mesh, [0., -2., 0.], [1., 0., 3.], 1e-9, "Axis2 = -y");
    assert_solid(&mesh, 6.0, "Axis2 = -y");
    // all default: identity
    let m = mapped_block("#9=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,1.,$);");
    assert_box(&item(&m, 44), [0., 0., 0.], [1., 2., 3.], 1e-9, "identity");
}

#[test]
fn operator_2d_only_axis2() {
    // IfcBaseAxis: y = Axis2 = (0,-1), x = (y.y, -y.x) = (-1,0): a half turn
    let m = mapped_block("#9=IFCCARTESIANTRANSFORMATIONOPERATOR2D($,#52,#55,1.);");
    let mesh = item(&m, 44);
    assert_box(&mesh, [-1., -2., 0.], [0., 0., 3.], 1e-9, "2D Axis2 = -y");
    assert_solid(&mesh, 6.0, "2D Axis2 = -y");
}

#[test]
fn operator_2d_axis2_picks_side_of_axis1() {
    // x = Axis1 = (0,1); its complement (-1,0) is turned to Axis2 = (1,0): a mirror
    let m = mapped_block("#9=IFCCARTESIANTRANSFORMATIONOPERATOR2D(#53,#54,#55,1.);");
    let mesh = item(&m, 44);
    assert_box(&mesh, [0., 0., 0.], [2., 1., 3.], 1e-9, "2D mirror");
    assert_solid(&mesh, 6.0, "2D mirror");
    // without Axis2 the complement is kept: a quarter turn
    let m = mapped_block("#9=IFCCARTESIANTRANSFORMATIONOPERATOR2D(#53,$,#55,1.);");
    let mesh = item(&m, 44);
    assert_box(&mesh, [-2., 0., 0.], [0., 1., 3.], 1e-9, "2D quarter turn");
    assert_solid(&mesh, 6.0, "2D quarter turn");
}

#[test]
fn mirrored_mapped_product_faces_outward() {
    // the product's own (shared, instanced) copy of a mirrored map
    let m = mapped_block("#9=IFCCARTESIANTRANSFORMATIONOPERATOR3D(#50,$,#22,1.,$);");
    let k = Kernel::new(&m, Settings::default());
    let (shapes, errors) = k.shapes();
    assert!(errors.is_empty(), "{errors:?}");
    let mut w = shapes.iter().find(|s| s.id == 100).expect("shape").world_mesh(k.length_unit);
    w.weld(1e-9);
    assert_box(&w, [-1., 0., 0.], [0., 2., 3.], 1e-9, "product");
    assert_solid(&w, 6.0, "product");
}

// ------------------------------------------------ parameter trims

/// Swept disk of radius `r` along trimmed curve `#62` (the caller defines
/// #60.. for the basis and the trim).
fn disk(data: &str, r: f64) -> Mesh {
    let m = model(&format!("{data}#69=IFCSWEPTDISKSOLID(#62,{r},$,$,$);\n"));
    item(&m, 69)
}

#[test]
fn indexed_poly_curve_trims_whole_segments() {
    // segment 0 is the arc (0,0)-(10,0)-(10,10), segment 1 the line to (20,10)
    let mesh = disk(
        "#60=IFCCARTESIANPOINTLIST2D(((0.,0.),(10.,0.),(10.,10.),(20.,10.)));
#61=IFCINDEXEDPOLYCURVE(#60,(IFCARCINDEX((1,2,3)),IFCLINEINDEX((3,4))),$);
#62=IFCTRIMMEDCURVE(#61,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(1.)),.T.,.PARAMETER.);
",
        0.5,
    );
    // the whole arc (centre (5,5), radius 50^0.5) and nothing of the line
    let (lo, hi) = mesh.bbox().unwrap();
    let r = 50f64.sqrt();
    assert!((hi.x - (5. + r + 0.5)).abs() < 0.05 && (lo.y - (5. - r - 0.5)).abs() < 0.05, "{lo:?} .. {hi:?}");
    assert!(hi.y < 10.6, "runs on along the line: {hi:?}");
    assert!(mesh.is_closed());
}

#[test]
fn indexed_poly_curve_trims_inside_an_arc() {
    // the upper half circle round (5,0), radius 5; [0, 0.5] is its first quarter
    let mesh = disk(
        "#60=IFCCARTESIANPOINTLIST2D(((0.,0.),(5.,5.),(10.,0.)));
#61=IFCINDEXEDPOLYCURVE(#60,(IFCARCINDEX((1,2,3))),$);
#62=IFCTRIMMEDCURVE(#61,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(0.5)),.T.,.PARAMETER.);
",
        0.1,
    );
    assert_box(&mesh, [-0.1, 0., -0.1], [5., 5.1, 0.1], 0.02, "quarter arc");
    // against the sense, from 0.5 back to 0: the same quarter
    let back = disk(
        "#60=IFCCARTESIANPOINTLIST2D(((0.,0.),(5.,5.),(10.,0.)));
#61=IFCINDEXEDPOLYCURVE(#60,(IFCARCINDEX((1,2,3))),$);
#62=IFCTRIMMEDCURVE(#61,(IFCPARAMETERVALUE(0.5)),(IFCPARAMETERVALUE(0.)),.F.,.PARAMETER.);
",
        0.1,
    );
    assert_box(&back, [-0.1, 0., -0.1], [5., 5.1, 0.1], 0.02, "quarter arc backwards");
    assert!((back.volume() - mesh.volume()).abs() < 1e-6 * mesh.volume() && mesh.volume() > 0.0);
}

#[test]
fn polyline_trims_count_repeated_points() {
    // the repeated first point is segment 0: [0, 2] ends at (10,0), not (20,0)
    let mesh = disk(
        "#63=IFCCARTESIANPOINT((0.,0.,0.));
#64=IFCCARTESIANPOINT((10.,0.,0.));
#65=IFCCARTESIANPOINT((20.,0.,0.));
#61=IFCPOLYLINE((#63,#63,#64,#65));
#62=IFCTRIMMEDCURVE(#61,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(2.)),.T.,.PARAMETER.);
",
        0.5,
    );
    assert_box(&mesh, [0., -0.5, -0.5], [10., 0.5, 0.5], 1e-6, "polyline [0, 2]");
}

#[test]
fn polyline_trims_between_vertices() {
    // [0.5, 1.5] on (0,0)-(10,0)-(10,10): from (5,0) to (10,5)
    let mesh = disk(
        "#63=IFCCARTESIANPOINT((0.,0.));
#64=IFCCARTESIANPOINT((10.,0.));
#65=IFCCARTESIANPOINT((10.,10.));
#61=IFCPOLYLINE((#63,#64,#65));
#62=IFCTRIMMEDCURVE(#61,(IFCPARAMETERVALUE(0.5)),(IFCPARAMETERVALUE(1.5)),.T.,.PARAMETER.);
",
        0.5,
    );
    let (lo, hi) = mesh.bbox().unwrap();
    assert!((lo.x - 5.).abs() < 1e-6 && (hi.y - 5.).abs() < 1e-6, "{lo:?} .. {hi:?}");
    assert!((hi.x - 10.5).abs() < 0.05 && (lo.y + 0.5).abs() < 0.05, "{lo:?} .. {hi:?}");
}

/// Triangle (0,0) (10,0) (0,10), extruded by 1, as a composite curve whose
/// first segment is `#5`, a trimmed curve over `#4`; then (0,0)-(0,10)-(10,0).
fn composite_triangle(trim: &str) -> Mesh {
    let m = model(&format!(
        "#61=IFCCARTESIANPOINT((0.,0.));
#62=IFCCARTESIANPOINT((10.,0.));
#63=IFCCARTESIANPOINT((0.,10.));
{trim}
#66=IFCPOLYLINE((#61,#63));
#67=IFCPOLYLINE((#63,#62));
#68=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#65);
#69=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#66);
#70=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#67);
#71=IFCCOMPOSITECURVE((#68,#69,#70),.F.);
#72=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#71);
#73=IFCDIRECTION((0.,0.,1.));
#74=IFCEXTRUDEDAREASOLID(#72,$,#73,1.);
"
    ));
    item(&m, 74)
}

#[test]
fn polyline_trim_against_sense_starts_at_trim1() {
    // (0,0)-(10,0) from parameter 1 back to 0: it runs (10,0) -> (0,0)
    let mesh = composite_triangle(
        "#64=IFCPOLYLINE((#61,#62));
#65=IFCTRIMMEDCURVE(#64,(IFCPARAMETERVALUE(1.)),(IFCPARAMETERVALUE(0.)),.F.,.PARAMETER.);",
    );
    assert_box(&mesh, [0., 0., 0.], [10., 10., 1.], 1e-9, "parameter trims");
    assert_solid(&mesh, 50.0, "parameter trims");
    // the same with cartesian trims
    let mesh = composite_triangle(
        "#64=IFCPOLYLINE((#61,#62));
#65=IFCTRIMMEDCURVE(#64,(#62),(#61),.F.,.CARTESIAN.);",
    );
    assert_solid(&mesh, 50.0, "cartesian trims");
}

#[test]
fn closed_polyline_trim_runs_through_its_start() {
    // square (0,0) (10,0) (10,10) (0,10): from 3 (at (0,10)) along the sense
    // through the start to 1 (at (10,0)); closed by the line back to (0,10)
    let m = model(
        "#61=IFCCARTESIANPOINT((0.,0.));
#62=IFCCARTESIANPOINT((10.,0.));
#63=IFCCARTESIANPOINT((0.,10.));
#75=IFCCARTESIANPOINT((10.,10.));
#64=IFCPOLYLINE((#61,#62,#75,#63,#61));
#65=IFCTRIMMEDCURVE(#64,(IFCPARAMETERVALUE(3.)),(IFCPARAMETERVALUE(1.)),.T.,.PARAMETER.);
#67=IFCPOLYLINE((#62,#63));
#68=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#65);
#70=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#67);
#71=IFCCOMPOSITECURVE((#68,#70),.F.);
#72=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#71);
#73=IFCDIRECTION((0.,0.,1.));
#74=IFCEXTRUDEDAREASOLID(#72,$,#73,1.);
",
    );
    let mesh = item(&m, 74);
    assert_box(&mesh, [0., 0., 0.], [10., 10., 1.], 1e-9, "wrapped trim");
    assert_solid(&mesh, 50.0, "wrapped trim");
}

// ------------------------------------------------ cyclic maps

#[test]
fn self_mapping_representation_is_an_error() {
    let m = model(&format!(
        "#40=IFCAXIS2PLACEMENT3D(#22,$,$);
#41=IFCBLOCK(#40,1.,1.,1.);
#42=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#44,#45,#41));
#43=IFCREPRESENTATIONMAP(#40,#42);
#46=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,1.,$);
#44=IFCMAPPEDITEM(#43,#46);
#45=IFCMAPPEDITEM(#43,#46);
{}",
        proxy(100, 44)
    ));
    let k = Kernel::new(&m, Settings::default());
    let e = k.item_mesh(44).expect_err("a map that maps itself");
    assert!(e.0.contains("cyclic mapped representation"), "{e:?}");
    let (shapes, errors) = k.shapes();
    assert!(shapes.iter().all(|s| s.id != 100), "no copies");
    assert!(errors.iter().any(|(id, e)| *id == 100 && e.contains("cyclic mapped representation")), "{errors:?}");
}

#[test]
fn two_map_cycle_is_an_error() {
    let m = model(
        "#40=IFCAXIS2PLACEMENT3D(#22,$,$);
#41=IFCBLOCK(#40,1.,1.,1.);
#46=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,1.,$);
#42=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#41,#52));
#43=IFCREPRESENTATIONMAP(#40,#42);
#44=IFCMAPPEDITEM(#43,#46);
#50=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#41,#44));
#51=IFCREPRESENTATIONMAP(#40,#50);
#52=IFCMAPPEDITEM(#51,#46);
",
    );
    let k = Kernel::new(&m, Settings::default());
    for id in [44, 52] {
        let e = k.item_mesh(id).expect_err("cycle");
        assert!(e.0.contains("cyclic mapped representation"), "#{id}: {e:?}");
    }
}

#[test]
fn map_used_twice_is_not_a_cycle() {
    // a map placed twice in another map, and that one placed twice: 4 blocks
    let m = model(
        "#40=IFCAXIS2PLACEMENT3D(#22,$,$);
#41=IFCBLOCK(#40,1.,1.,1.);
#42=IFCSHAPEREPRESENTATION(#25,'Body','CSG',(#41));
#43=IFCREPRESENTATIONMAP(#40,#42);
#46=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,1.,$);
#47=IFCCARTESIANPOINT((2.,0.,0.));
#48=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#47,1.,$);
#44=IFCMAPPEDITEM(#43,#46);
#45=IFCMAPPEDITEM(#43,#48);
#50=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#44,#45));
#51=IFCREPRESENTATIONMAP(#40,#50);
#53=IFCCARTESIANPOINT((0.,2.,0.));
#54=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#53,1.,$);
#52=IFCMAPPEDITEM(#51,#46);
#55=IFCMAPPEDITEM(#51,#54);
#56=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#52,#55));
#57=IFCREPRESENTATIONMAP(#40,#56);
#58=IFCMAPPEDITEM(#57,#46);
",
    );
    let mesh = item(&m, 58);
    assert_box(&mesh, [0., 0., 0.], [3., 3., 1.], 1e-9, "4 blocks");
    assert!((mesh.volume() - 4.0).abs() < 1e-9, "{}", mesh.volume());
}
