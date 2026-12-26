//! Accuracy of curved geometry, and products that must survive bad or
//! indirect cutters: each case has a size known by calculation.

use ifcnext_core::geom::{Kernel, Settings, Shape};
use ifcnext_core::math::v3;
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

/// Faces on spheres, tori, B-spline surfaces and swept surfaces follow the
/// surface, and booleans of round solids are right and closed: the volumes are
/// known by calculation (`None`: only closed, outward and without a warning).
#[test]
fn curved_solids_have_their_volume() {
    let m = Model::from_bytes(include_bytes!("fixtures/curved_solids.ifc").to_vec()).unwrap();
    let want = [
        ("cone", PI / 3.0 * (0.36 + 0.0625 + 0.15)),
        ("wave", 0.8),
        ("sphere", 4.0 / 3.0 * PI * 0.216),
        ("hemisphere", 2.0 / 3.0 * PI * 0.216),
        ("torus", 2.0 * PI * 0.7 * PI * 0.04),
        ("pillow", 0.5 + 0.8 / 9.0),
        ("rational pillow", 0.67895),
        // a box and a sphere's common part, less the union of three cylinders
        ("drilled die", 0.48350),
        // a hollow half sphere with seven holes
        ("dome", 0.70205),
    ];
    let s = built(&m, Settings::default());
    assert_eq!(s.len(), want.len());
    for (name, want) in want {
        let s = s.iter().find(|s| s.name == name).unwrap();
        assert!(s.warnings.is_empty(), "{name}: {:?}", s.warnings);
        let mesh = s.world_mesh(1.0);
        assert!(mesh.is_closed(), "{name} is not closed");
        // a surface curved both ways is at most 1 mm off along each of its lines
        assert!((mesh.volume() - want).abs() <= 0.0011 * mesh.area(), "{name}: {} instead of {want}", mesh.volume());
        assert!(mesh.tri.len() < 25_000, "{name}: {} triangles", mesh.tri.len());
    }
}

/// A free-form face between straight edges follows its surface up to the edges:
/// no flat triangles along a whole edge.
#[test]
fn free_form_faces_follow_their_surface_up_to_the_edge() {
    let m = Model::from_bytes(include_bytes!("fixtures/curved_solids.ifc").to_vec()).unwrap();
    let s = built(&m, Settings::default());
    let mesh = &s.iter().find(|s| s.name == "pillow").unwrap().parts[0].mesh;
    let lo = mesh.bbox().unwrap().0;
    let height = |x: f64, y: f64| 0.5 + 3.2 * x * (1.0 - x) * y * (1.0 - y);
    let (mut gap, mut lean, mut seen) = (0.0f64, 1.0f64, 0);
    for t in &mesh.tri {
        let p = t.map(|i| mesh.pos[i as usize] - lo);
        let Some(n) = (p[1] - p[0]).cross(p[2] - p[0]).normalized() else { continue };
        let c = (p[0] + p[1] + p[2]) * (1.0 / 3.0);
        if n.z < 0.1 {
            continue; // a side or the bottom
        }
        seen += 1;
        for q in [c, (p[0] + p[1]) * 0.5, (p[1] + p[2]) * 0.5, (p[2] + p[0]) * 0.5] {
            gap = gap.max((q.z - height(q.x, q.y)).abs());
        }
        let up = v3(-3.2 * (1.0 - 2.0 * c.x) * c.y * (1.0 - c.y), -3.2 * (1.0 - 2.0 * c.y) * c.x * (1.0 - c.x), 1.0).normalized().unwrap();
        lean = lean.min(n.dot(up));
    }
    assert!(seen > 100);
    assert!(gap <= 0.0011, "{gap} m off the surface");
    assert!(lean.acos().to_degrees() < 8.0, "turned by {} degrees from the surface", lean.acos().to_degrees());
}

/// IFClite issue 9945: separate pieces of a plane written as one face, each with an
/// outer bound of its own. All but the first were taken as its holes, and the
/// triangles between them covered twice the area.
#[test]
fn a_face_in_several_pieces() {
    let area = |bounds: &[(&str, &[[f64; 2]])]| {
        let mut data = product("IFCPLATE", 100, 110) + "#110=IFCFACEBASEDSURFACEMODEL((#111));\n#111=IFCCONNECTEDFACESET((#112));\n";
        let ids: Vec<String> = (0..bounds.len()).map(|i| format!("#{}", 200 + 20 * i)).collect();
        data += &format!("#112=IFCFACE(({}));\n", ids.join(","));
        for (i, (kind, ring)) in bounds.iter().enumerate() {
            let id = 200 + 20 * i;
            let points: Vec<String> = (0..ring.len()).map(|k| format!("#{}", id + 2 + k)).collect();
            data += &format!("#{id}={kind}(#{},.T.);\n#{}=IFCPOLYLOOP(({}));\n", id + 1, id + 1, points.join(","));
            for (k, p) in ring.iter().enumerate() {
                data += &format!("#{}=IFCCARTESIANPOINT(({:?},{:?},0.));\n", id + 2 + k, p[0], p[1]);
            }
        }
        let s = built(&model(&data), Settings::default());
        (s[0].world_mesh(1.0).area(), extent(&s, 100)[3])
    };
    let square = |x: f64, y: f64, a: f64| [[x, y], [x + a, y], [x + a, y + a], [x, y + a]];
    let turned = |s: [[f64; 2]; 4]| [s[3], s[2], s[1], s[0]];
    const OUTER: &str = "IFCFACEOUTERBOUND";
    const INNER: &str = "IFCFACEBOUND";
    let close = |got: (f64, f64), want: (f64, f64)| assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9, "got {got:?}, want {want:?}");
    let triangle = |x: f64| [[x, 0.0], [x + 2.0, 0.0], [x, 2.0]];
    close(area(&[(OUTER, &triangle(0.)), (OUTER, &triangle(4.)), (OUTER, &triangle(8.))]), (6.0, 10.0));
    // each piece with its own hole, the holes first
    close(area(&[(INNER, &square(5., 1., 1.)), (INNER, &square(1., 1., 2.)), (OUTER, &square(0., 0., 4.)), (OUTER, &square(4.5, 0., 3.))]), (16.0 - 4.0 + 9.0 - 1.0, 7.5));
    // every bound marked as an outer one: the inner ones are still holes, with an island in one
    close(area(&[(OUTER, &square(0., 0., 9.)), (OUTER, &turned(square(1., 1., 2.)))]), (81.0 - 4.0, 9.0));
    close(area(&[(OUTER, &turned(square(1., 1., 5.))), (OUTER, &square(0., 0., 9.)), (OUTER, &square(2., 2., 1.))]), (81.0 - 25.0 + 1.0, 9.0));
    // one outer bound, as before
    close(area(&[(INNER, &square(1., 1., 2.)), (OUTER, &square(0., 0., 4.))]), (12.0, 4.0));
}

/// The edges of a curved face decide which side of it is kept, also where
/// nothing but a point or a loop round the surface bounds it.
#[test]
fn parts_of_a_sphere() {
    let circle = |id: u64, z: f64, r: f64| {
        let [c, p, e, v, l] = [1, 2, 3, 4, 5].map(|i| id + i);
        format!(
            "#{id}=IFCORIENTEDEDGE(*,*,#{e},.T.);
#{e}=IFCEDGECURVE(#{v},#{v},#{c},.T.);
#{v}=IFCVERTEXPOINT(#{l}1);
#{l}1=IFCCARTESIANPOINT(({r:?},0.,{z:?}));
#{c}=IFCCIRCLE(#{p}1,{r:?});
#{p}1=IFCAXIS2PLACEMENT3D(#{p}2,$,$);
#{p}2=IFCCARTESIANPOINT((0.,0.,{z:?}));
#{l}=IFCEDGELOOP((#{id}));
"
        )
    };
    let face = |bounds: &str, same: &str| format!("#110=IFCFACEBASEDSURFACEMODEL((#111));\n#111=IFCCONNECTEDFACESET((#112));\n#112=IFCADVANCEDFACE(({bounds}),#113,{same});\n#113=IFCSPHERICALSURFACE(#21,1.);\n");
    let loops = circle(120, 0.6, 0.8) + &circle(140, -0.6, 0.8) + "#150=IFCVERTEXLOOP(#151);\n#151=IFCVERTEXPOINT(#152);\n#152=IFCCARTESIANPOINT((0.,0.,1.));\n";
    let bounds = "#160=IFCFACEOUTERBOUND(#125,.T.);\n#161=IFCFACEOUTERBOUND(#125,.F.);\n#162=IFCFACEBOUND(#145,.T.);\n#163=IFCFACEOUTERBOUND(#150,.T.);\n";
    for (used, same, height) in [
        ("#160", ".T.", 0.4),       // above the loop
        ("#161", ".T.", 1.6),       // below it
        ("#160", ".F.", 1.6),       // seen from inside, what is to the left is below
        ("#161,#162", ".T.", 1.2),  // between two
        ("#163", ".T.", 2.0),       // all of it
    ] {
        let m = model(&(product("IFCPLATE", 100, 110) + &face(used, same) + &loops + bounds));
        let s = built(&m, Settings::default());
        assert!(s[0].warnings.is_empty(), "{used}: {:?}", s[0].warnings);
        // the area of a zone of a sphere is that of the cylinder round it
        near(s[0].world_mesh(1.0).area(), 2.0 * PI * height, 0.004);
    }
}

/// Faces on a surface that is not supported are drawn flat, with a warning.
#[test]
fn faces_drawn_flat_are_reported() {
    let m = model(
        &(product("IFCPLATE", 100, 110)
            + "#110=IFCFACEBASEDSURFACEMODEL((#111));
#111=IFCCONNECTEDFACESET((#112,#114));
#112=IFCFACESURFACE((#115),#113,.T.);
#114=IFCFACESURFACE((#115),#113,.T.);
#113=IFCSPHERICALSURFACE(#21,-1.);
#115=IFCFACEOUTERBOUND(#116,.T.);
#116=IFCPOLYLOOP((#117,#118,#119));
#117=IFCCARTESIANPOINT((1.,0.,0.));
#118=IFCCARTESIANPOINT((0.,1.,0.));
#119=IFCCARTESIANPOINT((0.,0.,1.));
"),
    );
    let s = built(&m, Settings::default());
    assert_eq!(s[0].triangle_count(), 2);
    assert_eq!(s[0].warnings.len(), 1, "once per item: {:?}", s[0].warnings);
    assert!(s[0].warnings[0].contains("IFCSPHERICALSURFACE drawn flat"), "{:?}", s[0].warnings);
}

/// A brep none of whose faces has an area used to vanish without a word.
#[test]
fn a_brep_without_faces_is_an_error() {
    let m = model(
        &(product("IFCPLATE", 100, 110)
            + "#110=IFCFACETEDBREP(#111);
#111=IFCCLOSEDSHELL((#112));
#112=IFCFACE((#115));
#115=IFCFACEOUTERBOUND(#116,.T.);
#116=IFCPOLYLOOP((#117,#118,#117));
#117=IFCCARTESIANPOINT((1.,0.,0.));
#118=IFCCARTESIANPOINT((0.,1.,0.));
"),
    );
    let (shapes, errors) = Kernel::new(&m, Settings::default()).shapes();
    assert!(shapes.is_empty());
    assert_eq!(errors.len(), 1, "{errors:?}");
}

/// Areas of rolled sections as printed in the tables of their standards
/// (DIN 1025-1 and DIN 1026-1, in cm²), where the tapered flanges are as
/// thick as they say at a quarter (I) and at the middle (U) of their width.
#[test]
fn tapered_sections_have_the_area_of_the_tables() {
    let (i, u) = (0.14f64.atan(), 0.08f64.atan());
    for (profile, want) in [
        (format!("IFCISHAPEPROFILEDEF(.AREA.,'IPN 300',$,0.125,0.3,0.0108,0.0162,0.0108,0.0065,{i:?})"), 69.0),
        (format!("IFCISHAPEPROFILEDEF(.AREA.,'IPN 200',$,0.09,0.2,0.0075,0.0113,0.0075,0.0045,{i:?})"), 33.4),
        (format!("IFCASYMMETRICISHAPEPROFILEDEF(.AREA.,'IPN 300',$,0.125,0.3,0.0108,0.0162,0.0108,0.125,0.0162,0.0108,0.0065,{i:?},0.0065,{i:?})"), 69.0),
        (format!("IFCUSHAPEPROFILEDEF(.AREA.,'UPN 300',$,0.3,0.1,0.01,0.016,0.016,0.008,{u:?})"), 58.8),
        (format!("IFCUSHAPEPROFILEDEF(.AREA.,'UPN 200',$,0.2,0.075,0.0085,0.0115,0.0115,0.006,{u:?})"), 32.2),
    ] {
        let m = model(&(product("IFCBEAM", 100, 110) + &format!("#110=IFCEXTRUDEDAREASOLID(#111,$,#23,1.);\n#111={profile};\n")));
        near(volume(&built(&m, Settings::default()), 100) * 1e4, want, 0.004);
    }
    // L and T have no table with tapered sides: what the taper adds at one end it takes at the other
    for (profile, flat) in [
        ("IFCLSHAPEPROFILEDEF(.AREA.,$,$,1.,0.6,0.12,$,$,", "0.05)"),
        ("IFCTSHAPEPROFILEDEF(.AREA.,$,$,1.,0.8,0.12,0.14,$,$,$,0.05,", "0.1)"),
    ] {
        let of = |slope: &str| volume(&built(&model(&(product("IFCBEAM", 100, 110) + &format!("#110=IFCEXTRUDEDAREASOLID(#111,$,#23,1.);\n#111={profile}{slope};\n"))), Settings::default()), 100);
        near(of(flat), of("$)"), 0.03);
        assert!(of(flat) != of("$)"));
    }
}

/// The lip of a cold-formed C is shorter than twice the outer radius of its
/// corner, but there is nothing to round at its other end.
#[test]
fn c_profile_keeps_its_corner_radius() {
    let m = model(&(product("IFCBEAM", 100, 110) + "#110=IFCEXTRUDEDAREASOLID(#111,$,#23,1.);\n#111=IFCCSHAPEPROFILEDEF(.AREA.,$,$,1.,0.5,0.06,0.2,0.06);\n"));
    let want = 0.5 - 0.88 * 0.38 - 0.06 * 0.6 - (4.0 - PI) * (0.12f64.powi(2) - 0.06f64.powi(2));
    near(volume(&built(&m, Settings::default()), 100), want, 0.004);
}

/// The ends of a profile swept along an arc are square to the arc, not to the
/// first and last chord of it.
#[test]
fn swept_ends_are_square_to_the_curve() {
    let m = model(
        &(product("IFCBEAM", 100, 110)
            + "#110=IFCFIXEDREFERENCESWEPTAREASOLID(#111,$,#112,$,$,#23);
#111=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,0.2,0.4);
#112=IFCTRIMMEDCURVE(#113,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(3.141592653589793)),.T.,.PARAMETER.);
#113=IFCCIRCLE(#21,1.);
"),
    );
    let s = built(&m, Settings::default());
    // half a turn from x = 1 to x = -1: both ends lie in the plane y = 0
    let (lo, _) = s[0].world_mesh(1.0).bbox().unwrap();
    assert!(lo.y.abs() < 1e-9, "{}", lo.y);
    near(volume(&s, 100), PI * 0.08, 0.002);
}

/// A closed B-spline as the edge of a profile: as fine as the chord asks for.
#[test]
fn bspline_edges_stay_within_the_chord_tolerance() {
    // a quadratic spline through the sides of a 20 m square: four parabolas
    let m = model(
        &(product("IFCSLAB", 100, 110)
            + "#110=IFCEXTRUDEDAREASOLID(#111,$,#23,1.);
#111=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#112);
#112=IFCBSPLINECURVEWITHKNOTS(2,(#1001,#1002,#1003,#1004,#1005,#1006,#1007,#1008,#1001),.UNSPECIFIED.,.T.,.F.,(3,2,2,2,3),(0.,1.,2.,3.,4.),.UNSPECIFIED.);
#1001=IFCCARTESIANPOINT((10.,0.));
#1002=IFCCARTESIANPOINT((10.,10.));
#1003=IFCCARTESIANPOINT((0.,10.));
#1004=IFCCARTESIANPOINT((-10.,10.));
#1005=IFCCARTESIANPOINT((-10.,0.));
#1006=IFCCARTESIANPOINT((-10.,-10.));
#1007=IFCCARTESIANPOINT((0.,-10.));
#1008=IFCCARTESIANPOINT((10.,-10.));
"),
    );
    let s = built(&m, Settings::default());
    // each parabola takes a third of its corner's triangle away from the square
    let want = 400.0 - 4.0 * 100.0 / 6.0;
    let v = volume(&s, 100);
    assert!(v <= want && want - v < 0.001 * 70.0, "{v} instead of {want}");
}

// ---- alignment curves, sectioned solids and the other shapes of infrastructure models ----

/// Smallest and largest distance from the z axis, and height, of product `id`.
fn reach(shapes: &[Shape], id: u64) -> [f64; 4] {
    let m = shape(shapes, id).world_mesh(1.0);
    let r: Vec<f64> = m.pos.iter().map(|p| p.x.hypot(p.y)).collect();
    let z: Vec<f64> = m.pos.iter().map(|p| p.z).collect();
    [r.iter().copied().fold(f64::MAX, f64::min), r.iter().copied().fold(0.0, f64::max), z.iter().copied().fold(f64::MAX, f64::min), z.iter().copied().fold(f64::MIN, f64::max)]
}

/// web-ifc issue 2338: a profile swept along a curve on a curved surface has its
/// x axis along the normal of the surface, which was read for planes only. A
/// slab edge of Revit came out on the other side of its curve, and above it.
#[test]
fn a_profile_follows_the_normal_of_a_curved_surface() {
    let common = "#40=IFCCARTESIANPOINT((0.,0.));
#41=IFCAXIS2PLACEMENT2D(#40,$);
#42=IFCCIRCLE(#41,10.);
#43=IFCTRIMMEDCURVE(#42,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(0.5)),.T.,.PARAMETER.);
#44=IFCTRIMMEDCURVE(#42,(IFCPARAMETERVALUE(0.5)),(IFCPARAMETERVALUE(0.)),.F.,.PARAMETER.);
#45=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#43);
#46=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#44);
#47=IFCDIRECTION((0.,0.,-1.));
#48=IFCCARTESIANPOINT((0.,0.,5.));
#49=IFCAXIS2PLACEMENT3D(#48,$,$);
#50=IFCSURFACEOFLINEAREXTRUSION(#45,#49,#47,1.);
#51=IFCSURFACEOFLINEAREXTRUSION(#46,#49,#47,1.);
#52=IFCCYLINDRICALSURFACE(#21,10.);
#53=IFCRECTANGULARTRIMMEDSURFACE(#52,0.,-1.,1.,1.,.T.,.T.);
#54=IFCPLANE(#21);
#60=IFCCARTESIANPOINTLIST2D(((0.,0.),(0.2,0.),(0.2,-1.),(0.,-1.),(0.,0.)),$);
#61=IFCINDEXEDPOLYCURVE(#60,$,$);
#62=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#61);
#70=IFCSURFACECURVESWEPTAREASOLID(#62,$,#43,$,$,#50);
#71=IFCSURFACECURVESWEPTAREASOLID(#62,$,#43,$,$,#51);
#72=IFCSURFACECURVESWEPTAREASOLID(#62,$,#43,$,$,#53);
#73=IFCSURFACECURVESWEPTAREASOLID(#62,$,#43,$,$,#54);
";
    let data = common.to_string() + &(0..4).map(|i| product("IFCSLAB", 100 + 10 * i, 70 + i)).collect::<String>();
    let s = built(&model(&data), Settings { segments: 200, ..Settings::default() });
    // the surface goes down from the curve: its normal points to the axis
    all_near(reach(&s, 100), [9.8, 10.0, -1.0, 0.0], 1e-3);
    // the curve of the surface the other way round, or a cylinder: away from it
    all_near(reach(&s, 110), [10.0, 10.2, 0.0, 1.0], 1e-3);
    all_near(reach(&s, 120), [10.0, 10.2, 0.0, 1.0], 1e-3);
    // a plane, as before: x is up
    all_near(reach(&s, 130), [9.0, 10.0, 0.0, 0.2], 1e-3);
    // the solids are whole: area times the way of its centre
    near(volume(&s, 100), 0.2 * 0.5 * 9.9, 1e-3);
    near(volume(&s, 110), 0.2 * 0.5 * 10.1, 1e-3);
    assert!(s.iter().all(|s| s.warnings.is_empty()));
}

fn shape(shapes: &[Shape], id: u64) -> &Shape {
    shapes.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("no shape for #{id}"))
}

/// Lowest and highest corner of product `id`.
fn extent(shapes: &[Shape], id: u64) -> [f64; 6] {
    let (lo, hi) = shape(shapes, id).world_mesh(1.0).bbox().unwrap();
    [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z]
}

fn all_near<const N: usize>(got: [f64; N], want: [f64; N], by: f64) {
    assert!(got.iter().zip(&want).all(|(a, b)| (a - b).abs() <= by), "got {got:?}, want {want:?}");
}

/// The end and the direction of a clothoid of constant `a` and length `l` that
/// starts straight: the Fresnel series.
fn clothoid(a: f64, l: f64) -> ([f64; 2], f64) {
    let tau = l * l / (2.0 * a * a);
    let (mut p, mut term) = ([0.0; 2], l);
    for n in 0..30 {
        let sign = if n % 4 < 2 { 1.0 } else { -1.0 };
        p[n % 2] += sign * term / (2 * n + 1) as f64;
        term *= tau / (n + 1) as f64;
    }
    (p, tau)
}

/// A bolt of one cubic metre, `#id`, placed at distance `d` along curve `curve`.
fn along(id: u64, curve: u64, d: f64, left: f64, up: f64) -> String {
    product("IFCFASTENER", id, id + 10).replace("#31", &format!("#{}", id + 3))
        + &cuboid(id + 10, 1.0, 1.0, 1.0)
        + &format!(
            "#{}=IFCLINEARPLACEMENT($,#{},$);\n#{}=IFCAXIS2PLACEMENTLINEAR(#{},$,$);\n#{}=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE({d:?}),{left:?},{up:?},$,#{curve});\n",
            id + 3,
            id + 4,
            id + 4,
            id + 5,
            id + 5
        )
}

/// A track: 100 m straight, 60 m of transition to a radius of 200 m, 40 m of
/// that (`#500`); climbing 5 % from a height of 10 m (`#600`); with a cant that
/// grows from 0 to 0.1 rad, and 0.075 m, in the transition (`#700`).
fn track() -> String {
    let a = 12000f64.sqrt();
    let (p, dir) = clothoid(a, 60.0);
    let slope = 0.05f64.atan();
    let (s, c) = 0.1f64.sin_cos();
    format!(
        "#500=IFCCOMPOSITECURVE((#501,#502,#503),.F.);
#501=IFCCURVESEGMENT(.CONTINUOUS.,#511,IFCLENGTHMEASURE(0.),IFCLENGTHMEASURE(100.),#505);
#502=IFCCURVESEGMENT(.CONTINUOUS.,#512,IFCLENGTHMEASURE(0.),IFCLENGTHMEASURE(60.),#506);
#503=IFCCURVESEGMENT(.CONTINUOUS.,#513,IFCLENGTHMEASURE(0.),IFCPARAMETERVALUE(0.2),#507);
#505=IFCLINE(#508,#509);
#506=IFCCLOTHOID(#510,{a:?});
#507=IFCCIRCLE(#510,200.);
#508=IFCCARTESIANPOINT((0.,0.));
#509=IFCVECTOR(#514,1.);
#510=IFCAXIS2PLACEMENT2D(#508,$);
#511=IFCAXIS2PLACEMENT2D(#508,$);
#512=IFCAXIS2PLACEMENT2D(#515,$);
#513=IFCAXIS2PLACEMENT2D(#516,#517);
#514=IFCDIRECTION((1.,0.));
#515=IFCCARTESIANPOINT((100.,0.));
#516=IFCCARTESIANPOINT(({:?},{:?}));
#517=IFCDIRECTION(({:?},{:?}));
#600=IFCGRADIENTCURVE((#601),.F.,#500,$);
#601=IFCCURVESEGMENT(.CONTINUOUS.,#602,IFCLENGTHMEASURE(0.),IFCLENGTHMEASURE({:?}),#505);
#602=IFCAXIS2PLACEMENT2D(#603,#604);
#603=IFCCARTESIANPOINT((0.,10.));
#604=IFCDIRECTION((1.,0.05));
#700=IFCSEGMENTEDREFERENCECURVE((#701,#702,#703),.F.,#600,$);
#701=IFCCURVESEGMENT(.CONTINUOUS.,#711,IFCLENGTHMEASURE(0.),IFCLENGTHMEASURE(100.),#505);
#702=IFCCURVESEGMENT(.CONTINUOUS.,#712,IFCLENGTHMEASURE(0.),IFCPARAMETERVALUE(60.),#506);
#703=IFCCURVESEGMENT(.CONTINUOUS.,#713,IFCLENGTHMEASURE(0.),IFCLENGTHMEASURE(40.),#505);
#711=IFCAXIS2PLACEMENT3D(#721,$,$);
#712=IFCAXIS2PLACEMENT3D(#722,$,$);
#713=IFCAXIS2PLACEMENT3D(#723,#724,#725);
#721=IFCCARTESIANPOINT((0.,0.,0.));
#722=IFCCARTESIANPOINT((100.,0.,0.));
#723=IFCCARTESIANPOINT((160.,0.075,0.));
#724=IFCDIRECTION((0.,{:?},{c:?}));
#725=IFCDIRECTION((1.,0.,0.));
",
        100.0 + p[0],
        p[1],
        dir.cos(),
        dir.sin(),
        200.0 / slope.cos(),
        -s
    )
}

/// Linear placements without a stored result: on the line, in the clothoid and on the arc.
#[test]
fn linear_placements_follow_the_alignment() {
    let bolts = [(1000, 500, 40.0), (1100, 500, 130.0), (1200, 500, 180.0), (1300, 600, 130.0), (1400, 700, 130.0), (1500, 700, 180.0)];
    let m = model(&(track() + &bolts.map(|(id, c, d)| along(id, c, d, 2.0, 0.5)).concat()));
    let s = built(&m, Settings::default());
    let a = 12000f64.sqrt();
    let ((p, half), (q, whole)) = (clothoid(a, 30.0), clothoid(a, 60.0));
    assert!((whole - 0.15).abs() < 1e-12);
    // where the arc is after 20 m: 0.1 rad further
    let r = [100.0 + q[0] + 200.0 * ((whole + 0.1).sin() - whole.sin()), q[1] + 200.0 * (whole.cos() - (whole + 0.1).cos())];
    for (id, at, dir) in [(1000, [40.0, 0.0], 0.0f64), (1100, [100.0 + p[0], p[1]], half), (1200, r, whole + 0.1)] {
        let tf = shape(&s, id).placement;
        all_near([tf.t.x, tf.t.y, tf.t.z], [at[0] - 2.0 * dir.sin(), at[1] + 2.0 * dir.cos(), 0.5], 1e-9);
        all_near([tf.x.x, tf.x.y, tf.z.z], [dir.cos(), dir.sin(), 1.0], 1e-9);
    }
    // 5 % up: "up" of the curve leans back
    let (sin, cos) = 0.05f64.atan().sin_cos();
    let tf = shape(&s, 1300).placement;
    all_near([tf.t.z, tf.x.z, tf.z.z], [10.0 + 130.0 * 0.05 + 0.5 * cos, sin, cos], 1e-9);
    // half way through the transition half the cant: the curvature of a clothoid grows evenly
    let tf = shape(&s, 1400).placement;
    let up = 10.0 + 130.0 * 0.05 + 0.0375;
    // (the rise itself adds a little to the slope)
    assert!((tf.t.z - (up + 2.0 * 0.05f64.sin() + 0.5 * 0.05f64.cos())).abs() < 2e-3, "{}", tf.t.z);
    assert!((tf.y.z.asin() - 0.05).abs() < 2e-4, "{}", tf.y.z);
    let tf = shape(&s, 1500).placement;
    assert!((tf.y.z.asin() - 0.1).abs() < 2e-4, "{}", tf.y.z);
}

/// A solid between two cross sections along the same track, and the sweeps that end at a length.
#[test]
fn solids_along_an_alignment() {
    let m = model(
        &(track()
            + &product("IFCPAVEMENT", 1000, 1010)
            + &product("IFCRAIL", 1100, 1110)
            + &product("IFCRAIL", 1200, 1210)
            + "#1010=IFCSECTIONEDSOLIDHORIZONTAL(#500,(#1011,#1011),(#1012,#1013));
#1011=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,4.,0.5);
#1012=IFCAXIS2PLACEMENTLINEAR(#1014,$,$);
#1013=IFCAXIS2PLACEMENTLINEAR(#1015,$,$);
#1014=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE(50.),$,$,$,#500);
#1015=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE(190.),$,$,$,#500);
#1110=IFCFIXEDREFERENCESWEPTAREASOLID(#1011,$,#500,IFCLENGTHMEASURE(50.),IFCLENGTHMEASURE(190.),#23);
#1210=IFCSWEPTDISKSOLID(#500,0.1,$,IFCLENGTHMEASURE(170.),IFCLENGTHMEASURE(190.));
"),
    );
    let s = built(&m, Settings::default());
    // a section that is centred on the curve sweeps its area times the length
    near(volume(&s, 1000), 280.0, 1e-4);
    near(volume(&s, 1100), 280.0, 1e-4);
    near(volume(&s, 1200), PI * 0.01 * 20.0, 0.02);
}

/// On a canted curve the reference of IfcDirectrixDerivedReferenceSweptAreaSolid
/// turns with the cant; that of IfcFixedReferenceSweptAreaSolid does not.
#[test]
fn a_derived_reference_turns_with_the_cant() {
    let m = model(
        &(track()
            + &product("IFCRAIL", 1000, 1010)
            + &product("IFCRAIL", 1100, 1110)
            + "#1010=IFCDIRECTRIXDERIVEDREFERENCESWEPTAREASOLID(#1011,$,#700,IFCLENGTHMEASURE(180.),IFCLENGTHMEASURE(181.),#23);
#1011=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,0.2,4.);
#1110=IFCFIXEDREFERENCESWEPTAREASOLID(#1011,$,#700,IFCLENGTHMEASURE(180.),IFCLENGTHMEASURE(181.),#23);
"),
    );
    let s = built(&m, Settings::default());
    let height = |id| {
        let e = extent(&s, id);
        e[5] - e[2]
    };
    // 4 m across at 0.1 rad is 0.4 m higher on one side
    assert!((height(1000) - height(1100) - 4.0 * 0.1f64.sin()).abs() < 0.01, "{} {}", height(1000), height(1100));
    near(volume(&s, 1000), volume(&s, 1100), 0.001);
}

/// Cross sections that change on the way.
#[test]
fn cross_sections_blend_evenly() {
    let line = |id: u64, l: f64| format!("#{id}=IFCPOLYLINE((#{},#{}));\n#{}=IFCCARTESIANPOINT((0.,0.,0.));\n#{}=IFCCARTESIANPOINT(({l:?},0.,0.));\n", id + 1, id + 2, id + 1, id + 2);
    let at = |id: u64, curve: u64, d: f64, axis: &str| format!("#{id}=IFCAXIS2PLACEMENTLINEAR(#{},{axis},$);\n#{}=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE({d:?}),$,$,$,#{curve});\n", id + 1, id + 1);
    let m = model(
        &(product("IFCPAVEMENT", 1000, 1010)
            + &product("IFCPAVEMENT", 1100, 1110)
            + &product("IFCCHIMNEY", 1200, 1210)
            + &line(500, 3.0)
            + &at(510, 500, 0.0, "$")
            + &at(520, 500, 3.0, "$")
            + &at(530, 500, 3.0, "#540")
            + "#540=IFCDIRECTION((0.,-1.,1.));
#1010=IFCSECTIONEDSOLIDHORIZONTAL(#500,(#1011,#1012),(#510,#520));
#1011=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,0.8,0.4);
#1012=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,0.4,0.8);
#1110=IFCSECTIONEDSOLIDHORIZONTAL(#500,(#1111,#1111),(#510,#530));
#1111=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,4.,0.5);
#1210=IFCSECTIONEDSPINE(#1211,(#1212,#1213),(#1214,#1215));
#1211=IFCCOMPOSITECURVE((#1216),.F.);
#1212=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,1.,1.);
#1213=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,0.4,0.4);
#1214=IFCAXIS2PLACEMENT3D(#22,$,$);
#1215=IFCAXIS2PLACEMENT3D(#1218,$,$);
#1216=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#1217);
#1217=IFCPOLYLINE((#22,#1218));
#1218=IFCCARTESIANPOINT((0.,0.,2.));
"),
    );
    let s = built(&m, Settings::default());
    // ∫ (0.8 - 0.4t)(0.4 + 0.4t) 3 dt
    near(volume(&s, 1000), 1.04, 1e-9);
    // turned by 45°, point by point: 2 m² · 3 m · (1 - (1 - cos 45°) / 3)
    near(volume(&s, 1100), 6.0 * (1.0 - (1.0 - (PI / 4.0).cos()) / 3.0), 1e-3);
    // a frustum: h/3 (A + B + √AB)
    near(volume(&s, 1200), 2.0 / 3.0 * (1.0 + 0.16 + 0.4), 1e-9);
}

/// Surfaces whose cross sections have their points matched by tags, in both orders of the attributes.
#[test]
fn sectioned_surfaces_match_their_tags() {
    let lists = ["(#510,#520),(#530,#540)", "(#530,#540),(#510,#520)"];
    for l in lists {
        let m = model(
            &(product("IFCPAVEMENT", 1000, 1010)
                + &format!("#1010=IFCSECTIONEDSURFACE(#500,{l});\n")
                + "#500=IFCPOLYLINE((#22,#501));
#501=IFCCARTESIANPOINT((10.,0.,0.));
#510=IFCAXIS2PLACEMENTLINEAR(#511,$,$);
#511=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE(0.),$,$,$,#500);
#520=IFCAXIS2PLACEMENTLINEAR(#521,$,$);
#521=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE(10.),$,$,$,#500);
#530=IFCOPENCROSSPROFILEDEF(.CURVE.,$,.T.,(3.,1.),(0.,0.),('edge','kerb','path'),$);
#540=IFCOPENCROSSPROFILEDEF(.CURVE.,$,.T.,(3.,2.,1.),(0.,0.,0.),('edge','lane','kerb','path'),$);
"),
        );
        let s = built(&m, Settings::default());
        // 4 m wide at the start, 6 m at the end, to the right
        near(shape(&s, 1000).world_mesh(1.0).area(), 50.0, 1e-9);
        all_near(extent(&s, 1000), [0.0, -6.0, 0.0, 10.0, 0.0, 0.0], 1e-9);
    }
}

/// A corner of one cross section is on a straight line of the next: a point that is
/// not needed there still belongs to the corner.
#[test]
fn a_corner_that_flattens_out_keeps_its_place() {
    let gable = "((0.,0.),(2.,0.),(2.,1.),(1.,1.5),(0.,1.))";
    let flat = "((0.,0.),(2.,0.),(2.,1.),(1.,1.),(0.,1.))";
    // six points each, one of them on a line, but not the same one
    let above = "((0.,0.),(1.,0.),(2.,0.),(2.,1.),(1.,1.5),(0.,1.))";
    let below = "((0.,0.),(1.,-0.5),(2.,0.),(2.,1.),(1.,1.),(0.,1.))";
    // the same as `flat`, the other way round
    let (gable_back, flat_back) = ("((0.,1.),(1.,1.5),(2.,1.),(2.,0.),(0.,0.))", "((0.,1.),(1.,1.),(2.,1.),(2.,0.),(0.,0.))");
    for (a, b, area) in [(gable, flat, 2.25), (flat, gable, 2.25), (above, below, 2.5), (gable_back, flat_back, 2.25), (flat, flat, 2.0)] {
        let profile = |id: u64, points: &str| {
            format!("#{id}=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#{});\n#{}=IFCINDEXEDPOLYCURVE(#{},$,$);\n#{}=IFCCARTESIANPOINTLIST2D({points},$);\n", id + 1, id + 1, id + 2, id + 2)
        };
        let m = model(
            &(product("IFCPAVEMENT", 1000, 1010)
                + &product("IFCBEAM", 1100, 1110)
                + &profile(600, a)
                + &profile(610, b)
                + "#1010=IFCSECTIONEDSOLIDHORIZONTAL(#500,(#600,#610),(#510,#520));
#1110=IFCEXTRUDEDAREASOLIDTAPERED(#600,$,#23,10.,#610);
#500=IFCPOLYLINE((#22,#501));
#501=IFCCARTESIANPOINT((10.,0.,0.));
#510=IFCAXIS2PLACEMENTLINEAR(#511,$,$);
#511=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE(0.),$,$,$,#500);
#520=IFCAXIS2PLACEMENTLINEAR(#521,$,$);
#521=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE(10.),$,$,$,#500);
"),
        );
        let s = built(&m, Settings::default());
        near(volume(&s, 1000), 10.0 * area, 1e-9);
        near(volume(&s, 1100), 10.0 * area, 1e-9);
    }
}

/// Sections that cannot be joined are an error, not a wrong solid.
#[test]
fn cross_sections_that_do_not_fit_are_an_error() {
    let m = model(
        &(product("IFCPAVEMENT", 1000, 1010)
            + "#1010=IFCSECTIONEDSOLIDHORIZONTAL(#500,(#1011,#1012),(#510,#520));
#1011=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,0.8,0.4);
#1012=IFCLSHAPEPROFILEDEF(.AREA.,$,$,0.8,0.4,0.1,$,$,$);
#500=IFCPOLYLINE((#22,#501));
#501=IFCCARTESIANPOINT((10.,0.,0.));
#510=IFCAXIS2PLACEMENTLINEAR(#511,$,$);
#511=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE(0.),$,$,$,#500);
#520=IFCAXIS2PLACEMENTLINEAR(#521,$,$);
#521=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE(10.),$,$,$,#500);
"),
    );
    let (shapes, errors) = Kernel::new(&m, Settings::default()).shapes();
    assert!(shapes.is_empty());
    assert!(errors.len() == 1 && format!("{errors:?}").contains("do not have the same points"), "{errors:?}");
}

/// The face of an IfcStructuralSurfaceMember is drawn, the edge of a curve member is
/// not, and a product with a body shows that instead of its topology.
#[test]
fn faces_of_an_analysis_model_are_drawn() {
    let m = model(
        "#1000=IFCSTRUCTURALSURFACEMEMBER('0000000000000000001000',$,'s',$,$,#31,#1001,.SHELL.,0.2);
#1001=IFCPRODUCTDEFINITIONSHAPE($,$,(#1002));
#1002=IFCTOPOLOGYREPRESENTATION($,'Reference','Face',(#1003));
#1003=IFCFACESURFACE((#1004),#1005,.T.);
#1004=IFCFACEBOUND(#1007,.T.);
#1005=IFCPLANE(#1006);
#1006=IFCAXIS2PLACEMENT3D(#1021,$,$);
#1007=IFCEDGELOOP((#1011,#1012,#1013,#1014));
#1011=IFCORIENTEDEDGE(*,*,#1015,.T.);
#1012=IFCORIENTEDEDGE(*,*,#1016,.T.);
#1013=IFCORIENTEDEDGE(*,*,#1017,.F.);
#1014=IFCORIENTEDEDGE(*,*,#1018,.T.);
#1015=IFCEDGE(#1031,#1032);
#1016=IFCEDGE(#1032,#1033);
#1017=IFCEDGE(#1034,#1033);
#1018=IFCEDGE(#1034,#1031);
#1021=IFCCARTESIANPOINT((0.,0.,0.));
#1022=IFCCARTESIANPOINT((4.,0.,0.));
#1023=IFCCARTESIANPOINT((4.,3.,0.));
#1024=IFCCARTESIANPOINT((0.,3.,0.));
#1031=IFCVERTEXPOINT(#1021);
#1032=IFCVERTEXPOINT(#1022);
#1033=IFCVERTEXPOINT(#1023);
#1034=IFCVERTEXPOINT(#1024);
#1100=IFCSTRUCTURALCURVEMEMBER('0000000000000000001100',$,'c',$,$,#31,#1101,.RIGID_JOINED_MEMBER.,$);
#1101=IFCPRODUCTDEFINITIONSHAPE($,$,(#1102));
#1102=IFCTOPOLOGYREPRESENTATION($,'Reference','Edge',(#1015));
#1200=IFCSLAB('0000000000000000001200',$,'b',$,$,#31,#1201,$,$);
#1201=IFCPRODUCTDEFINITIONSHAPE($,$,(#1002,#1202));
#1202=IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#1203));
#1203=IFCEXTRUDEDAREASOLID(#1204,$,#23,0.2);
#1204=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,4.,3.);
",
    );
    let s = built(&m, Settings::default());
    assert_eq!(s.iter().map(|s| s.id).collect::<Vec<_>>(), [1000, 1200]);
    near(shape(&s, 1000).world_mesh(1.0).area(), 12.0, 1e-9);
    near(volume(&s, 1200), 2.4, 1e-9);
}

/// IFC2X3 crane rails: straight lines between the widths and depths, the top corners rounded.
#[test]
fn crane_rails_have_their_area() {
    let m = model(
        &(product("IFCBEAM", 100, 110)
            + &product("IFCBEAM", 200, 210)
            + "#110=IFCEXTRUDEDAREASOLID(#111,$,#23,1.);
#111=IFCCRANERAILASHAPEPROFILEDEF(.AREA.,$,#300,1.,0.9,0.02,0.5,0.3,0.2,0.12,0.5,0.06,0.15,0.1,$);
#210=IFCEXTRUDEDAREASOLID(#211,$,#23,1.);
#211=IFCCRANERAILFSHAPEPROFILEDEF(.AREA.,$,#300,0.8,0.6,0.02,0.2,0.15,0.1,0.1,0.15,$);
#300=IFCAXIS2PLACEMENT2D(#301,$);
#301=IFCCARTESIANPOINT((0.,0.));
"),
    );
    let s = built(&m, Settings::default());
    let corners = 2.0 * (1.0 - PI / 4.0) * 0.02 * 0.02;
    // foot in two parts, web, head
    near(volume(&s, 100), 2.0 * (0.2 * 0.08 + 0.19 * 0.125 + 0.06 + 0.19 * 0.25) - corners, 1e-3);
    near(volume(&s, 200), 2.0 * (0.25 * 0.125 + 0.05 * 0.8 + 0.25 * 0.175) - corners, 1e-3);
}

/// Curves beside another one and curves drawn on a surface.
#[test]
fn offset_and_surface_curves() {
    let m = model(
        &(product("IFCPIPESEGMENT", 100, 110)
            + &product("IFCPIPESEGMENT", 200, 210)
            + "#110=IFCSWEPTDISKSOLID(#111,0.05,$,$,$);
#111=IFCOFFSETCURVE3D(#112,0.2,.F.,#23);
#112=IFCPOLYLINE((#22,#113,#114));
#113=IFCCARTESIANPOINT((1.,0.,0.));
#114=IFCCARTESIANPOINT((1.,1.,0.));
#210=IFCSWEPTDISKSOLID(#211,0.02,$,$,$);
#211=IFCPCURVE(#212,#213);
#212=IFCCYLINDRICALSURFACE(#21,0.6);
#213=IFCPOLYLINE((#214,#215));
#214=IFCCARTESIANPOINT((0.,0.));
#215=IFCCARTESIANPOINT((4.,1.));
"),
    );
    let s = built(&m, Settings::default());
    // to the left, its corner at (0.8, 0.2)
    let e = extent(&s, 100);
    all_near([e[0], e[1], e[3], e[4]], [0.0, 0.15, 0.85, 1.0], 1e-3);
    // a helix: 4 rad of radius 0.6, 1 m up
    let rod = volume(&s, 200);
    near(rod, PI * 0.0004 * (2.4f64.powi(2) + 1.0).sqrt(), 0.05);
    let e = extent(&s, 200);
    assert!((e[3] - 0.62).abs() < 2e-3 && (e[0] + 0.62).abs() < 2e-3 && e[5] > 1.0, "{e:?}");
}
