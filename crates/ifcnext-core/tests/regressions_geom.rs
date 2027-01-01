//! Regression tests for geometry-kernel bugs, on small inline IFC files.

use ifcnext_core::export;
use ifcnext_core::geom::{Kernel, Settings, Shape};
use ifcnext_core::mesh::Mesh;
use ifcnext_core::tess;
use ifcnext_core::Model;
use std::f64::consts::PI;
use std::sync::mpsc;
use std::time::Duration;

const HEADER: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPROJECT('1xS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,(#20),#10);
#10=IFCUNITASSIGNMENT((#11,#12));
#11=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#12=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#23=IFCDIRECTION((0.,0.,1.));
#24=IFCDIRECTION((1.,0.,0.));
#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);
#31=IFCLOCALPLACEMENT($,#21);
";

/// Model from the common header plus `data` (entity lines).
fn model(data: &str) -> Model {
    Model::from_bytes(format!("{HEADER}{data}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap()
}

/// Product proxy `#id` with a body made of the item `#item`.
fn proxy(id: u64, item: u64) -> String {
    format!(
        "#{id}=IFCBUILDINGELEMENTPROXY('{:022}',$,'p{id}',$,$,#31,#{},$,$);\n#{}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{}));\n#{}=IFCSHAPEREPRESENTATION(#25,'Body','X',(#{item}));\n",
        id,
        id + 1,
        id + 1,
        id + 2,
        id + 2
    )
}

fn shapes(m: &Model) -> (Kernel<'_>, Vec<Shape>) {
    let k = Kernel::new(m, Settings::default());
    let (s, errors) = k.shapes();
    assert!(errors.is_empty(), "{errors:?}");
    (k, s)
}

fn mesh(k: &Kernel, s: &[Shape], id: u64) -> Mesh {
    let s = s.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("no shape for #{id}"));
    let mut m = s.world_mesh(k.length_unit);
    m.weld(1e-6);
    m
}

fn rect(id: u64, x0: f64, y0: f64, x1: f64, y1: f64) -> String {
    let p = |k: u64, x: f64, y: f64| format!("#{}=IFCCARTESIANPOINT(({x:?},{y:?}));\n", id + k);
    format!(
        "#{id}=IFCPOLYLINE((#{a},#{b},#{c},#{d},#{a}));\n{}{}{}{}",
        p(1, x0, y0),
        p(2, x1, y0),
        p(3, x1, y1),
        p(4, x0, y1),
        a = id + 1,
        b = id + 2,
        c = id + 3,
        d = id + 4
    )
}

/// Slab `outer` with rectangular voids extruded by 1.
fn slab_with_voids(outer: [f64; 4], holes: &[[f64; 4]]) -> String {
    let mut s = proxy(100, 110);
    s += &rect(1000, outer[0], outer[1], outer[2], outer[3]);
    let mut ids = vec![];
    for (i, h) in holes.iter().enumerate() {
        let id = 2000 + 10 * i as u64;
        s += &rect(id, h[0], h[1], h[2], h[3]);
        ids.push(format!("#{id}"));
    }
    s += &format!("#111=IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,#1000,({}));\n", ids.join(","));
    s += "#110=IFCEXTRUDEDAREASOLID(#111,#21,#23,1.);\n";
    s
}

fn check_slab(outer: [f64; 4], holes: &[[f64; 4]]) {
    let m = model(&slab_with_voids(outer, holes));
    let (k, s) = shapes(&m);
    let mesh = mesh(&k, &s, 100);
    let area = |r: &[f64; 4]| (r[2] - r[0]) * (r[3] - r[1]);
    let want = area(&outer) - holes.iter().map(area).sum::<f64>();
    let got = mesh.volume();
    assert!((got - want).abs() < 1e-9 * want, "volume {got}, want {want} for holes {holes:?}");
    assert!(mesh.is_closed(), "open mesh for holes {holes:?}");
}

/// Revit wrote the boundary of a half space with two of its four segments 11 m
/// away: the strip between them hardly touched the wall, whose sloped top was
/// then not cut, without a word.
#[test]
fn a_half_space_with_a_scattered_boundary_cuts_with_its_plane() {
    // a 1 x 1 x 3 m block, cut by a slope from 2 m at x = 0 to 3 m at x = 1
    let block = rect(200, 0.0, 0.0, 1.0, 1.0)
        + "#210=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#200);\n#211=IFCEXTRUDEDAREASOLID(#210,#21,#23,3.);\n\
#220=IFCDIRECTION((-1.,0.,1.));\n#221=IFCDIRECTION((1.,0.,1.));\n#222=IFCCARTESIANPOINT((0.,0.,2.));\n\
#223=IFCAXIS2PLACEMENT3D(#222,#220,#221);\n#224=IFCPLANE(#223);\n\
#226=IFCPOLYGONALBOUNDEDHALFSPACE(#224,.F.,#21,#240);\n#227=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#211,#226);\n";
    // the boundary: a square around the block, two opposite sides of it moved by `away`
    let bounded = |away: f64, sides: &[u64]| {
        let corner = |k: u64| [(-1.0, -1.0), (2.0, -1.0), (2.0, 2.0), (-1.0, 2.0)][k as usize % 4];
        let mut s = block.clone() + &proxy(100, 227);
        for k in 0..4 {
            let dx = if k % 2 == 0 { away } else { 0.0 };
            let (p, q) = (corner(k), corner(k + 1));
            let n = 250 + 10 * k;
            s += &format!("#{}=IFCCARTESIANPOINT(({:?},{:?}));\n#{}=IFCCARTESIANPOINT(({:?},{:?}));\n", n, p.0 + dx, p.1, n + 1, q.0 + dx, q.1);
            s += &format!("#{}=IFCPOLYLINE((#{n},#{}));\n#{}=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#{});\n", n + 2, n + 1, n + 3, n + 2);
        }
        let list: Vec<String> = sides.iter().map(|k| format!("#{}", 253 + 10 * k)).collect();
        let m = model(&(s + &format!("#240=IFCCOMPOSITECURVE(({}),.F.);\n", list.join(","))));
        let (_, mut s) = shapes(&m);
        (s[0].solid_volume().unwrap(), std::mem::take(&mut s[0].warnings))
    };
    let (volume, warnings) = bounded(20.0, &[0, 1, 2, 3]);
    assert!((volume - 2.5).abs() < 1e-6, "{volume}");
    assert!(warnings.len() == 1 && warnings[0].contains("#226") && warnings[0].contains("whole plane"), "{warnings:?}");
    // a whole boundary, and one whose last side is left out, bound as before
    for sides in [&[0, 1, 2, 3][..], &[0, 1, 2]] {
        let (volume, warnings) = bounded(0.0, sides);
        assert!((volume - 2.5).abs() < 1e-6 && warnings.is_empty(), "{volume} {warnings:?}");
    }
}

/// Hole bridges ran along another hole's edge / through its vertex and
/// folded the outline (volume 99.667 and an open mesh).
#[test]
fn voids_bridged_past_other_holes() {
    check_slab([0., 0., 10., 10.], &[[4., 2., 5., 3.], [4., 5., 5., 6.], [5., 7., 7., 8.], [1., 5., 3., 7.]]);
}

/// The weld at 0.01 mm moves a point onto a near one: a sliver beside it then has
/// three points on a line and went, which opened a solid that is closed as written.
#[test]
fn details_finer_than_the_weld_do_not_open_a_solid() {
    // a box with a corner at (0.5, 0, 0), and a prism that has a point 4 micrometres from it
    let boxed = [(0.5, 0.0), (0.5, -1.0), (0.7, -1.0), (0.7, 0.0)];
    let prism = [(0.0, 0.0), (0.5, -0.000004), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let (mut points, mut faces) = (vec![], vec![]);
    for (outline, z, caps) in [(&boxed[..], -1.0, vec![[0, 1, 2], [0, 2, 3]]), (&prism[..], 0.0, vec![[0, 1, 2], [0, 2, 3], [0, 3, 4]])] {
        let (first, n) = (points.len() + 1, outline.len());
        points.extend([z, z + 1.0].iter().flat_map(|z| outline.iter().map(move |(x, y)| format!("({x:?},{y:?},{z:?})"))));
        let mut add = |a: usize, b: usize, c: usize| faces.push(format!("({},{},{})", first + a, first + b, first + c));
        for [a, b, c] in caps {
            add(c, b, a);
            add(a + n, b + n, c + n);
        }
        for i in 0..n {
            let j = (i + 1) % n;
            add(i, j, j + n);
            add(i, j + n, i + n);
        }
    }
    let data = format!("#200=IFCCARTESIANPOINTLIST3D(({}));\n#201=IFCTRIANGULATEDFACESET(#200,$,.T.,({}),$);\n", points.join(","), faces.join(","));
    let m = model(&(data + &proxy(100, 201)));
    let (_, s) = shapes(&m);
    assert!(s[0].parts[0].mesh.is_closed());
    let volume = s[0].solid_volume().expect("a closed solid");
    assert!((volume - 1.200002).abs() < 1e-9, "{volume}");
}

/// Randomised grid-aligned rectangular voids (fixed seed): many share lines
/// and vertex coordinates, the hard case for hole bridging.
#[test]
fn random_grid_voids() {
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut rnd = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for _ in 0..5000 {
        let count = 2 + rnd(14) as usize;
        let mut holes: Vec<[f64; 4]> = vec![];
        for _ in 0..count * 8 {
            if holes.len() == count {
                break;
            }
            let (x0, y0) = (1 + rnd(9), 1 + rnd(9));
            let (x1, y1) = (x0 + 1 + rnd(2), y0 + 1);
            let h = [x0 as f64, y0 as f64, x1.min(10) as f64, y1.min(10) as f64];
            if h[2] <= h[0] || h[3] <= h[1] {
                continue;
            }
            // keep a gap of at least one unit between voids
            let apart = |o: &[f64; 4]| h[0] > o[2] || o[0] > h[2] || h[1] > o[3] || o[1] > h[3];
            if holes.iter().all(apart) {
                holes.push(h);
            }
        }
        check_slab([0., 0., 11., 11.], &holes);
    }
}

/// NaN / infinite coordinates must not panic the triangulator.
#[test]
fn triangulate_non_finite_does_not_panic() {
    let outer = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
    let holes = vec![vec![[2., 2.], [f64::NAN, 2.], [4., 4.], [2., 4.]], vec![[6., 6.], [8., 6.], [f64::INFINITY, 8.], [6., 8.]]];
    let _ = tess::triangulate(&outer, &holes);
    let _ = tess::triangulate(&[[0., 0.], [f64::NAN, 0.], [1., 1.], [0., f64::NAN]], &[vec![[0.2, 0.2], [0.4, 0.2], [0.3, f64::NAN]]]);
}

/// IfcAdvancedBrep cylinder (two circular edges, no seam): the side band
/// folded at the seam (volume 4.14 instead of 6.21).
#[test]
fn advanced_brep_cylinder_band() {
    let m = model(&(proxy(100, 110)
        + "#110=IFCADVANCEDBREP(#111);
#111=IFCCLOSEDSHELL((#120,#130,#140));
#150=IFCCARTESIANPOINT((1.,0.,0.));
#151=IFCCARTESIANPOINT((1.,0.,2.));
#152=IFCVERTEXPOINT(#150);
#153=IFCVERTEXPOINT(#151);
#154=IFCCIRCLE(#21,1.);
#155=IFCAXIS2PLACEMENT3D(#156,$,$);
#156=IFCCARTESIANPOINT((0.,0.,2.));
#157=IFCCIRCLE(#155,1.);
#158=IFCEDGECURVE(#152,#152,#154,.T.);
#159=IFCEDGECURVE(#153,#153,#157,.T.);
#121=IFCEDGELOOP((#122));
#122=IFCORIENTEDEDGE(*,*,#158,.F.);
#123=IFCFACEOUTERBOUND(#121,.T.);
#124=IFCPLANE(#21);
#120=IFCADVANCEDFACE((#123),#124,.F.);
#131=IFCEDGELOOP((#132));
#132=IFCORIENTEDEDGE(*,*,#159,.T.);
#133=IFCFACEOUTERBOUND(#131,.T.);
#134=IFCPLANE(#155);
#130=IFCADVANCEDFACE((#133),#134,.T.);
#141=IFCEDGELOOP((#142));
#142=IFCORIENTEDEDGE(*,*,#158,.T.);
#143=IFCFACEOUTERBOUND(#141,.T.);
#144=IFCEDGELOOP((#145));
#145=IFCORIENTEDEDGE(*,*,#159,.F.);
#146=IFCFACEBOUND(#144,.T.);
#147=IFCCYLINDRICALSURFACE(#21,1.);
#140=IFCADVANCEDFACE((#143,#146),#147,.T.);
"));
    let (k, s) = shapes(&m);
    let mesh = mesh(&k, &s, 100);
    let n = 72.0f64; // within 1 mm at a radius of 1 m
    let want = n / 2.0 * (2.0 * PI / n).sin() * 2.0; // polygon area * height
    assert!((mesh.volume() - want).abs() < 0.01 * want, "volume {} want {want}", mesh.volume());
    assert!(mesh.is_closed());
}

/// StartParam / EndParam of IfcSweptDiskSolid on a circle were ignored: a
/// full torus came out instead of a quarter.
#[test]
fn swept_disk_start_end_params() {
    let m = model(&(proxy(100, 110)
        + &proxy(200, 210)
        + "#109=IFCCIRCLE(#21,10.);
#110=IFCSWEPTDISKSOLID(#109,0.5,$,0.,1.5707963);
#208=IFCTRIMMEDCURVE(#109,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(1.5707963)),.T.,.PARAMETER.);
#210=IFCSWEPTDISKSOLID(#208,0.5,$,$,$);
"));
    let (k, s) = shapes(&m);
    let quarter = mesh(&k, &s, 100);
    let reference = mesh(&k, &s, 200);
    let torus = PI * 0.25 * 2.0 * PI * 10.0 / 4.0;
    assert!((quarter.volume() - torus).abs() < 0.03 * torus, "volume {} want ~{torus}", quarter.volume());
    assert!((quarter.volume() - reference.volume()).abs() < 1e-9 * torus, "{} vs trimmed curve {}", quarter.volume(), reference.volume());
    assert!(quarter.is_closed());
    let (lo, hi) = quarter.bbox().unwrap();
    // a quarter in the first quadrant (end discs follow the first / last chord)
    assert!(lo.x > -0.1 && lo.y > -0.1 && hi.x < 10.5 + 1e-6 && hi.y < 10.5 + 1e-6, "{lo:?} {hi:?}");
}

/// StartParam / EndParam of a sweep along a composite curve count the
/// parameters of its segments one after the other: 1 for the line, then the
/// angle of the arc.
#[test]
fn a_part_of_a_composite_curve_is_swept() {
    let curve = "#151=IFCCARTESIANPOINT((5.,-4.,0.));
#152=IFCCARTESIANPOINT((5.,0.,0.));
#153=IFCPOLYLINE((#151,#152));
#154=IFCCIRCLE(#21,5.);
#155=IFCTRIMMEDCURVE(#154,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(1.5707963267949)),.T.,.PARAMETER.);
#156=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#153);
#157=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#155);
#158=IFCCOMPOSITECURVE((#156,#157),.F.);
";
    let length = |params: &str, curve: &str| {
        let m = model(&(proxy(100, 110) + curve + &format!("#110=IFCSWEPTDISKSOLID(#158,0.1,$,{params});\n")));
        let (k, s) = shapes(&m);
        let mesh = mesh(&k, &s, 100);
        assert!(mesh.is_closed(), "{params}");
        mesh.volume() / (PI * 0.01)
    };
    let quarter = 2.5 * PI;
    // a disk is a polygon, a little smaller
    let near = |got: f64, want: f64| assert!(got < want && got > want * 0.97, "{got} want {want}");
    near(length("0.,1.7853981633974", curve), 4.0 + quarter / 2.0);
    near(length("0.5,1.7853981633974", curve), 2.0 + quarter / 2.0);
    near(length("1.7853981633974,$", curve), quarter / 2.0);
    // the whole curve: all of it, beyond it, and as some exporters write it
    for all in ["$,$", "0.,2.5707963267949", "0.,99.", "0.,1.", "5.,3."] {
        near(length(all, curve), 4.0 + quarter);
    }
    // a segment used against its direction, and a line measured by its vector
    let back = curve.replace("(#151,#152)", "(#152,#151)").replace(".T.,#153", ".F.,#153");
    near(length("0.25,1.7853981633974", &back), 3.0 + quarter / 2.0);
    let line = curve.replace("#153=IFCPOLYLINE((#151,#152));", "#170=IFCDIRECTION((0.,1.,0.));\n#171=IFCVECTOR(#170,1.);\n#172=IFCLINE(#151,#171);\n#153=IFCTRIMMEDCURVE(#172,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(4.)),.T.,.PARAMETER.);");
    near(length("1.,4.7853981633974", &line), 3.0 + quarter / 2.0);
}

/// A trimmed circle with a huge parameter (-1e20) looped forever in
/// Conic::arc stepping by 2π.
#[test]
fn huge_trim_parameter_terminates() {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let m = model(&(proxy(100, 110)
            + "#111=IFCCIRCLE(#21,1.);
#112=IFCTRIMMEDCURVE(#111,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(-1.E20)),.T.,.PARAMETER.);
#110=IFCSWEPTDISKSOLID(#112,0.1,$,$,$);
"));
        let k = Kernel::new(&m, Settings::default());
        let _ = k.shapes();
        tx.send(()).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(60)).expect("geometry of a huge trim parameter did not finish");
}

/// export::center transformed only two bbox corners: wrong for rotated
/// placements.
#[test]
fn export_center_uses_all_corners() {
    let m = model(
        "#100=IFCBUILDINGELEMENTPROXY('0000000000000000000100',$,'bar45',$,$,#120,#101,$,$);
#101=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));
#102=IFCSHAPEREPRESENTATION(#25,'Body','CSG',(#110));
#110=IFCBLOCK(#21,10.,1.,1.);
#120=IFCLOCALPLACEMENT($,#121);
#121=IFCAXIS2PLACEMENT3D(#22,#23,#122);
#122=IFCDIRECTION((1.,1.,0.));
#200=IFCBUILDINGELEMENTPROXY('0000000000000000000200',$,'cube',$,$,#220,#201,$,$);
#201=IFCPRODUCTDEFINITIONSHAPE($,$,(#202));
#202=IFCSHAPEREPRESENTATION(#25,'Body','CSG',(#210));
#210=IFCBLOCK(#21,1.,1.,1.);
#220=IFCLOCALPLACEMENT($,#221);
#221=IFCAXIS2PLACEMENT3D(#222,$,$);
#222=IFCCARTESIANPOINT((-5.,-5.,0.));
",
    );
    let (k, s) = shapes(&m);
    let c = export::center(&s, k.length_unit);
    let mut all = Mesh::default();
    for sh in &s {
        all.append(&sh.world_mesh(k.length_unit));
    }
    let (lo, hi) = all.bbox().unwrap();
    let want = (lo + hi) * 0.5;
    assert!((c - want).len() < 1e-9, "center {c:?}, want {want:?}");
}

// ------------------------------------------------- skipped work is reported

#[test]
fn a_difference_with_an_open_operand_says_so() {
    let data = format!(
        "{}#200=IFCBOOLEANRESULT(.DIFFERENCE.,#201,#202);
#201=IFCBLOCK(#21,1.,1.,1.);
#202=IFCSHELLBASEDSURFACEMODEL((#203));
#203=IFCOPENSHELL((#204));
#204=IFCFACE((#205));
#205=IFCFACEOUTERBOUND(#206,.T.);
#206=IFCPOLYLOOP((#207,#208,#209));
#207=IFCCARTESIANPOINT((-1.,-1.,0.5));
#208=IFCCARTESIANPOINT((3.,-1.,0.5));
#209=IFCCARTESIANPOINT((-1.,3.,0.5));
",
        proxy(100, 200)
    );
    let m = model(&data);
    let (k, s) = shapes(&m);
    assert!((mesh(&k, &s, 100).volume() - 1.0).abs() < 1e-9, "the first operand is kept");
    assert_eq!(s[0].warnings, ["#200: operand #202 is not a closed solid; not subtracted"]);
}

#[test]
fn an_end_profile_that_cannot_be_used_is_reported() {
    let common = "#201=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,1.,1.);
#202=IFCCIRCLEPROFILEDEF(.AREA.,$,$,0.2);
#203=IFCAXIS1PLACEMENT(#204,#205);
#204=IFCCARTESIANPOINT((5.,0.,0.));
#205=IFCDIRECTION((0.,1.,0.));
";
    let tapers = [
        ("#200=IFCEXTRUDEDAREASOLIDTAPERED(#201,$,#23,1.,#202);\n", "does not match"),
        ("#200=IFCEXTRUDEDAREASOLIDTAPERED(#201,$,#23,1.,#999);\n", "dangling reference"),
        ("#200=IFCREVOLVEDAREASOLIDTAPERED(#201,$,#203,1.,#202);\n", "does not match"),
        ("#200=IFCREVOLVEDAREASOLIDTAPERED(#201,$,#203,1.,#999);\n", "dangling reference"),
    ];
    for (solid, why) in tapers {
        let m = model(&format!("{}{common}{solid}", proxy(100, 200)));
        let (_, s) = shapes(&m);
        assert!(s[0].triangle_count() > 0);
        assert!(matches!(&s[0].warnings[..], [w] if w.contains("end profile") && w.contains(why)), "{solid}: {:?}", s[0].warnings);
    }
}

// --------------------------------------------- results independent of depth

#[test]
fn a_map_used_deep_in_another_is_still_whole_on_its_own() {
    // product #100 places map 0, which places map 1, ... 20 levels down to a
    // block; product #500 places map 18 directly
    let mut data = format!("{}{}", proxy(100, 1000), proxy(500, 1018));
    data.push_str("#26=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,$,$);\n#40=IFCBLOCK(#21,1.,1.,1.);\n");
    for level in 0..20 {
        let item = if level == 19 { 40 } else { 1001 + level };
        data.push_str(&format!(
            "#{}=IFCMAPPEDITEM(#{},#26);\n#{}=IFCREPRESENTATIONMAP(#21,#{});\n#{}=IFCSHAPEREPRESENTATION(#25,'Body','X',(#{item}));\n",
            1000 + level,
            2000 + level,
            2000 + level,
            3000 + level,
            3000 + level
        ));
    }
    let m = model(&data);
    let k = Kernel::new(&m, Settings::default());
    // the deep product first: what it leaves behind must not harm the other
    let deep = k.shape(100);
    let s = k.shape(500).unwrap().expect("a block two maps down");
    assert_eq!((s.triangle_count(), s.warnings.len()), (12, 0));
    assert!(deep.is_err(), "nested too deep");
}

#[test]
fn long_placement_chains_are_followed_to_the_top() {
    // #1000 is relative to #1001, ... #1199; each moves by 1 along x
    let mut data = String::from("#26=IFCAXIS2PLACEMENT3D(#27,$,$);\n#27=IFCCARTESIANPOINT((1.,0.,0.));\n");
    for id in 1000..1200 {
        let parent = if id == 1199 { "$".to_string() } else { format!("#{}", id + 1) };
        data.push_str(&format!("#{id}=IFCLOCALPLACEMENT({parent},#26);\n"));
    }
    let m = model(&data);
    let k = Kernel::new(&m, Settings::default());
    for id in 1000..1200 {
        assert_eq!(k.object_transform(id).t.x, (1200 - id) as f64, "#{id}");
    }
}

#[test]
fn cyclic_placements_end_with_a_warning() {
    let data = format!(
        "{}#40=IFCBLOCK(#21,1.,1.,1.);\n#1000=IFCLOCALPLACEMENT(#1001,#21);\n#1001=IFCLOCALPLACEMENT(#1002,#21);\n#1002=IFCLOCALPLACEMENT(#1000,#21);\n",
        proxy(100, 40).replace("#31", "#1000")
    );
    let m = model(&data);
    let (_, s) = shapes(&m);
    assert_eq!(s[0].triangle_count(), 12);
    assert!(s[0].warnings.len() == 1 && s[0].warnings[0].contains("placement"), "{:?}", s[0].warnings);
}

// ------------------------------------------------------------------ export

#[test]
fn glb_bounds_stay_valid_json_for_coordinates_beyond_f32() {
    let m = model(&format!("{}#40=IFCBLOCK(#21,1.E39,1.,1.);\n", proxy(100, 40)));
    let (_, s) = shapes(&m);
    let mut glb = Vec::new();
    export::write_glb(&s, &export::ExportOptions::default(), &mut glb).unwrap();
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let json = std::str::from_utf8(&glb[20..20 + json_len]).unwrap();
    assert!(json.contains(r#""max":["#) && !json.contains("inf"), "{json}");
}

#[test]
fn shared_representations_with_huge_ids_keep_their_own_key() {
    // ids that differ only above bit 48, which an instance key cannot hold
    let (a, b) = (3000u64, 3000 + (1u64 << 48));
    let mut data = format!("{}{}", proxy(100, 1000), proxy(500, 1001));
    data.push_str(&format!(
        "#26=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,$,$);
#40=IFCBLOCK(#21,1.,1.,1.);
#41=IFCBLOCK(#21,2.,2.,2.);
#1000=IFCMAPPEDITEM(#2000,#26);
#1001=IFCMAPPEDITEM(#2001,#26);
#2000=IFCREPRESENTATIONMAP(#21,#{a});
#2001=IFCREPRESENTATIONMAP(#21,#{b});
#{a}=IFCSHAPEREPRESENTATION(#25,'Body','X',(#40));
#{b}=IFCSHAPEREPRESENTATION(#25,'Body','X',(#41));
"
    ));
    let m = model(&data);
    let k = Kernel::new(&m, Settings { min_uses_to_share: 1, ..Settings::default() });
    let key = |id: u64| k.shape(id).unwrap().unwrap().parts[0].instance.as_ref().map(|i| i.key);
    assert!(key(100).is_some());
    assert_ne!(key(100), key(500));
}

#[test]
fn a_spline_trimmed_by_a_parameter_and_a_point_uses_its_knots() {
    // a straight spline from x 0 to 10 over the knots 0 to 100, kept from
    // parameter 50 to the point at x 10: 5 long, 2 wide
    let data = format!(
        "{}#200=IFCSURFACECURVESWEPTAREASOLID(#201,$,#202,$,$,$);
#201=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,1.,2.);
#202=IFCTRIMMEDCURVE(#203,(IFCPARAMETERVALUE(50.)),(#205),.T.,.PARAMETER.);
#203=IFCBSPLINECURVEWITHKNOTS(1,(#204,#205),.UNSPECIFIED.,.F.,.F.,(2,2),(0.,100.),.UNSPECIFIED.);
#204=IFCCARTESIANPOINT((0.,0.,0.));
#205=IFCCARTESIANPOINT((10.,0.,0.));
",
        proxy(100, 200)
    );
    let m = model(&data);
    let (k, s) = shapes(&m);
    let volume = mesh(&k, &s, 100).volume();
    assert!((volume - 10.0).abs() < 1e-6, "{volume}");
}

/// Some programs put the 3D bodies in the context "Plan". A plan drawing
/// beside a body in the model context is still not drawn.
#[test]
fn a_body_in_the_plan_context_is_drawn_when_there_is_no_other() {
    let data = "#26=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Plan',3,1.E-05,#21,$);
#40=IFCBLOCK(#21,1.,1.,1.);
#41=IFCBLOCK(#21,2.,2.,2.);
#42=IFCPOLYLINE((#22,#43));
#43=IFCCARTESIANPOINT((1.,0.,0.));
#50=IFCSHAPEREPRESENTATION(#26,'Body','SolidModel',(#40));
#51=IFCSHAPEREPRESENTATION(#25,'Body','SolidModel',(#41));
#52=IFCSHAPEREPRESENTATION(#26,'Body','Curve3D',(#42));
#60=IFCPRODUCTDEFINITIONSHAPE($,$,(#50));
#61=IFCPRODUCTDEFINITIONSHAPE($,$,(#50,#51));
#62=IFCPRODUCTDEFINITIONSHAPE($,$,(#52));
#100=IFCWALL('0000000000000000000100',$,'only in the plan',$,$,#31,#60,$,$);
#101=IFCWALL('0000000000000000000101',$,'in both',$,$,#31,#61,$,$);
#102=IFCWALL('0000000000000000000102',$,'lines',$,$,#31,#62,$,$);
";
    let m = model(data);
    let (k, s) = shapes(&m);
    assert_eq!(s.iter().map(|s| s.id).collect::<Vec<_>>(), [100, 101]);
    assert!((mesh(&k, &s, 100).volume() - 1.0).abs() < 1e-9);
    assert!((mesh(&k, &s, 101).volume() - 8.0).abs() < 1e-9);
}

/// IFClite issue 3256: a cut taken out of an embankment was drawn as a solid
/// in it. A cut that is taken out of nothing is still drawn.
#[test]
fn cuts_taken_out_of_an_element_are_not_drawn() {
    let data = "#40=IFCBLOCK(#21,1.,1.,1.);
#50=IFCSHAPEREPRESENTATION(#25,'Body','SolidModel',(#40));
#60=IFCPRODUCTDEFINITIONSHAPE($,$,(#50));
#100=IFCEARTHWORKSFILL('0000000000000000000100',$,'fill',$,$,#31,#60,$,$);
#101=IFCEARTHWORKSCUT('0000000000000000000101',$,'cut out of it',$,$,#31,#60,$,$);
#102=IFCEARTHWORKSCUT('0000000000000000000102',$,'a pit',$,$,#31,#60,$,$);
#103=IFCVOIDINGFEATURE('0000000000000000000103',$,'notch',$,$,#31,#60,$,$);
#110=IFCRELVOIDSELEMENT('0000000000000000000110',$,$,$,#100,#101);
#111=IFCRELVOIDSELEMENT('0000000000000000000111',$,$,$,#100,#103);
";
    let m = model(data);
    let products = |s: Settings| Kernel::new(&m, s).products();
    assert_eq!(products(Settings::default()), [100, 102]);
    assert_eq!(products(Settings { include: vec!["IfcEarthworksCut".into()], ..Settings::default() }), [101, 102]);
    assert_eq!(products(Settings { exclude: vec![], ..Settings::default() }), [100, 101, 102, 103]);
}

/// Openings are left out by default, also those of the subtype IFC4 has for them.
#[test]
fn standard_case_openings_are_not_drawn() {
    let data = "#40=IFCBLOCK(#21,1.,1.,1.);
#50=IFCSHAPEREPRESENTATION(#25,'Body','SolidModel',(#40));
#60=IFCPRODUCTDEFINITIONSHAPE($,$,(#50));
#100=IFCOPENINGELEMENT('0000000000000000000100',$,'a',$,$,#31,#60,$,.OPENING.);
#101=IFCOPENINGSTANDARDCASE('0000000000000000000101',$,'b',$,$,#31,#60,$,.OPENING.);
#102=IFCSLAB('0000000000000000000102',$,'c',$,$,#31,#60,$,$);
";
    let m = model(data);
    let products = |s: Settings| Kernel::new(&m, s).products();
    assert_eq!(products(Settings::default()), [102]);
    assert_eq!(products(Settings { include: vec!["IfcOpeningStandardCase".into()], ..Settings::default() }), [101]);
    assert_eq!(products(Settings { exclude: vec![], ..Settings::default() }), [100, 101, 102]);
}

/// A long hollow section cut near its end (a Tekla column): the tips of the
/// needles its rounded corners are made of stayed behind the cut.
#[test]
fn no_spikes_stay_behind_a_cut_of_a_long_section() {
    for profile in ["IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,'SHS',#152,0.16,0.16,0.004,0.004,0.008)", "IFCROUNDEDRECTANGLEPROFILEDEF(.AREA.,'R',#152,0.16,0.16,0.008)"] {
        let m = model(
            &(proxy(100, 110)
                + &format!("#150={profile};\n#151=IFCCARTESIANPOINT((0.,0.));\n#152=IFCAXIS2PLACEMENT2D(#151,$);\n")
                + "#153=IFCEXTRUDEDAREASOLID(#150,#21,#23,9.8);
#154=IFCCARTESIANPOINT((0.,0.,0.0205));
#155=IFCAXIS2PLACEMENT3D(#154,#23,#24);
#156=IFCPLANE(#155);
#157=IFCHALFSPACESOLID(#156,.T.);
#110=IFCBOOLEANRESULT(.DIFFERENCE.,#153,#157);
"),
        );
        for segments in [24, 48, 64] {
            let k = Kernel::new(&m, Settings { segments, ..Settings::default() });
            let cut = mesh(&k, &k.shapes().0, 100);
            assert!(cut.is_closed(), "{profile} {segments}");
            let (lo, hi) = cut.bbox().unwrap();
            assert!((lo.z - 0.0205).abs() < 1e-6 && (hi.z - 9.8).abs() < 1e-6, "{profile} {segments}: {} to {}", lo.z, hi.z);
        }
    }
}

/// A half space whose boundary crosses itself, as an exporter wrote it for a
/// curved wall (ISSUE_129_N1540 of web-ifc): the boundary lies beside the
/// wall, but the wall came out far too long and inside out.
#[test]
fn a_boundary_that_crosses_itself_leaves_the_wall_whole() {
    let m = model(
        &(proxy(100, 110)
            + "#150=IFCCARTESIANPOINTLIST2D(((-5.2481,-4.9119),(-4.9054,-4.6994),(-4.5670,-4.4800),(-4.2331,-4.2539),(-3.9037,-4.0212),(-3.5791,-3.7819),(-3.2593,-3.5363),(-2.9444,-3.2843),(-2.6347,-3.0260),(-2.3301,-2.7616),(-2.0309,-2.4912),(-1.7372,-2.2149),(-1.4491,-1.9328),(-1.1666,-1.6449),(-0.8899,-1.3515),(-0.6192,-1.0526),(-0.3544,-0.7484),(-0.0958,-0.4390),(0.1565,-0.1244),(-0.1579,0.1228),(-0.4053,-0.1856),(-0.6588,-0.4889),(-0.9183,-0.7871),(-1.1837,-1.0800),(-1.4549,-1.3676),(-1.7317,-1.6498),(-2.0142,-1.9263),(-2.3021,-2.1972),(-2.5954,-2.4622),(-2.8939,-2.7213),(-3.1975,-2.9745),(-3.5061,-3.2215),(-3.8196,-3.4623),(-4.1378,-3.6968),(-4.4606,-3.9249),(-4.7879,-4.1465),(-5.1196,-4.3616),(-5.4555,-4.5699),(-5.2481,-4.9119)));
#151=IFCINDEXEDPOLYCURVE(#150,$,$);
#152=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#151);
#153=IFCEXTRUDEDAREASOLID(#152,#21,#23,1.9);
#154=IFCCARTESIANPOINT((-5.2493,-4.9127,1.9));
#155=IFCDIRECTION((0.,0.,-1.));
#156=IFCDIRECTION((0.,-1.,0.));
#157=IFCAXIS2PLACEMENT3D(#154,#155,#156);
#158=IFCPLANE(#157);
#159=IFCCARTESIANPOINTLIST2D(((0.0000,0.0000),(-0.1431,0.0000),(11.5379,-7.2820),(11.3448,-7.5856),(11.1462,-7.8856),(10.9422,-8.1819),(10.7329,-8.4745),(10.5183,-8.7633),(10.2984,-9.0481),(10.0734,-9.3288),(9.8434,-9.6054),(9.6083,-9.8778),(9.3684,-10.1459),(9.1236,-10.4096),(8.8741,-10.6688),(8.6199,-10.9234),(8.3611,-11.1733),(8.0978,-11.4185),(7.8302,-11.6589),(7.5581,-11.8944),(7.2819,-12.1249),(6.9711,-12.3742),(-1.4595,-1.6477),(-1.5350,-1.5520),(7.2191,-12.6880),(7.5337,-12.4356),(7.8432,-12.1770),(8.1475,-11.9122),(8.4465,-11.6414),(8.7399,-11.3646),(9.0278,-11.0821),(9.3100,-10.7939),(9.5863,-10.5001),(9.8568,-10.2008),(10.1212,-9.8962),(10.3795,-9.5864),(10.6315,-9.2715),(10.8773,-8.9516),(11.1165,-8.6269),(11.3493,-8.2975),(11.5754,-7.9634),(11.7948,-7.6250),(12.0074,-7.2822),(0.0000,0.0000)));
#160=IFCINDEXEDPOLYCURVE(#159,$,$);
#161=IFCPOLYGONALBOUNDEDHALFSPACE(#158,.T.,#157,#160);
#110=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#153,#161);
"),
    );
    let (k, s) = shapes(&m);
    let wall = mesh(&k, &s, 100);
    assert!((wall.volume() - 5.4620).abs() < 1e-3, "{}", wall.volume());
    assert!(wall.is_closed());
}

/// Round holes in a wall, each overlapping the next, so that they cannot all be cut in
/// one go. Each stays a hole, and where two overlap the wall is
/// not cut twice.
#[test]
fn many_openings_are_cut_together() {
    let mut data = proxy(100, 150)
        + "#150=IFCBLOCK(#21,20.,0.3,3.);
#151=IFCDIRECTION((0.,1.,0.));
#152=IFCCARTESIANPOINT((0.,0.));
#153=IFCAXIS2PLACEMENT2D(#152,$);
#154=IFCCIRCLEPROFILEDEF(.AREA.,$,#153,0.3);
";
    // every 0.5 m, 0.6 m wide: each overlaps the next one
    let at: Vec<f64> = (0..38).map(|i| 0.75 + 0.5 * f64::from(i)).collect();
    for (i, x) in at.iter().enumerate() {
        let n = 1000 + 10 * i;
        data += &format!(
            "#{n}=IFCCARTESIANPOINT(({x:?},-0.1,1.5));
#{}=IFCAXIS2PLACEMENT3D(#{n},#151,#24);
#{}=IFCEXTRUDEDAREASOLID(#154,#{},#23,0.5);
#{}=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#{}));
#{}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{}));
#{}=IFCOPENINGELEMENT('{:022}',$,$,$,$,#31,#{},$,$);
#{}=IFCRELVOIDSELEMENT('{:022}',$,$,$,#100,#{});
",
            n + 1,
            n + 2,
            n + 1,
            n + 3,
            n + 2,
            n + 4,
            n + 3,
            n + 5,
            n + 5,
            n + 4,
            n + 6,
            n + 6,
            n + 5
        );
    }
    let m = model(&data);
    let k = Kernel::new(&m, Settings { segments: 48, ..Settings::default() });
    let wall = mesh(&k, &k.shapes().0, 100);
    // a chain of circles 0.5 m apart: their areas less the lenses two share
    let (r, d): (f64, f64) = (0.3, 0.5);
    let lens = 2.0 * r * r * (d / (2.0 * r)).acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
    let holes = 38.0 * PI * r * r - 37.0 * lens;
    let want = 0.3 * (60.0 - holes);
    assert!((wall.volume() - want).abs() < 2e-3 * want, "{} for {want}", wall.volume());
    assert!(wall.is_closed());
}

/// The area of the triangles of `m`, whichever way they face.
fn covered(m: &Mesh) -> f64 {
    m.tri.iter().map(|t| t.map(|i| m.pos[i as usize])).map(|[a, b, c]| (b - a).cross(c - a).len() / 2.0).sum()
}

#[test]
fn faces_whose_holes_overlap_are_covered_once() {
    let square = |x: f64, y: f64, s: f64| vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]];
    let plate = || square(0.0, 0.0, 10.0);
    // outline, holes, area that is left
    let cases = [
        (plate(), vec![square(2.0, 2.0, 2.0)], 96.0),
        // side by side, corner to corner, on the edge, the same twice, one in the other
        (plate(), vec![square(2.0, 2.0, 2.0), square(4.0, 2.0, 2.0)], 92.0),
        (plate(), vec![square(2.0, 2.0, 2.0), square(4.0, 4.0, 2.0)], 92.0),
        (plate(), vec![square(0.0, 2.0, 2.0)], 96.0),
        (plate(), vec![square(2.0, 2.0, 2.0), square(2.0, 2.0, 2.0)], 96.0),
        (plate(), vec![square(2.0, 2.0, 4.0), square(3.0, 3.0, 1.0)], 84.0),
        // over each other, over the edge, over a corner
        (plate(), vec![square(2.0, 2.0, 2.0), square(3.0, 3.0, 2.0)], 93.0),
        (plate(), vec![square(-1.0, 2.0, 2.0)], 98.0),
        (plate(), vec![square(9.0, 9.0, 2.0), square(1.0, 1.0, 2.0)], 95.0),
        // right across: two parts
        (plate(), vec![vec![[-1.0, 4.0], [11.0, 4.0], [11.0, 6.0], [-1.0, 6.0]]], 80.0),
        // a bow tie, with and without a hole, and one with parts of different size
        (vec![[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]], vec![], 50.0),
        (vec![[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]], vec![square(8.0, 4.0, 1.0)], 49.0),
        (vec![[0.0, 0.0], [8.0, 8.0], [8.0, 0.0], [2.0, 6.0], [0.0, 6.0]], vec![], 30.0),
        // an outline that comes to the hole in it over a bridge
        (vec![[0.0, 0.0], [5.0, 0.0], [5.0, 3.0], [5.0, 5.0], [7.0, 5.0], [7.0, 3.0], [5.0, 3.0], [5.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], vec![square(1.0, 6.0, 2.0)], 92.0),
    ];
    for (nth, (outline, holes, want)) in cases.iter().enumerate() {
        // on a slope, so that the plane is none of the axes'
        let point = |[x, y]: [f64; 2]| format!("({:?},{y:?},{:?})", 0.6 * x, 0.8 * x);
        let mut data = String::new();
        let mut bounds = vec![];
        for (i, ring) in std::iter::once(outline).chain(holes).enumerate() {
            let n = 200 + 100 * i;
            let refs: Vec<String> = (0..ring.len()).map(|k| format!("#{}", n + k)).collect();
            ring.iter().enumerate().for_each(|(k, p)| data += &format!("#{}=IFCCARTESIANPOINT({});\n", n + k, point(*p)));
            data += &format!("#{}=IFCPOLYLOOP(({}));\n", n + 50, refs.join(","));
            data += &format!("#{}={}(#{},.T.);\n", n + 51, if i == 0 { "IFCFACEOUTERBOUND" } else { "IFCFACEBOUND" }, n + 50);
            bounds.push(format!("#{}", n + 51));
        }
        data += &format!("#900=IFCFACE(({}));\n#901=IFCOPENSHELL((#900));\n#902=IFCSHELLBASEDSURFACEMODEL((#901));\n", bounds.join(","));
        // the same as a face set, whose faces are read another way
        let list: Vec<String> = std::iter::once(outline).chain(holes).flatten().map(|p| point(*p)).collect();
        let mut next = 1;
        let mut index = |r: &Vec<[f64; 2]>| {
            let ids: Vec<String> = (next..next + r.len()).map(|i| i.to_string()).collect();
            next += r.len();
            format!("({})", ids.join(","))
        };
        let outer = index(outline);
        let inner: Vec<String> = holes.iter().map(index).collect();
        data += &format!("#910=IFCCARTESIANPOINTLIST3D(({}));\n#912=IFCPOLYGONALFACESET(#910,.F.,(#911),$);\n", list.join(","));
        data += &if inner.is_empty() { format!("#911=IFCINDEXEDPOLYGONALFACE({outer});\n") } else { format!("#911=IFCINDEXEDPOLYGONALFACEWITHVOIDS({outer},({}));\n", inner.join(",")) };
        let m = model(&(data + &proxy(100, 902) + &proxy(110, 912)));
        let k = Kernel::new(&m, Settings::default());
        for id in [100, 110] {
            let got = covered(&mesh(&k, &k.shapes().0, id));
            assert!((got - want).abs() < 1e-6, "case {nth}, #{id}: {got} for {want}");
        }
    }
}

/// A 2 x 3 x 4 box at `x` as an IfcFaceBasedSurfaceModel, the way older Revit
/// versions write ceilings and walls; `turned`: the faces wound the wrong way
/// round. `#id + 90` is the connected face set.
fn box_of_faces(id: u64, x: f64, turned: &[usize]) -> String {
    let mut s = String::new();
    for i in 0..8 {
        let at = |bit: u64, size: f64| if i & bit == 0 { 0.0 } else { size };
        s += &format!("#{}=IFCCARTESIANPOINT(({:?},{:?},{:?}));\n", id + i, x + at(1, 2.0), at(2, 3.0), at(4, 4.0));
    }
    let faces = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    for (k, mut f) in faces.into_iter().enumerate() {
        if turned.contains(&k) {
            f.reverse();
        }
        let n = id + 10 + 3 * k as u64;
        let refs: Vec<String> = f.iter().map(|i| format!("#{}", id + i)).collect();
        s += &format!("#{n}=IFCPOLYLOOP(({}));\n#{}=IFCFACEOUTERBOUND(#{n},.T.);\n#{}=IFCFACE((#{}));\n", refs.join(","), n + 1, n + 2, n + 1);
    }
    let all: Vec<String> = (0..6).map(|k| format!("#{}", id + 12 + 3 * k)).collect();
    s + &format!("#{}=IFCCONNECTEDFACESET(({}));\n", id + 90, all.join(","))
}

/// The faces of a surface model kept the direction the file gave each of them: a
/// closed solid whose faces disagree enclosed no volume.
#[test]
fn a_closed_surface_model_is_a_solid_whatever_way_its_faces_run() {
    let volume = |data: &str| {
        let m = model(data);
        let (_, s) = shapes(&m);
        s[0].solid_volume()
    };
    let one = |turned: &[usize]| volume(&(box_of_faces(200, 0.0, turned) + "#400=IFCFACEBASEDSURFACEMODEL((#290));\n" + &proxy(100, 400)));
    for turned in [&[][..], &[0], &[1, 3], &[0, 1, 2, 3], &[0, 1, 2, 3, 4, 5]] {
        let got = one(turned).unwrap_or_else(|| panic!("no volume with {turned:?} turned"));
        assert!((got - 24.0).abs() < 1e-9, "{got} with {turned:?} turned");
    }
    // two solids in one model, the second inside out: they add up
    let two = box_of_faces(200, 0.0, &[0]) + &box_of_faces(300, 10.0, &[0, 1, 2, 3, 4, 5]) + "#400=IFCFACEBASEDSURFACEMODEL((#290,#390));\n" + &proxy(100, 400);
    assert!((volume(&two).unwrap() - 48.0).abs() < 1e-9, "{:?}", volume(&two));
    // without its top it is a sheet, which has none
    let open = (box_of_faces(200, 0.0, &[0]) + "#400=IFCFACEBASEDSURFACEMODEL((#290));\n" + &proxy(100, 400)).replace("#215,", "");
    assert_eq!(volume(&open), None);
}
