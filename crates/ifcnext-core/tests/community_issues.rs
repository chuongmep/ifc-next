//! Problems that users of other IFC viewers and libraries report in public:
//! FreeCAD, That Open Fragments and Components, xeokit, BIMserver, xBIM viewers,
//! IFC++, Assimp, Geometry Gym, the Revit exporter, Hypar, and the forums of
//! FreeCAD, Safe Software and Dlubal. Read on 2026-12-26. Here is the geometry;
//! text, properties and structure are in `ifcnext-cli/tests/community_issues.rs`.
//!
//! A test is named after the project and the number of the issue. The models are
//! written by hand from what the issue describes, and the expected values are
//! worked out by hand: the files of the issues are private or have no licence.
//!
//! A test with `#[ignore = "known bug: ..."]` describes the right result and
//! fails today. Remove the line in the change that fixes the bug. To see them:
//!
//! ```text
//! cargo test -p ifcnext-core --test community_issues -- --ignored
//! ```

use ifcnext_core::geom::{Kernel, Settings};
use ifcnext_core::mesh::Mesh;
use ifcnext_core::Model;
use std::f64::consts::PI;
use std::fmt::Write as _;

/// What every model here starts with: metres, radians, and proxy #60, which
/// stands at the origin and has the shape #70. #9 is the origin of the plane,
/// #11 to #13 are the axes.
const FRAME: &str = "#1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,(#2),#3);
#2=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-5,#4,$);
#3=IFCUNITASSIGNMENT((#5,#6));
#4=IFCAXIS2PLACEMENT3D(#7,$,$);
#5=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#6=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
#7=IFCCARTESIANPOINT((0.,0.,0.));
#8=IFCLOCALPLACEMENT($,#4);
#9=IFCAXIS2PLACEMENT2D(#10,$);
#10=IFCCARTESIANPOINT((0.,0.));
#11=IFCDIRECTION((1.,0.,0.));
#12=IFCDIRECTION((0.,1.,0.));
#13=IFCDIRECTION((0.,0.,1.));
#60=IFCBUILDINGELEMENTPROXY('0000000000000000000060',$,'W',$,$,#8,#61,$,$);
#61=IFCPRODUCTDEFINITIONSHAPE($,$,(#62));
#62=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',(#70));
";

/// A model of `lines`. A line replaces the one of `FRAME` with its number.
fn model_of(schema: &str, lines: &str) -> Model {
    let number = |l: &str| l.split('=').next().unwrap().to_string();
    let own: Vec<String> = lines.lines().map(number).collect();
    let mut data: String = FRAME.lines().filter(|l| !own.contains(&number(l))).map(|l| format!("{l}\n")).collect();
    data += lines;
    let head = "FILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');";
    Model::from_bytes(format!("ISO-10303-21;\nHEADER;\n{head}\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap()
}

fn model(lines: &str) -> Model {
    model_of("IFC4X3_ADD2", lines)
}

fn fine() -> Settings {
    Settings { segments: 256, ..Settings::default() }
}

/// The shape of product `id` of `m` in metres, sewn, and its warnings.
fn shape(m: &Model, id: u64) -> Result<(Mesh, Vec<String>), String> {
    let k = Kernel::new(m, fine());
    let s = k.shape(id).map_err(|e| e.to_string())?.ok_or("no shape")?;
    let mut w = s.world_mesh(k.length_unit);
    w.weld(1e-7);
    Ok((w, s.warnings))
}

fn mesh(lines: &str) -> Mesh {
    shape(&model(lines), 60).unwrap().0
}

fn close(got: f64, want: f64, rel: f64, what: &str) {
    assert!((got - want).abs() <= rel * want.abs().max(1e-12), "{what}: got {got}, want {want}");
}

/// `m` is a closed solid, turned outwards, of this volume and area.
fn is_solid(m: &Mesh, volume: f64, area: f64) {
    // volumes far from the origin lose digits: measure at the middle
    let (lo, hi) = m.bbox().expect("empty mesh");
    let mut m = m.clone();
    m.pos.iter_mut().for_each(|p| *p = *p - (lo + hi) * 0.5);
    close(m.volume(), volume, 3e-3, "volume");
    close(m.area(), area, 3e-3, "area");
    assert!(m.is_closed(), "not closed");
}

/// Product #60 of `lines` is a closed solid of this volume and area, without a warning.
fn solid(lines: &str, volume: f64, area: f64) {
    let (m, warnings) = shape(&model(lines), 60).unwrap();
    is_solid(&m, volume, area);
    assert!(warnings.is_empty(), "{warnings:?}");
}

fn surface(lines: &str, area: f64) {
    close(mesh(lines).area(), area, 3e-3, "area");
}

/// The smallest and the largest corner of `m`, to a tenth of a millimetre.
fn corners(m: &Mesh) -> ([f64; 3], [f64; 3]) {
    let (lo, hi) = m.bbox().unwrap();
    let r = |v: f64| (v * 1e4).round() / 1e4 + 0.0;
    ([r(lo.x), r(lo.y), r(lo.z)], [r(hi.x), r(hi.y), r(hi.z)])
}

fn list(v: impl IntoIterator<Item = usize>) -> String {
    v.into_iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",")
}

/// Solid `#id`: a box with its smallest corner at `at`. Takes 4 numbers.
fn block(id: usize, at: [f64; 3], size: [f64; 3]) -> String {
    let [x, y, z] = at;
    let [dx, dy, dz] = size;
    format!(
        "#{id}=IFCEXTRUDEDAREASOLID(#{},#{},#13,{dz:?});\n#{}=IFCRECTANGLEPROFILEDEF(.AREA.,$,#9,{dx:?},{dy:?});\n#{}=IFCAXIS2PLACEMENT3D(#{},$,$);\n#{}=IFCCARTESIANPOINT(({:?},{:?},{z:?}));\n",
        id + 1,
        id + 2,
        id + 1,
        id + 2,
        id + 3,
        id + 3,
        x + dx / 2.0,
        y + dy / 2.0
    )
}

/// Solid `#id`: profile `profile` pulled up by `depth`.
fn pulled(id: usize, profile: usize, depth: f64) -> String {
    format!("#{id}=IFCEXTRUDEDAREASOLID(#{profile},#4,#13,{depth:?});\n")
}

/// Polyline `#id` through `points`, which are its next numbers.
fn polyline(id: usize, points: &[&[f64]]) -> String {
    let mut out = format!("#{id}=IFCPOLYLINE(({}));\n", list((0..points.len()).map(|i| id + 1 + i)));
    for (i, p) in points.iter().enumerate() {
        let xyz: Vec<String> = p.iter().map(|v| format!("{v:?}")).collect();
        writeln!(out, "#{}=IFCCARTESIANPOINT(({}));", id + 1 + i, xyz.join(",")).unwrap();
    }
    out
}

/// Product `#id` of class `class` with items `items`, at placement `#at`. Takes 3 numbers.
fn product(class: &str, id: usize, at: usize, items: &[usize]) -> String {
    let last = if class == "IFCOPENINGELEMENT" { "$,$" } else { "$,$,$" }.trim_start_matches("$,");
    format!(
        "#{id}={class}('{id:022}',$,'p',$,$,#{at},#{},{last});\n#{}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{}));\n#{}=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',({}));\n",
        id + 1,
        id + 1,
        id + 2,
        id + 2,
        list(items.iter().copied())
    )
}

/// Opening `#id` of `host` with the solids `items`. Takes 4 numbers.
fn opening(id: usize, host: usize, items: &[usize]) -> String {
    product("IFCOPENINGELEMENT", id, 8, items) + &format!("#{}=IFCRELVOIDSELEMENT('{:022}',$,$,$,#{host},#{id});\n", id + 3, id + 3)
}

/// Style `#id` of item `item`. Takes 4 numbers.
fn style(id: usize, item: usize, [r, g, b]: [f64; 3]) -> String {
    format!(
        "#{id}=IFCSTYLEDITEM(#{item},(#{}),$);\n#{}=IFCSURFACESTYLE($,.BOTH.,(#{}));\n#{}=IFCSURFACESTYLESHADING(#{},$);\n#{}=IFCCOLOURRGB($,{r:?},{g:?},{b:?});\n",
        id + 1,
        id + 1,
        id + 2,
        id + 2,
        id + 3,
        id + 3
    )
}

/// How much area of product `id` is drawn in `rgb`.
fn painted(m: &Model, id: u64, rgb: [f64; 3]) -> f64 {
    let s = Kernel::new(m, fine()).shape(id).unwrap().unwrap();
    let s = s.by_colour();
    let same = |c: [f32; 4]| c[..3].iter().zip(rgb).all(|(a, b)| (f64::from(*a) - b).abs() < 1e-3);
    s.parts.iter().filter(|p| p.color.is_some_and(same)).map(|p| p.mesh.area()).sum()
}

const RED: [f64; 3] = [1.0, 0.0, 0.0];

/// Angles in degrees, as most programs write them.
const DEGREES: &str = "#6=IFCCONVERSIONBASEDUNIT(#401,.PLANEANGLEUNIT.,'DEGREE',#402);
#401=IFCDIMENSIONALEXPONENTS(0,0,0,0,0,0,0);
#402=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.0174532925199433),#403);
#403=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
";

/// The profile of `lines`, #71, pulled up by `h`.
fn pull(h: f64, lines: &str) -> String {
    pulled(70, 71, h) + lines
}

/// The shape of #60 is a surface, not a solid.
fn sheet(lines: &str) -> String {
    format!("#62=IFCSHAPEREPRESENTATION(#2,'Body','Surface3D',(#70));\n{lines}")
}

// ------------------------------------------------------------------ profiles

/// A profile of four corners, one of them inwards.
#[test]
fn fragments_385_concave_profile_of_four_points() {
    let l = 10f64.sqrt();
    for turn in 0..4 {
        let mut p: Vec<&[f64]> = vec![&[0.0, 0.0], &[4.0, 0.0], &[1.0, 1.0], &[0.0, 4.0]];
        p.rotate_left(turn);
        p.push(p[0]);
        solid(&pull(2.0, &("#71=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#80);\n".to_string() + &polyline(80, &p))), 8.0, 8.0 + 2.0 * (8.0 + 2.0 * l));
    }
}

/// Half an ellipse, trimmed by angles in degrees and by points.
#[test]
fn ifcplusplus_234_trimmed_ellipse() {
    for trim in ["(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(180.)),.T.,.PARAMETER.", "(#81),(#82),.T.,.CARTESIAN."] {
        let lines = format!(
            "#71=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#72);\n#72=IFCCOMPOSITECURVE((#73,#74),.F.);\n#73=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#75);\n#74=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#83);\n#75=IFCTRIMMEDCURVE(#76,{trim});\n#76=IFCELLIPSE(#9,2.,1.);\n#81=IFCCARTESIANPOINT((2.,0.));\n#82=IFCCARTESIANPOINT((-2.,0.));\n#83=IFCPOLYLINE((#82,#81));\n"
        );
        let m = mesh(&(pull(1.0, &lines) + DEGREES));
        close(m.volume(), PI, 1e-3, trim);
        assert_eq!(corners(&m), ([-2.0, 0.0, 0.0], [2.0, 1.0, 1.0]));
    }
}

/// The swing of a door: a quarter of a circle through three points.
#[test]
fn revit_ifc_359_arc_through_three_points() {
    let lines = "#71=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#72);\n#72=IFCINDEXEDPOLYCURVE(#73,(IFCARCINDEX((1,2,3)),IFCLINEINDEX((3,4,1))),$);\n#73=IFCCARTESIANPOINTLIST2D(((1010.,60.),(730.286976033,735.286976033),(55.,1015.),(55.,60.)),$);\n#5=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n";
    let m = mesh(&pull(1000.0, lines));
    close(m.volume(), PI / 4.0 * 0.955 * 0.955, 1e-3, "volume");
    assert_eq!(corners(&m), ([0.055, 0.06, 0.0], [1.01, 1.015, 1.0]));
}

/// A stud of sheet of 1.5 mm, in a file that states a precision of 10 mm.
#[test]
fn freecad_forum_30133_coarse_precision_of_the_file() {
    let rough = "#2=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-2,#4,$);\n";
    let area = 0.0015 * (0.092 + 0.079 + 0.017);
    let m = mesh(&(pull(3.0, "#71=IFCCSHAPEPROFILEDEF(.AREA.,$,#9,0.092,0.041,0.0015,0.01,$);\n") + rough));
    assert!(m.is_closed());
    close(m.volume(), 3.0 * area, 1e-6, "profile");
    let l = "#71=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#80);\n".to_string() + &polyline(80, &[&[0.0, 0.0], &[0.05, 0.0], &[0.05, 0.0015], &[0.0015, 0.0015], &[0.0015, 0.04], &[0.0, 0.04], &[0.0, 0.0]]);
    close(mesh(&(pull(2.0, &l) + rough)).volume(), 2.0 * 0.0015 * (0.05 + 0.0385), 1e-6, "outline");
}

/// An extrusion along its own profile has no volume: that is said, not drawn
/// as a wall without thickness.
#[test]
fn hypar_800_extrusion_along_the_profile() {
    let lines = "#70=IFCEXTRUDEDAREASOLID(#71,#4,#11,3.);\n#71=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,2.,1.);\n";
    let (m, warnings) = shape(&model(lines), 60).unwrap();
    close(m.volume(), 0.0, 1e-12, "volume");
    assert!(warnings.len() == 1 && warnings[0].starts_with("#70: drawn flat"), "{warnings:?}");
    // a slanted one is as good as any other
    let (m, warnings) = shape(&model(&lines.replace("#11,3.", "#12,3.").replace("#71=", "#12=IFCDIRECTION((1.,0.,1.));\n#71=")), 60).unwrap();
    close(m.volume(), 2.0 * 3.0 / 2f64.sqrt(), 1e-9, "slanted");
    assert!(warnings.is_empty(), "{warnings:?}");
}

// ------------------------------------------------------- placements and sizes

/// Directions of any length turn a shape, they do not scale it.
#[test]
fn bimserver_1381_directions_that_are_not_of_length_one() {
    let lines = "#8=IFCLOCALPLACEMENT($,#20);\n#20=IFCAXIS2PLACEMENT3D(#7,#21,#22);\n#21=IFCDIRECTION((0.,0.,2.));\n#22=IFCDIRECTION((0.,5.,0.));
#70=IFCMAPPEDITEM(#71,#72);\n#71=IFCREPRESENTATIONMAP(#23,#73);\n#23=IFCAXIS2PLACEMENT3D(#7,#21,#24);\n#24=IFCDIRECTION((3.,0.,0.));\n#72=IFCCARTESIANTRANSFORMATIONOPERATOR3D(#24,$,#7,$,#21);
#73=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',(#80));\n#80=IFCEXTRUDEDAREASOLID(#81,#23,#25,3.);\n#25=IFCDIRECTION((0.,0.,7.));\n#81=IFCRECTANGLEPROFILEDEF(.AREA.,$,#82,1.,2.);\n#82=IFCAXIS2PLACEMENT2D(#10,#83);\n#83=IFCDIRECTION((4.,0.));\n";
    let m = mesh(lines);
    is_solid(&m, 6.0, 22.0);
    assert_eq!(corners(&m), ([-1.0, -0.5, 0.0], [1.0, 0.5, 3.0]));
}

/// The far end of a long, turned element stays where it belongs.
#[test]
fn fragments_355_turned_by_an_odd_angle() {
    let (s, c) = 37.123_f64.to_radians().sin_cos();
    let lines = block(70, [0.0; 3], [100.0, 1.0, 1.0]) + &format!("#8=IFCLOCALPLACEMENT($,#20);\n#20=IFCAXIS2PLACEMENT3D(#7,#13,#21);\n#21=IFCDIRECTION(({c:?},{s:?},0.));\n");
    let (lo, hi) = mesh(&lines).bbox().unwrap();
    for (got, want) in [(lo.x, -s), (hi.x, 100.0 * c), (lo.y, 0.0), (hi.y, 100.0 * s + c)] {
        assert!((got - want).abs() < 1e-9, "{got} instead of {want}");
    }
}

/// A product without a placement stands at the origin.
#[test]
fn freecad_nativeifc_23_product_without_a_placement() {
    let m = mesh(&(block(70, [1.0, 2.0, 3.0], [1.0; 3]) + "#60=IFCWALL('0000000000000000000060',$,'W',$,$,$,#61,$,$);\n"));
    assert_eq!(corners(&m), ([1.0, 2.0, 3.0], [2.0, 3.0, 4.0]));
}

#[test]
fn components_233_bimserver_1359_units_of_length() {
    for (unit, size) in [("#5=IFCSIUNIT(*,.LENGTHUNIT.,.CENTI.,.METRE.);\n", 0.01), ("#5=IFCSIUNIT(*,.LENGTHUNIT.,.DECI.,.METRE.);\n", 0.1), ("#5=IFCCONVERSIONBASEDUNIT(#501,.LENGTHUNIT.,'INCH',#502);\n#501=IFCDIMENSIONALEXPONENTS(1,0,0,0,0,0,0);\n#502=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(25.4),#503);\n#503=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n", 0.0254)] {
        let (lo, hi) = mesh(&(block(70, [0.0, 0.0, 300.0], [100.0; 3]) + unit)).bbox().unwrap();
        assert!((lo.z - 300.0 * size).abs() < 1e-9 && (hi.x - 100.0 * size).abs() < 1e-9, "{lo:?} {hi:?}");
    }
}

/// A plate with a notch, mirrored by a mapped item: turned outwards, and the
/// notch on the other side.
#[test]
fn fragments_152_mirrored_plate() {
    let lines = "#70=IFCMAPPEDITEM(#71,#72);\n#71=IFCREPRESENTATIONMAP(#4,#73);\n#72=IFCCARTESIANTRANSFORMATIONOPERATOR3D(#74,#12,#7,1.,#13);\n#74=IFCDIRECTION((-1.,0.,0.));\n#73=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',(#75));\n#76=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#80);\n".to_string()
        + &pulled(75, 76, 1.0)
        + &polyline(80, &[&[0.0, 0.0], &[3.0, 0.0], &[3.0, 1.0], &[1.0, 1.0], &[1.0, 2.0], &[0.0, 2.0], &[0.0, 0.0]]);
    let m = mesh(&lines);
    is_solid(&m, 4.0, 18.0);
    assert_eq!(corners(&m), ([-3.0, 0.0, 0.0], [0.0, 2.0, 1.0]));
}

/// The box that some programs write next to the shape is not drawn.
#[test]
fn xbim_webui_90_bounding_box_next_to_the_body() {
    let lines = block(70, [0.0; 3], [1.0; 3]) + "#61=IFCPRODUCTDEFINITIONSHAPE($,$,(#63,#62));\n#63=IFCSHAPEREPRESENTATION(#2,'Box','BoundingBox',(#64));\n#64=IFCBOUNDINGBOX(#7,50.,50.,50.);\n";
    solid(&lines, 1.0, 6.0);
}

// ------------------------------------------------------ solids that are swept

/// A bar with two bends, the second out of the plane of the first, with arcs
/// from 270 to 360 degrees. IFC2X3 wants the parameters of its ends.
#[test]
fn rebar_with_bends_in_two_planes() {
    // BIMserver 608, 824, 974, xBIM 65, 174, Fragments 88, 95, 146, Safe Software 18488
    let line = |id: usize, a: [f64; 3], b: [f64; 3]| polyline(id, &[&a, &b]);
    let lines = "#71=IFCCOMPOSITECURVE((#101,#102,#103,#104,#105),.F.);\n".to_string()
        + &(0..5).map(|i| format!("#{}=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#{});\n", 101 + i, 110 + 10 * i)).collect::<String>()
        + &line(110, [0.0; 3], [1.0, 0.0, 0.0])
        + &line(130, [1.1, 0.1, 0.0], [1.1, 1.0, 0.0])
        + &line(150, [1.1, 1.1, 0.1], [1.1, 1.1, 1.0])
        + "#120=IFCTRIMMEDCURVE(#121,(IFCPARAMETERVALUE(270.)),(IFCPARAMETERVALUE(360.)),.T.,.PARAMETER.);\n#121=IFCCIRCLE(#122,0.1);\n#122=IFCAXIS2PLACEMENT3D(#123,#13,#11);\n#123=IFCCARTESIANPOINT((1.,0.1,0.));\n"
        + "#140=IFCTRIMMEDCURVE(#141,(IFCPARAMETERVALUE(270.)),(IFCPARAMETERVALUE(360.)),.T.,.PARAMETER.);\n#141=IFCCIRCLE(#142,0.1);\n#142=IFCAXIS2PLACEMENT3D(#143,#11,#12);\n#143=IFCCARTESIANPOINT((1.1,1.,0.1));\n"
        + DEGREES;
    let (r, length) = (0.01, 2.8 + 0.1 * PI);
    for (schema, ends) in [("IFC4", "$,$"), ("IFC2X3", "0.,183.")] {
        let (m, warnings) = shape(&model_of(schema, &format!("{lines}#70=IFCSWEPTDISKSOLID(#71,{r},$,{ends});\n")), 60).unwrap();
        is_solid(&m, PI * r * r * length, 2.0 * PI * r * (length + r));
        assert!(warnings.is_empty(), "{schema}: {warnings:?}");
        let (lo, hi) = m.bbox().unwrap();
        assert!((hi.z - 1.0).abs() < 1e-6 && lo.x.abs() < 1e-6 && (hi.y - 1.11).abs() < 1e-4, "{schema}: {lo:?} {hi:?}");
    }
}

/// A pole: a trapezium with one side on the axis, turned all the way round.
const POLE: f64 = PI * 0.19 / 3.0;

#[test]
fn freecad_24835_revolved_pole() {
    let lines = "#70=IFCREVOLVEDAREASOLID(#71,#4,#72,360.);\n#71=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#80);\n#72=IFCAXIS1PLACEMENT(#7,#12);\n".to_string() + &polyline(80, &[&[0.0, 0.0], &[0.3, 0.0], &[0.2, 1.0], &[0.0, 1.0], &[0.0, 0.0]]) + DEGREES;
    solid(&lines, POLE, PI * 0.13 + PI * 0.5 * 1.01f64.sqrt());
}

/// The same pole as a brep whose side is a surface of revolution.
#[test]
fn freecad_18319_face_on_a_surface_of_revolution() {
    let lines = "#70=IFCADVANCEDBREP(#100);\n#100=IFCCLOSEDSHELL((#101,#102,#103));
#101=IFCADVANCEDFACE((#111),#121,.F.);\n#102=IFCADVANCEDFACE((#112),#122,.T.);\n#103=IFCADVANCEDFACE((#113),#123,.T.);
#111=IFCFACEOUTERBOUND(#114,.T.);\n#112=IFCFACEOUTERBOUND(#115,.T.);\n#113=IFCFACEOUTERBOUND(#116,.T.);
#114=IFCEDGELOOP((#131));\n#115=IFCEDGELOOP((#132));\n#116=IFCEDGELOOP((#133,#134,#135,#136));
#131=IFCORIENTEDEDGE(*,*,#141,.F.);\n#132=IFCORIENTEDEDGE(*,*,#142,.T.);\n#133=IFCORIENTEDEDGE(*,*,#141,.T.);\n#134=IFCORIENTEDEDGE(*,*,#143,.T.);\n#135=IFCORIENTEDEDGE(*,*,#142,.F.);\n#136=IFCORIENTEDEDGE(*,*,#143,.F.);
#141=IFCEDGECURVE(#151,#151,#161,.T.);\n#142=IFCEDGECURVE(#152,#152,#162,.T.);\n#143=IFCEDGECURVE(#151,#152,#163,.T.);
#151=IFCVERTEXPOINT(#153);\n#152=IFCVERTEXPOINT(#154);\n#153=IFCCARTESIANPOINT((0.3,0.,0.));\n#154=IFCCARTESIANPOINT((0.2,1.,0.));
#161=IFCCIRCLE(#171,0.3);\n#162=IFCCIRCLE(#172,0.2);\n#163=IFCPOLYLINE((#153,#154));
#171=IFCAXIS2PLACEMENT3D(#7,#12,#11);\n#172=IFCAXIS2PLACEMENT3D(#173,#12,#11);\n#173=IFCCARTESIANPOINT((0.,1.,0.));
#121=IFCPLANE(#171);\n#122=IFCPLANE(#172);\n#123=IFCSURFACEOFREVOLUTION(#124,$,#125);\n#124=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#126);\n#125=IFCAXIS1PLACEMENT(#7,#12);\n#126=IFCPOLYLINE((#127,#128));\n#127=IFCCARTESIANPOINT((0.3,0.));\n#128=IFCCARTESIANPOINT((0.2,1.));\n";
    solid(lines, POLE, PI * 0.13 + PI * 0.5 * 1.01f64.sqrt());
}

/// The side of a cylinder as a surface, and a panel whose inner boundaries are
/// `$`, which the standard does not allow and two programs write.
#[test]
fn geometrygym_54_55_103_revit_ifc_270_surfaces() {
    surface(&sheet("#70=IFCSURFACEOFLINEAREXTRUSION(#71,#4,#13,2.);\n#71=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#72);\n#72=IFCCIRCLE(#9,0.5);\n"), 2.0 * PI);
    for inner in ["$", "()"] {
        surface(&sheet(&(format!("#70=IFCCURVEBOUNDEDPLANE(#71,#80,{inner});\n#71=IFCPLANE(#4);\n") + &polyline(80, &[&[0.0, 0.0], &[2.0, 0.0], &[2.0, 1.0], &[0.0, 1.0], &[0.0, 0.0]]))), 2.0);
    }
}

// ------------------------------------------------------------- holes and cuts

/// An opening that is a thousand kilometres deep still is a window.
#[test]
fn xbim_webui_461_revit_ifc_763_very_long_opening() {
    for depth in [1e3, 1e6] {
        solid(&(block(70, [0.0; 3], [4.0, 0.3, 3.0]) + &block(80, [1.0, -depth / 2.0, 1.0], [1.0, depth, 1.5]) + &opening(1000, 60, &[80])), 3.15, 2.0 * 10.5 + 0.6 * 7.0 + 0.3 * 5.0);
    }
}

/// Shafts within a floor, along its edge and along each other.
#[test]
fn revit_ifc_609_shafts_that_share_edges() {
    let lines = block(70, [0.0; 3], [4.0, 4.0, 0.2])
        + &block(80, [3.0, 1.0, -1.0], [1.0, 2.0, 3.0])
        + &block(84, [1.0, 1.0, 0.0], [1.0, 1.0, 0.2])
        + &block(88, [2.0, 1.0, -1.0], [0.5, 1.0, 3.0])
        + &opening(1000, 60, &[80])
        + &opening(1010, 60, &[84])
        + &opening(1020, 60, &[88]);
    solid(&lines, 0.2 * 12.5, 2.0 * 12.5 + 0.2 * (18.0 + 5.0));
}

/// A round hole in a slab at 45 degrees stays round.
#[test]
fn revit_ifc_561_round_hole_in_a_sloped_slab() {
    let s = 0.5f64.sqrt();
    let lines = block(70, [0.0; 3], [4.0, 4.0, 0.2])
        + &format!("#8=IFCLOCALPLACEMENT($,#20);\n#20=IFCAXIS2PLACEMENT3D(#7,#21,#11);\n#21=IFCDIRECTION((0.,{:?},{s:?}));\n", -s)
        + "#80=IFCEXTRUDEDAREASOLID(#81,#82,#13,2.);\n#81=IFCCIRCLEPROFILEDEF(.AREA.,$,#9,0.5);\n#82=IFCAXIS2PLACEMENT3D(#83,$,$);\n#83=IFCCARTESIANPOINT((2.,2.,-1.));\n"
        + &opening(1000, 60, &[80]);
    let hole = PI / 4.0;
    solid(&lines, 0.2 * (16.0 - hole), 2.0 * (16.0 - hole) + 0.2 * (16.0 + PI));
}

/// A wall cut by a half space within a polygon that has a place of its own:
/// above the plane, or below it.
#[test]
fn walls_cut_by_the_right_side_of_a_half_space() {
    // BIMserver 923, 1063, xBIM 15, 107, 219, FreeCAD 24181
    let cut = |flag: &str, corners: &[&[f64]]| {
        "#70=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#71,#72);\n".to_string()
            + &block(80, [0.0; 3], [4.0, 0.3, 4.0]).replace("#80=", "#71=")
            + &format!("#72=IFCPOLYGONALBOUNDEDHALFSPACE(#90,.{flag}.,#94,#100);\n")
            + "#90=IFCPLANE(#91);\n#91=IFCAXIS2PLACEMENT3D(#92,#13,$);\n#92=IFCCARTESIANPOINT((7.,8.,3.));\n#94=IFCAXIS2PLACEMENT3D(#95,$,$);\n#95=IFCCARTESIANPOINT((2.,0.,0.));\n"
            + &polyline(100, corners)
    };
    let square: [&[f64]; 5] = [&[-1.0, -1.0], &[1.0, -1.0], &[1.0, 1.0], &[-1.0, 1.0], &[-1.0, -1.0]];
    solid(&cut("F", &square), 4.2, 2.0 * 14.0 + 0.3 * 18.0);
    solid(&cut("T", &square), 3.0, 2.0 * 10.0 + 0.3 * 22.0);
    // Assimp 1481: corners written twice, a side of no length
    let twice: [&[f64]; 8] = [&[-1.0, -1.0], &[-1.0, -1.0], &[1.0, -1.0], &[1.0, 1.0], &[1.0, 1.0], &[0.0, 1.0], &[-1.0, 1.0], &[-1.0, -1.0]];
    solid(&cut("F", &twice), 4.2, 2.0 * 14.0 + 0.3 * 18.0);
}

/// Two plates that differ only in where their holes are: the same volume, area,
/// centre and number of triangles.
#[test]
fn fragments_237_plates_with_holes_at_other_places() {
    let plate = |id: usize, holes: [[f64; 2]; 2]| {
        let mut l = format!("#{id}=IFCEXTRUDEDAREASOLID(#{},#4,#13,0.1);\n#{}=IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,#{},(#{},#{}));\n", id + 1, id + 1, id + 10, id + 20, id + 30);
        l += &polyline(id + 10, &[&[0.0, 0.0], &[1.0, 0.0], &[1.0, 1.0], &[0.0, 1.0], &[0.0, 0.0]]);
        for (i, [x, y]) in holes.into_iter().enumerate() {
            l += &polyline(id + 20 + 10 * i, &[&[x, y], &[x + 0.1, y], &[x + 0.1, y + 0.1], &[x, y + 0.1], &[x, y]]);
        }
        l
    };
    let lines = plate(100, [[0.2, 0.1], [0.7, 0.8]]).replace("#100=", "#70=") + &plate(200, [[0.2, 0.8], [0.7, 0.1]]) + &product("IFCPLATE", 300, 8, &[200]);
    let m = model(&lines);
    let (a, b) = (shape(&m, 60).unwrap().0, shape(&m, 300).unwrap().0);
    close(a.volume(), b.volume(), 1e-12, "volume");
    let at = |m: &Mesh, x: f64, y: f64| m.pos.iter().any(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9);
    assert!(at(&a, 0.2, 0.1) && !at(&a, 0.2, 0.8) && at(&b, 0.2, 0.8) && !at(&b, 0.2, 0.1));
}

// -------------------------------------------------- face sets and their colour

const TETRAHEDRON: &str = "#62=IFCSHAPEREPRESENTATION(#2,'Body','Tessellation',(#70));\n#80=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(0.,0.,1.)),$);\n";

fn tetrahedron(corners: &str) -> String {
    format!("{TETRAHEDRON}#70=IFCTRIANGULATEDFACESET(#80,$,.T.,({corners}),$);\n")
}

/// Neither normals nor an index of its own.
#[test]
fn bimserver_209_ifcplusplus_81_82_180_face_set_with_corners_only() {
    solid(&tetrahedron("(1,3,2),(1,2,4),(1,4,3),(2,3,4)"), 1.0 / 6.0, 1.5 + 0.75f64.sqrt());
}

/// Corners are counted from 1. A file that counts from 0 is wrong: a shape that
/// loses three of its four triangles needs a word.
#[test]
fn bimserver_209_corners_counted_from_zero() {
    let (_, warnings) = shape(&model(&tetrahedron("(0,2,1),(0,1,3),(0,3,2),(1,2,3)")), 60).unwrap();
    assert!(warnings.len() == 1 && warnings[0].starts_with("#70: 3 of 4 faces left out"), "{warnings:?}");
    // the same mistake in a set of polygons, one of them with a hole
    let polygons = tetrahedron("(1,3,2)").replace("#70=IFCTRIANGULATEDFACESET(#80,$,.T.,((1,3,2)),$);", "#70=IFCPOLYGONALFACESET(#80,.F.,(#90,#91),$);")
        + "#90=IFCINDEXEDPOLYGONALFACE((0,1,2,3));\n#91=IFCINDEXEDPOLYGONALFACEWITHVOIDS((1,2,3),((0,1,2)));\n";
    let (_, warnings) = shape(&model(&polygons), 60).unwrap();
    assert!(warnings.len() == 1 && warnings[0].starts_with("#70: 2 of 2 faces drawn without some"), "{warnings:?}");
}

/// Fewer colours than triangles: the shape is there, and the first are right.
#[test]
fn revit_ifc_847_fewer_colours_than_faces() {
    let lines = tetrahedron("(1,3,2),(1,2,4),(1,4,3),(2,3,4)") + "#85=IFCINDEXEDCOLOURMAP(#70,$,#86,(1,1));\n#86=IFCCOLOURRGBLIST(((1.,0.,0.),(0.,0.,1.)));\n";
    let m = model(&lines);
    is_solid(&shape(&m, 60).unwrap().0, 1.0 / 6.0, 1.5 + 0.75f64.sqrt());
    close(painted(&m, 60, RED), 1.0, 1e-9, "red");
}

/// `*` for a transparency that is not given.
#[test]
fn bimserver_812_style_with_a_star_for_its_transparency() {
    let lines = block(70, [0.0; 3], [1.0; 3]) + &style(200, 70, RED).replace("IFCSURFACESTYLESHADING(#203,$)", "IFCSURFACESTYLERENDERING(#203,*,$,$,$,$,$,$,.NOTDEFINED.)");
    let m = model(&lines);
    close(painted(&m, 60, RED), 6.0, 1e-9, "red");
    let s = Kernel::new(&m, fine()).shape(60).unwrap().unwrap();
    assert!(s.by_colour().parts.iter().all(|p| p.color.is_some_and(|c| c[3] == 1.0)));
}
