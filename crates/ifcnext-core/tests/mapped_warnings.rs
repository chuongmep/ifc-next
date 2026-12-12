//! A mapped representation is tessellated once and cached; its warnings
//! must reach every product that uses it, not only the first one.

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
#40=IFCBLOCK(#21,1.,1.,1.);
#41=IFCLINE(#22,#42);
#42=IFCVECTOR(#43,1.);
#43=IFCDIRECTION((1.,0.,0.));
#50=IFCSHAPEREPRESENTATION(#25,'Body','CSG',(#40,#41));
#51=IFCREPRESENTATIONMAP(#21,#50);
#52=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,$,$);
#60=IFCMAPPEDITEM(#51,#52);
#100=IFCBUILDINGELEMENTPROXY('0000000000000000000100',$,'a',$,$,#31,#101,$,$);
#101=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));
#102=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#60));
#200=IFCBUILDINGELEMENTPROXY('0000000000000000000200',$,'b',$,$,#31,#201,$,$);
#201=IFCPRODUCTDEFINITIONSHAPE($,$,(#202));
#202=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#60));
ENDSEC;
END-ISO-10303-21;
";

#[test]
fn every_user_of_a_mapped_representation_gets_its_warnings() {
    let m = Model::from_bytes(IFC.as_bytes().to_vec()).unwrap();
    let k = Kernel::new(&m, Settings::default());
    for id in [100, 200, 100] {
        let s = k.shape(id).unwrap().unwrap();
        assert_eq!(s.triangle_count(), 12);
        assert_eq!(s.warnings.len(), 1, "#{id}: {:?}", s.warnings);
        assert!(s.warnings[0].starts_with("#41:"), "{:?}", s.warnings);
    }
}
