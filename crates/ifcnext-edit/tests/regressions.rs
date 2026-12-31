//! Regression tests for editor bugs (attribute names, deletes, ids of the
//! file used by new elements, atomic operations, concurrent edits, ...).

use ifcnext::{Model, Value};
use ifcnext_edit::Editor;
use serde_json::{json, Value as Json};
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    // Windows reuses process ids: start from an empty folder, or files left by
    // an earlier run (stray .tmp files, existing outputs) fail the checks
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let d = DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("ifcnext_edit_reg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    });
    d.join(name)
}

/// A small IFC4 file: a wall (#36) with a property set (#38, whose property
/// #37 and material #49 have names that look like GlobalIds), quantities and
/// the spatial structure.
const BASE: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('ViewDefinition [ReferenceView_V1.2]'),'2;1');
FILE_NAME('base.ifc','1970-01-01T00:00:00',(''),(''),'ifcnext-write 0.1.0','ifcnext-write 0.1.0','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPERSON($,'Unknown',$,$,$,$,$,$);
#2=IFCORGANIZATION($,'Unknown',$,$,$);
#3=IFCPERSONANDORGANIZATION(#1,#2,$);
#4=IFCAPPLICATION(#2,'0.1.0','ifcnext-write','ifcnext-write');
#5=IFCOWNERHISTORY(#3,#4,$,.ADDED.,0,#3,#4,0);
#6=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#7=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);
#8=IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.);
#9=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
#10=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);
#11=IFCSIUNIT(*,.TIMEUNIT.,$,.SECOND.);
#12=IFCUNITASSIGNMENT((#6,#7,#8,#9,#10,#11));
#13=IFCCARTESIANPOINT((0.,0.,0.));
#14=IFCDIRECTION((0.,0.,1.));
#15=IFCDIRECTION((1.,0.,0.));
#16=IFCAXIS2PLACEMENT3D(#13,#14,#15);
#17=IFCCARTESIANPOINT((0.,0.));
#18=IFCAXIS2PLACEMENT2D(#17,$);
#19=IFCDIRECTION((0.,1.));
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-5,#16,#19);
#21=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);
#22=IFCPROJECT('2XiFkWFuXTUBRCLPUq1M3r',#5,'Project',$,$,$,$,(#20),#12);
#23=IFCLOCALPLACEMENT($,#16);
#24=IFCSITE('2MdAgC4erHaPrVDR2R3PWh',#5,'Site',$,$,#23,$,$,.ELEMENT.,$,$,$,$,$);
#25=IFCLOCALPLACEMENT(#23,#16);
#26=IFCBUILDING('3eCPdFTqvL3BSmRj55oKJH',#5,'Building',$,$,#25,$,$,.ELEMENT.,$,$,$);
#27=IFCLOCALPLACEMENT(#25,#16);
#28=IFCBUILDINGSTOREY('29pAEF5NbGv8PwWxKsp5K_',#5,'L1',$,$,#27,$,$,.ELEMENT.,0.);
#29=IFCRECTANGLEPROFILEDEF(.AREA.,$,#18,5.,0.2);
#30=IFCCARTESIANPOINT((2.5,0.,0.));
#31=IFCAXIS2PLACEMENT3D(#30,#14,#15);
#32=IFCEXTRUDEDAREASOLID(#29,#31,#14,3.);
#33=IFCLOCALPLACEMENT(#27,#16);
#34=IFCSHAPEREPRESENTATION(#21,'Body','SweptSolid',(#32));
#35=IFCPRODUCTDEFINITIONSHAPE($,$,(#34));
#36=IFCWALL('07BQbOyRzVHxxkNE484XqT',#5,$,$,$,#33,#35,$,.STANDARD.);
#37=IFCPROPERTYSINGLEVALUE('ABCDEFGHIJKLMNOPQRSTUV',$,IFCLABEL('x'),$);
#38=IFCPROPERTYSET('09JI45H5XK4hRDsIF_w7JN',#5,'Pset_WallCommon',$,(#37));
#39=IFCRELDEFINESBYPROPERTIES('2csvUcr9zMouwxlaCxd7EB',#5,$,$,(#36),#38);
#40=IFCQUANTITYAREA('GrossSideArea',$,$,15.,$);
#41=IFCQUANTITYVOLUME('GrossVolume',$,$,3.,$);
#42=IFCQUANTITYLENGTH('Height',$,$,3.,$);
#43=IFCQUANTITYLENGTH('Length',$,$,5.,$);
#44=IFCQUANTITYAREA('NetSideArea',$,$,15.,$);
#45=IFCQUANTITYVOLUME('NetVolume',$,$,3.,$);
#46=IFCQUANTITYLENGTH('Width',$,$,0.2,$);
#47=IFCELEMENTQUANTITY('19t_AFhfDPpgspl_t47xBa',#5,'Qto_WallBaseQuantities',$,$,(#40,#41,#42,#43,#44,#45,#46));
#48=IFCRELDEFINESBYPROPERTIES('1lx2JbYYnHiuSTYafJuka1',#5,$,$,(#36),#47);
#49=IFCMATERIAL('ABCDEFGHIJKLMNOPQRSTUV',$,$);
#50=IFCRELAGGREGATES('05C3Jm36rHmeXy$c$7zVe3',#5,$,$,#22,(#24));
#51=IFCRELAGGREGATES('2ajWrqrlnTQAg7wowhvGXW',#5,$,$,#24,(#26));
#52=IFCRELAGGREGATES('0CRTFXlB5QnQ3ANCpavUk$',#5,$,$,#26,(#28));
#53=IFCRELCONTAINEDINSPATIALSTRUCTURE('31fNNSv$1NDe148$I6_ho_',#5,$,$,(#36),#28);
#54=IFCGRID('3XiFkWFuXTUBRCLPUq1M3r',#5,'G',$,$,#27,$,(),(),$,$);
#55=IFCDISTRIBUTIONPORT('1XiFkWFuXTUBRCLPUq1M3r',#5,'P',$,$,$,$,$,$,$);
ENDSEC;
END-ISO-10303-21;
";

fn base() -> Editor {
    Editor::from_bytes(tmp("base.ifc"), BASE.as_bytes().to_vec()).unwrap()
}

fn base_file(name: &str) -> PathBuf {
    let p = tmp(name);
    std::fs::write(&p, BASE).unwrap();
    p
}

fn text(ed: &mut Editor) -> String {
    String::from_utf8(ed.to_bytes().unwrap()).unwrap()
}

fn line(t: &str, id: u64) -> String {
    let p = format!("#{id}=");
    t.lines().find(|l| l.starts_with(&p)).unwrap_or_else(|| panic!("no #{id}")).to_string()
}

/// Every reference of a saved file resolves.
fn dangling(m: &Model) -> Vec<String> {
    let mut out = vec![];
    fn walk(v: &Value, m: &Model, id: u64, out: &mut Vec<String>) {
        match v {
            Value::Ref(r) if !m.contains(*r) => out.push(format!("#{id}: dangling #{r}")),
            Value::List(l) => l.iter().for_each(|x| walk(x, m, id, out)),
            Value::Typed(_, x) => walk(x, m, id, out),
            _ => {}
        }
    }
    for e in m.iter() {
        for v in e.args().unwrap() {
            walk(&v, m, e.id(), &mut out);
        }
    }
    out
}

fn set_attr(ed: &mut Editor, id: u64, name: &str, value: Json) -> Result<Json, String> {
    ed.call("set_attribute", &json!({"id": id, "attribute": name, "value": value}), &[]).map_err(|e| e.message)
}

#[test]
fn attribute_names_follow_the_schema() {
    let mut ed = base();
    for (id, name) in [(38, "ObjectType"), (50, "ObjectType"), (54, "Tag"), (55, "Tag"), (49, "Tag"), (37, "ObjectType")] {
        let e = set_attr(&mut ed, id, name, json!("x")).unwrap_err();
        assert!(e.contains("has no attribute"), "#{id} {name}: {e}");
    }
    assert_eq!(ed.counts(), (0, 0, 0), "refused names change nothing");
    // names that look like GlobalIds do not make properties and materials rooted
    assert_eq!(set_attr(&mut ed, 37, "Name", json!("IsExternal")).unwrap()["set"]["Name"], 0);
    assert_eq!(set_attr(&mut ed, 49, "Name", json!("Brick")).unwrap()["set"]["Name"], 0);
    assert_eq!(set_attr(&mut ed, 49, "Category", json!("Masonry")).unwrap()["set"]["Category"], 2);
    assert_eq!(set_attr(&mut ed, 38, "Name", json!("Pset_Renamed")).unwrap()["set"]["Name"], 2);
    assert_eq!(set_attr(&mut ed, 54, "ObjectType", json!("grid")).unwrap()["set"]["ObjectType"], 4);
    assert_eq!(set_attr(&mut ed, 36, "Tag", json!("T-1")).unwrap()["set"]["Tag"], 7);
    let t = text(&mut ed);
    assert_eq!(line(&t, 37), "#37=IFCPROPERTYSINGLEVALUE('IsExternal',$,IFCLABEL('x'),$);");
    assert_eq!(line(&t, 49), "#49=IFCMATERIAL('Brick',$,'Masonry');");
    assert_eq!(line(&t, 38), "#38=IFCPROPERTYSET('09JI45H5XK4hRDsIF_w7JN',#5,'Pset_Renamed',$,(#37));");
    assert_eq!(line(&t, 50), "#50=IFCRELAGGREGATES('05C3Jm36rHmeXy$c$7zVe3',#5,$,$,#22,(#24));");
}

#[test]
fn ifc2x3_door_style_has_no_element_type() {
    let ifc = "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC2X3'));ENDSEC;\nDATA;\n\
#1=IFCDOORSTYLE('0aS3BCk291UvhgP2a6eflL',$,'DS',$,$,$,$,$,.SINGLE_SWING_LEFT.,.WOOD.,.F.,.F.);\n\
#2=IFCWALLTYPE('1aS3BCk291UvhgP2a6eflL',$,'WT',$,$,$,$,$,$,.STANDARD.);\n\
ENDSEC;\nEND-ISO-10303-21;\n";
    let mut ed = Editor::from_bytes(tmp("x3.ifc"), ifc.as_bytes().to_vec()).unwrap();
    let e = set_attr(&mut ed, 1, "ElementType", json!("x")).unwrap_err();
    assert!(e.contains("has no attribute"), "{e}");
    assert_eq!(set_attr(&mut ed, 1, "OperationType", json!("double_door_single_swing")).unwrap()["set"]["OperationType"], 8);
    assert_eq!(set_attr(&mut ed, 2, "ElementType", json!("Basic")).unwrap()["set"]["ElementType"], 8);
    assert_eq!(set_attr(&mut ed, 2, "PredefinedType", json!("shear")).unwrap()["set"]["PredefinedType"], 9);
    let t = text(&mut ed);
    assert_eq!(line(&t, 1), "#1=IFCDOORSTYLE('0aS3BCk291UvhgP2a6eflL',$,'DS',$,$,$,$,$,.DOUBLE_DOOR_SINGLE_SWING.,.WOOD.,.F.,.F.);");
    assert_eq!(line(&t, 2), "#2=IFCWALLTYPE('1aS3BCk291UvhgP2a6eflL',$,'WT',$,$,$,$,$,'Basic',.SHEAR.);");
}

/// Any attribute of any entity by name, with the values its type allows.
#[test]
fn every_attribute_is_known_by_name() {
    let ifc = "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4X3_ADD2'));ENDSEC;\nDATA;\n\
#1=IFCSTAIRFLIGHT('0aS3BCk291UvhgP2a6eflL',$,'SF',$,$,$,$,$,$,$,$,$,$);\n\
#2=IFCTASK('1aS3BCk291UvhgP2a6eflL',$,'T',$,$,$,$,$,$,.F.,$,$,$);\n\
#3=IFCMATERIALLAYER($,0.2,$,$,$,$,$);\n\
#4=IFCPAVEMENT('2aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,$);\n\
ENDSEC;\nEND-ISO-10303-21;\n";
    let mut ed = Editor::from_bytes(tmp("x4x3.ifc"), ifc.as_bytes().to_vec()).unwrap();
    set_attr(&mut ed, 1, "NumberOfRisers", json!(12)).unwrap();
    set_attr(&mut ed, 1, "RiserHeight", json!(0.17)).unwrap();
    set_attr(&mut ed, 2, "IsMilestone", json!(true)).unwrap();
    set_attr(&mut ed, 3, "IsVentilated", json!("unknown")).unwrap();
    set_attr(&mut ed, 3, "Name", json!("Core")).unwrap();
    set_attr(&mut ed, 4, "PredefinedType", json!("rigid")).unwrap();
    for (id, name, value, why) in [
        (1, "NumberOfRisers", json!(1.5), "whole number"),
        (2, "IsMilestone", json!("yes"), "true or false"),
        (4, "PredefinedType", json!("soft"), "FLEXIBLE, RIGID"),
        (4, "ObjectPlacement", json!("x"), "raw STEP"),
        (4, "Elevation", json!(1), "has no attribute"),
    ] {
        let e = set_attr(&mut ed, id, name, value).unwrap_err();
        assert!(e.contains(why), "{name}: {e}");
    }
    let count = |v: Json| json!({"element": 4, "qto": "Q", "name": "Count", "value": v});
    ed.call("set_quantity", &count(json!(3)), &[]).unwrap();
    assert!(ed.call("set_quantity", &count(json!(2.5)), &[]).unwrap_err().message.contains("whole number"));
    let t = text(&mut ed);
    assert_eq!(line(&t, 1), "#1=IFCSTAIRFLIGHT('0aS3BCk291UvhgP2a6eflL',$,'SF',$,$,$,$,$,12,$,0.17,$,$);");
    assert_eq!(line(&t, 2), "#2=IFCTASK('1aS3BCk291UvhgP2a6eflL',$,'T',$,$,$,$,$,$,.T.,$,$,$);");
    assert_eq!(line(&t, 3), "#3=IFCMATERIALLAYER($,0.2,.U.,'Core',$,$,$);");
    assert!(line(&t, 4).ends_with(",.RIGID.);"));
    assert!(t.contains("IFCQUANTITYCOUNT('Count',$,$,3,$)"), "IFC4X3 counts in whole numbers: {t}");
}

#[test]
fn numbers_are_quoted_for_text_and_refused_for_enums() {
    let mut ed = base();
    set_attr(&mut ed, 36, "Name", json!(2.5)).unwrap();
    set_attr(&mut ed, 28, "LongName", json!(3)).unwrap();
    assert!(set_attr(&mut ed, 36, "PredefinedType", json!(7.5)).is_err());
    assert!(set_attr(&mut ed, 36, "PredefinedType", json!(7)).is_err());
    assert!(set_attr(&mut ed, 36, "GlobalId", json!(1)).is_err());
    assert!(set_attr(&mut ed, 36, "Name", json!(true)).is_err());
    let t = text(&mut ed);
    assert_eq!(line(&t, 36), "#36=IFCWALL('07BQbOyRzVHxxkNE484XqT',#5,'2.5',$,$,#33,#35,$,.STANDARD.);");
    assert!(line(&t, 28).contains(",'3',.ELEMENT.,"), "{}", line(&t, 28));
}

#[test]
fn only_objects_can_be_deleted() {
    let mut ed = base();
    for id in [5u64, 35, 12, 37, 38, 49] {
        let e = ed.call("delete_element", &json!({"id": id}), &[]).unwrap_err();
        assert!(e.message.contains("cannot be deleted") || e.message.contains("only those can be deleted"), "#{id}: {e}");
    }
    assert_eq!(ed.counts(), (0, 0, 0));
    ed.call("delete_element", &json!({"id": 36}), &[]).unwrap();
    let m = Model::from_bytes(ed.to_bytes().unwrap()).unwrap();
    assert!(dangling(&m).is_empty(), "{:?}", dangling(&m));
    assert!(m.contains(5));
}

#[test]
fn ids_of_the_file_are_checked_for_new_elements() {
    let mut ed = base();
    let e = ed.call("pset", &json!({"element": 35, "name": "P", "properties": {"A": 1}}), &[]).unwrap_err();
    assert!(e.message.contains("#35 is not an object"), "{e}");
    let e = ed.call("box", &json!({"storey": "L1", "min": [0, 0, 0], "max": [1, 1, 1], "material": 13}), &[]).unwrap_err();
    assert!(e.message.contains("#13 is not a material"), "{e}");
    let e = ed.call("box", &json!({"storey": "L1", "min": [0, 0, 0], "max": [1, 1, 1], "type": 14}), &[]).unwrap_err();
    assert!(e.message.contains("#14 is not a type"), "{e}");
    assert_eq!(ed.counts(), (0, 0, 0));
    // real ones are fine
    ed.call("pset", &json!({"element": 36, "name": "P", "properties": {"A": 1}}), &[]).unwrap();
    ed.call("box", &json!({"storey": "L1", "min": [0, 0, 0], "max": [1, 1, 1], "material": 49}), &[]).unwrap();
    let m = Model::from_bytes(ed.to_bytes().unwrap()).unwrap();
    assert!(dangling(&m).is_empty(), "{:?}", dangling(&m));
}

#[test]
fn failed_operations_change_nothing() {
    let mut ed = base();
    // a bad value type for a new set: no empty set, no relationship
    let e = ed.call("set_property", &json!({"element": 36, "pset": "NewSet", "properties": {"A": {"type": "bad type", "value": 1}}}), &[]).unwrap_err();
    assert!(e.message.contains("bad type"), "{e}");
    assert_eq!(ed.counts(), (0, 0, 0));
    // several properties: all or nothing
    assert!(ed.call("set_property", &json!({"element": 36, "pset": "Pset_WallCommon", "properties": {"A": 1, "B": {"type": "no good", "value": 2}}}), &[]).is_err());
    assert_eq!(ed.counts(), (0, 0, 0));
    // several attributes: all or nothing
    assert!(ed.call("set_attribute", &json!({"id": 36, "attributes": {"Description": "d", "Name": "n", "Bogus": 1}}), &[]).is_err());
    assert_eq!(ed.counts(), (0, 0, 0));
    // a second box whose property set is refused is not kept
    ed.call("box", &json!({"storey": "L1", "min": [0, 0, 0], "max": [1, 1, 1], "name": "First"}), &[]).unwrap();
    let after_first = ed.counts();
    let next = ed.next_id();
    assert!(ed.call("box", &json!({"storey": "L1", "min": [0, 0, 0], "max": [1, 1, 1], "name": "Second", "psets": {"P": {"A": {"type": "bad type", "value": 1}}}}), &[]).is_err());
    // (the first box's relationships are merged meanwhile: changed may grow)
    assert_eq!((ed.counts().1, ed.counts().2, ed.next_id()), (after_first.1, after_first.2, next));
    // and the session goes on
    ed.call("box", &json!({"storey": "L1", "min": [0, 0, 0], "max": [1, 1, 1], "name": "Third"}), &[]).unwrap();
    let t = text(&mut ed);
    assert!(t.contains("'First'") && t.contains("'Third'") && !t.contains("'Second'"));
    let m = Model::from_bytes(t.into_bytes()).unwrap();
    assert!(dangling(&m).is_empty(), "{:?}", dangling(&m));
    // both boxes joined the storey
    let rel = m.args(53).unwrap();
    assert_eq!(rel[4].as_refs().len(), 3, "{rel:?}");
}

/// `{"Set": {"Prop": "<raw STEP value>"}}` of `obj`, reading IFC4 lists of
/// sets (plain or `IFCPROPERTYSETDEFINITIONSET`) in the relationships.
fn list_props(m: &Model, obj: u64) -> Json {
    fn defs(v: &Value) -> Vec<u64> {
        match v {
            Value::Ref(r) => vec![*r],
            Value::List(_) => v.as_refs(),
            Value::Typed(_, x) => defs(x),
            _ => vec![],
        }
    }
    let text = |id: u64| m.get(id).unwrap().to_step();
    let mut out = serde_json::Map::new();
    for r in m.by_type("IFCRELDEFINESBYPROPERTIES") {
        let a = r.args().unwrap();
        if !a[4].as_refs().contains(&obj) {
            continue;
        }
        for s in defs(&a[5]) {
            let sa = m.args(s).unwrap();
            let mut props = serde_json::Map::new();
            for p in sa[4].as_refs() {
                let pa = m.args(p).unwrap();
                let step = text(p);
                // the third argument as written: IFCLABEL('x')
                let v = step.splitn(3, ',').nth(2).unwrap().rsplit_once(',').unwrap().0.to_string();
                props.insert(pa[0].as_str().unwrap().into_owned(), json!(v));
            }
            out.insert(sa[2].as_str().unwrap().into_owned(), Json::Object(props));
        }
    }
    Json::Object(out)
}

#[test]
fn ifc4_property_set_lists() {
    for defs in ["IFCPROPERTYSETDEFINITIONSET((#5,#8))", "(#5,#8)"] {
        let ifc = format!(
            "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n\
#1=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,'A',$,$,$,$,$,$);\n\
#2=IFCWALL('1aS3BCk291UvhgP2a6eflL',$,'B',$,$,$,$,$,$);\n\
#3=IFCPROPERTYSINGLEVALUE('Width',$,IFCLENGTHMEASURE(200.),$);\n\
#5=IFCPROPERTYSET('2aS3BCk291UvhgP2a6eflL',$,'Dims',$,(#3));\n\
#6=IFCRELDEFINESBYPROPERTIES('3aS3BCk291UvhgP2a6eflL',$,$,$,(#1,#2),{defs});\n\
#7=IFCPROPERTYSINGLEVALUE('Mark',$,IFCLABEL('x'),$);\n\
#8=IFCPROPERTYSET('4aS3BCk291UvhgP2a6eflL',$,'Other',$,(#7));\n\
ENDSEC;\nEND-ISO-10303-21;\n"
        );
        let mut ed = Editor::from_bytes(tmp("list.ifc"), ifc.as_bytes().to_vec()).unwrap();
        // the set is found in the list (not created again), copied for #1, which keeps "Other"
        let r = ed.call("set_property", &json!({"element": 1, "pset": "Dims", "name": "Width", "value": 250}), &[]).unwrap();
        assert_eq!(r["created"], false, "{defs}");
        let r = ed.call("set_property", &json!({"element": 2, "pset": "Other", "name": "Mark", "value": "y"}), &[]).unwrap();
        assert_eq!(r["created"], false, "{defs}");
        let out = ed.to_bytes().unwrap();
        let m = Model::from_bytes(out.clone()).unwrap();
        assert!(dangling(&m).is_empty());
        let (a, b) = (list_props(&m, 1), list_props(&m, 2));
        assert_eq!((a["Dims"]["Width"].as_str(), a["Other"]["Mark"].as_str()), (Some("IFCLENGTHMEASURE(250.)"), Some("IFCLABEL('x')")), "{defs}: {a}");
        assert_eq!((b["Dims"]["Width"].as_str(), b["Other"]["Mark"].as_str()), (Some("IFCLENGTHMEASURE(200.)"), Some("IFCLABEL('y')")), "{defs}: {b}");
        assert_eq!(m.count_of("IFCRELDEFINESBYPROPERTIES"), 2, "{}", String::from_utf8_lossy(&out));
        assert_eq!(m.count_of("IFCPROPERTYSET"), 4, "each wall has its own copies");
        // removing the last property of a listed set takes it out of the list
        let mut ed = Editor::from_bytes(tmp("list.ifc"), ifc.as_bytes().to_vec()).unwrap();
        ed.call("delete_element", &json!({"id": 2}), &[]).unwrap();
        ed.call("set_property", &json!({"element": 1, "pset": "Dims", "name": "Width", "value": null}), &[]).unwrap();
        let t = text(&mut ed);
        assert!(!t.contains("'Dims'"), "{t}");
        assert!(line(&t, 6).ends_with("(#1),IFCPROPERTYSETDEFINITIONSET((#8)));") || line(&t, 6).ends_with("(#1),(#8));"), "{}", line(&t, 6));
        let m = Model::from_bytes(t.into_bytes()).unwrap();
        assert!(dangling(&m).is_empty(), "{:?}", dangling(&m));
    }
}

#[test]
fn unparsable_entities_are_reported() {
    let ifc = "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n\
#1=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,'A',$,$,$,$,$,$);\n\
#2=IFCWALL('1aS3BCk291UvhgP2a6eflL',$,'B',(((,$);\n\
ENDSEC;\nEND-ISO-10303-21;\n";
    let mut ed = Editor::from_bytes(tmp("bad.ifc"), ifc.as_bytes().to_vec()).unwrap();
    let r = ed.call("get", &json!({"ids": [1, 2]}), &[]).unwrap();
    assert_eq!(r[0]["args"][2], "A");
    assert!(r[1]["args"].is_null(), "{r}");
    assert!(r[1]["error"]["message"].is_string(), "{r}");
}

/// Saving in place through a link changes the file it names, which stays private.
#[cfg(unix)]
#[test]
fn saving_in_place_keeps_links_and_permissions() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let real = base_file("private.ifc");
    let link = tmp("link_to_private.ifc");
    let _ = std::fs::remove_file(&link);
    symlink(&real, &link).unwrap();
    std::fs::set_permissions(&real, PermissionsExt::from_mode(0o600)).unwrap();
    let mut ed = Editor::open(&link).unwrap();
    set_attr(&mut ed, 36, "Name", json!("Renamed")).unwrap();
    ed.save(None).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert!(std::fs::read_to_string(&real).unwrap().contains("'Renamed'"));
    assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
    // read-only: refused, and the editor goes on
    std::fs::set_permissions(&real, PermissionsExt::from_mode(0o400)).unwrap();
    set_attr(&mut ed, 36, "Name", json!("Again")).unwrap();
    let e = ed.save(None).unwrap_err();
    assert!(e.message.contains("read-only"), "{e}");
    std::fs::set_permissions(&real, PermissionsExt::from_mode(0o600)).unwrap();
    ed.save(None).unwrap();
    assert!(std::fs::read_to_string(&real).unwrap().contains("'Again'"));
    let _ = (std::fs::remove_file(&link), std::fs::remove_file(&real));
}

#[test]
fn concurrent_edits_of_one_file_are_all_kept() {
    let src = base_file("concurrent_edits.ifc");
    let threads: Vec<_> = (1..=12)
        .map(|i| {
            let src = src.clone();
            std::thread::spawn(move || {
                let spec = json!({"ops": [{"op": "set_property", "element": 36, "pset": "Pset_WallCommon", "name": format!("k{i}"), "value": i}]});
                ifcnext_edit::json::edit(&src, None, &spec).unwrap();
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let m = Model::open(&src).unwrap();
    let idx = ifcnext::meta::pset_index(&m);
    let p: Json = serde_json::from_str(&ifcnext::meta::properties_json(&m, &idx, 36)).unwrap();
    for i in 1..=12 {
        assert_eq!(p["Pset_WallCommon"][format!("k{i}")], json!(i), "k{i} lost: {p}");
    }
}

#[test]
fn edit_output_exists_check_is_atomic() {
    let src = base_file("exists_src.ifc");
    let out = tmp("exists_out.ifc");
    let _ = std::fs::remove_file(&out);
    let spec = json!({"ops": [{"op": "set_attribute", "id": 36, "attribute": "Name", "value": "x"}]});
    let wins: usize = (0..8)
        .map(|_| {
            let (src, out, spec) = (src.clone(), out.clone(), spec.clone());
            std::thread::spawn(move || ifcnext_edit::json::edit_with(&src, Some(&out), &spec, false))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|t| t.join().unwrap())
        .filter(|r| match r {
            Ok(_) => true,
            Err(e) => {
                assert!(e.message.contains("exists (pass"), "{e}");
                false
            }
        })
        .count();
    assert_eq!(wins, 1);
}

#[test]
fn saving_in_place_over_a_changed_file_is_a_conflict() {
    let src = base_file("conflict.ifc");
    let mut a = Editor::open(&src).unwrap();
    let mut b = Editor::open(&src).unwrap();
    a.call("set_attribute", &json!({"id": 36, "attribute": "Name", "value": "A"}), &[]).unwrap();
    b.call("set_attribute", &json!({"id": 36, "attribute": "Description", "value": "B"}), &[]).unwrap();
    let ra = a.save(None);
    let rb = b.save(None);
    // whichever saved first wins; the other is told instead of losing the first update
    let errs: Vec<String> = [ra, rb].into_iter().filter_map(|r| r.err().map(|e| e.message)).collect();
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].starts_with("conflict:") || errs[0].starts_with("cannot write"), "{errs:?}");
}

#[test]
fn a_refused_save_leaves_no_temporary_file() {
    let dir = tmp("refused_save_dir");
    std::fs::create_dir_all(&dir).unwrap();
    let mut ed = base();
    // the target is a folder: renaming over it fails
    let target = dir.join("is_a_dir.ifc");
    std::fs::create_dir_all(&target).unwrap();
    assert!(ed.save(Some(&target)).is_err());
    let left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tmp")).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_property_set_without_its_list_is_an_error_not_a_panic() {
    // #38 has no HasProperties list (argument 4): adding a property must fail cleanly
    let ifc = BASE.replace("#38=IFCPROPERTYSET('09JI45H5XK4hRDsIF_w7JN',#5,'Pset_WallCommon',$,(#37));", "#38=IFCPROPERTYSET('09JI45H5XK4hRDsIF_w7JN',#5,'Pset_WallCommon',$);");
    let mut ed = Editor::from_bytes(tmp("short_pset.ifc"), ifc.into_bytes()).unwrap();
    let e = ed.call("set_property", &json!({"element": 36, "pset": "Pset_WallCommon", "name": "New", "value": 1}), &[]).unwrap_err();
    assert!(e.message.contains("#38 is malformed"), "{e:?}");
    assert_eq!(ed.counts(), (0, 0, 0), "nothing changed");
    // a shared set is copied: the copy needs the list too
    let ifc = BASE
        .replace("#38=IFCPROPERTYSET('09JI45H5XK4hRDsIF_w7JN',#5,'Pset_WallCommon',$,(#37));", "#38=IFCPROPERTYSET('09JI45H5XK4hRDsIF_w7JN',#5,'Pset_WallCommon');")
        .replace("$,$,(#36),#38);", "$,$,(#36,#54),#38);");
    let mut ed = Editor::from_bytes(tmp("short_shared_pset.ifc"), ifc.into_bytes()).unwrap();
    let e = ed.call("set_property", &json!({"element": 36, "pset": "Pset_WallCommon", "name": "New", "value": 1}), &[]).unwrap_err();
    assert!(e.message.contains("#38 is malformed"), "{e:?}");
    assert_eq!(ed.counts(), (0, 0, 0));
}

#[test]
fn a_real_attribute_must_be_finite() {
    let mut ed = base();
    for bad in ["NaN", "inf", "-infinity", "x"] {
        let e = set_attr(&mut ed, 28, "Elevation", json!(bad)).unwrap_err();
        assert!(e.contains("is not a number"), "{bad}: {e}");
    }
    assert_eq!(ed.counts(), (0, 0, 0));
    assert_eq!(set_attr(&mut ed, 28, "Elevation", json!("2.5")).unwrap()["set"]["Elevation"], 9);
    assert!(line(&text(&mut ed), 28).ends_with(",2.5);"));
}

/// A value whose object has no `value` was read as `null` and removed the property: also a table
/// value written back as it was read. A `unit` next to the number was ignored.
#[test]
fn a_value_that_is_not_understood_removes_nothing() {
    let mut ed = base();
    let wall = Model::from_bytes(text(&mut ed).into_bytes()).unwrap().by_type("IFCWALL").next().unwrap().id();
    let mut set = |op: &str, value: Json| {
        let req = json!({"element": wall, if op == "set_quantity" { "qto" } else { "pset" }: "Checked", "name": "N", "value": value});
        ed.call(op, &req, &[]).map(|_| ()).map_err(|e| e.to_string())
    };
    set("set_property", json!(5)).unwrap();
    for (value, why) in [
        (json!({"defining": [1], "defined": [3]}), "\"defin"),
        (json!({"valeu": 3}), "\"valeu\" is not a part of a value (type, value)"),
        (json!({"type": "IfcLabel"}), "needs \"value\""),
        (json!({}), "needs \"value\""),
        (json!({"value": 3, "unit": "m"}), "numbers are in the project's unit"),
        (json!({"value": [3], "unit": "m"}), "numbers are in the project's unit"),
    ] {
        let refused = set("set_property", value.clone()).unwrap_err();
        assert!(refused.contains(why), "{value}: {refused}");
    }
    let refused = set("set_quantity", json!({"value": 3, "unit": "m"})).unwrap_err();
    assert!(refused.contains("numbers are in the project's unit"), "{refused}");
    // more digits than an integer of 64 bits
    set("set_property", json!({"type": "IfcInteger", "value": 1e20})).unwrap();
    let all = text(&mut ed);
    assert!(all.contains("IFCPROPERTYSINGLEVALUE('N',$,IFCINTEGER(100000000000000000000),$)"), "{all}");
    let req = json!({"element": wall, "pset": "Checked", "name": "N", "value": {"value": null}});
    ed.call("set_property", &req, &[]).unwrap();
    assert!(!text(&mut ed).contains("'Checked'"), "null, said so, removes it");
}

/// A wall (#100) of type #110 whose set #200 it gets by a relationship and
/// the type lists in HasPropertySets.
fn shared_with_type() -> Editor {
    let s = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('P0000000000000000000a1',$,'P',$,$,$,$,(#20),#10);\n#10=IFCUNITASSIGNMENT((#11));\n#11=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);\n#21=IFCAXIS2PLACEMENT3D(#22,$,$);\n#22=IFCCARTESIANPOINT((0.,0.,0.));\n\
#50=IFCBUILDINGSTOREY('S000000000000000000001',$,'Level 1',$,$,#51,$,$,.ELEMENT.,0.);\n#51=IFCLOCALPLACEMENT($,#21);\n#60=IFCRELAGGREGATES('R000000000000000000001',$,$,$,#1,(#50));\n\
#100=IFCWALL('W000000000000000000001',$,'w',$,$,$,$,$,$);\n\
#110=IFCWALLTYPE('T000000000000000000001',$,'wt',$,$,(#200),$,$,$,.STANDARD.);\n\
#200=IFCPROPERTYSET('PS00000000000000000001',$,'Pset_X',$,(#201));\n#201=IFCPROPERTYSINGLEVALUE('A',$,IFCLABEL('x'),$);\n\
#210=IFCRELDEFINESBYPROPERTIES('RD0000000000000000001',$,$,$,(#100),#200);\n\
#220=IFCRELDEFINESBYTYPE('RT0000000000000000001',$,$,$,(#100),#110);\n\
#230=IFCRELCONTAINEDINSPATIALSTRUCTURE('RC0000000000000000001',$,$,$,(#100),#50);\nENDSEC;\nEND-ISO-10303-21;\n";
    Editor::from_bytes(tmp("type_pset.ifc"), s.as_bytes().to_vec()).unwrap()
}

#[test]
fn a_set_shared_with_a_type_is_copied_before_it_changes() {
    let mut ed = shared_with_type();
    ed.call("set_property", &json!({"element": 100, "pset": "Pset_X", "name": "A", "value": "changed"}), &[]).unwrap();
    let t = text(&mut ed);
    // the type keeps its set and its value; the wall gets a copy
    assert!(line(&t, 110).contains("(#200)"), "{t}");
    assert!(line(&t, 201).contains("IFCLABEL('x')"), "{t}");
    assert!(!line(&t, 210).contains("#200)"), "the wall's relationship names the copy: {t}");
    assert!(t.contains("IFCLABEL('changed')"), "{t}");
    let m = Model::from_bytes(ed.to_bytes().unwrap()).unwrap();
    assert!(m.get(200).is_some());
}

#[test]
fn removing_the_last_property_of_a_set_a_type_uses_keeps_it_for_the_type() {
    let mut ed = shared_with_type();
    ed.call("set_property", &json!({"element": 100, "pset": "Pset_X", "name": "A", "value": null}), &[]).unwrap();
    let t = text(&mut ed);
    // the type still points at an existing set, with its property
    assert!(line(&t, 110).contains("(#200)"), "{t}");
    assert!(line(&t, 200).contains("(#201)"), "{t}");
    assert!(line(&t, 201).contains("IFCLABEL('x')"), "{t}");
    let m = Model::from_bytes(t.into_bytes()).unwrap();
    assert!(dangling(&m).is_empty(), "{:?}", dangling(&m));
}

#[test]
fn a_global_id_set_by_index_is_checked_as_by_name() {
    let mut ed = base();
    for bad in [json!("not a guid"), json!("x".repeat(22)), json!(5), json!(true)] {
        let e = set_index(&mut ed, 36, json!(0), bad.clone()).unwrap_err();
        assert!(e.contains("GlobalId") || e.contains("not a valid value"), "{bad}: {e}");
        let e2 = set_index(&mut ed, 36, json!("0"), bad.clone()).unwrap_err();
        assert!(e2.contains("GlobalId") || e2.contains("not a valid value"), "{bad}: {e2}");
    }
    assert_eq!(ed.counts(), (0, 0, 0));
    let g = "3vB2YO$MX4xv5uCqZZG0Xq";
    set_index(&mut ed, 36, json!(0), json!(g)).unwrap();
    assert!(line(&text(&mut ed), 36).contains(&format!("('{g}',")));
}

fn set_index(ed: &mut Editor, id: u64, index: Json, value: Json) -> Result<Json, String> {
    ed.call("set_attribute", &json!({"id": id, "attribute": index, "value": value}), &[]).map_err(|e| e.message)
}

/// The statement `#id` of a saved file, as bytes.
fn line_bytes(file: &[u8], id: u64) -> Vec<u8> {
    let start = format!("#{id}=");
    file.split(|&b| b == b'\n').find(|l| l.starts_with(start.as_bytes())).unwrap_or_else(|| panic!("no #{id}")).to_vec()
}

#[test]
fn a_raw_step_value_cannot_swallow_the_file() {
    let mut ed = base();
    for bad in ["$) /* ", "$ /* ", "$,$", "1) /* x */", "", "'a", "$);#99=IFCWALL("] {
        let e = set_index(&mut ed, 36, json!(3), json!({"step": bad})).unwrap_err();
        assert!(e.contains("raw STEP value"), "{bad:?}: {e}");
    }
    assert_eq!(ed.counts(), (0, 0, 0));
    set_index(&mut ed, 36, json!(3), json!({"step": "'a' /* , */"})).unwrap();
    let m = Model::from_bytes(ed.to_bytes().unwrap()).unwrap();
    assert_eq!(m.len(), base().len() as usize);
    assert_eq!(m.args(36).unwrap()[3].as_str().unwrap(), "a");
    assert_eq!(m.args(36).unwrap().len(), 9);
}

/// Every kind of edit on entities with Latin-1 strings and comments: the
/// bytes of the attributes not asked for stay.
#[test]
fn untouched_attributes_keep_their_bytes() {
    let latin = BASE
        .replace("#36=IFCWALL('07BQbOyRzVHxxkNE484XqT',#5,$,$,$,#33,", "#36=IFCWALL(/* id, (1) */'07BQbOyRzVHxxkNE484XqT', #5,/* a,b' */'Old','Caf@',$,#33,")
        .replace("#37=IFCPROPERTYSINGLEVALUE('ABCDEFGHIJKLMNOPQRSTUV',$,", "#37=IFCPROPERTYSINGLEVALUE('A','Caf@',")
        .replace("'Pset_WallCommon',$,(#37)", "'Pset_WallCommon','Caf@',(/* , */#37)")
        .replace("#39=IFCRELDEFINESBYPROPERTIES('2csvUcr9zMouwxlaCxd7EB',#5,$,$,(#36)", "#39=IFCRELDEFINESBYPROPERTIES('2csvUcr9zMouwxlaCxd7EB',#5,'Caf@',$,(#36,#54)")
        .replace("'31fNNSv$1NDe148$I6_ho_',#5,$,$,(#36)", "'31fNNSv$1NDe148$I6_ho_',#5,'Caf@',$,(#36,/* , */#54)");
    let bytes: Vec<u8> = latin.bytes().map(|b| if b == b'@' { 0xe9 } else { b }).collect();
    let open = || Editor::from_bytes(tmp("latin.ifc"), bytes.clone()).unwrap();

    let mut ed = open();
    ed.call("set_attribute", &json!({"id": 36, "attributes": {"Name": "New"}}), &[]).unwrap();
    let file = ed.to_bytes().unwrap();
    assert_eq!(line_bytes(&file, 36), b"#36=IFCWALL(/* id, (1) */'07BQbOyRzVHxxkNE484XqT', #5,/* a,b' */'New','Caf\xe9',$,#33,#35,$,.STANDARD.);");

    // a property of a shared set: the copied set, the relationship and the property
    let mut ed = open();
    ed.call("set_property", &json!({"element": 36, "pset": "Pset_WallCommon", "properties": {"A": "y", "B": 1}}), &[]).unwrap();
    let file = ed.to_bytes().unwrap();
    assert!(line_bytes(&file, 39).windows(6).any(|w| w == b"'Caf\xe9'"));
    let copy = file.split(|&b| b == b'\n').filter(|l| l.windows(24).any(|w| w == b"'Pset_WallCommon','Caf\xe9'")).count();
    assert_eq!(copy, 2);
    assert!(!file.windows(3).any(|w| w == b"\xef\xbf\xbd"));

    // an added element joins the storey; a deleted one leaves it
    let mut ed = open();
    ed.call("box", &json!({"storey": "L1", "min": [0, 0, 0], "max": [1, 1, 1]}), &[]).unwrap();
    ed.call("delete_element", &json!({"id": 36}), &[]).unwrap();
    let file = ed.to_bytes().unwrap();
    assert!(line_bytes(&file, 53).windows(6).any(|w| w == b"'Caf\xe9'"));
    assert!(!file.windows(3).any(|w| w == b"\xef\xbf\xbd"));
    let m = Model::from_bytes(file).unwrap();
    assert!(dangling(&m).is_empty(), "{:?}", dangling(&m));
    assert_eq!(m.args(53).unwrap()[4].as_refs().len(), 2);
}

#[test]
fn a_type_object_keeps_its_sets_in_has_property_sets() {
    let type_sets = |ed: &mut Editor| Model::from_bytes(ed.to_bytes().unwrap()).unwrap().args(110).unwrap()[5].as_refs();
    // the set is shared with the wall: the type gets a copy, the wall keeps its value
    let mut ed = shared_with_type();
    ed.call("set_property", &json!({"element": 110, "pset": "Pset_X", "name": "A", "value": "type"}), &[]).unwrap();
    let t = text(&mut ed);
    assert_eq!(t.matches("IFCRELDEFINESBYPROPERTIES").count(), 1, "{t}");
    assert!(line(&t, 201).contains("IFCLABEL('x')") && t.contains("IFCLABEL('type')"), "{t}");
    let copy = type_sets(&mut ed);
    assert!(copy.len() == 1 && copy[0] != 200, "{t}");
    // now its own: changed in place; new sets are added to the list
    ed.call("set_property", &json!({"element": 110, "pset": "Pset_X", "name": "A", "value": "again"}), &[]).unwrap();
    assert_eq!(type_sets(&mut ed), copy);
    ed.call("set_quantity", &json!({"element": 110, "qto": "Qto_X", "name": "Width", "value": 0.2}), &[]).unwrap();
    assert_eq!(type_sets(&mut ed).len(), 2);
    // removing the last member removes the set, the last set leaves `$`
    ed.call("set_property", &json!({"element": 110, "pset": "Pset_X", "name": "A", "value": null}), &[]).unwrap();
    ed.call("set_quantity", &json!({"element": 110, "qto": "Qto_X", "name": "Width", "value": null}), &[]).unwrap();
    let t = text(&mut ed);
    assert!(line(&t, 110).contains("'wt',$,$,$,$"), "{t}");
    assert_eq!(t.matches("IFCPROPERTYSET(").count() + t.matches("IFCELEMENTQUANTITY(").count(), 1, "{t}");
    let m = Model::from_bytes(t.into_bytes()).unwrap();
    assert!(dangling(&m).is_empty(), "{:?}", dangling(&m));
    // the writer's `pset` attaches by relationship, which must not name a type
    let e = ed.call("pset", &json!({"element": 110, "name": "P", "properties": {"A": 1}}), &[]).unwrap_err();
    assert!(e.message.contains("#110 is not an object"), "{e}");
}

#[test]
fn only_objects_have_property_sets() {
    let mut ed = base();
    for id in [13, 33, 35, 37, 38, 39, 49] {
        let e = ed.call("set_property", &json!({"element": id, "pset": "P", "name": "A", "value": 1}), &[]).unwrap_err();
        assert!(e.message.contains("have property sets"), "#{id}: {e}");
        let e = ed.call("set_quantity", &json!({"element": id, "qto": "Q", "name": "Width", "value": 1}), &[]).unwrap_err();
        assert!(e.message.contains("have property sets"), "#{id}: {e}");
    }
    assert_eq!(ed.counts(), (0, 0, 0));
    for id in [22, 24, 28, 36, 54, 55] {
        ed.call("set_property", &json!({"element": id, "pset": "P", "name": "A", "value": 1}), &[]).unwrap();
    }
}

#[test]
fn an_integer_property_does_not_round_a_fraction() {
    let ifc = BASE.replace("$,IFCLABEL('x'),$);", "$,IFCINTEGER(2),$);");
    let mut ed = Editor::from_bytes(tmp("integer.ifc"), ifc.into_bytes()).unwrap();
    let mut set = |value: Json| {
        ed.call("set_property", &json!({"element": 36, "pset": "Pset_WallCommon", "name": "ABCDEFGHIJKLMNOPQRSTUV", "value": value}), &[]).unwrap();
        line(&text(&mut ed), 37)
    };
    assert!(set(json!(3.0)).contains("IFCINTEGER(3)"));
    assert!(set(json!(2.5)).contains("IFCREAL(2.5)"));
}

#[test]
fn a_global_id_cannot_be_cleared() {
    let mut ed = base();
    for bad in [json!(null), json!({"step": "$"}), json!({"type": "IfcLabel", "value": "x"})] {
        assert!(set_attr(&mut ed, 36, "GlobalId", bad.clone()).is_err(), "{bad}");
        assert!(set_index(&mut ed, 36, json!(0), bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(ed.counts(), (0, 0, 0));
}

#[test]
fn removing_a_quantity_of_a_missing_set_creates_nothing() {
    let mut ed = base();
    let r = ed.call("set_quantity", &json!({"element": 36, "qto": "Qto_None", "name": "Width", "value": null}), &[]).unwrap();
    assert_eq!(r, json!({"element": 36, "qto": null, "created": false}));
    assert_eq!(ed.counts(), (0, 0, 0));
}

#[test]
fn a_placement_shared_with_a_linear_element_stays() {
    let ifc = BASE.replace("#55=", "#56=IFCLINEARELEMENT('1YiFkWFuXTUBRCLPUq1M3r',#5,'L',$,$,#33,$);\n#55=");
    let mut ed = Editor::from_bytes(tmp("linear.ifc"), ifc.into_bytes()).unwrap();
    ed.call("delete_element", &json!({"id": 36}), &[]).unwrap();
    let m = Model::from_bytes(ed.to_bytes().unwrap()).unwrap();
    assert!(dangling(&m).is_empty(), "{:?}", dangling(&m));
}

#[test]
fn a_set_given_by_two_relationships_is_copied_for_one() {
    // the wall and the port each get #38 by a relationship of their own
    let ifc = BASE.replace("#55=", "#56=IFCRELDEFINESBYPROPERTIES('1YiFkWFuXTUBRCLPUq1M3r',#5,$,$,(#55),#38);\n#55=");
    let mut ed = Editor::from_bytes(tmp("two_rels.ifc"), ifc.into_bytes()).unwrap();
    let r = ed.call("set_property", &json!({"element": 55, "pset": "Pset_WallCommon", "name": "New", "value": 1}), &[]).unwrap();
    assert_eq!(r, json!({"element": 55, "pset": 57, "created": false}));
    let t = text(&mut ed);
    // its relationship names the copy; no other relationship is made
    assert!(line(&t, 56).ends_with("(#55),#57);"), "{t}");
    assert!(line(&t, 39).ends_with("(#36),#38);"), "{t}");
    assert!(line(&t, 38).ends_with("(#37));") && line(&t, 57).ends_with("(#37,#58));"), "{t}");
    assert_eq!(t.matches("IFCRELDEFINESBYPROPERTIES").count(), 3, "{t}");
}

#[test]
fn quantities_keep_or_change_their_type() {
    let mut ed = base();
    let mut set = |name: &str, value: Json| ed.call("set_quantity", &json!({"element": 36, "qto": "Qto_WallBaseQuantities", "quantities": {name: value}}), &[]).map(|_| text(&mut ed)).map_err(|e| e.message);
    // same type: the quantity is changed in place
    let t = set("Width", json!(0.3)).unwrap();
    assert!(line(&t, 46).contains("IFCQUANTITYLENGTH('Width',$,$,0.3,$)"), "{t}");
    // another type: a new quantity takes its place in the list
    let t = set("Width", json!({"type": "count", "value": 2})).unwrap();
    assert!(!t.contains("#46=") && line(&t, 56).contains("IFCQUANTITYCOUNT('Width',$,$,2.,$)"), "{t}");
    assert!(line(&t, 47).ends_with("(#40,#41,#42,#43,#44,#45,#56));"), "{t}");
    // a new one is added at the end, of the type its name tells
    let t = set("GrossFootprintArea", json!(1)).unwrap();
    assert!(line(&t, 57).contains("IFCQUANTITYAREA(") && line(&t, 47).ends_with(",#56,#57));"), "{t}");
}

/// `n` walls with a property set each, and the ids and GlobalIds of the walls.
fn many_walls(name: &str, n: usize) -> (PathBuf, Vec<(u64, String)>) {
    let path = tmp(name);
    let mut ed = Editor::from_bytes(&path, BASE.as_bytes().to_vec()).unwrap();
    for i in 0..n {
        let wall = json!({"storey": "L1", "name": format!("W{i}"), "start": [i, 0], "end": [i, 5], "height": 3, "thickness": 0.2});
        ed.call("wall", &wall, &[]).unwrap();
    }
    ed.save(Some(&path)).unwrap();
    let m = Model::open(&path).unwrap();
    let walls = m.by_type("IFCWALL").filter(|e| e.id() != 36).map(|e| (e.id(), e.args().unwrap()[0].as_str().unwrap().into_owned())).collect();
    (path, walls)
}

/// How many entities the edited file has; nothing in it may point at one that is gone.
fn checked_len(ed: &mut Editor) -> usize {
    let m = Model::from_bytes(ed.to_bytes().unwrap()).unwrap();
    for e in m.iter() {
        for r in e.args().unwrap().iter().flat_map(Value::as_refs) {
            assert!(m.contains(r), "#{} points at #{r}, which is gone", e.id());
        }
    }
    m.len()
}

#[test]
fn deleting_one_by_one_is_deleting_at_once() {
    let (path, walls) = many_walls("one_by_one.ifc", 40);
    assert_eq!(walls.len(), 40);
    let (mut each, mut all) = (Editor::open(&path).unwrap(), Editor::open(&path).unwrap());
    for (k, (id, guid)) in walls.iter().enumerate().take(30) {
        // edits in between, and one that fails, keep what the deletes look up right
        each.call("set_property", &json!({"element": guid, "pset": "P", "name": "A", "value": k}), &[]).unwrap();
        assert!(each.call("delete_element", &json!({"ids": [id, 999_999]}), &[]).is_err());
        let gone = each.call("delete_element", &json!({"id": guid}), &[]).unwrap();
        assert_eq!(gone["deleted"], json!([id]));
        assert!(each.find_guid(guid).is_none());
    }
    all.delete(&walls[..30].iter().map(|w| w.0).collect::<Vec<_>>()).unwrap();
    assert_eq!(checked_len(&mut each), checked_len(&mut all));
    for (id, guid) in &walls[30..] {
        assert_eq!(each.find_guid(guid), Some(*id));
    }
}

#[test]
fn new_elements_between_edits_know_the_file_as_it_is() {
    let (path, walls) = many_walls("between.ifc", 5);
    let mut ed = Editor::open(&path).unwrap();
    let wall = |storey: &str| json!({"storey": storey, "start": [0, 0], "end": [0, 5], "height": 3, "thickness": 0.2});
    ed.call("wall", &wall("L1"), &[]).unwrap();
    // the storey under its new name only, a deleted wall no longer
    ed.call("set_attribute", &json!({"id": 28, "attribute": "Name", "value": "Ground"}), &[]).unwrap();
    ed.call("wall", &wall("Ground"), &[]).unwrap();
    ed.call("delete_element", &json!({"id": walls[0].0}), &[]).unwrap();
    assert!(ed.call("wall", &wall("L1"), &[]).is_err());
    let on = |id: u64| json!({"element": id, "name": "P", "properties": {"A": 1}});
    assert!(ed.call("pset", &on(walls[0].0), &[]).is_err());
    ed.call("pset", &on(walls[1].0), &[]).unwrap();
    checked_len(&mut ed);
}

#[test]
fn a_delete_takes_the_representations_nothing_else_uses() {
    let deleted = |more: &str| {
        let ifc = BASE.replace("#55=", &format!("{more}\n#55="));
        let mut ed = Editor::from_bytes(tmp("representations.ifc"), ifc.into_bytes()).unwrap();
        ed.call("delete_element", &json!({"id": 36}), &[]).unwrap();
        let t = text(&mut ed);
        assert!(dangling(&Model::from_bytes(t.clone().into_bytes()).unwrap()).is_empty(), "{t}");
        assert!(!t.contains("#35="), "{t}");
        t
    };
    // IFC needs a shape representation to be in a shape, a map or an aspect
    let t = deleted("");
    assert!(!t.contains("IFCSHAPEREPRESENTATION") && t.contains("#32=IFCEXTRUDEDAREASOLID"), "{t}");
    // IFC2X3 also allows the supertype of the product shape (AutoCAD Architecture 2010)
    let mut ed = Editor::from_bytes(tmp("representations.ifc"), BASE.replace("IFCPRODUCTDEFINITIONSHAPE", "IFCPRODUCTREPRESENTATION").into_bytes()).unwrap();
    ed.call("delete_element", &json!({"id": 36}), &[]).unwrap();
    let t = text(&mut ed);
    assert!(!t.contains("IFCPRODUCTREPRESENTATION") && !t.contains("IFCSHAPEREPRESENTATION"), "{t}");
    // each of these still uses it
    for user in ["#60=IFCREPRESENTATIONMAP(#16,#34);", "#60=IFCSHAPEASPECT((#34),$,$,.U.,#61);\n#61=IFCREPRESENTATIONMAP(#16,#34);", "#60=IFCBUILDINGELEMENTPROXY('1YiFkWFuXTUBRCLPUq1M3r',#5,$,$,$,#27,#61,$,$);\n#61=IFCPRODUCTDEFINITIONSHAPE($,$,(#34));"] {
        let t = deleted(user);
        assert!(t.contains("#34=IFCSHAPEREPRESENTATION"), "{user}\n{t}");
    }
    // a layer does not keep it: it loses it, and goes when nothing is left on it
    let t = deleted("#60=IFCPRESENTATIONLAYERASSIGNMENT('A-WALL',$,(#34,#32),$);\n#61=IFCPRESENTATIONLAYERWITHSTYLE('A-ONLY',$,(#34),$,.T.,.F.,.F.,());");
    assert!(!t.contains("IFCSHAPEREPRESENTATION") && !t.contains("A-ONLY"), "{t}");
    assert!(line(&t, 60).ends_with("'A-WALL',$,(#32),$);"), "{t}");
}

/// BASE with more statements before its end.
fn base_with(more: &str) -> Editor {
    let at = BASE.rfind("ENDSEC;").unwrap();
    let text = format!("{}{more}{}", &BASE[..at], &BASE[at..]);
    Editor::from_bytes(tmp("base_with.ifc"), text.into_bytes()).unwrap()
}

/// The line of `#id`, empty when it is deleted.
fn statement(t: &str, id: u64) -> String {
    let p = format!("#{id}=");
    t.lines().find(|l| l.starts_with(&p)).unwrap_or_default().to_string()
}

/// What a deleted storey, building or site holds moves up to its parent.
#[test]
fn contents_of_a_deleted_spatial_element_move_up() {
    let relating = |ed: &mut Editor| {
        let t = text(ed);
        (statement(&t, 52), statement(&t, 53))
    };
    // the building: its storey goes to the site, the wall stays in the storey
    let mut ed = base();
    let d = ed.call("delete_element", &json!({"id": 26}), &[]).unwrap();
    assert_eq!((&d["deleted"], &d["updated"]), (&json!([26]), &json!(1)), "{d}");
    let (storeys, walls) = relating(&mut ed);
    assert!(storeys.ends_with("#24,(#28));") && walls.ends_with("(#36),#28);"), "{storeys} {walls}");
    // the storey: its wall goes to the building
    let mut ed = base();
    ed.call("delete_element", &json!({"id": 28}), &[]).unwrap();
    let (storeys, walls) = relating(&mut ed);
    assert!(storeys.is_empty() && walls.ends_with("(#36),#26);"), "{storeys} {walls}");
    // all but the project: storeys can be there, walls cannot, and are in no place then
    let mut ed = base();
    let d = ed.call("delete_element", &json!({"ids": [24, 26]}), &[]).unwrap();
    assert!(relating(&mut ed).0.ends_with("#22,(#28));") && d.get("without_place").is_none(), "{d}");
    let d = ed.call("delete_element", &json!({"id": 28}), &[]).unwrap();
    assert_eq!(d["without_place"], json!([36]));
    let t = text(&mut ed);
    assert!(statement(&t, 53).is_empty() && !statement(&t, 36).is_empty());
    // the wall goes too: nothing is left to move
    let mut ed = base();
    let d = ed.call("delete_element", &json!({"ids": [24, 26, 28, 36]}), &[]).unwrap();
    assert!(d.get("without_place").is_none(), "{d}");
    assert_eq!(relating(&mut ed), (String::new(), String::new()));
    // elements are still added to the file
    let mut ed = base();
    ed.call("delete_element", &json!({"id": 26}), &[]).unwrap();
    ed.call("wall", &json!({"storey": "L1", "start": [0, 0], "end": [3, 0], "thickness": 0.2, "height": 3}), &[]).unwrap();
    let m = Model::from_bytes(ed.to_bytes().unwrap()).unwrap();
    assert_eq!((m.by_type("IFCWALL").len(), dangling(&m)), (2, vec![]));
}

/// Features added to an element and its ports go with it, a port alone leaves
/// the element, and a material usage goes when nothing uses it any more.
#[test]
fn a_delete_takes_features_ports_and_material_usages() {
    const MORE: &str = "\
#60=IFCPROJECTIONELEMENT('1aiFkWFuXTUBRCLPUq1M3r',#5,'Rib',$,$,$,$,$,$);
#61=IFCRELPROJECTSELEMENT('1biFkWFuXTUBRCLPUq1M3r',#5,$,$,#36,#60);
#62=IFCSURFACEFEATURE('1ciFkWFuXTUBRCLPUq1M3r',#5,'Mark',$,$,$,$,$,$);
#63=IFCRELADHERESTOELEMENT('1diFkWFuXTUBRCLPUq1M3r',#5,$,$,#36,(#62));
#64=IFCRELCONNECTSPORTTOELEMENT('1eiFkWFuXTUBRCLPUq1M3r',#5,$,$,#55,#36);
#65=IFCMATERIALLAYER(#49,0.2,$,$,$,$,$);
#66=IFCMATERIALLAYERSET((#65),'W',$);
#67=IFCMATERIALLAYERSETUSAGE(#66,.AXIS2.,.POSITIVE.,0.,$);
#68=IFCWALL('1fiFkWFuXTUBRCLPUq1M3r',#5,$,$,$,$,$,$,$);
#69=IFCRELASSOCIATESMATERIAL('1giFkWFuXTUBRCLPUq1M3r',#5,$,$,(#36),#67);
#70=IFCRELASSOCIATESMATERIAL('1hiFkWFuXTUBRCLPUq1M3r',#5,$,$,(#68),#67);
";
    let mut ed = base_with(MORE);
    let d = ed.call("delete_element", &json!({"id": 36}), &[]).unwrap();
    assert_eq!(d["deleted"], json!([36, 55, 60, 62]), "{d}");
    let t = text(&mut ed);
    assert!([61, 63, 64, 69].iter().all(|&r| statement(&t, r).is_empty()), "{t}");
    assert!(!statement(&t, 67).is_empty(), "the other wall uses it");
    ed.call("delete_element", &json!({"id": 68}), &[]).unwrap();
    let t = text(&mut ed);
    assert!(statement(&t, 67).is_empty() && !statement(&t, 66).is_empty(), "the layers stay: {t}");
    let mut ed = base_with(MORE);
    assert_eq!(ed.call("delete_element", &json!({"ids": [55, 60]}), &[]).unwrap()["deleted"], json!([55, 60]));
}

/// An element or a type with two sets of one name: the value that is read is
/// the one that changes, and a removed one is gone from both.
#[test]
fn a_value_is_changed_in_the_set_it_is_read_from() {
    const MORE: &str = "\
#60=IFCPROPERTYSINGLEVALUE('a',$,IFCLABEL('1'),$);
#61=IFCPROPERTYSINGLEVALUE('b',$,IFCLABEL('1'),$);
#62=IFCPROPERTYSET('1aiFkWFuXTUBRCLPUq1M3r',#5,'P',$,(#60,#61));
#63=IFCPROPERTYSINGLEVALUE('b',$,IFCLABEL('2'),$);
#64=IFCPROPERTYSINGLEVALUE('c',$,IFCLABEL('2'),$);
#65=IFCPROPERTYSET('1biFkWFuXTUBRCLPUq1M3r',#5,'P',$,(#63,#64));
#66=IFCWALL('1ciFkWFuXTUBRCLPUq1M3r',#5,$,$,$,$,$,$,$);
#67=IFCRELDEFINESBYPROPERTIES('1diFkWFuXTUBRCLPUq1M3r',#5,$,$,(#66),#62);
#68=IFCRELDEFINESBYPROPERTIES('1eiFkWFuXTUBRCLPUq1M3r',#5,$,$,(#66),#65);
";
    let of_type = MORE.replace("#66=IFCWALL('1ciFkWFuXTUBRCLPUq1M3r',#5,$,$,$,$,$,$,$)", "#66=IFCWALLTYPE('1ciFkWFuXTUBRCLPUq1M3r',#5,'T',$,$,(#62,#65),$,$,$,.STANDARD.)");
    let of_type: String = of_type.lines().filter(|l| !l.starts_with("#67") && !l.starts_with("#68")).map(|l| format!("{l}\n")).collect();
    for more in [MORE, &of_type] {
        let mut ed = base_with(more);
        let r = ed.call("set_property", &json!({"element": 66, "pset": "P", "properties": {"a": "A", "b": "B", "c": "C", "d": "D"}}), &[]).unwrap();
        assert_eq!(r["created"], json!(false), "{r}");
        let t = text(&mut ed);
        for (id, value) in [(60, "'A'"), (61, "'1'"), (63, "'B'"), (64, "'C'")] {
            assert!(statement(&t, id).contains(value), "#{id}: {}", statement(&t, id));
        }
        // a new one goes where it is read last
        assert!(statement(&t, 62).contains("(#60,#61)") && statement(&t, 65).contains("(#63,#64,#"), "{t}");
        // removed from both, the set left empty goes as well
        ed.call("set_property", &json!({"element": 66, "pset": "P", "properties": {"b": null, "a": null}}), &[]).unwrap();
        let t = text(&mut ed);
        assert!([60, 61, 62, 63].iter().all(|&id| statement(&t, id).is_empty()) && !statement(&t, 65).is_empty(), "{t}");
        assert_eq!(dangling(&Model::from_bytes(t.into_bytes()).unwrap()), Vec::<String>::new());
    }
}

/// Queries show a value with a unit of its own in the project's: an edit takes it
/// in that one too, so that what was read can be written back, and says so once.
#[test]
fn an_edit_is_in_the_unit_that_queries_give() {
    const MORE: &str = "\
#60=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#61=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#62=IFCPROPERTYSINGLEVALUE('gap',$,IFCLENGTHMEASURE(30.),#60);
#63=IFCPROPERTYSINGLEVALUE('same',$,IFCLENGTHMEASURE(30.),#61);
#64=IFCPROPERTYSINGLEVALUE('none',$,IFCLENGTHMEASURE(30.),$);
#65=IFCPROPERTYLISTVALUE('list',$,(IFCLENGTHMEASURE(30.)),#60);
#66=IFCPROPERTYBOUNDEDVALUE('bounds',$,IFCLENGTHMEASURE(30.),$,#60,$);
#67=IFCPROPERTYSET('1aiFkWFuXTUBRCLPUq1M3r',#5,'P',$,(#62,#63,#64,#65,#66,#73));
#73=IFCPROPERTYENUMERATEDVALUE('step',$,(IFCLENGTHMEASURE(30.)),#74);
#74=IFCPROPERTYENUMERATION('Steps',(IFCLENGTHMEASURE(30.),IFCLENGTHMEASURE(60.)),#60);
#68=IFCQUANTITYLENGTH('Length',$,#60,30.,$);
#69=IFCELEMENTQUANTITY('1biFkWFuXTUBRCLPUq1M3r',#5,'Q',$,$,(#68));
#70=IFCWALL('1ciFkWFuXTUBRCLPUq1M3r',#5,$,$,$,$,$,$,$);
#71=IFCRELDEFINESBYPROPERTIES('1diFkWFuXTUBRCLPUq1M3r',#5,$,$,(#70),#67);
#72=IFCRELDEFINESBYPROPERTIES('1eiFkWFuXTUBRCLPUq1M3r',#5,$,$,(#70),#69);
";
    // what queries give for `field`, and the line of the entity `id`, after the edit
    let after = |op: &str, args: Json, id: u64, field: &str| {
        let mut ed = base_with(MORE);
        for _ in 0..2 {
            ed.call(op, &args, &[]).unwrap();
        }
        let (told, text) = (ed.warnings().to_vec(), text(&mut ed));
        let m = Model::from_bytes(text.clone().into_bytes()).unwrap();
        let mut read = String::new();
        let q = ifcnext::query::Query { types: vec!["IfcWall".into()], select: Some(vec![field.into()]), ..Default::default() };
        q.run(&m, |r| {
            if r.id == 70 {
                read = r.get(field).map(|v| v.to_text()).unwrap_or_default();
            }
            true
        })
        .unwrap();
        (told, statement(&text, id).to_string(), read)
    };
    let set = |id: u64, name: &str, value: Json| after("set_property", json!({"element": 70, "pset": "P", "name": name, "value": value}), id, &format!("P.{name}"));

    // the project is in metres: 0.031 m are 31 mm, and are read as 0.031 again
    let (told, line, read) = set(62, "gap", json!(0.031));
    assert_eq!(told, ["P.gap has a unit of its own: IFCLENGTHMEASURE(0.031), in the project's unit, was written as IFCLENGTHMEASURE(31.) in mm"]);
    assert!(line.contains("IFCLENGTHMEASURE(31.),#60"), "{line}");
    assert_eq!(read, "0.031");
    let (told, line, read) = set(65, "list", json!([0.001, 0.0025]));
    assert!(told.len() == 1 && line.contains("(IFCLENGTHMEASURE(1.),IFCLENGTHMEASURE(2.5)),#60"), "{line}");
    assert_eq!(read, "[0.001,0.0025]");
    // a bound that is not given stays
    let (told, line, _) = set(66, "bounds", json!({"lower": 0.01}));
    assert!(told.len() == 1 && line.contains("IFCLENGTHMEASURE(30.),IFCLENGTHMEASURE(10.),#60"), "{line}");
    let (told, line, read) = set(73, "step", json!(0.06));
    assert!(told.len() == 1 && line.contains("(IFCLENGTHMEASURE(60.)),#74"), "{line}");
    assert_eq!(read, "0.06", "an enumerated value has the unit of its enumeration");
    let (told, line, read) = after("set_quantity", json!({"element": 70, "qto": "Q", "name": "Length", "value": 0.031}), 68, "Q.Length");
    assert!(told.len() == 1 && line.contains("#60,31."), "{line}");
    assert_eq!(read, "0.031");

    // the unit of the project, no unit, a new property, a text: as given
    for (id, name) in [(63, "same"), (64, "none")] {
        let (told, line, _) = set(id, name, json!(31));
        assert!(told.is_empty() && line.contains("IFCLENGTHMEASURE(31.)"), "{told:?} {line}");
    }
    assert_eq!(set(62, "new", json!(31)).0, Vec::<String>::new());
    let told = set(62, "gap", json!("about 31")).0;
    assert!(told.len() == 1 && told[0].contains("is now an IFCLABEL"), "only that it is no length any more: {told:?}");
}

/// Files whose section keywords are not in capitals are read, so they can be edited:
/// the new entities go to the end of the data, not of the header.
#[test]
fn keywords_in_lower_case_can_be_edited() {
    let data = BASE.find("ENDSEC;").unwrap() + 7;
    let low = |s: &str| s.replace("ISO-10303-21", "iso-10303-21").replace("END-iso", "end-iso").replace("HEADER;", "header;").replace("ENDSEC;", "endsec;").replace("DATA;", "data;");
    for file in [low(BASE), format!("{}{}", &BASE[..data], low(&BASE[data..]))] {
        let mut ed = Editor::from_bytes("low.ifc", file.clone().into_bytes()).unwrap();
        let before = Model::from_bytes(file.clone().into_bytes()).unwrap();
        let door = before.by_type("IFCDOOR").chain(before.by_type("IFCWALL")).next().unwrap().id();
        ed.call("set_property", &json!({"element": door, "pset": "New", "name": "X", "value": "new value"}), &[]).unwrap();
        let out = text(&mut ed);
        let after = Model::from_bytes(out.clone().into_bytes()).unwrap_or_else(|e| panic!("{}: {out}", e.0));
        assert_eq!((after.len(), after.is_complete()), (before.len() + 3, true), "{out}");
        assert!(out.trim_end().ends_with("endsec;\nend-iso-10303-21;"), "{out}");
    }
}

/// A millimetre project with a wall #10 of the type #20: `sets` lists its own sets, `type_sets` those of the type.
fn measured(sets: &str, type_sets: &str, data: &str) -> Editor {
    let rels: String = sets.split(',').filter(|s| !s.is_empty()).enumerate().map(|(i, s)| format!("#{}=IFCRELDEFINESBYPROPERTIES('{:022}',$,$,$,(#10),{s});\n", 900 + i, 900 + i)).collect();
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
         #1=IFCPROJECT('{:022}',$,'p',$,$,$,$,$,#2);\n#2=IFCUNITASSIGNMENT((#3,#4));\n#3=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#4=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);\n\
         #5=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#6=IFCSIUNIT(*,.AREAUNIT.,.MILLI.,.SQUARE_METRE.);\n#10=IFCWALL('{:022}',$,'W',$,$,$,$,$,$);\n\
         #20=IFCWALLTYPE('{:022}',$,'T',$,$,{type_sets},$,$,$,.STANDARD.);\n#21=IFCRELDEFINESBYTYPE('{:022}',$,$,$,(#10),#20);\n{rels}{data}ENDSEC;\nEND-ISO-10303-21;\n",
        1, 10, 20, 21
    );
    let path = tmp(&format!("measured_{}.ifc", ifcnext_write::guid::new().replace('$', "-")));
    std::fs::write(&path, text).unwrap();
    Editor::open(&path).unwrap()
}

fn set(ed: &mut Editor, op: &str, set: &str, name: &str, value: Json) -> Result<Json, String> {
    let key = if op == "set_quantity" { "qto" } else { "pset" };
    ed.call(op, &json!({"element": 10, key: set, "name": name, "value": value}), &[]).map_err(|e| e.to_string())
}

/// The lines of the type that starts with `ty` after the edits.
fn lines_of(ed: &mut Editor, ty: &str) -> Vec<String> {
    text(ed).lines().filter(|l| l.split_once('=').is_some_and(|(_, l)| l.starts_with(ty))).map(|l| l.split_once('=').unwrap().1.to_string()).collect()
}

/// These were written, and broke a rule of the schema or could not be found again.
#[test]
fn names_and_values_that_ifc_does_not_have_are_refused() {
    let data = "#30=IFCPROPERTYSET('0000000000000000000030',$,'P',$,(#31,#32,#33,#34));\n#31=IFCPROPERTYSINGLEVALUE('On',$,IFCBOOLEAN(.T.),$);\n#32=IFCPROPERTYSINGLEVALUE('N',$,IFCINTEGER(3),$);\n\
                #33=IFCPROPERTYSINGLEVALUE('L',$,IFCLABEL('a'),$);\n#34=IFCPROPERTYSINGLEVALUE('',$,IFCLABEL('old'),$);\n#40=IFCELEMENTQUANTITY('0000000000000000000040',$,'Q',$,$,(#41));\n#41=IFCQUANTITYLENGTH('Width',$,$,500.,$);\n";
    let mut ed = measured("#30,#40", "$", data);
    let long = "x".repeat(256);
    for (op, set_name, name, value, says) in [
        ("set_property", "P", "", json!(1), "a property of P needs a name"),
        ("set_property", " ", "A", json!(1), "the property set needs a name"),
        ("set_property", "P", long.as_str(), json!(1), "256 characters"),
        ("set_quantity", "Q", "Width", json!(-1), "no quantity below 0"),
        ("set_quantity", "Q", "", json!(1), "needs a name"),
    ] {
        let refused = set(&mut ed, op, set_name, name, value).unwrap_err();
        assert!(refused.contains(says), "{refused}");
    }
    assert!(set_attr(&mut ed, 10, "Name", json!(long)).unwrap_err().contains("256 characters"));
    set_attr(&mut ed, 10, "Description", json!(long)).unwrap();
    assert!(ed.warnings().is_empty(), "{:?}", ed.warnings());

    // written as asked, and said
    set(&mut ed, "set_property", "P", "On", json!("yes")).unwrap();
    set(&mut ed, "set_property", "P", "N", json!({"type": "IfcLabel", "value": "three"})).unwrap();
    set(&mut ed, "set_property", "P", "L", json!(long)).unwrap();
    set(&mut ed, "set_property", "P", "", Json::Null).unwrap();
    set(&mut ed, "set_property", "P", "None", Json::Null).unwrap();
    set(&mut ed, "set_quantity", "Q9", "Width", Json::Null).unwrap();
    let said = ed.warnings();
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[0].starts_with("P.On was an IFCBOOLEAN and is now an IFCLABEL"), "{said:?}");
    assert_eq!(said[1..], ["#10 has no P.None: nothing was removed", "#10 has no Q9.Width: nothing was removed"]);
    assert!(!text(&mut ed).contains("'old'"));
}

/// A length of the type was written as `IFCINTEGER(900)` for the element: no longer a length.
#[test]
fn a_value_that_replaces_the_one_of_the_type_is_like_it() {
    let data = "#30=IFCPROPERTYSET('0000000000000000000030',$,'P',$,(#31,#32,#33));\n#31=IFCPROPERTYSINGLEVALUE('Width','d',IFCLENGTHMEASURE(2.),#5);\n\
                #32=IFCPROPERTYSINGLEVALUE('Code',$,IFCIDENTIFIER('A'),$);\n#33=IFCPROPERTYENUMERATEDVALUE('Status',$,(IFCLABEL('NEW')),#34);\n\
                #34=IFCPROPERTYENUMERATION('S',(IFCLABEL('NEW'),IFCLABEL('OLD')),$);\n#40=IFCELEMENTQUANTITY('0000000000000000000040',$,'Q',$,$,(#41));\n#41=IFCQUANTITYAREA('Foo',$,#6,5000000.,$);\n";
    let mut ed = measured("", "(#30,#40)", data);
    set(&mut ed, "set_property", "P", "Width", json!(900)).unwrap();
    set(&mut ed, "set_property", "P", "Code", json!("B")).unwrap();
    set(&mut ed, "set_property", "P", "Status", json!("OLD")).unwrap();
    set(&mut ed, "set_quantity", "Q", "Foo", json!(4)).unwrap();
    let all = text(&mut ed);
    for line in ["IFCPROPERTYSINGLEVALUE('Width','d',IFCLENGTHMEASURE(0.9),#5);", "IFCPROPERTYSINGLEVALUE('Code',$,IFCIDENTIFIER('B'),$);", "IFCPROPERTYENUMERATEDVALUE('Status',$,(IFCLABEL('OLD')),#34);", "IFCQUANTITYAREA('Foo',$,#6,4000000.,$);"] {
        assert!(all.contains(line), "{line} in\n{all}");
    }
    assert!(all.contains("#31=IFCPROPERTYSINGLEVALUE('Width','d',IFCLENGTHMEASURE(2.),#5);"), "the type keeps its own");
    // taking away the value of the element brings back that of the type, and says so
    set(&mut ed, "set_property", "P", "Width", Json::Null).unwrap();
    assert!(ed.warnings().iter().any(|w| w.contains("P.Width of #10 comes from its type #20")), "{:?}", ed.warnings());
}

/// `Mix: Depth` is how queries call `Depth` in the complex property `Mix`: a new property of that
/// name was written next to it.
#[test]
fn parts_of_complex_properties_are_changed_where_they_are() {
    let data = "#30=IFCPROPERTYSET('0000000000000000000030',$,'P',$,(#31));\n#31=IFCCOMPLEXPROPERTY('Mix',$,'use',(#32,#33));\n#32=IFCPROPERTYSINGLEVALUE('Depth',$,IFCLENGTHMEASURE(2.),#5);\n\
                #33=IFCPROPERTYSINGLEVALUE('Kind',$,IFCLABEL('a'),$);\n#40=IFCELEMENTQUANTITY('0000000000000000000040',$,'Q',$,$,(#41));\n\
                #41=IFCPHYSICALCOMPLEXQUANTITY('Layer',$,(#42),'l',$,$);\n#42=IFCQUANTITYLENGTH('Width',$,$,500.,$);\n";
    let mut ed = measured("#30,#40", "$", data);
    set(&mut ed, "set_property", "P", "Mix: Depth", json!(3000)).unwrap();
    set(&mut ed, "set_quantity", "Q", "Layer: Width", json!(600)).unwrap();
    let all = text(&mut ed);
    assert!(all.contains("#32=IFCPROPERTYSINGLEVALUE('Depth',$,IFCLENGTHMEASURE(3.),#5);") && all.contains("#42=IFCQUANTITYLENGTH('Width',$,$,600.,$);"), "{all}");
    assert_eq!(lines_of(&mut ed, "IFCPROPERTYSINGLEVALUE").len(), 2);
    assert!(ed.warnings()[0].starts_with("P.Mix: Depth has a unit"), "{:?}", ed.warnings());
    // the last part takes the complex property and the set with it
    set(&mut ed, "set_property", "P", "Mix: Depth", Json::Null).unwrap();
    assert_eq!(lines_of(&mut ed, "IFCCOMPLEXPROPERTY"), ["IFCCOMPLEXPROPERTY('Mix',$,'use',(#33));"]);
    set(&mut ed, "set_property", "P", "Mix: Kind", Json::Null).unwrap();
    assert!(!text(&mut ed).contains("IFCCOMPLEXPROPERTY") && lines_of(&mut ed, "IFCPROPERTYS").is_empty(), "{}", text(&mut ed));

    // shared with another set: that one keeps its value
    let mut ed = measured("#30", "(#50)", &format!("{data}#50=IFCPROPERTYSET('0000000000000000000050',$,'Other',$,(#31));\n"));
    set(&mut ed, "set_property", "P", "Mix: Depth", json!(3000)).unwrap();
    let all = text(&mut ed);
    assert!(all.contains("#32=IFCPROPERTYSINGLEVALUE('Depth',$,IFCLENGTHMEASURE(2.),#5);") && all.contains("=IFCPROPERTYSINGLEVALUE('Depth',$,IFCLENGTHMEASURE(3.),#5);"), "{all}");
    assert!(dangling(&Model::from_bytes(all.into_bytes()).unwrap()).is_empty());
}

/// What is read is what an edit changes, whatever the case of its name and also with two of one name.
#[test]
fn the_value_that_is_read_is_changed() {
    let data = "#30=IFCPROPERTYSET('0000000000000000000030',$,'Pset_A',$,(#31,#32,#33));\n#31=IFCPROPERTYSINGLEVALUE('X',$,IFCLABEL('a'),$);\n#32=IFCPROPERTYSINGLEVALUE('X',$,IFCLABEL('b'),$);\n\
                #33=IFCPROPERTYSINGLEVALUE('Len',$,IFCLENGTHMEASURE(2.),#5);\n#40=IFCELEMENTQUANTITY('0000000000000000000040',$,'Q',$,$,(#41));\n#41=IFCQUANTITYLENGTH('Width',$,$,500.,$);\n\
                #50=IFCDOORLININGPROPERTIES('0000000000000000000050',$,$,$,50.,60.,$,$,$,$,$,$,$,$,$,$,$);\n";
    let mut ed = measured("#30,#40,#50", "$", data);
    set(&mut ed, "set_property", "Pset_A", "X", json!("c")).unwrap();
    set(&mut ed, "set_property", "pset_a", "len", json!(1500)).unwrap();
    let all = text(&mut ed);
    assert!(all.contains("#32=IFCPROPERTYSINGLEVALUE('X',$,IFCLABEL('c'),$);") && all.contains("#33=IFCPROPERTYSINGLEVALUE('Len',$,IFCLENGTHMEASURE(1.5),#5);"), "{all}");
    assert_eq!(lines_of(&mut ed, "IFCPROPERTYSET").len(), 1);
    // read from something that is no property: a second value would hide it
    for (op, set_name, name, hint) in [("set_property", "Q", "Width", "set_quantity"), ("set_quantity", "Pset_A", "Len", "set_property"), ("set_property", "IfcDoorLiningProperties", "LiningDepth", "set_attribute on #50")] {
        let refused = set(&mut ed, op, set_name, name, json!(7)).unwrap_err();
        assert!(refused.contains(hint), "{refused}");
    }
    assert_eq!(text(&mut ed), all, "a refused edit changes nothing");
}

/// The unit of a length stayed on the area that took its place, and the number was converted with it.
#[test]
fn a_value_of_another_kind_does_not_keep_the_unit() {
    let mut ed = measured("#30", "$", "#30=IFCPROPERTYSET('0000000000000000000030',$,'P',$,(#31));\n#31=IFCPROPERTYSINGLEVALUE('L',$,IFCLENGTHMEASURE(2.),#5);\n");
    set(&mut ed, "set_property", "P", "L", json!({"type": "IfcAreaMeasure", "value": 4})).unwrap();
    assert_eq!(lines_of(&mut ed, "IFCPROPERTYSINGLEVALUE"), ["IFCPROPERTYSINGLEVALUE('L',$,IFCAREAMEASURE(4.),$);"]);
}

/// A type took its property sets out of use, but its lining and panel stayed, which are only allowed with a type.
#[test]
fn the_sets_of_a_deleted_type_go_with_it() {
    let sets = "#50=IFCDOORLININGPROPERTIES('0000000000000000000050',$,$,$,50.,60.,$,$,$,$,$,$,$,$,$,$,$);\n#51=IFCDOORPANELPROPERTIES('0000000000000000000051',$,$,$,40.,.SWINGING.,1.,.MIDDLE.,$);\n\
                #52=IFCPROPERTYSET('0000000000000000000052',$,'Own',$,(#53));\n#53=IFCPROPERTYSINGLEVALUE('A',$,IFCLABEL('a'),$);\n#54=IFCPROPERTYSET('0000000000000000000054',$,'Shared',$,(#55));\n#55=IFCPROPERTYSINGLEVALUE('B',$,IFCLABEL('b'),$);\n";
    let ty = |id: u64, sets: &str| format!("#{id}=IFCDOORTYPE('00000000000000000000{id}',$,'T',$,$,({sets}),$,$,$,.DOOR.,.SINGLE_SWING_LEFT.,$,$);\n");
    let mut ed = base_with(&format!("{sets}{}{}", ty(60, "#50,#51,#52,#54"), ty(61, "#54")).replace('#', "#9"));
    ed.delete(&[960]).unwrap();
    let all = text(&mut ed);
    assert!(!all.contains("IFCDOORLINING") && !all.contains("IFCDOORPANEL") && !all.contains("'Own'") && !all.contains("IFCLABEL('a')"), "{all}");
    assert!(all.contains("'Shared'") && all.contains("IFCLABEL('b')"), "the other type has it: {all}");
}

/// The axes of a deleted grid stayed, and IFC wants each in one grid.
#[test]
fn the_axes_of_a_deleted_grid_go_with_it() {
    let grid = |id: u64, axes: &str| format!("#{id}=IFCGRID('0000000000000000000{id}',$,'G',$,$,$,$,{axes},$,$);\n");
    let data = format!(
        "#970=IFCPOLYLINE((#17,#17));\n#971=IFCGRIDAXIS('A',#970,.T.);\n#972=IFCGRIDAXIS('1',#970,.T.);\n#973=IFCGRIDAXIS('B',#970,.T.);\n{}{}#976=IFCVIRTUALGRIDINTERSECTION((#971,#972),(1.,2.));\n\
         #977=IFCGRIDPLACEMENT($,#976,$);\n#978=IFCCOLUMN('0000000000000000000978',$,'C',$,$,#977,$,$,$);\n",
        grid(974, "(#971),(#972)"), grid(975, "(#973),(#973)")
    );
    let mut ed = base_with(&data);
    let refused = ed.delete(&[974]).unwrap_err().to_string();
    assert!(refused.contains("#978 (IFCCOLUMN) is placed on its axes"), "{refused}");
    ed.delete(&[978, 974]).unwrap();
    let all = text(&mut ed);
    assert!(!all.contains("#971=") && !all.contains("#972=") && !all.contains("IFCVIRTUALGRID") && !all.contains("IFCGRIDPLACEMENT"), "{all}");
    assert!(all.contains("#973=IFCGRIDAXIS"), "that of the other grid stays: {all}");
}

#[test]
fn a_project_library_is_not_called_the_project() {
    let data = "#970=IFCPROJECTLIBRARY('0000000000000000000970',$,'Doors',$,$,$,$,$,$);\n";
    let mut ed = base_with(data);
    let refused = ed.delete(&[970]).unwrap_err().to_string();
    assert!(refused.contains("#970 is an IFCPROJECTLIBRARY"), "{refused}");
    assert!(ed.delete(&[22]).unwrap_err().to_string().contains("#22 is the project"));
}
