//! The checks of `check_quality`: each finds what it is for, and nothing in a good file.

use ifcnext::Model;
use ifcnext_validate::{check_quality, Options, Report, Severity, Status};

/// A cube of 1 m at `x` metres with the id `n * 100`, its stated volume and what else is given.
fn cube(n: u64, x: f64, volume: f64) -> String {
    let i = n * 100;
    format!(
        "#{}=IFCCARTESIANPOINT(({x:?},0.,0.));\n#{}=IFCAXIS2PLACEMENT3D(#{},$,$);\n#{}=IFCLOCALPLACEMENT($,#{});\n\
        #{}=IFCBLOCK(#4,1.,1.,1.);\n#{}=IFCSHAPEREPRESENTATION(#5,'Body','CSG',(#{}));\n#{}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{}));\n\
        #{i}=IFCWALLSTANDARDCASE('{n:022}',$,'W{n}',$,$,#{},#{},$,$);\n\
        #{}=IFCQUANTITYVOLUME('NetVolume',$,$,{volume:?},$);\n#{}=IFCELEMENTQUANTITY('{:022}',$,'Qto_WallBaseQuantities',$,$,(#{}));\n\
        #{}=IFCRELDEFINESBYPROPERTIES('{:022}',$,$,$,(#{i}),#{});\n",
        i + 1, i + 2, i + 1, i + 3, i + 2, i + 4, i + 5, i + 4, i + 6, i + 5, i + 3, i + 6, i + 7, i + 8, i + 8, i + 7, i + 9, i + 9, i + 8
    )
}

fn model(schema: &str, units: &str, more: &str) -> Model {
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n#1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#2=IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.);\n\
        #3=IFCCARTESIANPOINT((0.,0.,0.));\n#4=IFCAXIS2PLACEMENT3D(#3,$,$);\n#5=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#4,$);\n\
        #6=IFCUNITASSIGNMENT(({units}));\n#7=IFCPROJECT('0000000000000000000009',$,'P',$,$,$,$,(#5),#6);\n{more}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    Model::from_bytes(text.into_bytes()).unwrap()
}

fn walls(volumes: &[(f64, f64)]) -> String {
    volumes.iter().zip(1..).map(|(&(x, v), n)| cube(n, x, v)).collect()
}

/// The ids and messages that a check lists.
fn hits(r: &Report, id: &str) -> Vec<(u64, String)> {
    r.rules.iter().find(|x| x.id == id).unwrap().failures.iter().map(|f| (f.id, f.message.clone())).collect()
}

const GOOD: [(f64, f64); 5] = [(0.0, 1.0), (2.0, 1.0), (4.0, 1.01), (6.0, 1.0), (8.0, 1.0)];

#[test]
fn a_good_file_has_nothing_to_tell() {
    let r = check_quality(&model("IFC4", "#1,#2", &walls(&GOOD)), &Options::default());
    assert!(r.ok() && r.rules.len() == 7);
    assert!(r.rules.iter().all(|x| x.failed == 0), "{}", r.to_text(9));
    // no element has a type
    let empty: Vec<&str> = r.rules.iter().filter(|x| x.status == Status::Empty).map(|x| x.id.as_str()).collect();
    assert_eq!(empty, ["quality.type"]);
}

#[test]
fn volumes_and_places_that_are_off() {
    let mut w = GOOD;
    w[1].1 = 0.5;
    w[2].1 = 12.0;
    w[3].1 = 0.0;
    w[4].0 = 3000.0;
    let r = check_quality(&model("IFC4", "#1,#2", &walls(&w)), &Options::default());
    assert_eq!(
        hits(&r, "quality.volume"),
        [(200, "NetVolume says 0.5 m³, its shape has 1 m³ (50 %)".into()), (300, "NetVolume says 12 m³, its shape has 1 m³ (12 times)".into()), (400, "NetVolume says 0 m³, its shape has 1 m³ (0 %)".into())]
    );
    let far = hits(&r, "quality.far");
    assert!(far.len() == 1 && far[0].0 == 500 && far[0].1.starts_with("is 2996 m from the middle"), "{far:?}");
    // valid IFC all the same
    assert!(r.ok());
}

#[test]
fn volumes_are_compared_in_the_unit_of_the_file() {
    let litre = "#8=IFCSIUNIT(*,.VOLUMEUNIT.,.DECI.,.CUBIC_METRE.);\n";
    let r = check_quality(&model("IFC4", "#1,#8", &format!("{litre}{}", walls(&[(0.0, 1000.0), (2.0, 1.0)]))), &Options::default());
    assert_eq!(hits(&r, "quality.volume").iter().map(|h| h.0).collect::<Vec<_>>(), [200]);
}

#[test]
fn units_that_the_project_lacks() {
    let own = "#90=IFCPROPERTYSINGLEVALUE('A',$,IFCVOLUMEMEASURE(1.),#2);\n#91=IFCPROPERTYSINGLEVALUE('B',$,IFCPOWERMEASURE(1.),$);\n#92=IFCPROPERTYSINGLEVALUE('C',$,IFCLABEL('x'),$);\n";
    let r = check_quality(&model("IFC4", "#1", &format!("{own}{}", walls(&GOOD[..2]))), &Options::default());
    // a value with a unit of its own, or without any, lacks nothing
    assert_eq!(
        hits(&r, "quality.units"),
        [(91, "1 value, this one first, is in the POWERUNIT of the project, which declares none".into()), (107, "2 values, this one first, are in the VOLUMEUNIT of the project, which declares none".into())]
    );
}

#[test]
fn types_of_another_class() {
    let typed = |class: &str, type_class: &str| format!("#90={type_class}('0000000000000000000090',$,'T',$,$,$,$,$,$,.NOTDEFINED.);\n#91={class}('0000000000000000000091',$,'E',$,$,$,$,$);\n#92=IFCRELDEFINESBYTYPE('0000000000000000000092',$,$,$,(#91),#90);\n");
    let wrong = |schema: &str, class: &str, type_class: &str| hits(&check_quality(&model(schema, "#1,#2", &typed(class, type_class)), &Options::default()), "quality.type").len();
    assert_eq!(wrong("IFC4", "IFCWALLSTANDARDCASE", "IFCWALLTYPE"), 0);
    assert_eq!(wrong("IFC4", "IFCDOOR", "IFCDOORSTYLE"), 0);
    assert_eq!(wrong("IFC4", "IFCWALL", "IFCTYPEPRODUCT"), 0);
    assert_eq!(wrong("IFC4", "IFCROOF", "IFCCURTAINWALLTYPE"), 1);
    // IFC2X3 has no other way to say what a flow segment is; in IFC4 it is an IfcDuctSegment
    assert_eq!(wrong("IFC2X3", "IFCFLOWSEGMENT", "IFCDUCTSEGMENTTYPE"), 0);
    assert_eq!(wrong("IFC4", "IFCFLOWSEGMENT", "IFCDUCTSEGMENTTYPE"), 1);
}

#[test]
fn geometry_that_nothing_uses() {
    // a colour does not make a solid used; the content of an unused shape is not told again
    let loose = "#90=IFCBLOCK(#4,1.,1.,1.);\n#91=IFCSTYLEDITEM(#90,(),$);\n#92=IFCBLOCK(#4,2.,1.,1.);\n#93=IFCBLOCK(#4,3.,1.,1.);\n#94=IFCSHAPEREPRESENTATION(#5,'Body','CSG',(#93));\n";
    let r = check_quality(&model("IFC4", "#1,#2", &format!("{loose}{}", walls(&GOOD))), &Options::default());
    assert_eq!(
        hits(&r, "quality.unused"),
        [(90, "and 1 more IFCBLOCK are used by nothing: they only make the file larger".into()), (94, "is used by nothing: it only makes the file larger".into())]
    );
}

#[test]
fn shapes_that_fail_and_heavy_ones() {
    let ball = "#90=IFCSPHERE(#4,1.);\n#91=IFCSHAPEREPRESENTATION(#5,'Body','CSG',(#90));\n#92=IFCPRODUCTDEFINITIONSHAPE($,$,(#91));\n#93=IFCBUILDINGELEMENTPROXY('0000000000000000000093',$,'Ball',$,$,$,#92,$,$);\n";
    let flat = "#94=IFCBLOCK(#4,0.,0.,0.);\n#95=IFCSHAPEREPRESENTATION(#5,'Body','CSG',(#94));\n#96=IFCPRODUCTDEFINITIONSHAPE($,$,(#95));\n#97=IFCBUILDINGELEMENTPROXY('0000000000000000000097',$,'Flat',$,$,$,#96,$,$);\n";
    let r = check_quality(&model("IFC4", "#1,#2", &format!("{ball}{flat}{}", walls(&GOOD))), &Options::default());
    let bad = hits(&r, "quality.shape");
    assert!(bad.len() == 1 && bad[0].0 == 97 && bad[0].1.starts_with("has a shape that cannot be built"), "{bad:?}");
    let heavy = hits(&r, "quality.heavy");
    assert!(heavy.len() == 1 && heavy[0].0 == 93 && heavy[0].1.contains("% of the model"), "{heavy:?}");
}

#[test]
fn only_what_is_asked_for() {
    let m = model("IFC4", "#1,#2", &walls(&[(0.0, 5.0), (2.0, 5.0)]));
    let ids = |o: &Options| check_quality(&m, o).rules.iter().map(|r| (r.id.clone(), r.failed)).collect::<Vec<_>>();
    assert_eq!(ids(&Options { only: Some(vec!["Quality.Volume".into()]), ids: Some(vec![200]), ..Options::default() }), [("quality.volume".into(), 1)]);
    assert_eq!(ids(&Options { min_severity: Some(Severity::Warning), ..Options::default() }).len(), 6);
    assert!(ids(&Options { min_severity: Some(Severity::Error), ..Options::default() }).is_empty());
    let r = check_quality(&m, &Options { max_failures: Some(1), ..Options::default() });
    assert!(r.rules[0].failed == 2 && r.rules[0].failures.len() == 1 && r.rules[0].truncated);
}
