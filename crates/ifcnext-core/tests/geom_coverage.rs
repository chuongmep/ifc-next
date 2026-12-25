//! Less common ways to write geometry: surfaces and curves given by the
//! parameters of another surface, parts of edges, products that have only a
//! surface. Each case has a size known by calculation.

use ifcnext_core::geom::{Kernel, Settings, Shape};
use ifcnext_core::mesh::Mesh;
use ifcnext_core::Model;
use std::f64::consts::PI;

/// A model in metres (`prefix` `$`) or millimetres (`.MILLI.`) with the entity lines `data`.
fn text_in(prefix: &str, data: &str) -> String {
    format!(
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
    )
}

fn model_in(prefix: &str, data: &str) -> Model {
    Model::from_bytes(text_in(prefix, data).into_bytes()).unwrap()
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
fn built(m: &Model, s: Settings) -> Vec<Shape> {
    let (shapes, errors) = Kernel::new(m, s).shapes();
    assert!(errors.is_empty(), "{errors:?}");
    shapes
}

/// The errors of the products that could not be built.
fn errors(m: &Model) -> Vec<String> {
    Kernel::new(m, Settings::default()).shapes().1.into_iter().map(|(_, e)| e.to_string()).collect()
}

/// The only product of `data` as a mesh; nothing may be reported about it.
fn only(data: &str) -> Mesh {
    let s = built(&model(data), Settings::default());
    assert_eq!(s.len(), 1);
    assert!(s[0].warnings.is_empty(), "{:?}", s[0].warnings);
    s[0].world_mesh(1.0)
}

fn near(got: f64, want: f64, rel: f64) {
    assert!((got - want).abs() <= rel * want.abs(), "got {got}, want {want}");
}

/// Lowest and highest corner of `m` within `by` of `want`.
fn spans(m: &Mesh, want: [f64; 6], by: f64) {
    let (lo, hi) = m.bbox().unwrap();
    let got = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z];
    assert!(got.iter().zip(&want).all(|(a, b)| (a - b).abs() <= by), "got {got:?}, want {want:?}");
}

/// `#id`, a polyline through `pts`; its points are `#id1`, `#id2`...
fn polyline(id: u64, pts: &[&[f64]]) -> String {
    let refs: Vec<String> = (1..=pts.len()).map(|i| format!("#{id}{i}")).collect();
    let mut out = format!("#{id}=IFCPOLYLINE(({}));\n", refs.join(","));
    for (r, p) in refs.iter().zip(pts) {
        let p: Vec<String> = p.iter().map(|x| format!("{x:?}")).collect();
        out += &format!("{r}=IFCCARTESIANPOINT(({}));\n", p.join(","));
    }
    out
}

/// `#120`, a cone round the z axis: radius 1 at the bottom, 0.5 at height 1.
fn cone() -> String {
    "#120=IFCSURFACEOFREVOLUTION(#121,#122,#125);
#121=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#130);
#122=IFCAXIS2PLACEMENT3D(#22,#123,#124);
#123=IFCDIRECTION((0.,-1.,0.));
#124=IFCDIRECTION((1.,0.,0.));
#125=IFCAXIS1PLACEMENT(#22,#126);
#126=IFCDIRECTION((0.,1.,0.));
"
    .to_string()
        + &polyline(130, &[&[1.0, 0.0], &[0.5, 1.0]])
}

/// `#120`, an upright surface 3 high over a line with a corner: 2 along x, 4 along y.
fn folded_wall() -> String {
    "#120=IFCSURFACEOFLINEAREXTRUSION(#121,#21,#23,3.);\n#121=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#130);\n".to_string()
        + &polyline(130, &[&[0.0, 0.0], &[2.0, 0.0], &[2.0, 4.0]])
}

/// `#120`, a flat B-spline surface 2 by 1 whose u runs from 0 to 1 and v from 0 to 2.
fn spline_plate() -> String {
    let mut out = "#120=IFCBSPLINESURFACEWITHKNOTS(1,1,((#1300,#1301),(#1310,#1311)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,2.),.UNSPECIFIED.);\n".to_string();
    for (i, x) in [0.0, 2.0].iter().enumerate() {
        for (j, y) in [0.0, 1.0].iter().enumerate() {
            out += &format!("#13{i}{j}=IFCCARTESIANPOINT(({x:?},{y:?},0.));\n");
        }
    }
    out
}

/// The surface `#120` of `basis` trimmed to `range` (u1, v1, u2, v2), as a product.
fn trimmed(basis: &str, range: [f64; 4]) -> String {
    let [u1, v1, u2, v2] = range;
    product("IFCPLATE", 100, 110) + &format!("#110=IFCRECTANGULARTRIMMEDSURFACE(#120,{u1:?},{v1:?},{u2:?},{v2:?},.T.,.T.);\n") + basis
}

#[test]
fn swept_surfaces_are_trimmed_by_the_parameter_of_their_curve() {
    // half a turn of the upper half of the cone: radii 0.75 and 0.5
    let m = only(&trimmed(&cone(), [0.0, 0.5, PI, 1.0]));
    near(m.area(), PI * 0.625 * 1.25f64.sqrt() / 2.0, 0.002);
    spans(&m, [-0.75, 0.0, 0.5, 0.75, 0.75, 1.0], 1e-3);
    // all round, over the seam
    let m = only(&trimmed(&cone(), [1.5 * PI, 0.0, PI / 2.0, 1.0]));
    near(m.area(), PI * 0.75 * 1.25f64.sqrt(), 0.002);
    spans(&m, [0.0, -1.0, 0.0, 1.0, 1.0, 1.0], 1e-3);
    // a polyline counts its corners; the height counts in depths
    let m = only(&trimmed(&folded_wall(), [0.5, 0.0, 1.25, 1.0]));
    near(m.area(), (1.0 + 1.0) * 3.0, 1e-9);
    spans(&m, [1.0, 0.0, 0.0, 2.0, 1.0, 3.0], 1e-9);
    let m = only(&trimmed(&folded_wall(), [0.0, 0.5, 2.0, 2.0]));
    near(m.area(), 6.0 * 4.5, 1e-9);
    spans(&m, [0.0, 0.0, 1.5, 2.0, 4.0, 6.0], 1e-9);
}

#[test]
fn spline_surfaces_are_trimmed_by_their_knots() {
    let m = only(&trimmed(&spline_plate(), [0.25, 0.5, 0.75, 2.0]));
    near(m.area(), 0.75, 1e-9);
    spans(&m, [0.5, 0.25, 0.0, 1.5, 1.0, 0.0], 1e-9);
    // beyond its knots there is nothing
    let m = only(&trimmed(&spline_plate(), [-1.0, 0.0, 3.0, 2.0]));
    near(m.area(), 2.0, 1e-9);
}

#[test]
fn a_trim_that_leaves_nothing_is_an_error() {
    for (basis, range) in [(cone(), [0.0, 0.5, PI, 0.5]), (folded_wall(), [1.0, 0.0, 1.0, 1.0]), (folded_wall(), [0.0, 1.0, 2.0, 1.0]), (spline_plate(), [0.75, 0.0, 0.25, 2.0])] {
        let e = errors(&model(&trimmed(&basis, range)));
        assert_eq!(e.len(), 1, "{range:?}: {e:?}");
    }
}

/// A rod of radius 0.01 along the curve through `pts` in the parameters of the surface `#120`.
fn rod_on(basis: &str, pts: &[&[f64]]) -> Mesh {
    let m = only(&(product("IFCPIPESEGMENT", 100, 110) + "#110=IFCSWEPTDISKSOLID(#111,0.01,$,$,$);\n#111=IFCPCURVE(#120,#140);\n" + &polyline(140, pts) + basis));
    assert!(m.is_closed());
    m
}

#[test]
fn curves_in_the_parameters_of_swept_surfaces() {
    let section = PI * 1e-4;
    // round the bottom of the cone, then up its side
    let m = rod_on(&cone(), &[&[0.0, 0.0], &[PI, 0.0]]);
    near(m.volume(), section * PI, 0.06);
    spans(&m, [-1.01, 0.0, -0.01, 1.01, 1.01, 0.01], 2e-3);
    near(rod_on(&cone(), &[&[0.0, 0.0], &[0.0, 1.0]]).volume(), section * 1.25f64.sqrt(), 0.06);
    // along the folded wall at half its height: 2 and 4 long, round its corner
    let m = rod_on(&folded_wall(), &[&[0.0, 0.5], &[2.0, 0.5]]);
    near(m.volume(), section * 6.0, 0.06);
    spans(&m, [0.0, -0.01, 1.49, 2.01, 4.0, 1.51], 2e-3);
    // straight up
    spans(&rod_on(&folded_wall(), &[&[1.5, 0.0], &[1.5, 1.0]]), [1.99, 1.99, 0.0, 2.01, 2.01, 3.0], 1e-3);
}

/// A flat face in the plane z = 0 bounded by `edges` (entity lines of `#130` on).
fn flat_face(edges: &str) -> Mesh {
    only(
        &(product("IFCPLATE", 100, 110)
            + "#110=IFCFACEBASEDSURFACEMODEL((#111));
#111=IFCCONNECTEDFACESET((#112));
#112=IFCADVANCEDFACE((#113),#114,.T.);
#113=IFCFACEOUTERBOUND(#115,.T.);
#114=IFCPLANE(#21);
"
            + edges),
    )
}

/// `#150`, the parabola y = 2x - x² from (0, 0) to (2, 0), and the vertices
/// `#140` and `#141` on it at `a` and `b`.
fn parabola(a: f64, b: f64) -> String {
    let y = |x: f64| 2.0 * x - x * x;
    format!(
        "#140=IFCVERTEXPOINT(#142);
#141=IFCVERTEXPOINT(#143);
#142=IFCCARTESIANPOINT(({a:?},{:?},0.));
#143=IFCCARTESIANPOINT(({b:?},{:?},0.));
#150=IFCBSPLINECURVEWITHKNOTS(2,(#22,#151,#152),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);
#151=IFCCARTESIANPOINT((1.,2.,0.));
#152=IFCCARTESIANPOINT((2.,0.,0.));
",
        y(a),
        y(b)
    )
}

#[test]
fn an_edge_is_only_the_part_of_its_curve_between_its_vertices() {
    let chord = "#131=IFCORIENTEDEDGE(*,*,#133,.T.);\n#133=IFCEDGE(#141,#140);\n";
    // between the parabola and its chord from a to b: (b - a)³ / 6
    for (a, b) in [(0.0, 2.0), (0.5, 1.5), (0.0, 1.0), (1.5, 0.5)] {
        let same = if a < b { ".T." } else { ".F." };
        let m = flat_face(&(format!("#115=IFCEDGELOOP((#130,#131));\n#130=IFCORIENTEDEDGE(*,*,#132,.T.);\n#132=IFCEDGECURVE(#140,#141,#150,{same});\n") + chord + &parabola(a, b)));
        near(m.area(), (b - a).abs().powi(3) / 6.0, 0.01);
    }
}

#[test]
fn subedges_lie_on_the_curve_of_their_parent() {
    // the arc from 0.5 to 1.5 in two parts, split at the top
    let m = flat_face(
        &("#115=IFCEDGELOOP((#130,#134,#131));
#130=IFCORIENTEDEDGE(*,*,#135,.T.);
#134=IFCORIENTEDEDGE(*,*,#136,.T.);
#135=IFCSUBEDGE(#140,#137,#132);
#136=IFCSUBEDGE(#137,#141,#132);
#137=IFCVERTEXPOINT(#138);
#138=IFCCARTESIANPOINT((1.,1.,0.));
#132=IFCEDGECURVE(#140,#141,#150,.T.);
#131=IFCORIENTEDEDGE(*,*,#133,.T.);
#133=IFCEDGE(#141,#140);
"
        .to_string()
            + &parabola(0.5, 1.5)),
    );
    near(m.area(), 1.0 / 6.0, 0.01);
}

/// Product 100 with one representation per (identifier, item).
fn represented(reps: &[(&str, u64)]) -> String {
    let refs: Vec<String> = (0..reps.len()).map(|i| format!("#{}", 102 + i)).collect();
    let mut out = format!("#100=IFCGEOGRAPHICELEMENT('0000000000000000000100',$,'p',$,$,#31,#101,$,.TERRAIN.);\n#101=IFCPRODUCTDEFINITIONSHAPE($,$,({}));\n", refs.join(","));
    for (r, (name, item)) in refs.iter().zip(reps) {
        out += &format!("{r}=IFCSHAPEREPRESENTATION(#20,'{name}','X',(#{item}));\n");
    }
    out + "#400=IFCTRIANGULATEDFACESET(#401,$,.F.,((1,2,3),(1,3,4)),$);
#401=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(4.,0.,0.),(4.,5.,1.),(0.,5.,1.)));
#410=IFCEXTRUDEDAREASOLID(#411,$,#23,1.);
#411=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,1.,1.);
"
}

#[test]
fn a_surface_representation_is_drawn_when_there_is_no_body() {
    let terrain = 4.0 * 26f64.sqrt();
    near(only(&represented(&[("Surface", 400)])).area(), terrain, 1e-9);
    near(only(&represented(&[("FootPrint", 410), ("Surface", 400)])).area(), terrain, 1e-9);
    // the body alone, however they are listed
    near(only(&represented(&[("Surface", 400), ("Body", 410)])).area(), 6.0, 1e-9);
    // these say something else than what the product looks like
    for other in ["Clearance", "Box", "Lighting", "Reference", "Axis"] {
        assert!(built(&model(&represented(&[(other, 410)])), Settings::default()).is_empty(), "{other}");
    }
}

#[test]
fn the_surfaces_of_a_geometric_set_are_drawn() {
    let set = |items: &str| represented(&[("Body", 420)]) + &format!("#420=IFCGEOMETRICSET(({items}));\n#421=IFCCURVEBOUNDEDPLANE(#422,#430,());\n#422=IFCPLANE(#21);\n") + &polyline(430, &[&[0.0, 0.0], &[3.0, 0.0], &[3.0, 2.0], &[0.0, 0.0]]);
    near(only(&set("#421")).area(), 3.0, 1e-9);
    near(only(&set("#22,#430,#421")).area(), 3.0, 1e-9);
    // points and curves alone: nothing to draw, and no failure
    for kind in ["IFCGEOMETRICSET", "IFCGEOMETRICCURVESET"] {
        let m = model(&set("#22,#430").replace("IFCGEOMETRICSET", kind));
        assert!(errors(&m).is_empty() && built(&m, Settings::default()).is_empty(), "{kind}");
    }
}

#[test]
fn new_geometry_is_the_same_in_millimetres() {
    // the parameters of a polyline, a depth and an angle have no unit of length
    let wall = trimmed(
        &("#120=IFCSURFACEOFLINEAREXTRUSION(#121,#21,#23,3000.);\n#121=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#130);\n".to_string() + &polyline(130, &[&[0.0, 0.0], &[2000.0, 0.0], &[2000.0, 4000.0]])),
        [0.5, 0.0, 1.25, 1.0],
    );
    let m = model_in(".MILLI.", &wall);
    let s = built(&m, Settings::default());
    near(s[0].world_mesh(Kernel::new(&m, Settings::default()).length_unit).area(), 6.0, 1e-9);
}

/// A 2 by 1 by 1 box as a face set with the triangles `extra` added.
fn boxed_faces(extra: &str) -> String {
    product("IFCPLATE", 100, 110)
        + &format!(
            "#110=IFCTRIANGULATEDFACESET(#111,$,.T.,((1,3,2),(1,4,3),(5,6,7),(5,7,8),(1,2,6),(1,6,5),(2,3,7),(2,7,6),(3,4,8),(3,8,7),(4,1,5),(4,5,8){extra}),$);
#111=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(2.,0.,0.),(2.,1.,0.),(0.,1.,0.),(0.,0.,1.),(2.,0.,1.),(2.,1.,1.),(0.,1.,1.)));
"
        )
}

#[test]
fn a_face_listed_twice_does_not_open_a_solid() {
    // again as it is, the other way round, and a triangle without area
    for extra in ["", ",(5,6,7)", ",(7,6,5)", ",(5,6,7),(5,6,7),(1,6,2)", ",(1,1,2)"] {
        let m = only(&boxed_faces(extra));
        assert!(m.is_closed(), "{extra}");
        assert_eq!(m.tri.len(), 12, "{extra}");
        near(m.volume(), 2.0, 1e-9);
        near(m.area(), 10.0, 1e-9);
    }
}

#[test]
fn holes_of_a_profile_may_meet() {
    let plate = |holes: &[&[&[f64]]]| {
        let refs: Vec<String> = (0..holes.len()).map(|i| format!("#{}", 500 + 10 * i)).collect();
        let mut out = product("IFCPLATE", 100, 110)
            + &format!("#110=IFCEXTRUDEDAREASOLID(#120,$,#23,0.5);\n#120=IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,#130,({}));\n", refs.join(","))
            + &polyline(130, &[&[0.0, 0.0], &[1.0, 0.0], &[1.0, 1.0], &[0.0, 1.0], &[0.0, 0.0]]);
        for (i, h) in holes.iter().enumerate() {
            out += &polyline(500 + 10 * i as u64, h);
        }
        only(&out)
    };
    let a: &[&[f64]] = &[&[0.2, 0.2], &[0.6, 0.2], &[0.6, 0.6], &[0.2, 0.6], &[0.2, 0.2]];
    let over: &[&[f64]] = &[&[0.4, 0.4], &[0.8, 0.4], &[0.8, 0.8], &[0.4, 0.8], &[0.4, 0.4]];
    let corner: &[&[f64]] = &[&[0.6, 0.6], &[0.8, 0.6], &[0.8, 0.8], &[0.6, 0.8], &[0.6, 0.6]];
    let side: &[&[f64]] = &[&[0.5, 0.0], &[1.5, 0.0], &[1.5, 0.1], &[0.5, 0.1], &[0.5, 0.0]];
    for (holes, taken) in [(&[a, over][..], 0.28), (&[a, corner], 0.2), (&[a, a], 0.16), (&[side], 0.05), (&[a, over, side], 0.33)] {
        let m = plate(holes);
        assert!(m.is_closed(), "{taken}");
        near(m.volume(), (1.0 - taken) * 0.5, 1e-6);
    }
}

/// `#120`, an upright surface 2 high over the curve `#130` (its lines in `curve`).
fn wall_over(curve: &str) -> String {
    format!("#120=IFCSURFACEOFLINEAREXTRUSION(#121,#21,#23,2.);\n#121=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#130);\n{curve}")
}

/// The model `data` with its angles in degrees.
fn in_degrees(data: &str) -> Model {
    let unit = "#10=IFCUNITASSIGNMENT((#11,#13));
#13=IFCCONVERSIONBASEDUNIT(#14,.PLANEANGLEUNIT.,'DEGREE',#15);
#14=IFCDIMENSIONALEXPONENTS(0,0,0,0,0,0,0);
#15=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.017453292519943295),#12);
";
    let text = text_in("$", data);
    Model::from_bytes(text.replace("#10=IFCUNITASSIGNMENT((#11,#12));\n", unit).into_bytes()).unwrap()
}

#[test]
fn surfaces_over_circles_count_in_angles() {
    let circle = "#130=IFCCIRCLE(#131,1.);\n#131=IFCAXIS2PLACEMENT2D(#132,$);\n#132=IFCCARTESIANPOINT((0.,0.));\n";
    // a quarter, and all of it
    for (u, area) in [([0.0, PI / 2.0], PI), ([0.0, 2.0 * PI], 4.0 * PI), ([PI / 4.0, PI], 1.5 * PI)] {
        let data = |f: f64| trimmed(&wall_over(circle), [u[0] * f, 0.0, u[1] * f, 1.0]);
        near(only(&data(1.0)).area(), area, 0.002);
        let s = built(&in_degrees(&data(180.0 / PI)), Settings::default());
        near(s[0].world_mesh(1.0).area(), area, 0.002);
    }
    // the same half turn of the cone in degrees
    let s = built(&in_degrees(&trimmed(&cone(), [0.0, 0.5, 180.0, 1.0])), Settings::default());
    near(s[0].world_mesh(1.0).area(), PI * 0.625 * 1.25f64.sqrt() / 2.0, 0.002);
}

#[test]
fn surfaces_over_other_curves() {
    // a spline counts in its knots: this one is straight, at an uneven pace (x = 2t²)
    let spline = "#130=IFCBSPLINECURVEWITHKNOTS(2,(#131,#131,#132),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);\n#131=IFCCARTESIANPOINT((0.,0.));\n#132=IFCCARTESIANPOINT((2.,0.));\n";
    let m = only(&trimmed(&wall_over(spline), [0.5, 0.0, 1.0, 1.0]));
    spans(&m, [0.5, 0.0, 0.0, 2.0, 0.0, 2.0], 1e-6);
    // round a closed polyline: three sides of a square, and all four
    let square = polyline(130, &[&[0.0, 0.0], &[1.0, 0.0], &[1.0, 1.0], &[0.0, 1.0], &[0.0, 0.0]]);
    for (u, area) in [(3.0, 6.0), (4.0, 8.0)] {
        near(only(&trimmed(&wall_over(&square), [0.0, 0.0, u, 1.0])).area(), area, 1e-9);
    }
    // a trimmed circle keeps the angles of the circle
    let arc = "#130=IFCTRIMMEDCURVE(#133,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(3.141592653589793)),.T.,.PARAMETER.);
#133=IFCCIRCLE(#131,1.);\n#131=IFCAXIS2PLACEMENT2D(#132,$);\n#132=IFCCARTESIANPOINT((0.,0.));\n";
    near(only(&trimmed(&wall_over(arc), [PI / 2.0, 0.0, PI, 1.0])).area(), PI, 0.002);
}

#[test]
fn full_circles_close() {
    let circle = "#130=IFCCIRCLE(#131,1.);\n#131=IFCAXIS2PLACEMENT2D(#132,$);\n#132=IFCCARTESIANPOINT((0.,0.));\n";
    // an upright tube, as a surface and as a wall 0.2 thick
    let m = only(&(product("IFCPLATE", 100, 120) + &wall_over(circle)));
    near(m.area(), 4.0 * PI, 0.002);
    let ring = "#110=IFCEXTRUDEDAREASOLID(#120,$,#23,1.);\n#120=IFCCENTERLINEPROFILEDEF(.CURVE.,$,#130,0.2);\n";
    let m = only(&(product("IFCPLATE", 100, 110) + ring + circle));
    assert!(m.is_closed());
    near(m.volume(), PI * (1.1f64.powi(2) - 0.9f64.powi(2)), 0.003);
}

#[test]
fn closed_center_lines_are_mitred_at_their_start() {
    let ring = "#110=IFCEXTRUDEDAREASOLID(#120,$,#23,1.);\n#120=IFCCENTERLINEPROFILEDEF(.CURVE.,$,#130,0.1);\n";
    let m = only(&(product("IFCPLATE", 100, 110) + ring + &polyline(130, &[&[0.0, 0.0], &[1.0, 0.0], &[1.0, 1.0], &[0.0, 1.0], &[0.0, 0.0]])));
    assert!(m.is_closed());
    near(m.volume(), 1.1 * 1.1 - 0.9 * 0.9, 1e-9);
    near(m.area(), 4.4 + 3.6 + 2.0 * 0.4, 1e-9);
    assert!(m.pos.iter().any(|p| p.x < -0.0499 && p.y < -0.0499), "its first corner");
}

#[test]
fn full_circles_close_inside_other_curves() {
    let circle = "#113=IFCCIRCLE(#21,1.);\n";
    let rod = product("IFCPIPESEGMENT", 100, 110) + "#110=IFCSWEPTDISKSOLID(#111,0.05,$,$,$);\n" + circle;
    let want = PI * 0.0025 * 2.0 * PI;
    for curve in ["#111=IFCCOMPOSITECURVE((#112),.F.);\n#112=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#113);\n", "#111=IFCSURFACECURVE(#113,(),.CURVE3D.);\n"] {
        let m = only(&(rod.clone() + curve));
        assert!(m.is_closed());
        near(m.volume(), want, 0.015);
    }
}

#[test]
fn edges_on_surface_curves_follow_the_curve_in_space() {
    // a half disc whose arc is given as a curve on its plane
    for (sense, from, to) in [(".T.", "1.", "-1."), (".F.", "-1.", "1.")] {
        let m = flat_face(&format!(
            "#115=IFCEDGELOOP((#130,#131));
#130=IFCORIENTEDEDGE(*,*,#132,.T.);
#131=IFCORIENTEDEDGE(*,*,#133,.T.);
#132=IFCEDGECURVE(#140,#141,#134,{sense});
#133=IFCEDGE(#141,#140);
#134=IFCSURFACECURVE(#135,(),.CURVE3D.);
#135=IFCCIRCLE(#21,1.);
#140=IFCVERTEXPOINT(#142);
#141=IFCVERTEXPOINT(#143);
#142=IFCCARTESIANPOINT(({from},0.,0.));
#143=IFCCARTESIANPOINT(({to},0.,0.));
"
        ));
        near(m.area(), PI / 2.0, 0.003);
        spans(&m, [-1.0, 0.0, 0.0, 1.0, 1.0, 0.0], 1e-3);
    }
}
