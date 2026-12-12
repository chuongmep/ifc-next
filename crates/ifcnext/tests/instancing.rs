//! Settings::instancing: a mapped representation placed many times comes out
//! once, as a shared mesh plus a transform per product, with the same world
//! geometry as the copied meshes.

use ifcnext::geom::{Kernel, Settings};
use ifcnext::Model;
use std::sync::Arc;

/// Three columns placing one mapped I-profile (one IfcMappedItem each, as
/// exporters write them); the third one has an opening.
const IFC: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,(#20),#10);
#10=IFCUNITASSIGNMENT((#11));
#11=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#23=IFCDIRECTION((0.,0.,1.));
#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);
#30=IFCLOCALPLACEMENT($,#21);
#40=IFCISHAPEPROFILEDEF(.AREA.,$,$,200.,300.,10.,20.,12.,$,$);
#41=IFCEXTRUDEDAREASOLID(#40,#21,#23,3000.);
#42=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#41));
#43=IFCREPRESENTATIONMAP(#21,#42);
#44=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,$,$);
#50=IFCMAPPEDITEM(#43,#44);
#51=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#50));
#52=IFCPRODUCTDEFINITIONSHAPE($,$,(#51));
#53=IFCMAPPEDITEM(#43,#44);
#54=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#53));
#55=IFCPRODUCTDEFINITIONSHAPE($,$,(#54));
#56=IFCMAPPEDITEM(#43,#44);
#57=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#56));
#58=IFCPRODUCTDEFINITIONSHAPE($,$,(#57));
#60=IFCCARTESIANPOINT((1000.,0.,0.));
#61=IFCDIRECTION((0.,1.,0.));
#62=IFCAXIS2PLACEMENT3D(#60,#23,#61);
#63=IFCLOCALPLACEMENT(#30,#62);
#70=IFCCARTESIANPOINT((5000.,2000.,0.));
#72=IFCAXIS2PLACEMENT3D(#70,$,$);
#73=IFCLOCALPLACEMENT(#30,#72);
#101=IFCCOLUMN('0000000000000000000101',$,'C1',$,$,#30,#52,$,.COLUMN.);
#102=IFCCOLUMN('0000000000000000000102',$,'C2',$,$,#63,#55,$,.COLUMN.);
#103=IFCCOLUMN('0000000000000000000103',$,'C3',$,$,#73,#58,$,.COLUMN.);
#110=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,1000.,1000.,$);
#111=IFCCARTESIANPOINT((0.,0.,1000.));
#112=IFCAXIS2PLACEMENT3D(#111,$,$);
#113=IFCEXTRUDEDAREASOLID(#110,#112,#23,500.);
#114=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#113));
#115=IFCPRODUCTDEFINITIONSHAPE($,$,(#114));
#116=IFCOPENINGELEMENT('0000000000000000000116',$,$,$,$,#73,#115,$,.OPENING.);
#117=IFCRELVOIDSELEMENT('0000000000000000000117',$,$,$,#103,#116);
ENDSEC;
END-ISO-10303-21;
";

fn kernel(m: &Model, instancing: usize) -> Kernel<'_> {
    Kernel::new(m, Settings { instancing, ..Settings::default() })
}

#[test]
fn shared_parts_match_copied_geometry() {
    let m = Model::from_bytes(IFC.as_bytes().to_vec()).unwrap();
    let (plain, shared) = (kernel(&m, 0), kernel(&m, 2));
    for id in [101, 102, 103] {
        let (a, b) = (plain.shape(id).unwrap().unwrap(), shared.shape(id).unwrap().unwrap());
        assert_eq!(a.triangle_count(), b.triangle_count(), "#{id}");
        let (wa, wb) = (a.world_mesh(0.001), b.world_mesh(0.001));
        let ((la, ha), (lb, hb)) = (wa.bbox().unwrap(), wb.bbox().unwrap());
        assert!((la - lb).len() < 1e-9 && (ha - hb).len() < 1e-9, "#{id} bbox");
        assert!((wa.volume() - wb.volume()).abs() < 1e-12, "#{id} volume");
        assert!(plain.shape(id).unwrap().unwrap().parts.iter().all(|p| p.instance.is_none()));
    }
}

#[test]
fn one_mesh_for_all_uses_except_cut_ones() {
    let m = Model::from_bytes(IFC.as_bytes().to_vec()).unwrap();
    let k = kernel(&m, 2);
    let inst = |id| k.shape(id).unwrap().unwrap().parts[0].instance.clone();
    let (a, b) = (inst(101).expect("shared"), inst(102).expect("shared"));
    assert_eq!(a.key, b.key);
    assert!(Arc::ptr_eq(&a.mesh, &b.mesh));
    // same mapping, different product placements
    assert!(k.shape(101).unwrap().unwrap().placement != k.shape(102).unwrap().unwrap().placement);
    // the opening cuts C3's own copy
    let c = k.shape(103).unwrap().unwrap();
    assert!(c.parts.iter().all(|p| p.instance.is_none() && !p.mesh.is_empty()));
    assert!(c.world_mesh(0.001).volume() < k.shape(101).unwrap().unwrap().world_mesh(0.001).volume());
    // below the threshold nothing is shared
    assert!(kernel(&m, 4).shape(101).unwrap().unwrap().parts[0].instance.is_none());
}
