//! `check_schema`: a model against the IFC schema. The rules named here were
//! compared with IfcOpenShell's validation of the same files.

use ifcnext::Model;
use ifcnext_validate::{check_schema, Options, Report};
use serde_json::json;

fn model(schema: &str, data: &str) -> Model {
    let head = format!("ISO-10303-21;HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('{schema}'));ENDSEC;DATA;");
    Model::from_bytes(format!("{head}{data}ENDSEC;END-ISO-10303-21;").into_bytes()).unwrap()
}

fn check(schema: &str, data: &str) -> Report {
    check_schema(&model(schema, data), &Options::default()).unwrap()
}

/// The rules that do not hold, with the instances: `IFCWALL.WR1 #1 #2`.
fn failed(schema: &str, data: &str) -> Vec<String> {
    let failed = |r: &ifcnext_validate::RuleReport| (r.failed > 0).then(|| r.failures.iter().fold(r.id.clone(), |s, f| format!("{s} #{}", f.id)));
    check(schema, data).rules.iter().filter_map(failed).collect()
}

/// What the writer writes is valid, in the three schemas.
#[test]
fn a_building_is_valid() {
    for schema in ["IFC2X3", "IFC4", "IFC4X3"] {
        let spec = json!({"schema": schema, "units": "mm", "project": "P", "ops": [
            {"op": "storey", "name": "L1", "elevation": 0},
            {"op": "material", "name": "Brick", "color": "#EDE6DA"},
            {"op": "type", "name": "T", "class": "IfcWallType", "predefined_type": "solidwall", "material": "Brick"},
            {"op": "wall", "start": [0, 0], "end": [8000, 0], "thickness": 200, "height": 3000, "type": "T",
             "openings": [{"offset": 1000, "width": 900, "height": 2100}, {"offset": 3000, "width": 1500, "height": 1200, "sill": 900}]},
            {"op": "slab", "rect": [0, 0, 8000, 6000], "thickness": 200},
            {"op": "space", "name": "1", "rect": [200, 200, 4000, 5000], "height": 3000},
            {"op": "column", "at": [7000, 5000], "diameter": 300, "height": 3000},
            {"op": "beam", "start": [0, 6000, 3000], "end": [8000, 6000, 3000], "width": 200, "height": 400}
        ]});
        let mut buf = Vec::new();
        ifcnext_write::json::build(&mut buf, &spec).unwrap();
        let report = check_schema(&Model::from_bytes(buf).unwrap(), &Options::default()).unwrap();
        assert!(report.ok(), "{schema}\n{}", report.to_text(5));
        assert_eq!(report.rules.len(), 6, "one entry per group");
    }
}

#[test]
fn entities_and_attributes() {
    let wall = |args: &str| failed("IFC4", &format!("#1=IFCWALL({args});"));
    assert!(wall("'0aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$,.SOLIDWALL.").is_empty());
    assert_eq!(wall("'0aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$"), ["IFCWALL #1"]);
    assert_eq!(wall("$,$,$,$,$,$,$,$,$"), ["IFCROOT.GlobalId #1"]);
    assert_eq!(wall("'4aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$,$"), ["IFCROOT.GlobalId #1"]);
    assert_eq!(wall("'0aS3BCk291UvhgP2a6eflL',$,3,$,$,$,$,$,$"), ["IFCROOT.Name #1"]);
    assert_eq!(wall("'0aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$,.ROUND."), ["IFCWALL.PredefinedType #1"]);
    assert_eq!(wall("'0aS3BCk291UvhgP2a6eflL',$,$,$,$,#1,$,$,$"), ["IFCPRODUCT.ObjectPlacement #1"]);
    assert_eq!(wall("'0aS3BCk291UvhgP2a6eflL',$,$,$,$,#9,$,$,$"), ["IFCPRODUCT.ObjectPlacement #1"]);
    let long = format!("'0aS3BCk291UvhgP2a6eflL',$,'{}',$,$,$,$,$,$", "x".repeat(256));
    assert_eq!(wall(&long), ["IFCROOT.Name #1"]);
    assert_eq!(failed("IFC4", "#1=IFCELEMENT();#2=IFCNOTHING();#3=IFCRAIL();"), ["IFCELEMENT #1", "IFCNOTHING #2", "IFCRAIL #3"]);
    assert_eq!(failed("IFC4", "#1=IFCSIUNIT($,.LENGTHUNIT.,$,.METRE.);"), ["IFCNAMEDUNIT.Dimensions #1"]);
}

#[test]
fn lists_and_selects() {
    let point = |c: &str| failed("IFC4", &format!("#1=IFCCARTESIANPOINT({c});"));
    assert!(point("(0.,1.)").is_empty());
    assert_eq!(point("(0.,1.,2.,3.)"), ["IFCCARTESIANPOINT.Coordinates #1"]);
    assert_eq!(point("(0,1.)"), ["IFCCARTESIANPOINT.Coordinates #1"]);
    let property = |v: &str| failed("IFC4", &format!("#1=IFCPROPERTYSINGLEVALUE('P',$,{v},$);"));
    assert!(property("IFCLABEL('x')").is_empty());
    assert!(property("IFCCOUNTMEASURE(3)").is_empty(), "a NUMBER may be whole");
    assert_eq!(property("'x'"), ["IFCPROPERTYSINGLEVALUE.NominalValue #1"]);
    assert_eq!(property("IFCREAL(3)"), ["IFCPROPERTYSINGLEVALUE.NominalValue #1"]);
    assert_eq!(property("IFCAXIS2PLACEMENT(1.)"), ["IFCPROPERTYSINGLEVALUE.NominalValue #1"]);
    // the rule of a type, wherever its values are
    assert_eq!(property("IFCPOSITIVELENGTHMEASURE(0.)"), ["IFCPOSITIVELENGTHMEASURE.WR1 #1"]);
    let set = |ids: &str| failed("IFC4", &format!("#1=IFCPROPERTYSINGLEVALUE('P',$,$,$);#2=IFCPROPERTYSET('0aS3BCk291UvhgP2a6eflL',$,'S',$,({ids}));"));
    assert!(set("#1").is_empty());
    assert!(set("#1,#1").contains(&"IFCPROPERTYSET.HasProperties #2".to_string()));
}

#[test]
fn where_rules() {
    // the rule of a supertype, and three-valued logic: an unknown value breaks nothing
    let wall = |pt: &str, object_type: &str| failed("IFC4", &format!("#1=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,$,$,{object_type},$,$,$,{pt});"));
    assert!(wall("$", "$").is_empty());
    assert!(wall(".USERDEFINED.", "'Curved'").is_empty());
    assert_eq!(wall(".USERDEFINED.", "$"), ["IFCWALL.CorrectPredefinedType #1"]);
    // derived attributes and functions: cross products, dimensions
    let axes = |axis: &str, reference: &str| {
        let data = format!("#1=IFCCARTESIANPOINT((0.,0.,0.));#2=IFCDIRECTION(({axis}));#3=IFCDIRECTION(({reference}));#4=IFCAXIS2PLACEMENT3D(#1,#2,#3);");
        failed("IFC4X3_ADD2", &data)
    };
    assert!(axes("0.,0.,1.", "1.,0.,0.").is_empty());
    assert_eq!(axes("0.,0.,1.", "0.,0.,2."), ["IFCAXIS2PLACEMENT3D.AxisToRefDirPosition #4"]);
    assert_eq!(axes("0.,1.", "1.,0.,0."), ["IFCAXIS2PLACEMENT3D.AxisIs3D #4"]);
    assert_eq!(axes("0.,0.,0.", "1.,0.,0."), ["IFCAXIS2PLACEMENT3D.AxisToRefDirPosition #4", "IFCDIRECTION.MagnitudeGreaterZero #2"]);
    // QUERY, units, inverse attributes
    let line = failed("IFC4", "#1=IFCCARTESIANPOINT((0.,0.));#2=IFCCARTESIANPOINT((0.,0.,1.));#3=IFCPOLYLINE((#1,#2));");
    assert_eq!(line, ["IFCPOLYLINE.SameDim #3"]);
    let units = failed("IFC4", "#1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);#2=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);#3=IFCUNITASSIGNMENT((#1,#2));");
    assert_eq!(units, ["IFCUNITASSIGNMENT.WR01 #3"]);
    assert_eq!(failed("IFC4", "#1=IFCDIMENSIONALEXPONENTS(0,1,0,0,0,0,0);#2=IFCCONTEXTDEPENDENTUNIT(#1,.LENGTHUNIT.,'x');"), ["IFCNAMEDUNIT.WR1 #2"]);
}

#[test]
fn between_instances() {
    let project = "#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,$);#2=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'Q',$,$,$,$,$,$);";
    assert_eq!(failed("IFC4", project), ["IFCROOT.UR1 #2", "IfcSingleProjectInstance.WR1 #0"]);
    // a part belongs to one whole
    let whole = |id: u32, guid: u32| format!("#{id}=IFCRELAGGREGATES('{guid}aS3BCk291UvhgP2a6eflL',$,$,$,#{guid},(#3));");
    let parts = format!("#1=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,'A',$,$,$,$,$,$);#2=IFCWALL('0bS3BCk291UvhgP2a6eflL',$,'B',$,$,$,$,$,$);#3=IFCWALL('0cS3BCk291UvhgP2a6eflL',$,'C',$,$,$,$,$,$);{}", whole(4, 1));
    let none: [&str; 0] = [];
    assert_eq!(failed("IFC4", &parts), none);
    assert_eq!(failed("IFC4", &format!("{parts}{}", whole(5, 2))), ["IFCOBJECTDEFINITION.Decomposes #3"]);
}

/// The rules of IFC2X3 are not known: the report says so, whatever is asked for.
#[test]
fn ifc2x3_without_rules() {
    let not_checked = |only: Option<Vec<String>>, data: &str| {
        let r = check_schema(&model("IFC2X3", data), &Options { only, ..Options::default() }).unwrap();
        let text = r.to_text(5);
        assert!(text.contains("note: WHERE rules: not checked for IFC2X3, only for IFC4 and IFC4X3"), "{text}");
        r.rules.iter().filter(|r| r.status.name() == "not_applicable").map(|r| r.id.clone()).collect::<Vec<_>>()
    };
    let point = "#1=IFCCARTESIANPOINT((0.,0.));";
    assert_eq!(not_checked(None, point), ["schema.inverses", "schema.where"]);
    assert_eq!(not_checked(Some(vec!["IFCWALL.WR1".into()]), point), ["schema.inverses", "schema.where"]);

    // what is still checked: entities, values, references and GlobalId
    let site = |latitude: &str| failed("IFC2X3", &format!("#1=IFCSITE('0aS3BCk291UvhgP2a6eflL',#2,$,$,$,$,$,$,.ELEMENT.,{latitude},$,$,$,$);#2=IFCOWNERHISTORY(#1,#1,$,.ADDED.,$,$,$,0);"));
    assert!(!site("(51,28,38)").iter().any(|f| f.starts_with("IFCSITE")));
    assert!(site("51").contains(&"IFCSITE.RefLatitude #1".to_string()));
    assert_eq!(failed("IFC2X3", "#1=IFCCARTESIANPOINT((0,1.));#2=IFCPOLYLINE((#1,#9));#3=IFCRAIL();"), ["IFCRAIL #3", "IFCCARTESIANPOINT.Coordinates #1", "IFCPOLYLINE.Points #2"]);
    assert_eq!(failed("IFC2X3", "#1=IFCPROPERTYSINGLEVALUE('P',$,IFCCOUNTMEASURE(3),$);#2=IFCBSPLINESURFACE();"), ["IFCBSPLINESURFACE #2"]);
    let twice = "#1=IFCRELAGGREGATES('0aS3BCk291UvhgP2a6eflL',#3,$,$,#1,(#1));#2=IFCRELAGGREGATES('0aS3BCk291UvhgP2a6eflL',#3,$,$,#1,(#1));#3=IFCOWNERHISTORY(#3,#3,$,.ADDED.,$,$,$,0);";
    assert!(failed("IFC2X3", twice).contains(&"IFCROOT.GlobalId #2".to_string()));
}

/// Sets with a standard name: a wrong use is a warning, and the file is valid.
#[test]
fn standard_property_sets() {
    let check = |class: &str, set: &str, property: &str| {
        let data = format!(
            "#1={class};#2=IFCPROPERTYSET('1aS3BCk291UvhgP2a6eflL',$,'{set}',$,(#3));#3={property};\
             #4=IFCRELDEFINESBYPROPERTIES('2aS3BCk291UvhgP2a6eflL',$,$,$,(#1),#2);"
        );
        let r = check("IFC4", &data);
        assert!(r.ok(), "{}", r.to_text(5));
        r.rules.iter().flat_map(|r| r.failures.iter().map(|f| format!("{} #{}: {}", r.id, f.id, f.message))).collect::<Vec<_>>()
    };
    let wall = "IFCWALL('0aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$,$)";
    let fire = "IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('REI60'),$)";
    let none: [&str; 0] = [];
    assert_eq!(check(wall, "Pset_WallCommon", fire), none);
    assert_eq!(check(wall, "Office data", "IFCPROPERTYSINGLEVALUE('Anything',$,IFCTEXT('x'),$)"), none);
    assert_eq!(check(wall, "Pset_WallComon", fire), ["Pset_WallComon #2: Pset_WallComon is not a standard set (did you mean \"Pset_WallCommon\"?): Pset_ and Qto_ are reserved for them"]);
    assert_eq!(check(wall, "Pset_WallCommon", "IFCPROPERTYSINGLEVALUE('Firerating',$,IFCLABEL('REI60'),$)"), ["Pset_WallCommon.Firerating #2: Pset_WallCommon has no \"Firerating\" (did you mean \"FireRating\"?)"]);
    assert_eq!(check(wall, "Pset_WallCommon", "IFCPROPERTYSINGLEVALUE('FireRating',$,IFCTEXT('REI60'),$)"), ["Pset_WallCommon.FireRating #2: FireRating is an IFCTEXT, not an IFCLABEL"]);
    assert_eq!(check(wall, "Pset_WallCommon", "IFCPROPERTYSINGLEVALUE('Status',$,IFCLABEL('NEW'),$)"), ["Pset_WallCommon.Status #2: Status is an IFCPROPERTYSINGLEVALUE, not an IFCPROPERTYENUMERATEDVALUE"]);
    let status = |v: &str| check(wall, "Pset_WallCommon", &format!("IFCPROPERTYENUMERATEDVALUE('Status',$,(IFCLABEL('{v}')),$)"));
    assert_eq!(status("EXISTING"), none);
    assert_eq!(status("Old"), ["Pset_WallCommon.Status #2: Status is \"Old\", not one of NEW, EXISTING, DEMOLISH, TEMPORARY, OTHER, NOTKNOWN, UNSET"]);
    assert_eq!(check("IFCSLAB('0aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$,$)", "Pset_WallCommon", fire), ["Pset_WallCommon #2: is on #1 IFCSLAB, but is for IFCWALL"]);

    // on a type, and quantities
    let ty = |class: &str| failed("IFC4", &format!("#1={class}('0aS3BCk291UvhgP2a6eflL',$,$,$,$,(#2),$,$,$,.NOTDEFINED.);#2=IFCPROPERTYSET('1aS3BCk291UvhgP2a6eflL',$,'Pset_WallCommon',$,(#3));#3={fire};"));
    assert!(!ty("IFCWALLTYPE").iter().any(|f| f.starts_with("Pset_")));
    assert!(ty("IFCSLABTYPE").contains(&"Pset_WallCommon #2".to_string()));
    let quantity = |schema: &str, q: &str| failed(schema, &format!("#2=IFCELEMENTQUANTITY('1aS3BCk291UvhgP2a6eflL',$,'Qto_WallBaseQuantities',$,$,(#3));#3={q}('Length',$,$,1.,$);"));
    assert!(quantity("IFC4", "IFCQUANTITYLENGTH").is_empty());
    assert_eq!(quantity("IFC4X3", "IFCQUANTITYAREA"), ["Qto_WallBaseQuantities.Length #2"]);
}

/// The report names the instance and says what is expected.
#[test]
fn messages() {
    let r = check("IFC4", "#1=IFCDOOR('0aS3BCk291UvhgP2a6eflL',$,'D1',$,$,$,$,$,-1.,$,$,$,$);#2=IFCWALL('1aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,.USERDEFINED.);");
    let messages: Vec<&str> = r.rules.iter().flat_map(|r| &r.failures).map(|f| f.message.as_str()).collect();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0], "OverallHeight breaks SELF > 0.0");
    assert!(messages[1].starts_with("breaks (NOT EXISTS(PredefinedType) OR (PredefinedType <> USERDEFINED))"), "{}", messages[1]);
    assert!(!r.ok());
    let wall = r.rules.iter().find(|r| r.id == "IFCWALL.CorrectPredefinedType").unwrap();
    assert_eq!((wall.scope, wall.failures[0].name.as_deref()), (1, Some("W1")));
}

#[test]
fn some_rules_or_instances() {
    let m = model("IFC4", "#1=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$,.USERDEFINED.);#2=IFCWALL('x',$,$,$,$,$,$,$,.USERDEFINED.);");
    let run = |only: Option<&[&str]>, ids: Option<Vec<u64>>| {
        let only = only.map(|o| o.iter().map(|s| s.to_string()).collect());
        let r = check_schema(&m, &Options { only, ids, ..Options::default() }).unwrap();
        r.rules.iter().map(|r| format!("{} {}", r.id, r.failed)).collect::<Vec<_>>()
    };
    assert_eq!(run(Some(&["ifcwall.correctpredefinedtype"]), None), ["IFCWALL.CorrectPredefinedType 2"]);
    assert_eq!(run(Some(&["schema.attributes", "IFCWALL.CorrectTypeAssigned"]), None), ["IFCROOT.GlobalId 1", "IFCWALL.CorrectTypeAssigned 0"]);
    assert_eq!(run(Some(&["schema.where", "schema.unique"]), Some(vec![2])), ["schema.unique 0", "IFCWALL.CorrectPredefinedType 1"]);
}

#[test]
fn other_schemas_are_refused() {
    let e = check_schema(&model("IFC4X1", "#1=IFCWALL();"), &Options::default()).unwrap_err();
    assert!(e.contains("IFC4X1"), "{e}");
}

/// Instances made of themselves, and lists that would take for ever, end.
#[test]
fn hostile_files_end() {
    failed("IFC4", "#1=IFCTRIMMEDCURVE(#1,(#1),(#1),.T.,.CARTESIAN.);#2=IFCOFFSETCURVE3D(#2,1.,$,$);");
    failed("IFC4", "#1=IFCBOOLEANRESULT(.UNION.,#1,#1);#2=IFCCOMPOSITECURVEONSURFACE((#3),.F.);#3=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#2);");
    failed("IFC2X3", "#1=IFCLOCALPLACEMENT(#1,#1);#2=IFCPROPERTYSET('0aS3BCk291UvhgP2a6eflL',$,$,$,(#2));#3=IFCMAPPEDITEM(#4,#3);#4=IFCREPRESENTATIONMAP(#4,#4);");
}
