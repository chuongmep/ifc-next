//! A few lines of IFC must not expand into exponential work or output:
//! shared boolean operands are built once, and nested mapped items,
//! composite curves and composite profiles stop at the geometry limits
//! (`TRIANGLES_MAX`, `POINTS_MAX`, `WARNINGS_MAX`) with an error or a warning.

use ifcnext_core::geom::{Kernel, Settings, TRIANGLES_MAX, WARNINGS_MAX};
use ifcnext_core::Model;
use std::fmt::Write;
use std::time::{Duration, Instant};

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
#23=IFCDIRECTION((0.,0.,1.));
#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);
#26=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,$,$);
#31=IFCLOCALPLACEMENT($,#21);
#40=IFCBLOCK(#21,1.,1.,1.);
#100=IFCBUILDINGELEMENTPROXY('0000000000000000000100',$,'p',$,$,#31,#101,$,$);
#101=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));
";

/// Far above what the fixed code needs (milliseconds), far below the
/// exponential time of the unfixed one (hours to forever).
const QUICK: Duration = Duration::from_secs(10);

/// Model of the header, product #100 with body items `items`, and `data`.
fn model(items: &str, data: &str) -> Model {
    let text = format!("{HEADER}#102=IFCSHAPEREPRESENTATION(#25,'Body','X',({items}));\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
    Model::from_bytes(text.into_bytes()).unwrap()
}

/// `(#id,#id,...)`: `id` repeated `k` times.
fn repeated(id: u64, k: usize) -> String {
    format!("({})", vec![format!("#{id}"); k].join(","))
}

#[test]
fn shared_boolean_operands_are_built_once() {
    // #1000 = #1001 ∪ #1001, #1001 = #1002 ∪ #1002, ... #1029 = block ∪ block:
    // 2^30 operand evaluations without memoisation
    let depth = 30;
    let mut data = String::new();
    for i in 0..depth {
        let next = if i + 1 == depth { 40 } else { 1001 + i };
        writeln!(data, "#{}=IFCBOOLEANRESULT(.UNION.,#{next},#{next});", 1000 + i).unwrap();
    }
    let m = model("#1000", &data);
    let k = Kernel::new(&m, Settings::default());
    let t = Instant::now();
    let s = k.shape(100).unwrap().expect("a union of a block with itself is the block");
    assert!(t.elapsed() < QUICK, "{:?}", t.elapsed());
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    let v = s.world_mesh(1.0).volume();
    assert!((v - 1.0).abs() < 1e-9, "volume {v}");
    assert!(s.triangle_count() <= 100, "{} triangles", s.triangle_count());
}

#[test]
fn nested_mapped_items_stop_at_the_triangle_limit() {
    // 16 levels of 8 mapped items each placing the level below: 8^16 blocks
    let (depth, fan) = (16u64, 8);
    let mut data = String::new();
    for i in 0..depth {
        // level i: mapped item #2000+i places representation #3000+i, which
        // holds 8 mapped items of the level below (or the block at the bottom)
        let inner = if i + 1 == depth { "(#40)".to_string() } else { repeated(2001 + i, fan) };
        writeln!(data, "#{}=IFCMAPPEDITEM(#{},#26);", 2000 + i, 4000 + i).unwrap();
        writeln!(data, "#{}=IFCREPRESENTATIONMAP(#21,#{});", 4000 + i, 3000 + i).unwrap();
        writeln!(data, "#{}=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',{inner});", 3000 + i).unwrap();
    }
    let m = model("#2000", &data);
    let k = Kernel::new(&m, Settings::default());
    let t = Instant::now();
    let (shapes, errors) = k.shapes();
    assert!(t.elapsed() < QUICK, "{:?}", t.elapsed());
    assert!(shapes.is_empty());
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].0, 100);
    assert!(errors[0].1.contains(&format!("limit of {TRIANGLES_MAX} triangles")), "{errors:?}");
    // the failure is cached: asking again is immediate and the same
    let t = Instant::now();
    let e = k.shape(100).unwrap_err();
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    assert_eq!(e.0, errors[0].1);
}

#[test]
fn warnings_of_nested_mapped_items_are_capped() {
    // 5 levels of 8 uses of a representation whose half space is skipped with a
    // warning: 8^5 = 32768 copies of that warning without the cap
    let (depth, fan) = (5u64, 8);
    let mut data = String::from("#41=IFCHALFSPACESOLID(#42,.F.);\n#42=IFCPLANE(#21);\n");
    for i in 0..depth {
        let inner = if i + 1 == depth { "(#40,#41)".to_string() } else { repeated(2001 + i, fan) };
        writeln!(data, "#{}=IFCMAPPEDITEM(#{},#26);", 2000 + i, 4000 + i).unwrap();
        writeln!(data, "#{}=IFCREPRESENTATIONMAP(#21,#{});", 4000 + i, 3000 + i).unwrap();
        writeln!(data, "#{}=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',{inner});", 3000 + i).unwrap();
    }
    let m = model("#2000", &data);
    let k = Kernel::new(&m, Settings::default());
    let s = k.shape(100).unwrap().unwrap();
    assert_eq!(s.triangle_count(), 12 * 8usize.pow(4));
    assert_eq!(s.warnings.len(), WARNINGS_MAX + 1);
    assert!(s.warnings[0].starts_with("#41:"), "{:?}", &s.warnings[..2]);
    assert!(s.warnings[WARNINGS_MAX].contains("not reported"), "{}", s.warnings[WARNINGS_MAX]);
}

#[test]
fn nested_composite_curves_stop_at_the_point_limit() {
    // a profile outline: 30 levels of composite curves, each of 8 segments
    // on the level below, down to a closed polyline
    let (depth, fan) = (30u64, 8);
    let mut data = String::from(
        "#50=IFCCARTESIANPOINT((0.,0.));\n#51=IFCCARTESIANPOINT((1.,0.));\n#52=IFCCARTESIANPOINT((1.,1.));\n\
         #53=IFCPOLYLINE((#50,#51,#52,#50));\n\
         #60=IFCEXTRUDEDAREASOLID(#61,#21,#23,1.);\n#61=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#5000);\n",
    );
    for i in 0..depth {
        let below = if i + 1 == depth { 53 } else { 5001 + i };
        writeln!(data, "#{}=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#{below});", 6000 + i).unwrap();
        writeln!(data, "#{}=IFCCOMPOSITECURVE({},.F.);", 5000 + i, repeated(6000 + i, fan)).unwrap();
    }
    let m = model("#60,#40", &data);
    let k = Kernel::new(&m, Settings::default());
    let t = Instant::now();
    let s = k.shape(100).unwrap().unwrap();
    assert!(t.elapsed() < QUICK, "{:?}", t.elapsed());
    // the block is kept, the runaway extrusion is skipped with a warning
    assert_eq!(s.triangle_count(), 12);
    assert_eq!(s.warnings.len(), 1, "{:?}", s.warnings);
    assert!(s.warnings[0].starts_with("#60:") && s.warnings[0].contains("points"), "{:?}", s.warnings);
}

#[test]
fn nested_composite_profiles_stop_at_the_point_limit() {
    // 16 levels of composite profiles, each of 8 uses of the level below
    let (depth, fan) = (16u64, 8);
    let mut data = String::from("#60=IFCEXTRUDEDAREASOLID(#7000,#21,#23,1.);\n#70=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,1.,1.);\n");
    for i in 0..depth {
        let below = if i + 1 == depth { 70 } else { 7001 + i };
        writeln!(data, "#{}=IFCCOMPOSITEPROFILEDEF(.AREA.,$,{},$);", 7000 + i, repeated(below, fan)).unwrap();
    }
    let m = model("#60,#40", &data);
    let k = Kernel::new(&m, Settings::default());
    let t = Instant::now();
    let s = k.shape(100).unwrap().unwrap();
    assert!(t.elapsed() < QUICK, "{:?}", t.elapsed());
    assert_eq!(s.triangle_count(), 12);
    assert_eq!(s.warnings.len(), 1, "{:?}", s.warnings);
    assert!(s.warnings[0].starts_with("#60:") && s.warnings[0].contains("points"), "{:?}", s.warnings);
}

#[test]
fn styles_that_contain_themselves_are_read_once() {
    let data = format!(
        "#300=IFCPRESENTATIONSTYLEASSIGNMENT({});\n#301=IFCSTYLEDITEM(#40,(#300),$);\n",
        repeated(300, 200)
    );
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let m = model("#40", &data);
        let k = Kernel::new(&m, Settings::default());
        done.send(k.shape(100).unwrap().unwrap().triangle_count()).unwrap();
    });
    assert_eq!(wait.recv_timeout(QUICK), Ok(12));
}
