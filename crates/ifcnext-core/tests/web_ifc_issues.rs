//! Cases from the web-ifc issue tracker (ThatOpen/engine_web-ifc), all 653
//! issues of 2021 to 2026 read on 2026-12-26. Here is the geometry; text,
//! numbers, properties and edits are in `ifcnext-cli/tests/web_ifc_issues.rs`.
//!
//! A test is named after its issues. The models are written by hand from what
//! the issue describes, and the expected values are worked out by hand: most
//! files of the issues are private or have no licence.
//!
//! A test with `#[ignore = "known bug: ..."]` describes the right result and
//! fails today. Remove the line in the change that fixes the bug. To see them:
//!
//! ```text
//! cargo test -p ifcnext-core --test web_ifc_issues -- --ignored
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

// --------------------------------------------------------- pieces of a file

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

/// Placement `#id` at `at`, relative to `#parent`, with x axis `x`. Takes 4 numbers.
fn placed(id: usize, parent: &str, at: [f64; 3], x: [f64; 3]) -> String {
    let [a, b, c] = at;
    let [u, v, w] = x;
    format!(
        "#{id}=IFCLOCALPLACEMENT({parent},#{});\n#{}=IFCAXIS2PLACEMENT3D(#{},#13,#{});\n#{}=IFCCARTESIANPOINT(({a:?},{b:?},{c:?}));\n#{}=IFCDIRECTION(({u:?},{v:?},{w:?}));\n",
        id + 1,
        id + 1,
        id + 2,
        id + 3,
        id + 2,
        id + 3
    )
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

/// Shell `#id` of class `class` (`IFCCLOSEDSHELL`, `IFCOPENSHELL`): `faces` are
/// loops of numbers of `points`, the first loop of a face its outline.
fn shell(class: &str, id: usize, points: &[[f64; 3]], faces: &[Vec<Vec<usize>>]) -> String {
    let mut next = id + 1 + points.len();
    let (mut lines, mut all) = (String::new(), Vec::new());
    for (i, [x, y, z]) in points.iter().enumerate() {
        writeln!(lines, "#{}=IFCCARTESIANPOINT(({x:?},{y:?},{z:?}));", id + 1 + i).unwrap();
    }
    for face in faces {
        let mut bounds = Vec::new();
        for (i, corners) in face.iter().enumerate() {
            writeln!(lines, "#{next}=IFCPOLYLOOP(({}));", list(corners.iter().map(|c| id + 1 + c))).unwrap();
            writeln!(lines, "#{}={}(#{next},.T.);", next + 1, if i == 0 { "IFCFACEOUTERBOUND" } else { "IFCFACEBOUND" }).unwrap();
            bounds.push(next + 1);
            next += 2;
        }
        writeln!(lines, "#{next}=IFCFACE(({}));", list(bounds)).unwrap();
        all.push(next);
        next += 1;
    }
    format!("#{id}={class}(({}));\n{lines}", list(all))
}

/// Brep `#id`: `outline` from height `z0` to `z1`, with vertical shafts `holes`.
/// All loops run counter-clockwise.
fn prism(id: usize, outline: &[[f64; 2]], holes: &[Vec<[f64; 2]>], z0: f64, z1: f64) -> String {
    let (mut points, mut faces) = (Vec::new(), Vec::new());
    let (mut bottom, mut top) = (Vec::new(), Vec::new());
    for (h, ring) in std::iter::once(outline).chain(holes.iter().map(Vec::as_slice)).enumerate() {
        let (first, n) = (points.len(), ring.len());
        for z in [z0, z1] {
            points.extend(ring.iter().map(|p| [p[0], p[1], z]));
        }
        let up: Vec<usize> = (first + n..first + 2 * n).collect();
        let down: Vec<usize> = (first..first + n).rev().collect();
        let turn = |mut v: Vec<usize>| {
            if h > 0 {
                v.reverse();
            }
            v
        };
        for i in 0..n {
            let j = (i + 1) % n;
            faces.push(vec![turn(vec![first + i, first + j, first + n + j, first + n + i])]);
        }
        bottom.push(turn(down));
        top.push(turn(up));
    }
    faces.push(bottom);
    faces.push(top);
    format!("#{id}=IFCFACETEDBREP(#{});\n", id + 1) + &shell("IFCCLOSEDSHELL", id + 1, &points, &faces)
}

fn rect(x: f64, y: f64, dx: f64, dy: f64) -> Vec<[f64; 2]> {
    vec![[x, y], [x + dx, y], [x + dx, y + dy], [x, y + dy]]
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

/// Material `#id` with a colour, given to `object`. Takes 9 numbers.
fn material(id: usize, object: usize, rgb: [f64; 3]) -> String {
    style(id + 1, 0, rgb).replace("(#0,", "($,")
        + &format!(
            "#{id}=IFCMATERIAL('M',$,$);\n#{}=IFCSTYLEDREPRESENTATION(#2,'Style','Material',(#{}));\n#{}=IFCMATERIALDEFINITIONREPRESENTATION($,$,(#{}),#{id});\n#{}=IFCRELASSOCIATESMATERIAL('{:022}',$,$,$,(#{object}),#{id});\n",
            id + 5,
            id + 1,
            id + 6,
            id + 5,
            id + 7,
            id + 7
        )
}

const RED: [f64; 3] = [1.0, 0.0, 0.0];
const BLUE: [f64; 3] = [0.0, 0.0, 1.0];

/// How much area of product `id` is drawn in `rgb`.
fn painted(m: &Model, id: u64, rgb: [f64; 3]) -> f64 {
    let s = Kernel::new(m, fine()).shape(id).unwrap().unwrap();
    let s = s.by_colour();
    let same = |c: [f32; 4]| c[..3].iter().zip(rgb).all(|(a, b)| (f64::from(*a) - b).abs() < 1e-3);
    s.parts.iter().filter(|p| p.color.is_some_and(same)).map(|p| p.mesh.area()).sum()
}

/// One test for each `name => check` line.
macro_rules! cases {
    ($($(#[$attr:meta])* $name:ident => $check:expr;)*) => {
        $($(#[$attr])* #[test] fn $name() { $check })*
    };
}

// ----------------------------------------------- profiles and simple solids

/// The profile of `lines`, #71, pulled up by `h`.
fn pull(h: f64, lines: &str) -> String {
    pulled(70, 71, h) + lines
}

/// Points around a circle.
fn ring(n: usize, r: f64, x: f64, y: f64) -> Vec<[f64; 2]> {
    (0..n).map(|i| 2.0 * PI * i as f64 / n as f64).map(|a| [x + r * a.cos(), y + r * a.sin()]).collect()
}

cases! {
    issues_44_760_composite_profile => solid(&pull(2.0, "#71=IFCCOMPOSITEPROFILEDEF(.AREA.,$,(#72,#73),$);\n#72=IFCRECTANGLEPROFILEDEF(.AREA.,$,#9,1.,1.);\n#73=IFCRECTANGLEPROFILEDEF(.AREA.,$,#74,1.,1.);\n#74=IFCAXIS2PLACEMENT2D(#75,$);\n#75=IFCCARTESIANPOINT((3.,0.));\n"), 4.0, 20.0);
    issue_2139_hollow_rectangle => solid(&pull(4.0, "#71=IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,$,#9,4.,3.,0.5,$,$);\n"), 24.0, 12.0 + 24.0 * 4.0);
    issue_2141_flange_of_a_t_profile => solid(&pull(4.0, "#71=IFCTSHAPEPROFILEDEF(.AREA.,$,#9,4.,3.,0.5,1.,$,$,$,$,$);\n"), 18.0, 9.0 + 14.0 * 4.0);
    issue_2090_circle_hollow_profile => solid(&pull(2.0, "#71=IFCCIRCLEHOLLOWPROFILEDEF(.AREA.,$,#9,1.,0.25);\n"), 0.875 * PI, 0.875 * PI + 7.0 * PI);
    issues_102_280_i_profile => solid(&pull(3.0, "#71=IFCISHAPEPROFILEDEF(.AREA.,$,#9,0.2,0.4,0.01,0.02,$,$,$);\n"), 3.0 * 0.0116, 2.0 * 0.0116 + 3.0 * 1.58);
    issues_18_765_966_u_z_and_c_profiles => {
        solid(&pull(1.0, "#71=IFCUSHAPEPROFILEDEF(.AREA.,$,#9,0.4,0.2,0.01,0.02,$,$,$);\n"), 0.0116, 2.0 * 0.0116 + 1.58);
        solid(&pull(1.0, "#71=IFCZSHAPEPROFILEDEF(.AREA.,$,#9,0.4,0.2,0.01,0.02,$,$);\n"), 0.0116, 2.0 * 0.0116 + 1.58);
        solid(&pull(1.0, "#71=IFCCSHAPEPROFILEDEF(.AREA.,$,#9,0.4,0.2,0.01,0.05,$);\n"), 0.0086, 2.0 * 0.0086 + 1.74);
    };
    issue_569_tapered_extrusion => solid("#70=IFCEXTRUDEDAREASOLIDTAPERED(#71,#4,#13,3.,#72);\n#71=IFCRECTANGLEPROFILEDEF(.AREA.,$,#9,4.,4.);\n#72=IFCRECTANGLEPROFILEDEF(.AREA.,$,#9,2.,2.);\n", 28.0, 20.0 + 12.0 * 10f64.sqrt());
    // a box with a round top
    issues_379_466_1881_arcs_and_lines_in_one_curve => solid(&pull(1.0, "#71=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#72);\n#72=IFCINDEXEDPOLYCURVE(#73,(IFCLINEINDEX((1,2,3,4)),IFCARCINDEX((4,5,1))),.F.);\n#73=IFCCARTESIANPOINTLIST2D(((-1.,0.),(-1.,-2.),(1.,-2.),(1.,0.),(0.,1.)),$);\n"), 4.0 + PI / 2.0, 8.0 + PI + 6.0 + PI);
    // the same from segments of which some run backwards
    issues_354_1450_arcs_that_run_backwards => solid(&pull(1.0, &("#71=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#72);\n#72=IFCCOMPOSITECURVE((#73,#74),.F.);\n#73=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#80);\n#74=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.F.,#75);\n#75=IFCTRIMMEDCURVE(#76,(IFCPARAMETERVALUE(3.141592653589793)),(IFCPARAMETERVALUE(0.)),.F.,.PARAMETER.);\n#76=IFCCIRCLE(#9,1.);\n".to_string() + &polyline(80, &[&[-1.0, 0.0], &[-1.0, -2.0], &[1.0, -2.0], &[1.0, 0.0]]))), 4.0 + PI / 2.0, 8.0 + PI + 6.0 + PI);
    // corners written twice, and the first one again at the end
    issues_217_231_296_1604_repeated_points => solid(&pull(1.0, &("#71=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#80);\n".to_string() + &polyline(80, &[&[0.0, 0.0], &[0.0, 0.0], &[2.0, 0.0], &[2.0, 0.0], &[2.0, 1.0], &[1.0, 1.0], &[0.0, 1.0], &[0.0, 0.0], &[0.0, 0.0]]))), 2.0, 10.0);
    issue_2098_1995_revolved_pipe_elbow => solid("#70=IFCREVOLVEDAREASOLID(#71,#4,#72,1.5707963267948966);\n#71=IFCCIRCLEHOLLOWPROFILEDEF(.AREA.,$,#9,0.1,0.02);\n#72=IFCAXIS1PLACEMENT(#73,#12);\n#73=IFCCARTESIANPOINT((0.5,0.,0.));\n", 0.0036 * PI * PI / 4.0, 2.0 * 0.0036 * PI + 0.36 * PI * PI / 4.0);
    // a cubic from (0, 0) to (3, 0) with 5.4 m2 below it
    issue_2369_cubic_b_spline_outline => close(mesh(&pull(0.2, &("#71=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#72);\n#72=IFCCOMPOSITECURVE((#73,#74),.F.);\n#73=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#75);\n#74=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#90);\n#75=IFCBSPLINECURVEWITHKNOTS(3,(#81,#82,#83,#84),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);\n#90=IFCPOLYLINE((#84,#81));\n".to_string() + &polyline(80, &[&[0.0, 0.0], &[0.0, 3.0], &[3.0, 3.0], &[3.0, 0.0]])))).volume(), 1.08, 1e-3, "volume");
    issue_2158_block => solid("#70=IFCCSGSOLID(#71);\n#71=IFCBLOCK(#4,2.,3.,4.);\n", 24.0, 52.0);
    issue_2158_cone => solid("#70=IFCCSGSOLID(#71);\n#71=IFCRIGHTCIRCULARCONE(#4,4.,2.);\n", 16.0 * PI / 3.0, 4.0 * PI + 2.0 * PI * 20f64.sqrt());
    issue_2158_pyramid => solid("#70=IFCCSGSOLID(#71);\n#71=IFCRECTANGULARPYRAMID(#4,2.,3.,4.);\n", 8.0, 6.0 + 2.0 * 18.25f64.sqrt() + 3.0 * 17f64.sqrt());
}

/// A pocket of 2 by 2 by 2 in a box of 4 by 4 by 4 cubic metres.
#[test]
fn issue_2158_void_in_a_brep() {
    let corners = |a: f64, b: f64| [[a, a, a], [b, a, a], [b, b, a], [a, b, a], [a, a, b], [b, a, b], [b, b, b], [a, b, b]];
    let faces: Vec<Vec<Vec<usize>>> = [[3, 2, 1, 0], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]].iter().map(|f| vec![f.to_vec()]).collect();
    let lines = "#70=IFCFACETEDBREPWITHVOIDS(#100,(#200));\n".to_string() + &shell("IFCCLOSEDSHELL", 100, &corners(0.0, 4.0), &faces) + &shell("IFCCLOSEDSHELL", 200, &corners(1.0, 3.0), &faces);
    solid(&lines, 56.0, 96.0 + 24.0);
}

/// The sphere stands where its placement says, at any size.
#[test]
fn issues_2167_1014_spheres() {
    let sphere = |r: f64| format!("#70=IFCCSGSOLID(#71);\n#71=IFCSPHERE(#72,{r:?});\n#72=IFCAXIS2PLACEMENT3D(#73,$,$);\n#73=IFCCARTESIANPOINT((10.,20.,30.));\n");
    solid(&sphere(2.0), 32.0 / 3.0 * PI, 16.0 * PI);
    let (lo, hi) = mesh(&sphere(2.0)).bbox().unwrap();
    for (got, want) in [(lo.x, 8.0), (lo.y, 18.0), (lo.z, 28.0), (hi.x, 12.0), (hi.y, 22.0), (hi.z, 32.0)] {
        assert!((got - want).abs() < 1e-3, "{got} instead of {want}");
    }
    // 5 and 10 mm, in a file in millimetres
    for r in [5.0, 10.0] {
        let m = mesh(&(sphere(r) + "#5=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n"));
        close(m.volume(), 4.0 / 3.0 * PI * (r * 1e-3f64).powi(3), 3e-3, "volume");
    }
}

/// The whole of a derived profile is transformed, its hole included.
#[test]
fn issues_2143_432_derived_and_mirrored_profiles() {
    let hollow = "#71=IFCDERIVEDPROFILEDEF(.AREA.,$,#72,#73,$);\n#72=IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,$,#9,4.,4.,1.,$,$);\n#73=IFCCARTESIANTRANSFORMATIONOPERATOR2D($,$,#10,0.5);\n";
    solid(&pull(4.0, hollow), 12.0, 6.0 + 48.0);
    // an L, mirrored: the foot points to -x
    let l = "#71=IFCDERIVEDPROFILEDEF(.AREA.,$,#72,#73,$);\n#72=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#80);\n#73=IFCCARTESIANTRANSFORMATIONOPERATOR2D(#74,#75,#10,1.);\n#74=IFCDIRECTION((-1.,0.));\n#75=IFCDIRECTION((0.,1.));\n".to_string()
        + &polyline(80, &[&[0.0, 0.0], &[3.0, 0.0], &[3.0, 1.0], &[1.0, 1.0], &[1.0, 2.0], &[0.0, 2.0], &[0.0, 0.0]]);
    let m = mesh(&pull(1.0, &l));
    is_solid(&m, 4.0, 8.0 + 10.0);
    assert_eq!(corners(&m), ([-3.0, 0.0, 0.0], [0.0, 2.0, 1.0]));
}

/// A circle has as many sides as asked for, in every shape, and more sides
/// bring it nearer to the circle.
#[test]
fn issues_195_849_2455_sides_of_a_circle() {
    let m = model(&pull(1.0, "#71=IFCCIRCLEPROFILEDEF(.AREA.,$,#9,1.);\n"));
    let mut before = 0.0;
    for n in [6, 12, 33, 128] {
        let k = Kernel::new(&m, Settings { segments: n, chord_tolerance: 0.0, ..Settings::default() });
        let mut s = k.shape(60).unwrap().unwrap().world_mesh(1.0);
        s.weld(1e-9);
        assert_eq!(s.pos.len(), 2 * n, "{n} sides");
        close(s.volume(), n as f64 / 2.0 * (2.0 * PI / n as f64).sin(), 1e-9, "volume");
        assert!(s.volume() > before && s.is_closed());
        before = s.volume();
    }
}

/// Holes are cut at once: no walls run between them.
#[test]
fn issues_5_and_231_profile_with_many_holes() {
    let mut lines = "#71=IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,#80,(".to_string() + &list((0..12).map(|i| 100 + 10 * i)) + "));\n";
    lines += &polyline(80, &[&[0.0, 0.0], &[9.0, 0.0], &[9.0, 7.0], &[0.0, 7.0], &[0.0, 0.0]]);
    for i in 0..12 {
        let (x, y) = ((i % 4) as f64 * 2.0 + 1.0, (i / 4) as f64 * 2.0 + 1.0);
        lines += &polyline(100 + 10 * i, &[&[x, y], &[x + 1.0, y], &[x + 1.0, y + 1.0], &[x, y + 1.0], &[x, y]]);
    }
    solid(&pull(0.5, &lines), 51.0 * 0.5, 102.0 + (32.0 + 48.0) * 0.5);
}

// --------------------------------------------- where things stand, and size

/// Placements of several levels, turned: site, building, storey, wall.
#[test]
fn issues_43_162_408_850_1113_1254_1667_nested_placements() {
    let lines = block(70, [0.0, 0.0, 0.0], [4.0, 1.0, 3.0])
        + "#60=IFCWALL('0000000000000000000060',$,'W',$,$,#130,#61,$,$);\n"
        + &placed(100, "$", [100.0, 200.0, 10.0], [0.0, 1.0, 0.0])
        + &placed(110, "#100", [5.0, 0.0, 0.0], [0.0, 1.0, 0.0])
        + &placed(120, "#110", [0.0, 0.0, 3.0], [1.0, 0.0, 0.0])
        + &placed(130, "#120", [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    // turned by 90 degrees three times: x of the wall is -y of the world
    let m = mesh(&lines);
    assert_eq!(corners(&m), ([99.0, 201.0, 13.0], [100.0, 205.0, 16.0]));
}

/// The building stands upright, z is up, however far away its site is.
#[test]
fn issues_84_96_173_504_857_1100_1973_far_from_the_origin() {
    let lines = block(70, [0.0, 0.0, 0.0], [4.0, 0.3, 3.0]) + "#60=IFCWALL('0000000000000000000060',$,'W',$,$,#100,#61,$,$);\n" + &placed(100, "$", [32_491_395.0, 5_875_855.0, 100.0], [1.0, 0.0, 0.0]);
    let m = mesh(&lines);
    is_solid(&m, 3.6, 2.0 * (12.0 + 1.2 + 0.9));
    assert_eq!(corners(&m), ([32_491_395.0, 5_875_855.0, 100.0], [32_491_399.0, 5_875_855.3, 103.0]));
}

/// Two models of one building, in metres and in millimetres, meet.
#[test]
fn issue_183_models_in_different_units() {
    let metres = mesh(&block(70, [1.0, 2.0, 3.0], [4.0, 5.0, 6.0]));
    let millimetres = mesh(&(block(70, [1e3, 2e3, 3e3], [4e3, 5e3, 6e3]) + "#5=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n"));
    assert_eq!(corners(&metres), corners(&millimetres));
}

/// One shape used twice in a product, each time at another place.
#[test]
fn issues_131_895_mapped_items() {
    let lines = "#62=IFCSHAPEREPRESENTATION(#2,'Body','MappedRepresentation',(#70,#71));
#70=IFCMAPPEDITEM(#72,#73);
#71=IFCMAPPEDITEM(#72,#74);
#72=IFCREPRESENTATIONMAP(#4,#75);
#73=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#7,$,$);
#74=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#76,$,$);
#75=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',(#80));
#76=IFCCARTESIANPOINT((5.,0.,0.));
"
    .to_string()
        + &block(80, [0.0, 0.0, 0.0], [1.0, 1.0, 3.0]);
    let m = mesh(&lines);
    is_solid(&m, 6.0, 28.0);
    assert_eq!(corners(&m), ([0.0, 0.0, 0.0], [6.0, 1.0, 3.0]));
}

/// A fitting that is the mirror of another keeps its outside outside.
#[test]
fn issue_1224_mirrored_mapped_item() {
    let lines = "#70=IFCMAPPEDITEM(#72,#73);
#72=IFCREPRESENTATIONMAP(#4,#75);
#73=IFCCARTESIANTRANSFORMATIONOPERATOR3D(#11,#74,#7,1.,#13);
#74=IFCDIRECTION((0.,-1.,0.));
#75=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',(#80));
"
    .to_string()
        + &block(80, [0.0, 1.0, 0.0], [1.0, 1.0, 3.0]);
    let m = mesh(&lines);
    is_solid(&m, 3.0, 14.0);
    assert_eq!(corners(&m), ([0.0, -2.0, 0.0], [1.0, -1.0, 3.0]));
}

/// The parts of a curtain wall are drawn, in their places.
#[test]
fn issues_408_750_parts_of_a_curtain_wall() {
    let lines = "#60=IFCCURTAINWALL('0000000000000000000060',$,'C',$,$,#100,$,$,$);\n#90=IFCRELAGGREGATES('0000000000000000000090',$,$,$,#60,(#200,#300));\n".to_string()
        + &placed(100, "$", [10.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        + &placed(110, "#100", [2.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        + &product("IFCMEMBER", 200, 110, &[70])
        + &product("IFCPLATE", 300, 100, &[80])
        + &block(70, [0.0, 0.0, 0.0], [0.1, 0.1, 3.0])
        + &block(80, [0.0, 0.0, 0.0], [2.0, 0.02, 3.0]);
    let m = model(&lines);
    let (shapes, failed) = Kernel::new(&m, fine()).shapes();
    let mut drawn: Vec<u64> = shapes.iter().filter(|s| s.triangle_count() > 0).map(|s| s.id).collect();
    drawn.sort_unstable();
    assert_eq!((drawn, failed), (vec![200, 300], vec![]));
    assert_eq!(corners(&shape(&m, 200).unwrap().0).0, [12.0, 0.0, 0.0]);
}

/// Spaces, and openings themselves, have a shape too.
#[test]
fn issues_49_467_596_1226_1462_spaces_and_openings_have_a_shape() {
    let lines = block(70, [0.0, 0.0, 0.0], [4.0, 0.3, 3.0]) + &opening(100, 60, &[80]) + &block(80, [1.0, 0.0, 1.0], [1.0, 0.3, 1.0]) + &product("IFCSPACE", 200, 8, &[90]).replace(",$,$);\n#201", ",.ELEMENT.,.INTERNAL.,$);\n#201") + &block(90, [0.0, 0.3, 0.0], [4.0, 5.0, 2.5]);
    let m = model(&lines);
    assert_eq!(corners(&shape(&m, 100).unwrap().0), ([1.0, 0.0, 1.0], [2.0, 0.3, 2.0]));
    is_solid(&shape(&m, 200).unwrap().0, 50.0, 40.0 + 18.0 * 2.5);
}

/// IFC2X3 files name the shape of a product in an older way, or give a
/// representation a name nobody knows.
#[test]
fn issues_41_364_names_of_representations() {
    let b = block(70, [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
    for line in [
        "#61=IFCPRODUCTREPRESENTATION($,$,(#62));\n",
        "#62=IFCSHAPEREPRESENTATION(#2,$,$,(#70));\n",
        "#62=IFCSHAPEREPRESENTATION(#2,'','',(#70));\n",
        "#62=IFCSHAPEREPRESENTATION(#2,'body','sweptsolid',(#70));\n",
        "#62=IFCSHAPEREPRESENTATION(#2,'Facetation','Brep',(#70));\n",
    ] {
        let m = model_of("IFC2X3", &(b.clone() + line));
        is_solid(&shape(&m, 60).unwrap_or_else(|e| panic!("{line}: {e}")).0, 1.0, 6.0);
    }
}

/// A grid whose axes have no name stops nothing.
#[test]
fn issue_431_grid_without_names() {
    let lines = block(70, [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]) + "#80=IFCGRID('0000000000000000000080',$,$,$,$,#8,$,(#81),(#82),$,$);\n#81=IFCGRIDAXIS($,#90,.T.);\n#82=IFCGRIDAXIS($,#95,.T.);\n" + &polyline(90, &[&[0.0, 0.0], &[5.0, 0.0]]) + &polyline(95, &[&[0.0, 0.0], &[0.0, 5.0]]);
    let (shapes, failed) = Kernel::new(&model(&lines), fine()).shapes();
    assert_eq!((shapes.iter().filter(|s| s.triangle_count() > 0).count(), failed), (1, vec![]));
}

// ------------------------------------------------- openings and booleans

const WALL: [f64; 3] = [4.0, 0.3, 3.0];

/// `body`, a wall of 4 by 0.3 by 3 m unless it says otherwise, less openings.
fn wall(holes: &[usize], rest: &str) -> String {
    let mut lines = rest.to_string();
    if !rest.starts_with("#70=") {
        lines += &block(70, [0.0; 3], WALL);
    }
    lines + &holes.iter().enumerate().map(|(i, h)| opening(1000 + 10 * i, 60, &[*h])).collect::<String>()
}

/// A window, in both schemas; the opening may stick out of the wall.
#[test]
fn issues_63_126_196_299_300_371_398_1057_window_opening() {
    for (y, dy) in [(0.0, 0.3), (-0.5, 1.3)] {
        let lines = wall(&[80], &block(80, [1.0, y, 1.0], [1.0, dy, 1.5]));
        for schema in ["IFC2X3", "IFC4", "IFC4X3_ADD2"] {
            let m = shape(&model_of(schema, &lines), 60).unwrap().0;
            is_solid(&m, 3.15, 2.0 * (12.0 - 1.5) + 0.6 * 7.0 + 0.3 * 5.0);
        }
    }
}

/// Seventeen openings in one wall, in two rows that meet.
#[test]
fn issue_1057_many_openings() {
    let at = |i: usize| [0.5 + (i % 9) as f64, 0.0, if i < 9 { 0.5 } else { 1.5 }];
    let mut lines = block(70, [0.0; 3], [10.0, 0.3, 3.0]);
    let mut ids = Vec::new();
    for i in 0..17 {
        lines += &block(100 + 10 * i, at(i), [0.5, 0.3, 1.0]);
        ids.push(100 + 10 * i);
    }
    // eight openings of 0.5 by 2 and one of 0.5 by 1
    solid(&wall(&ids, &lines), 0.3 * (30.0 - 8.5), 2.0 * 21.5 + 0.3 * (26.0 + 8.0 * 5.0 + 3.0));
}

/// Two windows with a rebate, so that openings of two boxes overlap.
#[test]
fn issue_933_overlapping_openings_of_two_boxes() {
    let lines = block(70, [0.0; 3], [6.0, 0.3, 3.0])
        + &opening(1000, 60, &[80, 84])
        + &opening(1010, 60, &[88, 92])
        + &block(80, [1.0, 0.0, 1.0], [1.0, 0.3, 1.0])
        + &block(84, [0.8, 0.0, 0.8], [1.4, 0.1, 1.4])
        + &block(88, [1.5, 0.0, 1.0], [1.5, 0.3, 1.0])
        + &block(92, [1.3, 0.0, 0.8], [1.9, 0.1, 1.4]);
    // the holes are 2 by 1 m, the rebate is 2.4 by 1.4 m and 0.1 m deep
    solid(&lines, 5.4 - 0.6 - 0.1 * (2.4 * 1.4 - 2.0), 2.0 * (18.0 - 2.0) + 0.3 * 18.0 + 0.1 * 7.6 + 0.2 * 6.0);
}

/// Round holes are round.
#[test]
fn issue_573_round_holes() {
    let lines = wall(&[80, 90], "#70=IFCEXTRUDEDAREASOLID(#71,#4,#13,0.2);\n#71=IFCRECTANGLEPROFILEDEF(.AREA.,$,#9,4.,4.);\n#80=IFCEXTRUDEDAREASOLID(#81,#82,#13,1.);\n#81=IFCCIRCLEPROFILEDEF(.AREA.,$,#9,0.5);\n#82=IFCAXIS2PLACEMENT3D(#83,$,$);\n#83=IFCCARTESIANPOINT((1.,0.,-0.5));\n#90=IFCEXTRUDEDAREASOLID(#91,#92,#13,1.);\n#91=IFCCIRCLEPROFILEDEF(.AREA.,$,#9,0.25);\n#92=IFCAXIS2PLACEMENT3D(#93,$,$);\n#93=IFCCARTESIANPOINT((-1.,0.,-0.5));\n");
    let a = 16.0 - PI * (0.25 + 0.0625);
    solid(&lines, 0.2 * a, 2.0 * a + 0.2 * (16.0 + 1.5 * PI));
}

/// An opening of a whole goes through its parts, which hold the shapes.
#[test]
fn issues_299_1206_2019_opening_of_an_assembly() {
    let lines = "#60=IFCWALL('0000000000000000000060',$,'W',$,$,#8,$,$,$);\n#90=IFCRELAGGREGATES('0000000000000000000090',$,$,$,#60,(#200,#300));\n".to_string()
        + &product("IFCBUILDINGELEMENTPART", 200, 8, &[70])
        + &product("IFCBUILDINGELEMENTPART", 300, 8, &[80])
        + &block(70, [0.0; 3], WALL)
        + &block(80, [0.0, 0.3, 0.0], [4.0, 0.1, 3.0])
        + &opening(1000, 60, &[100])
        + &block(100, [1.0, 0.0, 1.0], [1.0, 0.4, 1.0]);
    let m = model(&lines);
    close(shape(&m, 200).unwrap().0.volume(), 3.3, 1e-6, "first part");
    close(shape(&m, 300).unwrap().0.volume(), 1.1, 1e-6, "second part");
}

/// The opening misses the face of the wall by 0.05 mm: no skin over the window.
/// From 0.1 mm on the skin is drawn, as the file says.
#[test]
fn issue_2269_opening_that_misses_the_face_by_a_hair() {
    solid(&wall(&[80], &block(80, [1.0, 5e-5, 1.0], [1.0, 0.5, 1.5])), 3.15, 26.7);
}

/// Boolean `#70` of `#71` and `#72`.
fn boolean(op: &str) -> String {
    format!("#70=IFCBOOLEANRESULT(.{op}.,#71,#72);\n")
}

/// Half space `#72` above a plane at `at` whose normal is `n`.
fn above(at: [f64; 3], n: [f64; 3]) -> String {
    let [x, y, z] = at;
    let [a, b, c] = n;
    format!("#72=IFCHALFSPACESOLID(#90,.F.);\n#90=IFCPLANE(#91);\n#91=IFCAXIS2PLACEMENT3D(#92,#93,$);\n#92=IFCCARTESIANPOINT(({x:?},{y:?},{z:?}));\n#93=IFCDIRECTION(({a:?},{b:?},{c:?}));\n")
}

cases! {
    // 2 x 3 x 4 and 3 x 3 x 3, which share 2 x 3 x 2
    issue_2156_intersection => solid(&(boolean("INTERSECTION") + &block(80, [0.0; 3], [2.0, 3.0, 4.0]).replace("#80=", "#71=") + &block(84, [0.0, 0.0, 2.0], [3.0, 3.0, 3.0]).replace("#84=", "#72=")), 12.0, 32.0);
    issues_17_191_373_union => solid(&(boolean("UNION") + &block(80, [0.0; 3], [2.0, 3.0, 4.0]).replace("#80=", "#71=") + &block(84, [0.0, 0.0, 2.0], [3.0, 3.0, 3.0]).replace("#84=", "#72=")), 24.0 + 27.0 - 12.0, 52.0 + 54.0 - 32.0);
    issue_240_half_space_at_the_end_of_the_wall => solid(&(boolean("DIFFERENCE") + &block(80, [0.0; 3], WALL).replace("#80=", "#71=") + &above([0.0, 0.0, 3.0], [0.0, 0.0, 1.0])), 3.6, 28.2);
    issue_61_wall_cut_by_a_roof => solid(&(boolean("DIFFERENCE") + &block(80, [0.0; 3], [4.0, 0.3, 4.0]).replace("#80=", "#71=") + &above([0.0, 0.0, 0.0], [-1.0, 0.0, 1.0])), 2.4, 16.0 + 1.2 + 1.2 + 1.2 * 2f64.sqrt());
    // only the half within the polygon is cut
    issue_86_polygonal_half_space => solid(&(boolean("DIFFERENCE") + &block(80, [0.0; 3], [2.0, 1.0, 3.0]).replace("#80=", "#71=") + &above([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]).replace("IFCHALFSPACESOLID(#90,.F.)", "IFCPOLYGONALBOUNDEDHALFSPACE(#90,.F.,#4,#100)") + &polyline(100, &[&[1.0, -1.0], &[3.0, -1.0], &[3.0, 2.0], &[1.0, 2.0], &[1.0, -1.0]])), 5.0, 2.0 * 5.0 + 10.0);
}

/// A track of 0.762 mm sheet, cut at 45 degrees.
#[test]
fn issue_751_thin_sheet_with_a_mitre() {
    let (t, w, h) = (0.762, 50.0, 20.0);
    let outline = polyline(80, &[&[0.0, 0.0], &[w, 0.0], &[w, h], &[w - t, h], &[w - t, t], &[t, t], &[t, h], &[0.0, h], &[0.0, 0.0]]);
    let lines = boolean("DIFFERENCE") + &pulled(71, 73, 1000.0) + "#73=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#80);\n#5=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n" + &outline + &above([0.0, 0.0, 900.0], [0.0, -1.0, 1.0]);
    let area = w * h - (w - 2.0 * t) * (h - t);
    let moment = w * h * h / 2.0 - (w - 2.0 * t) * (h * h - t * t) / 2.0;
    let m = mesh(&lines);
    close(m.volume(), (900.0 * area + moment) * 1e-9, 1e-6, "volume");
    assert!(m.is_closed());
    close(m.bbox().unwrap().1.z, 0.92, 1e-12, "length");
}

/// Beam of 8 cm at 32 million metres from the origin, cut by half spaces that
/// lie in and next to its faces.
#[test]
fn issue_2211_cuts_far_from_the_origin() {
    let lines = "#70=IFCBOOLEANRESULT(.DIFFERENCE.,#73,#72);\n#73=IFCBOOLEANRESULT(.DIFFERENCE.,#71,#110);\n#110=IFCHALFSPACESOLID(#111,.T.);\n#111=IFCPLANE(#4);\n#60=IFCBEAM('0000000000000000000060',$,'B',$,$,#200,#61,$,$);\n".to_string()
        + &block(80, [0.0; 3], [0.08, 0.17, 4.0]).replace("#80=", "#71=")
        + &above([0.0, 0.085, 3.9], [0.0, 0.5, 0.8])
        + &placed(200, "$", [32_491_395.020196516, 5_875_855.635_329_188, 14.25], [0.9378712232116565, 0.1833359884163305, 0.0]);
    let (m, _) = shape(&model(&lines), 60).unwrap();
    let v = m.volume();
    close(v, 0.08 * 0.17 * 3.9, 2e-3, "volume");
    assert!(m.is_closed());
}

fn star(points: usize, x: f64, y: f64) -> (Vec<[f64; 2]>, f64) {
    let n = 2 * points;
    let corners: Vec<[f64; 2]> = (0..n).map(|i| (2.0 * PI * i as f64 / n as f64, if i % 2 == 0 { 3.0 } else { 1.5 })).map(|(a, r)| [x + r * a.cos(), y + r * a.sin()]).collect();
    (corners, n as f64 * 0.5 * 3.0 * 1.5 * (2.0 * PI / n as f64).sin())
}

/// A slab less a brep of 120 corners that is flush with its top and bottom.
#[test]
fn issue_2301_concave_cutter_flush_with_the_slab() {
    let (outline, area) = star(60, 5.0, 5.0);
    let alone = mesh(&prism(70, &outline, &[], 0.0, 0.24));
    close(alone.volume(), 0.24 * area, 1e-9, "cutter");
    assert!(alone.is_closed());
    let m = mesh(&(boolean("DIFFERENCE") + &block(80, [0.0; 3], [10.0, 10.0, 0.24]).replace("#80=", "#71=") + &prism(100, &outline, &[], 0.0, 0.24).replace("#100=", "#72=")));
    close(m.volume(), 0.24 * (100.0 - area), 1e-9, "slab");
    assert!(m.is_closed());
}

/// A plate less a brep that has a shaft with a corner at `x` = `off`; the brep
/// ends at 0. What stays is the plate within the shaft.
fn plate_in_a_shaft(off: f64) {
    let shaft = vec![[off, 1.0], [1.0, 0.5], [1.5, 1.0], [1.0, 1.5]];
    let lines = boolean("DIFFERENCE") + &block(80, [0.0, 0.0, 0.4], [2.0, 2.0, 0.2]).replace("#80=", "#71=") + &prism(100, &rect(0.0, 0.0, 2.0, 2.0), &[shaft], 0.0, 1.0).replace("#100=", "#72=");
    let m = mesh(&lines);
    close(m.volume(), 0.15, 1e-6, "volume");
    assert_eq!(corners(&m), ([0.0, 0.5, 0.4], [1.5, 1.5, 0.6]), "{off}");
}

#[test]
fn issue_2444_hole_that_touches_the_outline() {
    plate_in_a_shaft(0.0);
    plate_in_a_shaft(5e-10);
}

/// The corner is rounded to the other side of the outline, by 0.5 nm.
#[test]
fn issue_2444_hole_that_crosses_the_outline_by_a_rounding() {
    plate_in_a_shaft(-5e-10);
}

/// 53 breps cut out one after the other.
#[test]
fn issues_70_128_139_535_604_2366_long_chain_of_differences() {
    let n = 53;
    let mut lines = block(80, [0.0; 3], [n as f64, 2.0, 1.0]);
    let mut taken = 0.0;
    for i in 0..n {
        let first = if i == 0 { 80 } else { 100 + i - 1 };
        writeln!(lines, "#{}=IFCBOOLEANRESULT(.DIFFERENCE.,#{first},#{});", if i + 1 == n { 70 } else { 100 + i }, 1000 * (i + 1)).unwrap();
        lines += &prism(1000 * (i + 1), &ring(24, 0.4, i as f64 + 0.5, 1.0), &[], 0.5, 1.0);
        taken += 0.5 * 12.0 * 0.16 * (PI / 12.0).sin();
    }
    let m = mesh(&lines);
    close(m.volume(), 2.0 * n as f64 - taken, 1e-9, "volume");
    assert!(m.is_closed());
}

/// A waffle slab of 900 coffers, with a stair opening.
#[test]
fn issue_2097_waffle_slab() {
    let n = 30;
    let l = n as f64;
    let (mut points, mut faces) = (vec![[0.0, 0.0, 0.0], [l, 0.0, 0.0], [l, l, 0.0], [0.0, l, 0.0], [0.0, 0.0, 0.5], [l, 0.0, 0.5], [l, l, 0.5], [0.0, l, 0.5]], Vec::new());
    faces.extend([[4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]].map(|f| vec![f.to_vec()]));
    let mut bottom = vec![vec![3, 2, 1, 0]];
    for c in 0..n * n {
        let (x, y, k) = ((c % n) as f64 + 0.2, (c / n) as f64 + 0.2, points.len());
        for z in [0.0, 0.3] {
            points.extend(rect(x, y, 0.6, 0.6).iter().map(|p| [p[0], p[1], z]));
        }
        bottom.push(vec![k, k + 1, k + 2, k + 3]);
        faces.push(vec![vec![k + 7, k + 6, k + 5, k + 4]]);
        faces.extend((0..4).map(|i| vec![vec![k + (i + 1) % 4, k + i, k + 4 + i, k + 4 + (i + 1) % 4]]));
    }
    faces.push(bottom);
    let lines = "#70=IFCFACETEDBREP(#100000);\n".to_string() + &shell("IFCCLOSEDSHELL", 100_000, &points, &faces);
    let coffers = 900.0 * 0.36 * 0.3;
    close(mesh(&lines).volume(), 450.0 - coffers, 1e-9, "slab");
    let cut = mesh(&(lines + &opening(1000, 60, &[80]) + &block(80, [0.0, 0.0, -1.0], [3.0, 3.0, 2.0])));
    close(cut.volume(), 450.0 - coffers - (4.5 - 9.0 * 0.36 * 0.3), 1e-9, "slab with an opening");
    assert!(cut.is_closed());
}

// ------------------------------------------------------------------ sweeps

/// A bar of 10 cm radius along `directrix` (#71), hollow if `inner` is given.
fn bar(inner: &str, params: &str, directrix: &str) -> String {
    format!("#70=IFCSWEPTDISKSOLID(#71,0.1,{inner},{params});\n{directrix}")
}

/// 1 m, a quarter circle of radius 0.5 m, 1 m: a bar of Revit or Tekla.
const HOOK: &str = "#71=IFCCOMPOSITECURVE((#72,#73,#74),.F.);
#72=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#80);
#73=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#75);
#74=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#85);
#75=IFCTRIMMEDCURVE(#76,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(1.5707963267948966)),.T.,.PARAMETER.);
#76=IFCCIRCLE(#77,0.5);
#77=IFCAXIS2PLACEMENT3D(#78,#13,#79);
#78=IFCCARTESIANPOINT((1.,0.5,0.));
#79=IFCDIRECTION((0.,-1.,0.));
#80=IFCPOLYLINE((#7,#81));
#81=IFCCARTESIANPOINT((1.,0.,0.));
#85=IFCPOLYLINE((#86,#87));
#86=IFCCARTESIANPOINT((1.5,0.5,0.));
#87=IFCCARTESIANPOINT((1.5,1.5,0.));
";

/// Volume and area of a bar of length `l`.
fn bar_of(l: f64) -> (f64, f64) {
    (0.01 * PI * l, 0.02 * PI + 0.2 * PI * l)
}

#[test]
fn issues_88_90_355_2154_pipe_with_an_inside() {
    let quarter = PI / 4.0;
    solid(&bar("0.08", "$,$", HOOK), 0.0036 * PI * (2.0 + quarter), 2.0 * 0.0036 * PI + 0.36 * PI * (2.0 + quarter));
}

#[test]
fn issues_121_445_464_2075_2216_bar_along_a_composite_curve() {
    let whole = bar_of(2.0 + PI / 4.0);
    solid(&bar("$", "$,$", HOOK), whole.0, whole.1);
    // the parameter of a composite curve is the sum of those of its segments
    solid(&bar("$", "0.,3.5707963267948966", HOOK), whole.0, whole.1);
    // in degrees: 1 + 90 + 1
    let degrees = "#6=IFCCONVERSIONBASEDUNIT(#200,.PLANEANGLEUNIT.,'DEGREE',#201);\n#200=IFCDIMENSIONALEXPONENTS(0,0,0,0,0,0,0);\n#201=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.017453292519943295),#202);\n#202=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n";
    solid(&(bar("$", "0.,92.00000000000001", &HOOK.replace("1.5707963267948966", "90.")) + degrees), whole.0, whole.1);
    // half of it: 1 m and 45 degrees
    let half = bar_of(1.0 + PI / 8.0);
    solid(&bar("$", "0.,1.7853981633974483", HOOK), half.0, half.1);
}

/// Bends of reinforcement turn the right way.
#[test]
fn issues_529_773_1029_1568_bend_of_a_bar() {
    let (lo, hi) = corners(&mesh(&bar("$", "$,$", HOOK)));
    assert_eq!(([lo[1], lo[2]], [hi[1], hi[2]]), ([-0.1, -0.1], [1.5, 0.1]));
    assert!((lo[0], (hi[0] * 1e3).round()) == (0.0, 1600.0), "{lo:?} {hi:?}");
}

/// The number of triangles grows with the segments, not with their square.
#[test]
fn issue_995_triangles_of_a_bar() {
    let m = model(&bar("$", "$,$", HOOK));
    let count = |n: usize| Kernel::new(&m, Settings { segments: n, chord_tolerance: 0.0, ..Settings::default() }).shape(60).unwrap().unwrap().triangle_count();
    let (few, many) = (count(16), count(128));
    // 8 times the sides, 8 times the rings in the bend
    assert!(few < 1000 && many < 128 * 2 * (32 + 8), "{few} {many}");
}

/// Directrix of an IfcTrimmedCurve of an IfcLine, by parameter and by point.
#[test]
fn issue_472_trimmed_line() {
    let line = "#71=IFCTRIMMEDCURVE(#72,(IFCPARAMETERVALUE(1.)),(IFCPARAMETERVALUE(3.)),.T.,.PARAMETER.);\n#72=IFCLINE(#7,#73);\n#73=IFCVECTOR(#11,0.5);\n#74=IFCCARTESIANPOINT((0.5,0.,0.));\n#75=IFCCARTESIANPOINT((1.5,0.,0.));\n";
    let (v, a) = bar_of(1.0);
    solid(&bar("$", "$,$", line), v, a);
    solid(&bar("$", "$,$", &line.replace("(IFCPARAMETERVALUE(1.)),(IFCPARAMETERVALUE(3.)),.T.,.PARAMETER.", "(#74),(#75),.T.,.CARTESIAN.")), v, a);
}

const STEP_LINE: &str = "#71=IFCINDEXEDPOLYCURVE(#72,$,$);\n#72=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(1.,0.,0.5)),$);\n";

/// A curve of points in space, which some readers take for the plane only.
#[test]
fn issue_420_indexed_curve_in_space() {
    let m = mesh(&bar("$", "$,$", STEP_LINE));
    close(m.volume(), 0.01 * PI * 1.5, 3e-3, "volume");
    assert!(m.is_closed());
}

/// By the standard a polyline has the parameter 0 at its first point, 1 at its
/// second and so on: from 0.5 to 1.5 is half of each part. But there are files
/// that write 0 to 1 for the whole of a polyline of many parts (the model of
/// issue 171 does), and those are right today.
#[test]
#[ignore = "open question: StartParam and EndParam are not applied to a polyline"]
fn issue_2216_part_of_a_polyline() {
    let line = polyline(71, &[&[0.0, 0.0, 0.0], &[1.0, 0.0, 0.0], &[1.0, 0.0, 0.5]]);
    close(mesh(&bar("$", "0.5,1.5", &line)).volume(), 0.01 * PI * 0.75, 3e-3, "volume");
}

/// Ducts with a profile, along an arc.
#[test]
fn issues_171_512_2247_2248_duct_along_an_arc() {
    let arc = "#71=IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,$,#9,0.4,0.2,0.01,$,$);\n#72=IFCTRIMMEDCURVE(#73,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(1.5707963267948966)),.T.,.PARAMETER.);\n#73=IFCCIRCLE(#4,2.);\n#74=IFCPLANE(#4);\n";
    let section = 0.08 - 0.38 * 0.18;
    for solid_line in [
        "#70=IFCFIXEDREFERENCESWEPTAREASOLID(#71,#4,#72,IFCPARAMETERVALUE(0.),IFCPARAMETERVALUE(1.5707963267948966),#13);\n",
        "#70=IFCFIXEDREFERENCESWEPTAREASOLID(#71,#4,#72,$,$,#13);\n",
        "#70=IFCSURFACECURVESWEPTAREASOLID(#71,#4,#72,IFCPARAMETERVALUE(0.),IFCPARAMETERVALUE(1.5707963267948966),#74);\n",
        "#70=IFCSURFACECURVESWEPTAREASOLID(#71,#4,#72,0.,1.5707963267948966,#74);\n",
    ] {
        let m = mesh(&(arc.to_string() + solid_line));
        close(m.volume(), section * PI, 3e-3, solid_line);
        assert!(m.is_closed(), "{solid_line}");
    }
}

/// 2 by 3 m along 10 m, turned outwards.
#[test]
fn issue_2160_sectioned_solid() {
    solid("#70=IFCSECTIONEDSOLIDHORIZONTAL(#71,(#72,#72),(#73,#74));\n#71=IFCPOLYLINE((#7,#75));\n#75=IFCCARTESIANPOINT((10.,0.,0.));\n#72=IFCRECTANGLEPROFILEDEF(.AREA.,$,#9,2.,3.);\n#73=IFCAXIS2PLACEMENTLINEAR(#76,$,$);\n#74=IFCAXIS2PLACEMENTLINEAR(#77,$,$);\n#76=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE(0.),$,$,$,#71);\n#77=IFCPOINTBYDISTANCEEXPRESSION(IFCLENGTHMEASURE(10.),$,$,$,#71);\n", 60.0, 112.0);
}

/// 1000 m straight in plan; in height +4 %, a crest of 400 m, -4 %.
#[test]
fn issues_878_926_2464_crest_on_a_straight_line() {
    let half = (0..100_000).map(|i| (f64::from(i) + 0.5) * 2e-3).map(|x| (1.0 + (2e-4 * x).powi(2)).sqrt() * 2e-3).sum::<f64>();
    let slope = 300.0 * (1.0 + 0.0016f64).sqrt();
    let lines = format!(
        "#71=IFCGRADIENTCURVE((#80,#81,#82),.F.,#72,$);
#72=IFCCOMPOSITECURVE((#73),.F.);
#73=IFCCURVESEGMENT(.CONTINUOUS.,#9,IFCLENGTHMEASURE(0.),IFCLENGTHMEASURE(1000.),#74);
#74=IFCLINE(#10,#75);
#75=IFCVECTOR(#76,1.);
#76=IFCDIRECTION((1.,0.));
#80=IFCCURVESEGMENT(.CONTINUOUS.,#83,IFCLENGTHMEASURE(0.),IFCLENGTHMEASURE({slope:?}),#74);
#81=IFCCURVESEGMENT(.CONTINUOUS.,#84,IFCLENGTHMEASURE({:?}),IFCLENGTHMEASURE({:?}),#90);
#82=IFCCURVESEGMENT(.CONTINUOUS.,#85,IFCLENGTHMEASURE(0.),IFCLENGTHMEASURE({slope:?}),#74);
#83=IFCAXIS2PLACEMENT2D(#86,#87);
#84=IFCAXIS2PLACEMENT2D(#88,#87);
#85=IFCAXIS2PLACEMENT2D(#89,#91);
#86=IFCCARTESIANPOINT((0.,100.));
#87=IFCDIRECTION((1.,0.04));
#88=IFCCARTESIANPOINT((300.,112.));
#89=IFCCARTESIANPOINT((700.,112.));
#90=IFCPOLYNOMIALCURVE(#9,(0.,1.),(0.,0.,-0.0001),$);
#91=IFCDIRECTION((1.,-0.04));
",
        -half,
        2.0 * half
    );
    let m = mesh(&bar("$", "$,$", &lines));
    for (station, height) in [(0.0, 100.0), (300.0, 112.0), (400.0, 115.0), (500.0, 116.0), (600.0, 115.0), (700.0, 112.0), (1000.0, 100.0)] {
        // the top of the pipe near this station
        let near = m.pos.iter().filter(|p| (p.x - station).abs() < 12.0).map(|p| (p.z - 0.1 - height).abs()).fold(f64::MAX, f64::min);
        assert!(near < 0.02, "station {station}: {near} m off");
    }
    close(m.bbox().unwrap().1.z, 116.1, 1e-5, "highest point");
}

/// A spiral from a radius of 1000 m to one of 500 m, 250 m long.
#[test]
fn issue_2463_spiral_between_two_curves() {
    let mut end = [0.0f64; 2];
    let n = 100_000;
    for i in 0..n {
        let s = (f64::from(i) + 0.5) * 250.0 / f64::from(n);
        let turn = 1e-3 * s + 0.5 * 1e-3 * s * s / 250.0;
        end = [end[0] + turn.cos() * 250.0 / f64::from(n), end[1] + turn.sin() * 250.0 / f64::from(n)];
    }
    let m = mesh(&bar("$", "$,$", "#71=IFCCOMPOSITECURVE((#72),.F.);\n#72=IFCCURVESEGMENT(.CONTINUOUS.,#73,IFCLENGTHMEASURE(250.),IFCLENGTHMEASURE(250.),#74);\n#73=IFCAXIS2PLACEMENT2D(#10,#75);\n#74=IFCCLOTHOID(#9,500.);\n#75=IFCDIRECTION((1.,0.));\n"));
    // the cap at the end is a circle around the end of the curve
    let cap: Vec<_> = m.pos.iter().filter(|p| (p.x - end[0]).hypot(p.y - end[1]) < 0.101).collect();
    let mid = cap.iter().fold([0.0; 2], |c, p| [c[0] + p.x / cap.len() as f64, c[1] + p.y / cap.len() as f64]);
    assert!(cap.len() > 8 && (mid[0] - end[0]).hypot(mid[1] - end[1]) < 1e-3, "{mid:?} instead of {end:?}");
}

// ------------------------------------------------------ faces and surfaces

/// Face sets with faces of any number of corners, and a hole.
#[test]
fn issues_13_1783_polygonal_face_set() {
    solid(
        "#70=IFCPOLYGONALFACESET(#71,.T.,(#80,#81,#82,#83,#84,#85,#86,#87,#88,#89),$);
#71=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(3.,0.,0.),(3.,3.,0.),(0.,3.,0.),(0.,0.,1.),(3.,0.,1.),(3.,3.,1.),(0.,3.,1.),(1.,1.,0.),(2.,1.,0.),(2.,2.,0.),(1.,2.,0.),(1.,1.,1.),(2.,1.,1.),(2.,2.,1.),(1.,2.,1.)),$);
#80=IFCINDEXEDPOLYGONALFACEWITHVOIDS((4,3,2,1),((9,10,11,12)));
#81=IFCINDEXEDPOLYGONALFACEWITHVOIDS((5,6,7,8),((16,15,14,13)));
#82=IFCINDEXEDPOLYGONALFACE((1,2,6,5));
#83=IFCINDEXEDPOLYGONALFACE((2,3,7,6));
#84=IFCINDEXEDPOLYGONALFACE((3,4,8,7));
#85=IFCINDEXEDPOLYGONALFACE((4,1,5,8));
#86=IFCINDEXEDPOLYGONALFACE((10,9,13,14));
#87=IFCINDEXEDPOLYGONALFACE((11,10,14,15));
#88=IFCINDEXEDPOLYGONALFACE((12,11,15,16));
#89=IFCINDEXEDPOLYGONALFACE((9,12,16,13));
",
        8.0,
        16.0 + 12.0 + 4.0,
    );
}

/// Concave faces with many corners: no triangle outside, each edge in two.
#[test]
fn issues_877_938_1028_1677_1922_1932_concave_faces() {
    let (outline, area) = star(60, 0.0, 0.0);
    let hole = ring(24, 1.0, 0.0, 0.0);
    let less = 12.0 * (PI / 12.0).sin();
    let m = mesh(&prism(70, &outline, &[hole], 0.0, 1.0));
    close(m.volume(), area - less, 1e-9, "volume");
    assert!(m.is_closed());
    let mut edges = std::collections::HashMap::new();
    for t in &m.tri {
        for i in 0..3 {
            *edges.entry((t[i], t[(i + 1) % 3])).or_insert(0) += 1;
        }
    }
    assert!(edges.iter().all(|(&(a, b), &n)| n == 1 && edges.get(&(b, a)) == Some(&1)), "an edge is not shared by two triangles");
}

/// Shells whose faces are turned in and out at random come out turned outwards.
#[test]
fn issues_98_346_360_443_455_536_1670_1811_faces_turned_the_wrong_way() {
    let good = prism(70, &rect(0.0, 0.0, 2.0, 1.0), &[], 0.0, 3.0);
    let mut n = 0;
    let mixed: String = good
        .lines()
        .map(|l| {
            n += usize::from(l.contains("IFCFACEOUTERBOUND"));
            let l = if n % 2 == 0 { l.replace(",.T.);", ",.F.);") } else { l.to_string() };
            l + "\n"
        })
        .collect();
    let all: String = good.replace(",.T.);", ",.F.);");
    for lines in [good, mixed, all] {
        is_solid(&mesh(&lines), 6.0, 22.0);
    }
}

/// Faces whose bounds are all plain IfcFaceBound, and a face without an area.
#[test]
fn issues_402_1326_1402_odd_faces() {
    let lines = prism(70, &rect(0.0, 0.0, 3.0, 3.0), &[rect(1.0, 1.0, 1.0, 1.0)], 0.0, 1.0);
    is_solid(&mesh(&lines.replace("IFCFACEOUTERBOUND", "IFCFACEBOUND")), 8.0, 32.0);
    // the face runs along an edge and back
    let flat = lines.replacen("IFCCLOSEDSHELL((", "IFCCLOSEDSHELL((#900,", 1) + "#900=IFCFACE((#901));\n#901=IFCFACEOUTERBOUND(#902,.T.);\n#902=IFCPOLYLOOP((#72,#73,#72));\n";
    let m = mesh(&flat);
    close(m.volume(), 8.0, 1e-9, "volume");
}

/// Flat patches: a face of a shell on a B-spline surface, on a trimmed
/// circle, a plane with a hole, and a surface of revolution.
#[test]
fn issues_172_192_208_369_1666_2083_2165_surfaces() {
    let grid = "#80=IFCBSPLINESURFACEWITHKNOTS(1,1,((#81,#82),(#83,#84)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);\n#81=IFCCARTESIANPOINT((0.,0.,0.));\n#82=IFCCARTESIANPOINT((0.,4.,0.));\n#83=IFCCARTESIANPOINT((4.,0.,0.));\n#84=IFCCARTESIANPOINT((4.,4.,0.));\n";
    surface(&(grid.replace("#80=", "#70=")), 16.0);
    surface(&("#70=IFCSHELLBASEDSURFACEMODEL((#71));\n#71=IFCOPENSHELL((#72));\n#72=IFCFACESURFACE((#73),#80,.T.);\n#73=IFCFACEOUTERBOUND(#74,.T.);\n#74=IFCPOLYLOOP((#81,#83,#84,#82));\n".to_string() + grid), 16.0);
    let half_disc = |sense: &str| format!("#70=IFCSHELLBASEDSURFACEMODEL((#71));\n#71=IFCOPENSHELL((#72));\n#72=IFCADVANCEDFACE((#73),#74,{sense});\n#73=IFCFACEOUTERBOUND(#75,.T.);\n#74=IFCPLANE(#4);\n#75=IFCEDGELOOP((#76,#77));\n#76=IFCORIENTEDEDGE(*,*,#78,.T.);\n#77=IFCORIENTEDEDGE(*,*,#79,.T.);\n#78=IFCEDGECURVE(#80,#81,#82,.T.);\n#79=IFCEDGECURVE(#81,#80,#83,.T.);\n#80=IFCVERTEXPOINT(#84);\n#81=IFCVERTEXPOINT(#85);\n#82=IFCPOLYLINE((#84,#85));\n#83=IFCTRIMMEDCURVE(#86,(#85),(#84),.T.,.CARTESIAN.);\n#84=IFCCARTESIANPOINT((-1.,0.,0.));\n#85=IFCCARTESIANPOINT((1.,0.,0.));\n#86=IFCCIRCLE(#4,1.);\n");
    surface(&half_disc(".T."), PI / 2.0);
    surface("#70=IFCCURVEBOUNDEDPLANE(#71,#80,(#90));\n#71=IFCPLANE(#4);\n#80=IFCPOLYLINE((#81,#82,#83,#84,#81));\n#81=IFCCARTESIANPOINT((0.,0.));\n#82=IFCCARTESIANPOINT((4.,0.));\n#83=IFCCARTESIANPOINT((4.,3.));\n#84=IFCCARTESIANPOINT((0.,3.));\n#90=IFCPOLYLINE((#91,#92,#93,#94,#91));\n#91=IFCCARTESIANPOINT((1.,1.));\n#92=IFCCARTESIANPOINT((2.,1.));\n#93=IFCCARTESIANPOINT((2.,2.));\n#94=IFCCARTESIANPOINT((1.,2.));\n", 11.0);
    surface(&("#70=IFCSURFACEOFREVOLUTION(#71,#4,#72);\n#71=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#80);\n#72=IFCAXIS1PLACEMENT(#7,#12);\n".to_string() + &polyline(80, &[&[1.0, 0.0], &[1.0, 2.0]])), 4.0 * PI);
}

/// SameSense .F. turns a face to the other side of its surface.
#[test]
fn issue_1703_same_sense() {
    let face = |sense: &str, loop_: &str| format!("#70=IFCSHELLBASEDSURFACEMODEL((#71));\n#71=IFCOPENSHELL((#72));\n#72=IFCFACESURFACE((#73),#74,{sense});\n#73=IFCFACEOUTERBOUND(#75,.T.);\n#74=IFCPLANE(#4);\n#75=IFCPOLYLOOP(({loop_}));\n#81=IFCCARTESIANPOINT((0.,0.,0.));\n#82=IFCCARTESIANPOINT((1.,0.,0.));\n#83=IFCCARTESIANPOINT((1.,1.,0.));\n");
    for (sense, corners, up) in [(".T.", "#81,#82,#83", 1.0), (".F.", "#83,#82,#81", -1.0)] {
        let m = mesh(&face(sense, corners));
        let z: f64 = m.tri.iter().map(|t| m.tri_normal(t).z.signum()).sum();
        assert_eq!(z, up * m.tri.len() as f64, "{sense}");
    }
}

/// A quarter of a cylinder as a rational B-spline: exact at its ends, true
/// to the arc, and not of thousands of triangles.
#[test]
fn issues_125_520_2376_2395_rational_b_spline_surface() {
    let w = 0.5f64.sqrt();
    let lines = format!("#70=IFCRATIONALBSPLINESURFACEWITHKNOTS(2,1,((#81,#82),(#83,#84),(#85,#86)),.CYLINDRICAL_SURF.,.F.,.F.,.F.,(3,3),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.,((1.,1.),({w:?},{w:?}),(1.,1.)));\n#81=IFCCARTESIANPOINT((1.,0.,0.));\n#82=IFCCARTESIANPOINT((1.,0.,2.));\n#83=IFCCARTESIANPOINT((1.,1.,0.));\n#84=IFCCARTESIANPOINT((1.,1.,2.));\n#85=IFCCARTESIANPOINT((0.,1.,0.));\n#86=IFCCARTESIANPOINT((0.,1.,2.));\n");
    let m = mesh(&lines);
    close(m.area(), PI, 1e-3, "area");
    assert_eq!(corners(&m), ([0.0, 0.0, 0.0], [1.0, 1.0, 2.0]));
    assert!(m.pos.iter().all(|p| (p.x.hypot(p.y) - 1.0).abs() < 1e-6), "a point is not on the cylinder");
    let s = Kernel::new(&model(&lines), Settings::default()).shape(60).unwrap().unwrap();
    assert!(s.triangle_count() < 500, "{} triangles", s.triangle_count());
}

/// A pipe of 1 m radius and 10 m length on its axis, straight at the bottom and
/// mitred at 45 degrees at the top, as Revit writes handrails: two faces on a
/// cylinder, whose edges have different numbers of points.
const MITRED_PIPE: &str = "#70=IFCADVANCEDBREP(#100);
#100=IFCCLOSEDSHELL((#101,#102,#103,#104));
#110=IFCCYLINDRICALSURFACE(#4,1.);
#111=IFCPLANE(#4);
#120=IFCCARTESIANPOINT((-1.0,0.0,0.0));
#130=IFCVERTEXPOINT(#120);
#121=IFCCARTESIANPOINT((1.0,0.0,0.0));
#131=IFCVERTEXPOINT(#121);
#122=IFCCARTESIANPOINT((-1.0,0.0,10.0));
#132=IFCVERTEXPOINT(#122);
#123=IFCCARTESIANPOINT((1.0,0.0,10.0));
#133=IFCVERTEXPOINT(#123);
#140=IFCAXIS2PLACEMENT3D(#141,$,$);
#141=IFCCARTESIANPOINT((0.,0.,10.0));
#142=IFCCIRCLE(#4,1.);
#143=IFCCIRCLE(#140,1.);
#150=IFCPLANE(#151);
#151=IFCAXIS2PLACEMENT3D(#141,#152,#11);
#152=IFCDIRECTION((0.,1.,1.));
#200=IFCELLIPSE(#201,1.,1.4142135623730951);
#201=IFCAXIS2PLACEMENT3D(#141,#152,#11);
#160=IFCEDGECURVE(#132,#133,#200,.T.);
#161=IFCEDGECURVE(#133,#132,#200,.T.);
#162=IFCEDGECURVE(#130,#131,#142,.T.);
#163=IFCEDGECURVE(#131,#130,#142,.T.);
#164=IFCPOLYLINE((#120,#122));
#165=IFCPOLYLINE((#121,#123));
#166=IFCEDGECURVE(#130,#132,#164,.T.);
#167=IFCEDGECURVE(#131,#133,#165,.T.);
#300=IFCORIENTEDEDGE(*,*,#162,.T.);
#301=IFCORIENTEDEDGE(*,*,#167,.T.);
#302=IFCORIENTEDEDGE(*,*,#160,.F.);
#303=IFCORIENTEDEDGE(*,*,#166,.F.);
#304=IFCEDGELOOP((#300,#301,#302,#303));
#305=IFCFACEOUTERBOUND(#304,.T.);
#101=IFCADVANCEDFACE((#305),#110,.T.);
#306=IFCORIENTEDEDGE(*,*,#163,.T.);
#307=IFCORIENTEDEDGE(*,*,#166,.T.);
#308=IFCORIENTEDEDGE(*,*,#161,.F.);
#309=IFCORIENTEDEDGE(*,*,#167,.F.);
#310=IFCEDGELOOP((#306,#307,#308,#309));
#311=IFCFACEOUTERBOUND(#310,.T.);
#102=IFCADVANCEDFACE((#311),#110,.T.);
#312=IFCORIENTEDEDGE(*,*,#160,.T.);
#313=IFCORIENTEDEDGE(*,*,#161,.T.);
#314=IFCEDGELOOP((#312,#313));
#315=IFCFACEOUTERBOUND(#314,.T.);
#103=IFCADVANCEDFACE((#315),#150,.T.);
#316=IFCORIENTEDEDGE(*,*,#163,.F.);
#317=IFCORIENTEDEDGE(*,*,#162,.F.);
#318=IFCEDGELOOP((#316,#317));
#319=IFCFACEOUTERBOUND(#318,.T.);
#104=IFCADVANCEDFACE((#319),#111,.T.);
";

/// Seen in the file of issue 1695: its rails and bicycle stands lose up to half
/// of their volume.
#[test]
fn issues_1254_1695_pipe_with_a_mitred_end() {
    let m = mesh(MITRED_PIPE);
    assert!(m.is_closed());
    close(m.volume(), 10.0 * PI, 3e-3, "volume");
}

// ----------------------------------------------------------------- colours

/// Through a window and on the result of a boolean, a solid keeps its colour.
#[test]
fn issue_73_colour_of_a_solid_that_is_cut() {
    let window = wall(&[80], &block(80, [1.0, 0.0, 1.0], [1.0, 0.3, 1.0])) + &style(100, 70, RED);
    close(painted(&model(&window), 60, RED), 2.0 * 11.0 + 0.3 * 18.0, 1e-6, "with a window");
    close(painted(&model(&(shortened_wall() + &style(100, 70, RED))), 60, RED), 19.6, 1e-6, "style of the boolean");
}

/// A wall of 3 m, `#71`, cut at 2 m by a boolean, `#70`.
fn shortened_wall() -> String {
    boolean("DIFFERENCE") + &block(80, [0.0; 3], WALL).replace("#80=", "#71=") + &above([0.0, 0.0, 2.0], [0.0, 0.0, 1.0])
}

/// The style is that of the solid which is cut, not of the boolean.
#[test]
fn issue_73_colour_of_the_first_operand() {
    let red = shortened_wall() + &style(100, 71, RED);
    close(painted(&model(&red), 60, RED), 19.6, 1e-6, "red");
    // under two booleans and a CSG solid
    let deeper = red.replace("#70=", "#75=") + "#70=IFCCSGSOLID(#76);\n#76=IFCBOOLEANRESULT(.DIFFERENCE.,#75,#72);\n";
    close(painted(&model(&deeper), 60, RED), 19.6, 1e-6, "red, deeper");
    // a style of the boolean itself wins, and one of what is cut away does not count
    let both = red.clone() + &style(110, 70, BLUE);
    close(painted(&model(&both), 60, BLUE), 19.6, 1e-6, "blue");
    assert_eq!(painted(&model(&(shortened_wall() + &style(100, 72, RED))), 60, RED), 0.0);
}

/// Three layers, one of them red, and a window through all.
#[test]
fn issue_1733_colour_of_one_layer() {
    let lines = "#62=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',(#70,#74,#78));\n".to_string()
        + &block(70, [0.0; 3], [4.0, 0.1, 3.0])
        + &block(74, [0.0, 0.1, 0.0], [4.0, 0.1, 3.0])
        + &block(78, [0.0, 0.2, 0.0], [4.0, 0.1, 3.0])
        + &style(100, 74, RED)
        + &opening(1000, 60, &[90])
        + &block(90, [1.0, 0.0, 1.0], [1.0, 0.3, 1.0]);
    // the layer less the window
    close(painted(&model(&lines), 60, RED), 22.0 + 0.1 * 18.0, 1e-6, "red");
}

/// The colour of the material counts where the shape has none.
#[test]
fn issues_253_722_983_1793_1833_colour_of_the_material() {
    let b = block(70, [0.0; 3], [1.0, 1.0, 1.0]);
    let by_material = |of: usize| b.clone() + &material(200, of, RED);
    close(painted(&model(&by_material(60)), 60, RED), 6.0, 1e-6, "material of the wall");
    close(painted(&model_of("IFC4", &by_material(60)), 60, RED), 6.0, 1e-6, "in IFC4");
    // as a layer
    let layers = by_material(60).replace("(#60),#200)", "(#60),#300)") + "#300=IFCMATERIALLAYERSETUSAGE(#301,.AXIS2.,.POSITIVE.,0.,$);\n#301=IFCMATERIALLAYERSET((#302),$,$);\n#302=IFCMATERIALLAYER(#200,1.,$,$,$,$,$);\n";
    close(painted(&model(&layers), 60, RED), 6.0, 1e-6, "material of a layer");
    // a style of the shape wins
    let both = by_material(60) + &style(100, 70, BLUE);
    assert_eq!((painted(&model(&both), 60, RED), painted(&model(&both), 60, BLUE).round()), (0.0, 6.0));
}

#[test]
fn issue_2235_colour_of_the_material_of_the_type() {
    let lines = block(70, [0.0; 3], [1.0, 1.0, 1.0]) + "#400=IFCBUILDINGELEMENTPROXYTYPE('0000000000000000000400',$,'T',$,$,$,$,$,$,.NOTDEFINED.);\n#401=IFCRELDEFINESBYTYPE('0000000000000000000401',$,$,$,(#60),#400);\n" + &material(200, 400, RED);
    close(painted(&model(&lines), 60, RED), 6.0, 1e-6, "red");
}

/// The styled item names the shell, not the model of the shell.
#[test]
fn issue_1004_colour_of_a_shell() {
    let square = shell("IFCOPENSHELL", 100, &[[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]], &[vec![vec![0, 1, 2, 3]]]);
    let lines = "#70=IFCSHELLBASEDSURFACEMODEL((#100));\n".to_string() + &square + &style(300, 100, RED);
    close(painted(&model(&lines), 60, RED), 1.0, 1e-6, "red");
    // two shells: each has its own colour, and one without a style that of the model
    let triangle = shell("IFCOPENSHELL", 200, &[[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0]], &[vec![vec![0, 1, 2]]]);
    let two = lines.replace("((#100))", "((#100,#200))") + &triangle;
    for item in [200, 70] {
        let m = model(&(two.clone() + &style(400, item, BLUE)));
        close(painted(&m, 60, RED), 1.0, 1e-6, "red of two");
        close(painted(&m, 60, BLUE), 0.5, 1e-6, "blue of two");
    }
    // a door and a window on a wall, which is split where the door touches its edge: no colour runs over
    let on_the_wall = |[x, y]: [f64; 2], [w, h]: [f64; 2]| vec![[x, y, 0.0], [x + w, y, 0.0], [x + w, y + h, 0.0], [x, y + h, 0.0]];
    let wall = shell("IFCOPENSHELL", 100, &on_the_wall([0.0; 2], [4.0, 2.5]), &[vec![vec![0, 1, 2, 3]]]);
    let corners = [on_the_wall([1.5, 0.0], [0.9, 2.0]), on_the_wall([2.9, 1.0], [0.7, 0.8])].concat();
    let door_and_window = shell("IFCOPENSHELL", 200, &corners, &[vec![vec![0, 1, 2, 3]], vec![vec![4, 5, 6, 7]]]);
    let m = model(&("#70=IFCSHELLBASEDSURFACEMODEL((#100,#200));\n".to_string() + &wall + &door_and_window + &style(300, 100, RED) + &style(400, 200, BLUE)));
    close(painted(&m, 60, RED), 10.0, 1e-6, "wall");
    close(painted(&m, 60, BLUE), 1.8 + 0.56, 1e-6, "door and window");
}

/// IFC4 has a transparency in the plain style too; IFC2X3 wraps styles.
#[test]
fn issues_143_505_516_1796_2229_transparency_and_ifc2x3_styles() {
    let alpha = |schema: &str, lines: &str| {
        let m = model_of(schema, &(block(70, [0.0; 3], [1.0, 1.0, 1.0]) + lines));
        Kernel::new(&m, fine()).shape(60).unwrap().unwrap().parts[0].color.unwrap()
    };
    let red = style(100, 70, RED);
    assert_eq!(alpha("IFC4", &red.replace("#103,$)", "#103,0.6)")), [1.0, 0.0, 0.0, 0.4]);
    assert_eq!(alpha("IFC4", &red.replace("SHADING(#103,$)", "RENDERING(#103,0.6,$,$,$,$,$,$,.NOTDEFINED.)")), [1.0, 0.0, 0.0, 0.4]);
    let old = red.replace("(#101),$)", "(#110),$)").replace("#103,$)", "#103)") + "#110=IFCPRESENTATIONSTYLEASSIGNMENT((#101));\n";
    assert_eq!(alpha("IFC2X3", &old), [1.0, 0.0, 0.0, 1.0]);
}

// ----------------------------------------------- files that are not right

/// References to nothing, in circles and out of range end with a message.
#[test]
fn issues_425_2150_2332_references_that_lead_nowhere() {
    let b = block(70, [0.0; 3], [1.0, 1.0, 1.0]);
    let (m, w) = shape(&model(&(b.clone() + "#8=IFCLOCALPLACEMENT(#14,#4);\n#14=IFCLOCALPLACEMENT(#8,#4);\n")), 60).unwrap();
    close(m.volume(), 1.0, 1e-9, "volume");
    assert!(w.iter().any(|w| w.contains("itself")), "{w:?}");
    let (_, w) = shape(&model(&(b + "#8=IFCLOCALPLACEMENT($,#999);\n")), 60).unwrap();
    assert!(!w.is_empty());
    // a corner that is not in the list of points; an item that is not in the file
    let mesh = "#70=IFCTRIANGULATEDFACESET(#71,$,$,((1,2,9)),$);\n#71=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)),$);\n";
    for lines in [mesh, "#70=IFCMAPPEDITEM(#999,#998);\n", "#61=IFCPRODUCTDEFINITIONSHAPE($,$,(#999));\n"] {
        let got = shape(&model(lines), 60);
        assert!(got.as_ref().is_err() || !got.as_ref().unwrap().1.is_empty(), "{lines}: {got:?}");
    }
}

/// Numbers of entities far above their count need no memory for the gaps.
#[test]
fn issue_920_large_entity_numbers() {
    let far = 4_000_000_000usize;
    let m = model(&(format!("#62=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',(#{far}));\n") + &block(far, [0.0; 3], [1.0, 1.0, 1.0])));
    close(shape(&m, 60).unwrap().0.volume(), 1.0, 1e-9, "volume");
}

/// Lines and points are shapes that this engine does not draw: axes of
/// tracks, structural members, grid axes. They are no failures.
#[test]
fn issues_386_496_533_948_984_curves_and_points() {
    for item in ["#70=IFCINDEXEDPOLYCURVE(#71,$,$);\n#71=IFCCARTESIANPOINTLIST3D(((1779.6,150.,11.7),(1779.6,150.,10.3)),$);\n", "#70=IFCPOLYLINE((#7,#71));\n#71=IFCCARTESIANPOINT((1.,0.,0.));\n", "#70=IFCCARTESIANPOINT((1.,0.,0.));\n"] {
        let m = model(&("#62=IFCSHAPEREPRESENTATION(#2,'Body','Curve3D',(#70));\n".to_string() + item));
        let (_, failed) = Kernel::new(&m, fine()).shapes();
        assert_eq!(failed, vec![], "{item}");
        // beside a solid they leave it as it is, without a warning
        let m = model(&("#62=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',(#70,#80));\n".to_string() + item + &block(80, [0.0; 3], [1.0; 3])));
        let (mesh, warnings) = shape(&m, 60).unwrap();
        close(mesh.volume(), 1.0, 1e-9, "volume");
        assert_eq!(warnings, Vec::<String>::new(), "{item}");
    }
}
