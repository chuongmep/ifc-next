//! Object placements the kernel cannot evaluate (IfcGridPlacement) fall back
//! to identity; the products placed by them must say so in a warning.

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
