//! A few lines of IFC must not ask for gigabytes. The allocator of this test
//! program refuses to go past [`LIVE_MAX`], so code that runs away aborts the
//! program at once ("memory allocation of N bytes failed") instead of filling
//! the machine.

use ifcnext_core::geom::{boolean, Kernel, BooleanOp, Settings};
use ifcnext_core::math::{v3, Transform, V3};
use ifcnext_core::mesh::Mesh;
use ifcnext_core::Model;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

const LIVE_MAX: usize = 512 << 20;

struct Capped;
static LIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system allocator unchanged, or returns null (allowed: out of memory).
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size() > LIVE_MAX {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            return std::ptr::null_mut();
        }
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Capped = Capped;

const HEADER: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPROJECT('1xS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,(#20),$);
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#23=IFCDIRECTION((0.,0.,1.));
#31=IFCLOCALPLACEMENT($,#21);
#100=IFCBUILDINGELEMENTPROXY('0000000000000000000100',$,'p',$,$,#31,#101,$,$);
#101=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));
#102=IFCSHAPEREPRESENTATION(#20,'Body','X',(#40,#200));
#40=IFCBLOCK(#21,1.,1.,1.);
";

/// Triangles and warnings of product #100: a block (12 triangles) and item #200.
fn shape(data: &str) -> (usize, Vec<String>) {
    let m = Model::from_bytes(format!("{HEADER}{data}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap();
    let k = Kernel::new(&m, Settings::default());
    let s = k.shape(100).unwrap().unwrap();
    (s.triangle_count(), s.warnings)
}

#[test]
fn booleans_of_small_solids_far_from_the_origin_end() {
    // georeferenced millimetres: one rounding step of a coordinate is far
    // above the plane tolerance of a 3 mm solid
    let far = v3(5.0e8, 5.8e9, 1.0e5);
    for i in 0..200 {
        let turn = Transform::rotate(V3::ZERO, v3(0.3, 0.5, 0.8).normalized().unwrap(), 0.1 + i as f64 * 0.03);
        let place = Transform::translate(far).mul(&turn);
        let a = Mesh::cuboid(V3::ZERO, v3(3.0, 3.0, 3.0)).transformed(&place);
        let b = Mesh::cuboid(v3(1.0, 1.0, -1.0), v3(2.0, 2.0, 4.0)).transformed(&place);
        for op in [BooleanOp::Union, BooleanOp::Difference, BooleanOp::Intersection] {
            assert!(!boolean(&a, &b, op).is_empty(), "turn {i}, {op:?}");
        }
    }
}

#[test]
fn bspline_with_an_absurd_degree_is_not_expanded() {
    let data = "#200=IFCEXTRUDEDAREASOLID(#202,$,#23,1.);
#202=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#204);
#204=IFCBSPLINECURVEWITHKNOTS(9000000000000000000,(#210,#211,#212,#210),.UNSPECIFIED.,.T.,.F.,(9000000000000000000),(0.),.UNSPECIFIED.);
#210=IFCCARTESIANPOINT((0.,0.));
#211=IFCCARTESIANPOINT((1.,0.));
#212=IFCCARTESIANPOINT((0.,1.));
";
    // invalid: the control polygon is used as is
    assert_eq!(shape(data).0, 12 + 8);
}

/// `IfcPolyline`-like curve #`id` of `n` points given by `point`.
fn curve(id: u64, n: usize, point: impl Fn(usize) -> String) -> String {
    let points: Vec<String> = (0..n).map(point).collect();
    format!("#{id}=IFCINDEXEDPOLYCURVE(#{},$,.F.);\n#{}=IFCCARTESIANPOINTLIST3D(({}),$);\n", id + 1, id + 1, points.join(","))
}

#[test]
fn sweeps_past_the_triangle_limit_fail_before_they_are_built() {
    // 6000 path points x 6000 profile points: 36 million vertices
    let n = 6000;
    let path = curve(220, n, |i| format!("(0.,0.,{i}.)"));
    let outline = curve(230, n, |i| {
        let angle = i as f64 / n as f64 * std::f64::consts::TAU;
        format!("({:.9},{:.9},0.)", angle.cos(), angle.sin())
    });
    let open = format!("#202=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#230);\n{outline}");
    let data = format!("#200=IFCFIXEDREFERENCESWEPTAREASOLID(#202,$,#220,$,$,#24);\n#24=IFCDIRECTION((1.,0.,0.));\n{path}{open}");
    let (triangles, warnings) = shape(&data);
    assert_eq!(triangles, 12);
    assert!(warnings.len() == 1 && warnings[0].contains("triangles"), "{warnings:?}");
}
