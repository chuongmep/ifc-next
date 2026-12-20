//! Accuracy of curved geometry, and products that must survive bad or
//! indirect cutters: each case has a size known by calculation.

use ifcnext_core::geom::{Kernel, Settings, Shape};
use ifcnext_core::Model;
use std::f64::consts::PI;

/// A model in metres (`prefix` `$`) or millimetres (`.MILLI.`) with the entity lines `data`.
fn model_in(prefix: &str, data: &str) -> Model {
    let text = format!(
        "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPROJECT('1xS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,(#20),#10);
#10=IFCUNITASSIGNMENT((#11,#12));
#11=IFCSIUNIT(*,.LENGTHUNIT.,{prefix},.METRE.);
#12=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#23=IFCDIRECTION((0.,0.,1.));
#31=IFCLOCALPLACEMENT($,#21);
{data}ENDSEC;
END-ISO-10303-21;
"
    );
    Model::from_bytes(text.into_bytes()).unwrap()
}

fn model(data: &str) -> Model {
    model_in("$", data)
}

/// Product `#id` of type `ty` with a body made of the item `#item` (0: no body).
fn product(ty: &str, id: u64, item: u64) -> String {
    let guid = format!("{id:022}");
    if item == 0 {
        return format!("#{id}={ty}('{guid}',$,'p{id}',$,$,#31,$,$,$);\n");
    }
    let (pds, rep) = (id + 1, id + 2);
    format!(
        "#{id}={ty}('{guid}',$,'p{id}',$,$,#31,#{pds},$,$);
#{pds}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}));
#{rep}=IFCSHAPEREPRESENTATION(#20,'Body','X',(#{item}));
"
    )
}

/// Box `#id`, `x` by `y` by `z`, centred on the origin in plan, standing on it.
fn cuboid(id: u64, x: f64, y: f64, z: f64) -> String {
    let p = id + 1;
    format!("#{id}=IFCEXTRUDEDAREASOLID(#{p},$,#23,{z:?});\n#{p}=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,{x:?},{y:?});\n")
}

fn voids(id: u64, host: u64, opening: u64) -> String {
    format!("#{id}=IFCRELVOIDSELEMENT('{id:022}',$,$,$,#{host},#{opening});\n")
}

fn aggregates(id: u64, whole: u64, part: u64) -> String {
    format!("#{id}=IFCRELAGGREGATES('{id:022}',$,$,$,#{whole},(#{part}));\n")
}

fn built(m: &Model, s: Settings) -> Vec<Shape> {
    let (shapes, errors) = Kernel::new(m, s).shapes();
    assert!(errors.is_empty(), "{errors:?}");
    shapes
}

/// Volume of product `id` in model units, which must be a closed solid.
fn volume(shapes: &[Shape], id: u64) -> f64 {
    let s = shapes.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("no shape for #{id}"));
    let m = s.world_mesh(1.0);
    assert!(m.is_closed(), "#{id} is not closed");
    m.volume()
}

fn near(got: f64, want: f64, rel: f64) {
    assert!((got - want).abs() <= rel * want.abs(), "got {got}, want {want}");
}

/// Quarter of a ring wall, radii `r0` and `r1`, height `h`, as two arcs and two lines.
fn ring_wall(r0: f64, r1: f64, h: f64) -> String {
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let (m0, m1) = (r0 * d, r1 * d);
    product("IFCWALL", 100, 110)
        + &format!(
            "#110=IFCEXTRUDEDAREASOLID(#111,$,#23,{h:?});
#111=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#112);
#112=IFCINDEXEDPOLYCURVE(#113,(IFCARCINDEX((1,2,3)),IFCLINEINDEX((3,4)),IFCARCINDEX((4,5,6)),IFCLINEINDEX((6,1))),$);
#113=IFCCARTESIANPOINTLIST2D((({r1:?},0.),({m1:?},{m1:?}),(0.,{r1:?}),(0.,{r0:?}),({m0:?},{m0:?}),({r0:?},0.)),$);
"
        )
}

/// A thin wall on a wide radius came out up to 28 % too small: with the same
/// six chords for every quarter circle, its faces were off by centimetres.
#[test]
fn curved_walls_keep_their_volume() {
    let want = PI / 4.0 * (5.1f64.powi(2) - 5.0f64.powi(2)) * 3.0;
    let m = model(&ring_wall(5.0, 5.1, 3.0));
    let s = built(&m, Settings::default());
    near(volume(&s, 100), want, 0.001);
    // the same wall in millimetres: the limit is a real length, not a number of units
    let mm = model_in(".MILLI.", &ring_wall(5000.0, 5100.0, 3000.0));
    let smm = built(&mm, Settings::default());
    near(volume(&smm, 100), want * 1e9, 0.001);
    assert_eq!(smm[0].triangle_count(), s[0].triangle_count());
    // without the limit: the number of segments asked for, as before
    let coarse = built(&m, Settings { chord_tolerance: 0.0, ..Settings::default() });
    assert!(coarse[0].triangle_count() < s[0].triangle_count());
}

/// Every kind of circle is within 1 mm, and keeps its bounding box.
#[test]
fn circles_stay_within_the_chord_tolerance() {
    let cases = [
        ("IFCEXTRUDEDAREASOLID(#111,$,#23,1.);\n#111=IFCCIRCLEPROFILEDEF(.AREA.,$,$,5.)", PI * 25.0, 5.0),
        ("IFCEXTRUDEDAREASOLID(#111,$,#23,1.);\n#111=IFCELLIPSEPROFILEDEF(.AREA.,$,$,5.,2.)", PI * 10.0, 5.0),
        ("IFCRIGHTCIRCULARCYLINDER(#21,1.,5.)", PI * 25.0, 5.0),
        // a ring of 10 cm by 1 m revolved at a radius of 5 m
        (
            "IFCREVOLVEDAREASOLID(#111,$,#112,6.283185307179586);\n#111=IFCRECTANGLEPROFILEDEF(.AREA.,$,#114,0.1,1.);\n#112=IFCAXIS1PLACEMENT(#22,#113);\n#113=IFCDIRECTION((0.,1.,0.));\n#114=IFCAXIS2PLACEMENT2D(#115,$);\n#115=IFCCARTESIANPOINT((4.95,0.))",
            2.0 * PI * 4.95 * 0.1,
            5.0,
        ),
    ];
    for (item, want, r) in cases {
        let m = model(&(product("IFCCOLUMN", 100, 110) + "#110=" + item + ";\n"));
        let s = built(&m, Settings::default());
        near(volume(&s, 100), want, 0.001);
        let (lo, hi) = s[0].world_mesh(1.0).bbox().unwrap();
        assert!((hi.x - r).abs() < 1e-9 && (lo.x + r).abs() < 1e-9, "{item}: {lo:?} {hi:?}");
    }
}

/// Start and end circles of different radii ask for different numbers of
/// segments: the solid must still be tapered.
#[test]
fn tapered_circles_stay_tapered() {
    let m = model(
        &(product("IFCCOLUMN", 100, 110)
            + "#110=IFCEXTRUDEDAREASOLIDTAPERED(#111,$,#23,3.,#112);
#111=IFCCIRCLEPROFILEDEF(.AREA.,$,$,2.);
#112=IFCCIRCLEPROFILEDEF(.AREA.,$,$,0.1);
"),
    );
    let s = built(&m, Settings::default());
    assert!(s[0].warnings.is_empty(), "{:?}", s[0].warnings);
    near(volume(&s, 100), PI * 3.0 / 3.0 * (4.0 + 0.2 + 0.01), 0.002);
}

/// One operand that cannot be built took the whole product with it, without a word.
#[test]
fn a_bad_operand_does_not_lose_the_product() {
    // #130 has no depth; #140 is a half space without a plane
    let items = cuboid(120, 4.0, 4.0, 1.0) + &cuboid(130, 1.0, 1.0, 0.0) + "#140=IFCHALFSPACESOLID(#999,.F.);\n" + &cuboid(150, 1.0, 1.0, 1.0);
    for (op, bad) in [("DIFFERENCE", 130), ("DIFFERENCE", 140), ("UNION", 130)] {
        let m = model(&(product("IFCWALL", 100, 110) + &items + &format!("#110=IFCBOOLEANRESULT(.{op}.,#120,#{bad});\n")));
        let s = built(&m, Settings::default());
        near(volume(&s, 100), 16.0, 1e-9);
        assert!(s[0].warnings.iter().any(|w| w.contains(&format!("operand #{bad} left out"))), "{op} #{bad}: {:?}", s[0].warnings);
    }
    // the other cuts of the chain are still made
    let m = model(&(product("IFCWALL", 100, 110) + &items + "#110=IFCBOOLEANRESULT(.DIFFERENCE.,#111,#150);\n#111=IFCBOOLEANRESULT(.DIFFERENCE.,#120,#130);\n"));
    near(volume(&built(&m, Settings::default()), 100), 15.0, 1e-9);
}

/// 4x4x1 minus (1x1x1 minus something broken): the cutter would come out too
/// large, so it is left out whole instead of cutting too much.
#[test]
fn an_incomplete_cutter_cuts_nothing() {
    let m = model(
        &(product("IFCWALL", 100, 110)
            + &cuboid(120, 4.0, 4.0, 1.0)
            + &cuboid(130, 1.0, 1.0, 0.0)
            + &cuboid(150, 1.0, 1.0, 1.0)
            + "#110=IFCBOOLEANRESULT(.DIFFERENCE.,#120,#111);\n#111=IFCBOOLEANRESULT(.DIFFERENCE.,#150,#130);\n"),
    );
    let s = built(&m, Settings::default());
    near(volume(&s, 100), 16.0, 1e-9);
    assert!(!s[0].warnings.is_empty());
}

/// A product none of whose body can be built is reported, not dropped.
#[test]
fn a_body_that_cannot_be_built_is_an_error() {
    let items = cuboid(120, 4.0, 4.0, 1.0) + &cuboid(130, 1.0, 1.0, 0.0);
    for item in ["#110=IFCBOOLEANRESULT(.INTERSECTION.,#120,#130);\n", "#110=IFCBOOLEANRESULT(.DIFFERENCE.,#130,#120);\n"] {
        // #200 has no body at all: that is not an error
        let m = model(&(product("IFCWALL", 100, 110) + &product("IFCWALL", 200, 0) + &items + item));
        let (shapes, errors) = Kernel::new(&m, Settings::default()).shapes();
        assert!(shapes.is_empty());
        assert_eq!(errors.iter().map(|e| e.0).collect::<Vec<_>>(), [100], "{item}");
        assert!(format!("{:?}", errors[0].1).contains("zero extrusion depth"), "{errors:?}");
    }
}

/// An opening of a slab made of parts goes through the parts, at any depth,
/// but not through the window that fills it.
#[test]
fn openings_of_an_element_cut_its_parts() {
    let data = product("IFCSLAB", 100, 0)
        + &product("IFCBUILDINGELEMENTPART", 200, 210)
        + &product("IFCELEMENTASSEMBLY", 300, 0)
        + &product("IFCBUILDINGELEMENTPART", 400, 210)
        + &product("IFCWINDOW", 500, 220)
        + &product("IFCOPENINGELEMENT", 600, 220)
        + &product("IFCBUILDINGELEMENTPART", 700, 210)
        + &cuboid(210, 4.0, 4.0, 1.0)
        + &cuboid(220, 1.0, 1.0, 1.0)
        + &aggregates(800, 100, 200)
        + &aggregates(801, 100, 300)
        + &aggregates(802, 300, 400)
        + &aggregates(803, 100, 500)
        // a loop in the file must not hang
        + &aggregates(804, 400, 100)
        + &voids(805, 100, 600)
        // written for the part as well: cut once
        + &voids(806, 200, 600)
        + "#807=IFCRELFILLSELEMENT('0000000000000000000807',$,$,$,#600,#500);\n";
    let m = model(&data);
    let s = built(&m, Settings::default());
    near(volume(&s, 200), 15.0, 1e-9);
    near(volume(&s, 400), 15.0, 1e-9);
    near(volume(&s, 500), 1.0, 1e-9);
    // not a part of the slab
    near(volume(&s, 700), 16.0, 1e-9);
    assert!(s.iter().all(|s| s.warnings.is_empty()));
    let whole = built(&m, Settings { openings: false, ..Settings::default() });
    near(volume(&whole, 200), 16.0, 1e-9);
}

/// A shared opening follows the placement of each part and of itself.
#[test]
fn inherited_openings_follow_their_placement() {
    let moved = |s: String, id: u64, pl: u64| s.replace(&format!("'p{id}',$,$,#31"), &format!("'p{id}',$,$,#{pl}"));
    let data = product("IFCSLAB", 100, 0)
        + &moved(product("IFCBUILDINGELEMENTPART", 200, 210), 200, 40)
        + &moved(product("IFCBUILDINGELEMENTPART", 300, 210), 300, 43)
        + &moved(product("IFCOPENINGELEMENT", 600, 220), 600, 40)
        + &cuboid(210, 4.0, 4.0, 1.0)
        + &cuboid(220, 1.0, 1.0, 1.0)
        + "#40=IFCLOCALPLACEMENT($,#41);
#41=IFCAXIS2PLACEMENT3D(#42,$,$);
#42=IFCCARTESIANPOINT((100.,0.,0.));
#43=IFCLOCALPLACEMENT($,#44);
#44=IFCAXIS2PLACEMENT3D(#45,$,$);
#45=IFCCARTESIANPOINT((104.,0.,0.));
"
        + &aggregates(800, 100, 200)
        + &aggregates(801, 100, 300)
        + &voids(802, 100, 600);
    let m = model(&data);
    let s = built(&m, Settings::default());
    near(volume(&s, 200), 15.0, 1e-9);
    // the neighbouring part is whole
    near(volume(&s, 300), 16.0, 1e-9);
}
