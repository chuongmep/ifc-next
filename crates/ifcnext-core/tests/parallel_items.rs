//! The items of a big representation are built in parallel: the product comes
//! out as if they were built one after the other (same parts in the same
//! order, same meshes, same warnings).

use ifcnext_core::geom::{Kernel, Settings};
use ifcnext_core::Model;
use std::fmt::Write as _;

/// A triangulated face set of an `n` × `n` grid of squares at height `z`,
/// big enough in text to be built in parallel with another one.
fn grid(id: u64, points: u64, n: usize, z: f64) -> String {
    let mut s = format!("#{points}=IFCCARTESIANPOINTLIST3D((");
    for j in 0..=n {
        for i in 0..=n {
            let sep = if i + j > 0 { "," } else { "" };
            let _ = write!(s, "{sep}({}.,{}.,{z})", i * 100, j * 100);
        }
    }
    let _ = write!(s, "));\n#{id}=IFCTRIANGULATEDFACESET(#{points},$,.F.,(");
    let at = |i: usize, j: usize| j * (n + 1) + i + 1;
    for j in 0..n {
        for i in 0..n {
            let sep = if i + j > 0 { "," } else { "" };
            let _ = write!(s, "{sep}({},{},{}),({},{},{})", at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j), at(i + 1, j + 1), at(i, j + 1));
        }
    }
    s.push_str("),$);\n");
    s
}

fn model() -> Model {
    let mut data = String::from(
        "#1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,(#20),#10);
#10=IFCUNITASSIGNMENT((#11));
#11=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);
#30=IFCLOCALPLACEMENT($,#21);
",
    );
    data += &grid(40, 41, 60, 0.0);
    data += &grid(50, 51, 70, 500.0);
    // #60 fails: its points are missing
    data += "#60=IFCTRIANGULATEDFACESET(#999,$,.F.,((1,2,3)),$);
#70=IFCSHAPEREPRESENTATION(#25,'Body','Tessellation',(#40,#60,#50));
#71=IFCPRODUCTDEFINITIONSHAPE($,$,(#70));
#72=IFCSHAPEREPRESENTATION(#25,'Body','Tessellation',(#40));
#73=IFCPRODUCTDEFINITIONSHAPE($,$,(#72));
#74=IFCSHAPEREPRESENTATION(#25,'Body','Tessellation',(#50));
#75=IFCPRODUCTDEFINITIONSHAPE($,$,(#74));
#76=IFCSHAPEREPRESENTATION(#25,'Body','Tessellation',(#60));
#77=IFCPRODUCTDEFINITIONSHAPE($,$,(#76));
#101=IFCBUILDINGELEMENTPROXY('0000000000000000000101',$,'all',$,$,#30,#71,$,$);
#102=IFCBUILDINGELEMENTPROXY('0000000000000000000102',$,'first',$,$,#30,#73,$,$);
#103=IFCBUILDINGELEMENTPROXY('0000000000000000000103',$,'second',$,$,#30,#75,$,$);
#104=IFCBUILDINGELEMENTPROXY('0000000000000000000104',$,'broken',$,$,#30,#77,$,$);
";
    let text = format!("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
    Model::from_bytes(text.into_bytes()).unwrap()
}

#[test]
fn items_built_in_parallel_come_out_in_order() {
    let m = model();
    // the two grids are big enough to take the parallel path
    assert!(m.get(40).unwrap().raw_args().len() + m.get(50).unwrap().raw_args().len() >= 64 << 10);
    let k = Kernel::new(&m, Settings::default());
    let all = k.shape(101).unwrap().unwrap();
    let first = k.shape(102).unwrap().unwrap();
    let second = k.shape(103).unwrap().unwrap();
    assert_eq!(all.parts.len(), 2);
    assert_eq!(all.parts[0].mesh, first.parts[0].mesh);
    assert_eq!(all.parts[1].mesh, second.parts[0].mesh);
    assert_eq!(all.triangle_count(), 2 * 60 * 60 + 2 * 70 * 70);
    // the broken item: one warning, as when it is alone
    let broken = k.shape(104).unwrap_err().0;
    assert_eq!(all.warnings.len(), 1, "{:?}", all.warnings);
    assert!(all.warnings[0].starts_with("#60: "), "{:?}", all.warnings);
    assert!(broken.contains(all.warnings[0].trim_start_matches("#60: ")), "{broken} / {:?}", all.warnings);
    // and the same, product after product, through `shapes`
    let (shapes, failed) = k.shapes();
    assert_eq!(failed.len(), 1);
    let again = shapes.iter().find(|s| s.id == 101).unwrap();
    assert_eq!(again.parts.iter().map(|p| &p.mesh).collect::<Vec<_>>(), all.parts.iter().map(|p| &p.mesh).collect::<Vec<_>>());
}
