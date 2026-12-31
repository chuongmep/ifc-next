//! Clash tests on small models made of boxes, where every answer is known.

use ifcnext::Model;
use ifcnext_clash::{run, Kind, Report, Test};
use serde_json::json;

/// A box element: type, name, min corner and size in metres, and an optional
/// `Pset_Clash.System` value.
struct B {
    ty: &'static str,
    name: &'static str,
    at: [f64; 3],
    size: [f64; 3],
    system: Option<&'static str>,
}

fn b(ty: &'static str, name: &'static str, at: [f64; 3], size: [f64; 3]) -> B {
    B { ty, name, at, size, system: None }
}

/// An IFC4 file (metres) with one storey holding `boxes`, plus extra lines.
fn ifc(boxes: &[B], extra: &str) -> Model {
    let mut s = String::from(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('P',$,'P',$,$,$,$,(#20),#10);\n#10=IFCUNITASSIGNMENT((#11));\n#11=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);\n#21=IFCAXIS2PLACEMENT3D(#22,$,$);\n#22=IFCCARTESIANPOINT((0.,0.,0.));\n\
#23=IFCDIRECTION((0.,0.,1.));\n#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);\n\
#50=IFCBUILDINGSTOREY('S',$,'Level 1',$,$,#51,$,$,.ELEMENT.,0.);\n#51=IFCLOCALPLACEMENT($,#21);\n#60=IFCRELAGGREGATES('R',$,$,$,#1,(#50));\n",
    );
    let mut ids = vec![];
    for (i, x) in boxes.iter().enumerate() {
        let id = 1000 + i * 20;
        ids.push(format!("#{id}"));
        let [px, py, pz] = x.at;
        let [sx, sy, sz] = x.size;
        s.push_str(&format!(
            "#{id}={ty}('G{i:021}',$,'{name}',$,$,#{p},#{r},$,$);\n\
#{p}=IFCLOCALPLACEMENT(#51,#{a});\n#{a}=IFCAXIS2PLACEMENT3D(#{c},$,$);\n#{c}=IFCCARTESIANPOINT(({px},{py},{pz}));\n\
#{pr}=IFCRECTANGLEPROFILEDEF(.AREA.,$,#{p2},{sx},{sy});\n#{p2}=IFCAXIS2PLACEMENT2D(#{c2},$);\n#{c2}=IFCCARTESIANPOINT(({hx},{hy}));\n\
#{e}=IFCEXTRUDEDAREASOLID(#{pr},#21,#23,{sz});\n#{sr}=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#{e}));\n#{r}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{sr}));\n",
            ty = x.ty,
            name = x.name,
            p = id + 1,
            a = id + 2,
            c = id + 3,
            pr = id + 4,
            p2 = id + 5,
            c2 = id + 6,
            e = id + 7,
            sr = id + 8,
            r = id + 9,
            hx = sx / 2.0,
            hy = sy / 2.0,
            px = f(px),
            py = f(py),
            pz = f(pz),
            sx = f(sx),
            sy = f(sy),
            sz = f(sz),
        ));
        if let Some(sys) = x.system {
            s.push_str(&format!(
                "#{a}=IFCPROPERTYSET('PS{i}',$,'Pset_Clash',$,(#{b}));\n#{b}=IFCPROPERTYSINGLEVALUE('System',$,IFCLABEL('{sys}'),$);\n#{c}=IFCRELDEFINESBYPROPERTIES('RP{i}',$,$,$,(#{id}),#{a});\n",
                a = id + 10,
                b = id + 11,
                c = id + 12
            ));
        }
    }
    s.push_str(&format!("#70=IFCRELCONTAINEDINSPATIALSTRUCTURE('C',$,$,$,({}),#50);\n", ids.join(",")));
    s.push_str(extra);
    s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Model::from_bytes(s.into_bytes()).unwrap()
}

fn f(x: f64) -> String {
    format!("{x:?}")
}

fn test(v: serde_json::Value) -> Test {
    Test::from_json(&v).unwrap()
}

fn names(r: &Report, t: usize) -> Vec<(String, String)> {
    r.tests[t].clashes.iter().map(|c| (r.items[c.a].name.clone(), r.items[c.b].name.clone())).map(|(a, b)| if a <= b { (a, b) } else { (b, a) }).collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.into(), b.into())
    } else {
        (b.into(), a.into())
    }
}

#[test]
fn hard_clash_has_the_depth_of_the_overlap() {
    let m = ifc(
        &[
            b("IFCWALL", "wall", [0., 0., 0.], [4., 0.2, 3.]),
            // a 0.3 x 0.3 duct straight through the wall
            b("IFCDUCTSEGMENT", "duct", [1., -1., 2.], [0.3, 2., 0.3]),
            // a slab the wall stands on: touching only
            b("IFCSLAB", "slab", [-1., -1., -0.25], [6., 3., 0.25]),
        ],
        "",
    );
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard"}))]);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(names(&r, 0), vec![pair("duct", "wall")]);
    let c = &r.tests[0].clashes[0];
    // the overlap is 0.3 wide, 0.2 deep (the wall), 0.3 high: the thinnest side is 0.2
    assert!((c.distance + 0.2).abs() < 1e-6, "{}", c.distance);
    assert!((c.point.x - 1.15).abs() < 1e-6 && (c.point.y - 0.1).abs() < 1e-6 && (c.point.z - 2.15).abs() < 1e-6, "{:?}", c.point);
}

#[test]
fn tolerance_drops_shallow_overlaps() {
    let m = ifc(&[b("IFCBEAM", "beam", [0., 0., 0.], [3., 0.2, 0.4]), b("IFCCOLUMN", "col", [2.99, -0.1, -1.], [0.4, 0.4, 3.])], "");
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard", "tolerance": 0.005})), test(json!({"kind": "hard", "tolerance": 0.02}))]);
    assert_eq!(r.tests[0].clashes.len(), 1);
    assert!((r.tests[0].clashes[0].distance + 0.01).abs() < 1e-6, "{}", r.tests[0].clashes[0].distance);
    assert!(r.tests[1].clashes.is_empty());
}

#[test]
fn element_inside_another_is_a_hard_clash() {
    // a pipe fully inside a column: no faces cross, only the inside test sees it
    let m = ifc(&[b("IFCCOLUMN", "col", [0., 0., 0.], [1., 1., 3.]), b("IFCPIPESEGMENT", "pipe", [0.4, 0.4, 1.], [0.1, 0.1, 1.])], "");
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard"}))]);
    assert_eq!(names(&r, 0), vec![pair("col", "pipe")]);
    assert!((r.tests[0].clashes[0].distance + 0.1).abs() < 1e-6);
}

#[test]
fn clearance_finds_elements_too_close() {
    let m = ifc(&[b("IFCWALL", "wall", [0., 0., 0.], [4., 0.2, 3.]), b("IFCPIPESEGMENT", "pipe", [0., 0.23, 1.], [4., 0.1, 0.1])], "");
    let near = test(json!({"kind": "clearance", "tolerance": 0.05, "a": {"types": "IFCWALL"}, "b": {"types": "IFCPIPE*"}}));
    let far = test(json!({"kind": "clearance", "tolerance": 0.02, "a": {"types": "IFCWALL"}, "b": {"types": "IFCPIPE*"}}));
    let r = run(&[("m", &m)], &[near, far]);
    assert_eq!(r.tests[0].clashes.len(), 1);
    assert!((r.tests[0].clashes[0].distance - 0.03).abs() < 1e-6, "{}", r.tests[0].clashes[0].distance);
    assert!(r.tests[1].clashes.is_empty());
    // the hard test sees nothing
    assert!(run(&[("m", &m)], &[test(json!({"kind": "hard"}))]).tests[0].clashes.is_empty());
}

#[test]
fn duplicates_are_found() {
    let m = ifc(
        &[
            b("IFCCOLUMN", "c1", [0., 0., 0.], [0.4, 0.4, 3.]),
            b("IFCCOLUMN", "c2", [0., 0., 0.], [0.4, 0.4, 3.]),
            b("IFCCOLUMN", "c3", [0., 0., 0.], [0.4, 0.4, 2.]),
        ],
        "",
    );
    let r = run(&[("m", &m)], &[test(json!({"kind": "duplicate"}))]);
    assert_eq!(names(&r, 0), vec![pair("c1", "c2")]);
    assert_eq!(r.tests[0].test.kind, Kind::Duplicate);
}

/// A column whose profile is the polygon `points`, 3 m high, as the lines from #`id` on.
fn polygon_column(id: usize, name: &str, points: &[(f64, f64)]) -> String {
    let mut s = String::new();
    for (i, (x, y)) in points.iter().enumerate() {
        s.push_str(&format!("#{}=IFCCARTESIANPOINT(({x:?},{y:?}));\n", id + 10 + i));
    }
    let refs: Vec<String> = (0..=points.len()).map(|i| format!("#{}", id + 10 + i % points.len())).collect();
    s + &format!(
        "#{id}=IFCCOLUMN('H{id:021}',$,'{name}',$,$,#51,#{r},$,$);\n#{r}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{sr}));\n\
#{sr}=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#{e}));\n#{e}=IFCEXTRUDEDAREASOLID(#{p},#21,#23,3.);\n\
#{p}=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#{l});\n#{l}=IFCPOLYLINE(({}));\n",
        refs.join(","),
        r = id + 1,
        sr = id + 2,
        e = id + 3,
        p = id + 4,
        l = id + 5,
    )
}

/// The same box and volume are not enough: a wedge and its mirror image are two shapes.
#[test]
fn mirrored_shapes_are_no_duplicates() {
    let round = |n: usize| (0..n).map(|i| (i as f64 / n as f64 * std::f64::consts::TAU).sin_cos()).map(|(y, x)| (5.0 + x, y)).collect::<Vec<_>>();
    let extra = [
        polygon_column(5000, "wedge", &[(0., 0.), (2., 0.), (0., 1.)]),
        polygon_column(5100, "wedge again", &[(2., 0.), (0., 1.), (0., 0.)]),
        polygon_column(5200, "mirrored", &[(0., 0.), (2., 0.), (2., 1.)]),
        // the same round column with more segments
        polygon_column(5300, "round", &round(24)),
        polygon_column(5400, "round again", &round(48)),
    ]
    .concat();
    let r = run(&[("m", &ifc(&[], &extra))], &[test(json!({"kind": "duplicate"}))]);
    let mut found = names(&r, 0);
    found.sort();
    assert_eq!(found, vec![pair("round", "round again"), pair("wedge", "wedge again")]);
}

#[test]
fn selections_filter_by_type_and_property() {
    let mut pipes = vec![
        B { system: Some("Sanitary"), ..b("IFCPIPESEGMENT", "p-san", [1., -1., 1.], [0.1, 2., 0.1]) },
        B { system: Some("Heating"), ..b("IFCPIPESEGMENT", "p-heat", [2., -1., 1.], [0.1, 2., 0.1]) },
    ];
    pipes.push(b("IFCWALL", "wall", [0., 0., 0.], [4., 0.2, 3.]));
    let m = ifc(&pipes, "");
    let t = test(json!({"kind": "hard", "a": {"types": ["ifcwall"]}, "b": {"types": "IFCPIPE*", "where": "Pset_Clash.System=Heating"}}));
    let r = run(&[("m", &m)], &[t]);
    assert_eq!(names(&r, 0), vec![pair("p-heat", "wall")]);
    // `a` and `b` select only what they name: the two pipes never meet each other anyway
    assert_eq!(r.tests[0].checked, 1);
}

#[test]
fn ignore_same_value_and_same_model() {
    let m = ifc(
        &[
            B { system: Some("S1"), ..b("IFCPIPESEGMENT", "a", [0., 0., 0.], [1., 0.1, 0.1]) },
            B { system: Some("S1"), ..b("IFCPIPEFITTING", "b", [0.9, 0., 0.], [0.2, 0.1, 0.1]) },
            B { system: Some("S2"), ..b("IFCPIPESEGMENT", "c", [0.5, -0.5, 0.], [0.1, 1., 0.1]) },
        ],
        "",
    );
    let all = run(&[("m", &m)], &[test(json!({"kind": "hard"}))]);
    assert_eq!(all.tests[0].clashes.len(), 2);
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard", "ignore": {"same": ["Pset_Clash.System"]}}))]);
    assert_eq!(names(&r, 0), vec![pair("a", "c")]);
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard", "ignore": {"same": ["storey"]}}))]);
    assert!(r.tests[0].clashes.is_empty(), "all on one storey");
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard", "ignore": {"same_model": true}}))]);
    assert!(r.tests[0].clashes.is_empty());
}

#[test]
fn models_are_checked_against_each_other() {
    let arch = ifc(&[b("IFCWALL", "wall", [0., 0., 0.], [4., 0.2, 3.]), b("IFCWALL", "wall2", [3.9, 0., 0.], [0.2, 4., 3.])], "");
    let mep = ifc(&[b("IFCDUCTSEGMENT", "duct", [1., -1., 2.], [0.3, 2., 0.3])], "");
    let t = test(json!({"name": "arch vs mep", "kind": "hard", "a": {"models": "arch"}, "b": {"models": ["MEP"]}}));
    let r = run(&[("arch", &arch), ("mep", &mep)], &[t]);
    assert_eq!(names(&r, 0), vec![pair("duct", "wall")]);
    let c = &r.tests[0].clashes[0];
    assert_eq!((r.items[c.a].model, r.items[c.b].model), (0, 1));
    // the corner where the two walls meet is a clash within arch, not reported here
    let all = run(&[("arch", &arch), ("mep", &mep)], &[test(json!({"kind": "hard"}))]);
    assert_eq!(all.tests[0].clashes.len(), 2);
    let cross = run(&[("arch", &arch), ("mep", &mep)], &[test(json!({"kind": "hard", "ignore": {"same_model": true}}))]);
    assert_eq!(cross.tests[0].clashes.len(), 1);
    let j = r.to_json();
    assert_eq!(j["tests"][0]["clashes"][0]["a"]["model"], "arch");
    assert_eq!(j["tests"][0]["clashes"][0]["b"]["model"], "mep");
    assert_eq!(j["units"], "m");
}

#[test]
fn related_elements_are_ignored() {
    // a door filling an opening of the wall it overlaps (no opening cut, so they overlap)
    let extra = "#900=IFCOPENINGELEMENT('O',$,'o',$,$,$,$,$,$);\n#901=IFCRELVOIDSELEMENT('V',$,$,$,#1000,#900);\n#902=IFCRELFILLSELEMENT('F',$,$,$,#900,#1020);\n";
    let m = ifc(&[b("IFCWALL", "wall", [0., 0., 0.], [4., 0.2, 3.]), b("IFCDOOR", "door", [1., -0.05, 0.], [0.9, 0.3, 2.1])], extra);
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard"}))]);
    assert!(r.tests[0].clashes.is_empty());
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard", "ignore": {"related": false}}))]);
    assert_eq!(r.tests[0].clashes.len(), 1);
    // parts of one assembly
    let extra = "#900=IFCELEMENTASSEMBLY('A',$,'asm',$,$,$,$,$,$,$);\n#901=IFCRELAGGREGATES('AG',$,$,$,#900,(#1000,#1020));\n";
    let m = ifc(&[b("IFCMEMBER", "m1", [0., 0., 0.], [1., 0.1, 0.1]), b("IFCMEMBER", "m2", [0.95, 0., 0.], [1., 0.1, 0.1])], extra);
    assert!(run(&[("m", &m)], &[test(json!({"kind": "hard"}))]).tests[0].clashes.is_empty());
}

#[test]
fn limit_keeps_the_worst() {
    let mut v = vec![b("IFCWALL", "wall", [0., 0., 0.], [10., 0.3, 3.])];
    let names = ["p0", "p1", "p2", "p3", "p4"];
    for (i, n) in names.iter().enumerate() {
        // pipes of growing size through the wall
        let s = 0.05 + 0.05 * i as f64;
        v.push(b("IFCPIPESEGMENT", n, [1. + 2. * i as f64, -1., 1.], [s, 2., s]));
    }
    let m = ifc(&v, "");
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard", "limit": 2}))]);
    let t = &r.tests[0];
    assert_eq!((t.clashes.len(), t.dropped), (2, 3));
    let got: Vec<_> = t.clashes.iter().map(|c| r.items[if r.items[c.a].name == "wall" { c.b } else { c.a }].name.clone()).collect();
    assert_eq!(got, ["p4", "p3"]);
}

#[test]
fn bad_rules_are_explained() {
    for (v, msg) in [
        (json!({"kind": "soft"}), "unknown kind"),
        (json!({"tolerance": -1}), "tolerance"),
        (json!({"a": {"where": "name"}}), "a:"),
        (json!({"b": "IFCWALL"}), "b:"),
        (json!({"limit": 0}), "limit"),
    ] {
        let e = Test::from_json(&v).unwrap_err();
        assert!(e.contains(msg), "{v}: {e}");
    }
    // a rule round-trips through JSON
    let t = test(json!({"name": "x", "kind": "clearance", "tolerance": 0.1, "a": {"types": "IFCWALL", "where": ["name~ext"]}, "ignore": {"same": "storey"}}));
    let back = Test::from_json(&t.to_json()).unwrap();
    assert_eq!(back.to_json(), t.to_json());
}

/// The real models in `models/` (not in the repository): run with `--ignored`.
#[test]
#[ignore]
fn real_models() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    for f in ["models/revit/rac.ifc", "examples/web-viewer/samples/apartment.ifc", "models/revit/snowdon.ifc"] {
        let p = format!("{root}/{f}");
        let Ok(m) = Model::open(&p) else { continue };
        let tests = [
            test(json!({"name": "hard", "kind": "hard"})),
            test(json!({"name": "clearance", "kind": "clearance", "tolerance": 0.025})),
            test(json!({"name": "duplicates", "kind": "duplicate"})),
        ];
        let t0 = std::time::Instant::now();
        let r = run(&[(f, &m)], &tests);
        eprintln!("{f}: {} elements, {} triangles, mesh {:.0} ms, total {:.0} ms, {} errors", r.items.len(), r.triangles, r.mesh_ms, t0.elapsed().as_secs_f64() * 1e3, r.errors.len());
        for t in &r.tests {
            eprintln!("  {:10} {:6} clashes  {:7} candidates {:7} checked {:8.1} ms", t.test.name, t.clashes.len() + t.dropped, t.candidates, t.checked, t.ms);
            for c in t.clashes.iter().take(3) {
                let (a, b) = (&r.items[c.a], &r.items[c.b]);
                eprintln!("      {} {:?} x {} {:?}  {:.3} m", a.ty, a.name, b.ty, b.name, c.distance);
            }
        }
    }
}


#[test]
fn a_cache_gives_the_same_answer_without_meshing_again() {
    use ifcnext_clash::{run_cached, Cache};
    let m = ifc(&[b("IFCWALL", "wall", [0., 0., 0.], [4., 0.2, 3.]), b("IFCDUCTSEGMENT", "duct", [1., -1., 2.], [0.3, 2., 0.3])], "");
    let mut cache = Cache::default();
    let tests = [test(json!({"kind": "hard"}))];
    let first = run_cached(&mut [("m", &m, Some(&mut cache))], &tests);
    assert_eq!(cache.len(), 2);
    let again = run_cached(&mut [("m", &m, Some(&mut cache))], &[test(json!({"kind": "clearance", "tolerance": 0.1}))]);
    assert_eq!(first.tests[0].clashes.len(), 1);
    assert_eq!(again.tests[0].clashes.len(), 1);
    assert_eq!(first.to_json()["tests"][0]["clashes"][0]["distance"], again.to_json()["tests"][0]["clashes"][0]["distance"]);
    // a budget too small keeps nothing, and changes nothing either
    let mut tiny = Cache::with_budget(1);
    let r = run_cached(&mut [("m", &m, Some(&mut tiny))], &tests);
    assert!(tiny.is_empty());
    assert_eq!(r.tests[0].clashes.len(), 1);
}

#[test]
fn prepare_meshes_ahead_and_the_run_only_checks() {
    use ifcnext_clash::{prepare, run_cached, Cache};
    let m = ifc(&[b("IFCWALL", "wall", [0., 0., 0.], [4., 0.2, 3.]), b("IFCDUCTSEGMENT", "duct", [1., -1., 2.], [0.3, 2., 0.3])], "");
    let mut cache = Cache::default();
    assert_eq!(prepare(&m, &mut cache), 2);
    assert_eq!(cache.len(), 2);
    // nothing left to mesh, and the run finds what it finds without the cache
    assert_eq!(prepare(&m, &mut cache), 0);
    let tests = [test(json!({"kind": "hard"}))];
    let warm = run_cached(&mut [("m", &m, Some(&mut cache))], &tests);
    // (timings aside: "ms" can differ by a rounding step between two runs)
    let found = |r: &ifcnext_clash::Report| {
        let mut t = r.to_json()["tests"].clone();
        t.as_array_mut().unwrap().iter_mut().for_each(|t| _ = t.as_object_mut().unwrap().remove("ms"));
        t
    };
    assert_eq!(found(&warm), found(&run(&[("m", &m)], &tests)));
    // a full cache stops it at once
    let mut tiny = Cache::with_budget(0);
    assert_eq!(prepare(&m, &mut tiny), 0);
}

#[test]
fn clearance_with_zero_tolerance_keeps_real_overlaps() {
    let m = ifc(
        &[
            b("IFCWALL", "wall", [0., 0., 0.], [4., 0.2, 3.]),
            // straight through the wall
            b("IFCDUCTSEGMENT", "duct", [1., -1., 1.], [0.3, 2., 0.3]),
            // wholly inside the wall
            b("IFCBEAM", "inside", [1.5, 0.05, 2.5], [0.1, 0.1, 0.1]),
        ],
        "",
    );
    let want = vec![pair("duct", "wall"), pair("inside", "wall")];
    for t in [json!({"kind": "hard"}), json!({"kind": "clearance", "tolerance": 0}), json!({"kind": "clearance", "tolerance": 0.0001}), json!({"kind": "clearance"})] {
        let r = run(&[("m", &m)], &[test(t.clone())]);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        let mut got = names(&r, 0);
        got.sort();
        assert_eq!(got, want, "{t}");
        for c in &r.tests[0].clashes {
            assert!(c.distance < 0.0, "{t}: overlaps have a negative distance: {}", c.distance);
        }
    }
}

#[test]
fn a_selection_naming_ifcspace_finds_spaces() {
    let m = ifc(&[b("IFCSPACE", "room1", [0., 0., 0.], [4., 4., 3.]), b("IFCSPACE", "room2", [2., 0., 0.], [4., 4., 3.]), b("IFCWALL", "wall", [0., 0., 0.], [4., 0.2, 3.])], "");
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard", "a": {"types": ["IfcSpace"]}}))]);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(names(&r, 0), vec![pair("room1", "room2")]);
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard", "a": {"types": ["IfcSpace"]}, "b": {"types": ["IfcWall"]}}))]);
    let mut got = names(&r, 0);
    got.sort();
    assert_eq!(got, vec![pair("room1", "wall"), pair("room2", "wall")]);
    // naming no types still leaves spaces out
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard"}))]);
    assert!(r.tests[0].clashes.is_empty(), "{:?}", names(&r, 0));
    assert!(r.items.iter().all(|i| i.name == "wall"), "only the wall is an element");
}

/// An element at the origin, a box without a floor: an open mesh.
fn open_box(ty: &str, name: &str, size: [f64; 3]) -> String {
    let [x, y, z] = size;
    format!(
        "#800={ty}('0000000000000000000800',$,'{name}',$,$,#51,#801,$,$);\n#801=IFCPRODUCTDEFINITIONSHAPE($,$,(#802));\n#802=IFCSHAPEREPRESENTATION(#25,'Body','Tessellation',(#803));\n\
#803=IFCTRIANGULATEDFACESET(#804,$,.F.,((5,6,8),(5,8,7),(1,2,6),(1,6,5),(3,7,8),(3,8,4),(1,5,7),(1,7,3),(2,4,8),(2,8,6)),$);\n\
#804=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),({x:?},0.,0.),(0.,{y:?},0.),({x:?},{y:?},0.),(0.,0.,{z:?}),({x:?},0.,{z:?}),(0.,{y:?},{z:?}),({x:?},{y:?},{z:?})));\n"
    )
}

#[test]
fn clearance_sees_open_meshes() {
    let clearance = || test(json!({"kind": "clearance", "tolerance": 0.05}));
    // inside an enclosure that is not closed, 1 cm from its wall: a gap, not an overlap
    let m = ifc(&[b("IFCPUMP", "pump", [2.99, 1., 1.], [1., 1., 1.])], &open_box("IFCPLATE", "shell", [4., 4., 3.]));
    let r = run(&[("m", &m)], &[clearance()]);
    assert_eq!(names(&r, 0), vec![pair("pump", "shell")]);
    assert!((r.tests[0].clashes[0].distance - 0.01).abs() < 1e-6, "{}", r.tests[0].clashes[0].distance);
    // an open mesh wholly inside a solid overlaps it, as the hard test says
    let m = ifc(&[b("IFCTANK", "tank", [-1., -1., -1.], [4., 4., 4.])], &open_box("IFCPLATE", "shell", [1., 1., 1.]));
    let r = run(&[("m", &m)], &[clearance(), test(json!({"kind": "hard"}))]);
    assert_eq!((names(&r, 0), names(&r, 1)), (vec![pair("shell", "tank")], vec![pair("shell", "tank")]));
    assert_eq!(r.tests[0].clashes[0].distance, r.tests[1].clashes[0].distance);
}

/// The rooms of a storey are aggregated under it, as the storeys under their
/// building: that does not make them parts of one assembly.
#[test]
fn spaces_of_one_storey_are_not_an_assembly() {
    let rooms = [b("IFCSPACE", "room1", [0., 0., 0.], [4., 4., 3.]), b("IFCSPACE", "room2", [2., 0., 0.], [4., 4., 3.])];
    let m = ifc(&rooms, "#900=IFCRELAGGREGATES('AG',$,$,$,#50,(#1000,#1020));\n");
    let t = test(json!({"kind": "hard", "a": {"types": ["IfcSpace"]}}));
    assert_eq!(names(&run(&[("m", &m)], std::slice::from_ref(&t)), 0), vec![pair("room1", "room2")]);
    // a room and a part of it are still related
    let m = ifc(&rooms, "#900=IFCRELAGGREGATES('AG',$,$,$,#1000,(#1020));\n");
    assert!(run(&[("m", &m)], &[t]).tests[0].clashes.is_empty());
}

#[test]
fn every_test_of_a_long_list_keeps_its_own_selection() {
    let m = ifc(&[b("IFCWALL", "wall", [0., 0., 0.], [4., 0.2, 3.]), b("IFCBEAM", "beam", [1., -1., 1.], [0.3, 2., 0.3])], "");
    let mut tests = vec![test(json!({"a": {"types": "IfcNothing"}})); 32_769];
    tests[0] = test(json!({}));
    let r = run(&[("m", &m)], &tests);
    assert_eq!((r.tests[0].clashes.len(), r.tests[32_768].clashes.len()), (1, 0));
}

#[test]
fn an_empty_value_is_not_the_same_value() {
    // two unnamed beams that overlap
    let m = ifc(&[b("IFCBEAM", "", [1., -1., 1.], [0.3, 2., 0.3]), b("IFCBEAM", "", [1.1, -1., 1.], [2., 2., 0.3])], "");
    let r = run(&[("m", &m)], &[test(json!({"ignore": {"same": ["name"]}}))]);
    assert_eq!(r.tests[0].clashes.len(), 1);
}

#[test]
fn values_of_a_wrong_type_are_refused() {
    for bad in [json!({"kind": 5}), json!({"name": 5}), json!({"ignore": "related"}), json!({"ignore": {"related": "no"}}), json!({"ignore": {"same_model": 1}})] {
        assert!(Test::from_json(&bad).is_err(), "{bad}");
    }
    let t = test(json!({"kind": null, "name": null, "ignore": {"related": null, "same_model": null}}));
    assert_eq!((t.kind, t.name.as_str(), t.ignore.related, t.ignore.same_model), (Kind::Hard, "hard", true, false));
    assert!(test(json!({"ignore": null})).ignore.related);
}

#[test]
fn a_request_has_a_limit_of_tests() {
    let e = ifcnext_clash::tests_from_json(&json!(vec![json!({}); 1_001])).unwrap_err();
    assert!(e.contains("1000"), "{e}");
    assert_eq!(ifcnext_clash::tests_from_json(&json!(vec![json!({}); 1_000])).unwrap().len(), 1_000);
}

#[test]
fn a_selection_without_types_takes_physical_elements_only() {
    use ifcnext_clash::{prepare, Cache};
    let whole = [4., 4., 3.];
    let m = ifc(&[b("IFCBRIDGE", "bridge", [0., 0., 0.], whole), b("IFCBRIDGEPART", "deck", [0., 0., 0.], whole), b("IFCDISTRIBUTIONPORT", "port", [0., 0., 0.], whole), b("IFCWALL", "wall", [0., 0., 0.], whole)], "");
    let mut cache = Cache::default();
    assert_eq!(prepare(&m, &mut cache), 1, "the wall");
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard"}))]);
    assert!(r.tests[0].clashes.is_empty(), "{:?}", names(&r, 0));
}

/// The same MEP model in IFC2X3 and IFC4: a selection naming IFC4 classes
/// reaches the IFC2X3 occurrences typed for them (`IfcFlowSegment` with
/// `IfcDuctSegmentType` for `IfcDuctSegment`).
#[test]
fn ifc4_classes_select_ifc2x3_stand_ins() {
    let open = |f: &str| Model::open(format!("{}/../ifcnext-core/tests/data/{f}.ifc", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let (old, new) = (open("mep_ifc2x3"), open("mep_ifc4"));
    let t = test(json!({"kind": "clearance", "tolerance": 0.05, "a": {"types": ["IfcDuctSegment"]}, "b": {"types": ["IfcDuctFitting"]}}));
    let want = vec![pair("Supply bend", "Supply duct 1"), pair("Supply bend", "Supply duct 2")];
    for m in [&old, &new] {
        let r = run(&[("m", m)], std::slice::from_ref(&t));
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        let mut got = names(&r, 0);
        got.sort();
        assert_eq!(got, want, "{}", m.schema());
    }
    // the untyped IfcFlowSegment and the pipe and tray are no ducts
    let r = run(&[("m", &old)], &[test(json!({"kind": "duplicate", "a": {"types": ["IfcDuctSegment"]}}))]);
    assert!(r.tests[0].clashes.is_empty());
}

/// Lines that put a model on the map: east, north and height of its origin, and the angle its
/// x axis turns to the north, in degrees.
fn on_map(crs: &str, [east, north, height]: [f64; 3], angle: f64) -> String {
    let (sin, cos) = angle.to_radians().sin_cos();
    format!("#90=IFCPROJECTEDCRS('{crs}',$,$,$,$,$,#11);\n#91=IFCMAPCONVERSION(#20,#90,{east:?},{north:?},{height:?},{cos:?},{sin:?},$);\n")
}

#[test]
fn models_are_compared_by_their_places_on_the_map() {
    use ifcnext_clash::{run_in, Coordinates};
    let wall = |at: [f64; 3], extra: &str| ifc(&[b("IFCWALL", "wall", at, [4., 0.2, 3.])], extra);
    let pipe = |at: [f64; 3], extra: &str| ifc(&[b("IFCPIPESEGMENT", "pipe", at, [0.1, 2., 0.1])], extra);
    let tests = [test(json!({"kind": "hard"}))];
    let count = |a: &Model, c: &Model, how: Coordinates| {
        let r = run_in(&[("arch", a), ("mep", c)], &tests, how);
        (r.tests[0].clashes.len(), r.warnings.join("\n"), r)
    };
    let utm = "EPSG:25832";
    // the pipe goes through the wall on the map only: its origin is 100 m east and 50 m north
    let a = wall([0., 0., 0.], &on_map(utm, [600_000., 5_300_000., 500.], 0.));
    let c = pipe([-98., -51., 1.], &on_map(utm, [600_100., 5_300_050., 500.], 0.));
    let (n, w, r) = count(&a, &c, Coordinates::Map);
    assert_eq!(n, 1, "{w}");
    assert!(w.contains("mep has another place on the map than arch (111.803 m") && w.contains("it was moved there"), "{w}");
    // the point is in the coordinates of the first model
    let p = r.tests[0].clashes[0].point;
    assert!((p.x - 2.05).abs() < 1e-6 && (p.y - 0.1).abs() < 1e-6 && (p.z - 1.05).abs() < 1e-6, "{p:?}");
    let (n, w, _) = count(&a, &c, Coordinates::Model);
    assert_eq!(n, 0);
    assert!(w.contains("compared in their own coordinates"), "{w}");
    // turned by 90 degrees about the same origin: the pipe runs along y in its file, across the wall on the map
    let turned = pipe([-1., 1., 1.], &on_map(utm, [600_000., 5_300_000., 500.], 90.));
    let (n, w, _) = count(&a, &turned, Coordinates::Map);
    // on the map it lies along x from -3 to -1, at y -1 to -0.9: beside the wall
    assert_eq!(n, 0, "{w}");
    assert!(w.contains("turned by 90.000"), "{w}");
    // the same place, a place at 0, 0 (nobody set it) and none at all: nothing to say
    let same = pipe([2., -1., 1.], &on_map("epsg: 25832", [600_000., 5_300_000., 500.], 0.));
    assert_eq!(count(&a, &same, Coordinates::Map).0, 1);
    assert_eq!(count(&a, &same, Coordinates::Map).1, "");
    let (plain, unset) = (wall([0., 0., 0.], ""), pipe([2., -1., 1.], &on_map(utm, [0., 0., 0.], 0.)));
    assert_eq!((count(&plain, &unset, Coordinates::Map).0, count(&plain, &unset, Coordinates::Map).1), (1, String::new()));
    // only one has a place, or the systems differ: as they are, and it says so
    let (n, w, _) = count(&a, &unset, Coordinates::Map);
    assert!(n == 1 && w.contains("only some models") && w.contains("(arch do, mep do not)"), "{w}");
    let (n, w, _) = count(&a, &pipe([2., -1., 1.], &on_map("EPSG:25833", [600_100., 5_300_050., 500.], 0.)), Coordinates::Map);
    assert!(n == 1 && w.contains("EPSG:25832 and EPSG:25833"), "{w}");
}

/// A column that fills the notch of another touches it from three sides: that was a clash as deep as the column is wide.
#[test]
fn what_fits_exactly_does_not_clash() {
    let notched = |id| polygon_column(id, "notched", &[(0., 0.), (1., 0.), (1., 0.4), (0.8, 0.4), (0.8, 0.6), (1., 0.6), (1., 1.), (0., 1.)]);
    let clashes = |other: [f64; 6], tolerance: f64| {
        let [x, y, z, sx, sy, sz] = other;
        let m = ifc(&[b("IFCCOLUMN", "other", [x, y, z], [sx, sy, sz])], &notched(500));
        let r = run(&[("m", &m)], &[test(json!({"kind": "hard", "tolerance": tolerance}))]);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        r.tests[0].clashes.len()
    };
    // in the notch: as high as the column, higher, lower, and only part of the way in
    for fits in [[0.8, 0.4, 0., 0.2, 0.2, 3.], [0.8, 0.4, -1., 0.2, 0.2, 5.], [0.8, 0.4, 1., 0.2, 0.2, 1.], [0.9, 0.4, 0., 0.5, 0.2, 3.]] {
        assert_eq!(clashes(fits, 0.001), 0, "{fits:?}");
    }
    // too deep into it by 2 mm, or too wide by 2 mm on a side
    for deep in [[0.798, 0.4, 0., 0.2, 0.2, 3.], [0.8, 0.398, 0., 0.2, 0.202, 3.]] {
        assert_eq!((clashes(deep, 0.001), clashes(deep, 0.005)), (1, 0), "{deep:?}");
    }
}

/// Faces in one plane and plates thinner than the tolerance are still seen to clash.
#[test]
fn overlaps_without_a_clear_crossing_are_found() {
    let m = ifc(
        &[
            // the same box moved along itself: every edge lies in a face of the other
            b("IFCBEAM", "b1", [0., 0., 0.], [2., 1., 1.]),
            b("IFCBEAM", "b2", [1., 0., 0.], [2., 1., 1.]),
            // a box in the corner of a larger one
            b("IFCCOLUMN", "large", [10., 0., 0.], [2., 2., 2.]),
            b("IFCCOLUMN", "corner", [10., 0., 0.], [0.5, 0.5, 0.5]),
            // a sheet of 0.3 mm through a wall
            b("IFCWALL", "wall", [20., 0., 0.], [4., 0.2, 3.]),
            b("IFCPLATE", "sheet", [21., -1., 1.], [1., 2., 0.0003]),
        ],
        "",
    );
    let r = run(&[("m", &m)], &[test(json!({"kind": "hard", "tolerance": 0.0002}))]);
    let mut found = names(&r, 0);
    found.sort();
    assert_eq!(found, [pair("b1", "b2"), pair("corner", "large"), pair("sheet", "wall")]);
}
