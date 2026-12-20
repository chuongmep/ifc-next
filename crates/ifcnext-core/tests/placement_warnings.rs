//! Placements on a grid, and object placements the kernel cannot evaluate (an
//! IfcGridPlacement without a location): those fall back to identity, and the
//! products placed by them must say so in a warning.

use ifcnext_core::geom::{Kernel, Settings};
use ifcnext_core::Model;

const IFC: &str = "ISO-10303-21;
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
#32=IFCGRIDPLACEMENT($,$,$);
#33=IFCLOCALPLACEMENT(#32,#34);
#34=IFCAXIS2PLACEMENT3D(#35,$,$);
#35=IFCCARTESIANPOINT((5.,0.,0.));
#40=IFCBLOCK(#21,1.,1.,1.);
#41=IFCSHAPEREPRESENTATION(#25,'Body','CSG',(#40));
#42=IFCPRODUCTDEFINITIONSHAPE($,$,(#41));
#100=IFCBUILDINGELEMENTPROXY('0000000000000000000100',$,'grid',$,$,#32,#42,$,$);
#200=IFCBUILDINGELEMENTPROXY('0000000000000000000200',$,'on grid',$,$,#33,#42,$,$);
#300=IFCBUILDINGELEMENTPROXY('0000000000000000000300',$,'local',$,$,#31,#42,$,$);
ENDSEC;
END-ISO-10303-21;
";

#[test]
fn grid_placements_are_reported() {
    let m = Model::from_bytes(IFC.as_bytes().to_vec()).unwrap();
    let k = Kernel::new(&m, Settings::default());
    let grid = k.shape(100).unwrap().unwrap();
    assert!(grid.placement.is_identity());
    assert_eq!(grid.warnings.len(), 1, "{:?}", grid.warnings);
    assert!(grid.warnings[0].contains("IFCGRIDPLACEMENT"), "{:?}", grid.warnings);
    // relative to the grid placement: its own offset still applies, with the warning
    let on = k.shape(200).unwrap().unwrap();
    assert_eq!(on.placement.t.x, 5.0);
    assert_eq!(on.warnings, grid.warnings);
    assert!(k.shape(300).unwrap().unwrap().warnings.is_empty());
}

/// A product placed on the crossing of two axes of a grid that is placed
/// itself; `extra`: offsets and the reference direction.
fn on_grid(schema: &str, offsets: &str, direction: &str, curves: &str) -> ifcnext_core::math::Transform {
    let placement = if schema == "IFC4X3" { format!("$,#60,{direction}") } else { format!("#60,{direction}") };
    let ifc = IFC.replace("('IFC4')", &format!("('{schema}')")).replace("IFCGRIDPLACEMENT($,$,$)", &format!("IFCGRIDPLACEMENT({placement})")).replace(
        "ENDSEC;\nEND-ISO",
        &format!(
            "#60=IFCVIRTUALGRIDINTERSECTION((#61,#62),({offsets}));
#61=IFCGRIDAXIS('A',#63,.T.);
#62=IFCGRIDAXIS('1',#64,.T.);
{curves}
#70=IFCCARTESIANPOINT((0.,1.));
#71=IFCCARTESIANPOINT((1.,1.));
#72=IFCCARTESIANPOINT((2.,3.));
#73=IFCCARTESIANPOINT((2.,5.));
#74=IFCDIRECTION((0.,2.,7.));
#75=IFCVIRTUALGRIDINTERSECTION((#61,#62),(1.,-1.));
#80=IFCGRID('0000000000000000000080',$,'g',$,$,#81,$,(#61),(#62),$,$);
#81=IFCLOCALPLACEMENT($,#82);
#82=IFCAXIS2PLACEMENT3D(#83,$,#84);
#83=IFCCARTESIANPOINT((100.,0.,10.));
#84=IFCDIRECTION((0.,1.,0.));
ENDSEC;\nEND-ISO"
        ),
    );
    let m = Model::from_bytes(ifc.into_bytes()).unwrap();
    let k = Kernel::new(&m, Settings::default());
    let s = k.shape(100).unwrap().unwrap();
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    s.placement
}

#[test]
fn grid_placements_are_at_the_crossing_of_their_axes() {
    use ifcnext_core::math::{v3, V3};
    let near = |a: V3, b: V3| assert!((a - b).len() < 1e-6, "{a:?} instead of {b:?}");
    // y = 1 and x = 2, both drawn short of their crossing; the grid is turned by 90°
    let lines = "#63=IFCPOLYLINE((#70,#71));\n#64=IFCPOLYLINE((#72,#73));";
    let on = |x: f64, y: f64, z: f64| v3(100.0 - y, x, 10.0 + z);
    for schema in ["IFC4", "IFC4X3"] {
        let t = on_grid(schema, "0.,0.", "$", lines);
        near(t.t, on(2.0, 1.0, 0.0));
        near(t.x, V3::Y);
        near(t.z, V3::Z);
    }
    // an offset is to the left of its axis, the third one upwards
    near(on_grid("IFC4", "0.5,0.25,3.", "$", lines).t, on(1.75, 1.5, 3.0));
    // turned by a direction (its z does not count), or towards another crossing
    near(on_grid("IFC4", "0.,0.", "#74", lines).x, -V3::X);
    near(on_grid("IFC4", "0.,0.", "#75", lines).x, v3(-1.0, 1.0, 0.0).normalized().unwrap());
    // a round axis and a line
    let round = "#63=IFCCIRCLE(#65,5.);\n#65=IFCAXIS2PLACEMENT2D(#66,$);\n#66=IFCCARTESIANPOINT((2.,-2.));\n#64=IFCPOLYLINE((#72,#73));";
    let t = on_grid("IFC4", "0.,0.", "$", round);
    near(t.t, on(2.0, 3.0, 0.0));
}
