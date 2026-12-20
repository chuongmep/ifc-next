//! Malformed input must give warnings or skipped data, never a panic: the
//! wasm build cannot catch panics, so one aborts the whole conversion.
//! `Kernel::shape` is called directly (no `catch_unwind`) on purpose.

use ifcnext_core::geom::{Kernel, Settings};
use ifcnext_core::Model;

const HEADER: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPROJECT('1xS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,(#20),#10);
#10=IFCUNITASSIGNMENT((#11));
#11=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);
#31=IFCLOCALPLACEMENT($,#21);
#100=IFCBUILDINGELEMENTPROXY('0000000000000000000100',$,'p',$,$,#31,#101,$,$);
#101=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));
#102=IFCSHAPEREPRESENTATION(#25,'Body','Tessellation',(#200));
";

fn model(data: &str) -> Model {
    Model::from_bytes(format!("{HEADER}{data}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap()
}

/// Triangle count of product #100, built without panic protection.
fn triangles(data: &str) -> usize {
    let m = model(data);
    let k = Kernel::new(&m, Settings { weld: false, ..Settings::default() });
    k.shape(100).unwrap().map_or(0, |s| s.triangle_count())
}

const POINTS: &str = "#201=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(0.,0.,1.)),$);\n";

#[test]
fn triangulated_face_set_with_empty_and_non_integer_coord_index() {
    // an empty entry used to index t[0] before the length check
    let data = format!("{POINTS}#200=IFCTRIANGULATEDFACESET(#201,$,$,((),(1,2,3),('a',2,3),(1.5,2,3),(1,2),(1,2,3,4),(1,3,4)),$);\n");
    assert_eq!(triangles(&data), 2);
}

#[test]
fn triangulated_face_set_with_extreme_indices() {
    let data = format!(
        "{POINTS}#200=IFCTRIANGULATEDFACESET(#201,$,$,((1,2,3),(-9223372036854775808,2,3),(9223372036854775807,2,3),(0,2,3),(1,2,5)),$);\n"
    );
    assert_eq!(triangles(&data), 1);
}

#[test]
fn triangulated_face_set_with_bad_pn_index() {
    let data = format!("{POINTS}#200=IFCTRIANGULATEDFACESET(#201,$,$,((1,2,3),(-9223372036854775808,1,2),(4,1,2)),(1,2,3,-9223372036854775808));\n");
    assert_eq!(triangles(&data), 1);
}

#[test]
fn polygonal_face_set_with_extreme_indices() {
    let data = format!(
        "{POINTS}#200=IFCPOLYGONALFACESET(#201,$,(#210,#211),$);\n#210=IFCINDEXEDPOLYGONALFACE((1,2,3));\n#211=IFCINDEXEDPOLYGONALFACE((-9223372036854775808,(),'x',2));\n"
    );
    assert_eq!(triangles(&data), 1);
}

#[test]
fn indexed_poly_curve_with_extreme_indices() {
    // extrusion of an indexed poly curve profile whose arc index is malformed
    let data = "#200=IFCEXTRUDEDAREASOLID(#202,$,#203,1.);
#202=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#204);
#203=IFCDIRECTION((0.,0.,1.));
#204=IFCINDEXEDPOLYCURVE(#205,(IFCLINEINDEX((1,2,3,4)),IFCARCINDEX((-9223372036854775808,2)),IFCARCINDEX((-9223372036854775808,2,3))),$);
#205=IFCCARTESIANPOINTLIST2D(((0.,0.),(1.,0.),(1.,1.),(0.,1.)),$);
";
    let m = model(data);
    let k = Kernel::new(&m, Settings::default());
    // the bad index is reported as an error, not a panic
    let e = k.item_mesh(200).unwrap_err();
    assert!(e.0.contains("out of range"), "{e}");
    let e = k.shape(100).unwrap_err();
    assert!(e.0.contains("no geometry could be built") && e.0.contains("out of range"), "{e}");
}

#[test]
fn bspline_with_absurd_multiplicities() {
    let data = "#200=IFCEXTRUDEDAREASOLID(#202,$,#203,1.);
#202=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#204);
#203=IFCDIRECTION((0.,0.,1.));
#204=IFCBSPLINECURVEWITHKNOTS(1,(#210,#211,#212,#210),.UNSPECIFIED.,.T.,.F.,(9223372036854775807,-3,2),(0.,1.,2.),.UNSPECIFIED.);
#210=IFCCARTESIANPOINT((0.,0.));
#211=IFCCARTESIANPOINT((1.,0.));
#212=IFCCARTESIANPOINT((0.,1.));
";
    let m = model(data);
    let k = Kernel::new(&m, Settings::default());
    // invalid knots: the control polygon is used as is
    assert_eq!(k.shape(100).unwrap().unwrap().triangle_count(), 8);
}

/// An extrusion whose outline is curve #204, made of the points #210 to #213.
const SPLINE_PROFILE: &str = "#200=IFCEXTRUDEDAREASOLID(#202,$,#203,1.);
#202=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#204);
#203=IFCDIRECTION((0.,0.,1.));
#210=IFCCARTESIANPOINT((0.,0.));
#211=IFCCARTESIANPOINT((1.,0.));
#212=IFCCARTESIANPOINT((0.,1.));
";

#[test]
fn bspline_with_fewer_points_than_its_degree_needs() {
    // 2 points and 5 knots add up for degree 2, but degree 2 needs 3 points
    let line = "#205=IFCBSPLINECURVEWITHKNOTS(2,(#210,#211),.UNSPECIFIED.,.F.,.F.,(3,2),(0.,1.),.UNSPECIFIED.);\n";
    let rest = "#204=IFCCOMPOSITECURVE((#206,#207),.F.);
#206=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#205);
#207=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#208);
#208=IFCPOLYLINE((#211,#212,#210));
";
    assert_eq!(triangles(&format!("{SPLINE_PROFILE}{line}{rest}")), 8);
}

#[test]
fn trimmed_bspline_with_decreasing_knots() {
    let data = "#204=IFCCOMPOSITECURVE((#206,#207),.F.);
#206=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#209);
#207=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#208);
#208=IFCPOLYLINE((#211,#212,#210));
#209=IFCTRIMMEDCURVE(#205,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(5.)),.T.,.PARAMETER.);
#205=IFCBSPLINECURVEWITHKNOTS(1,(#210,#211),.UNSPECIFIED.,.F.,.F.,(2,2),(5.,0.),.UNSPECIFIED.);
";
    assert_eq!(triangles(&format!("{SPLINE_PROFILE}{data}")), 8);
}
