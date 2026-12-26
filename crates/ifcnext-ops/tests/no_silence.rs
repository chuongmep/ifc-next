//! What would end with an empty or wrong result without a word is said in `warnings`.

use ifcnext_ops::ops::{clash, convert, edit, model, validate, write};
use ifcnext::Model;
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ifcnext_ops_silence_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn file(data: &str) -> Vec<u8> {
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,(#5),#2);\n#2=IFCUNITASSIGNMENT((#3));\n#3=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
#4=IFCAXIS2PLACEMENT3D(#6,$,$);\n#5=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#4,$);\n#6=IFCCARTESIANPOINT((0.,0.,0.));\n\
#7=IFCLOCALPLACEMENT($,#4);\n#8=IFCBUILDINGSTOREY('0000000000000000000008',$,'L1',$,$,#7,$,$,.ELEMENT.,0.);\n\
#9=IFCRELAGGREGATES('0000000000000000000009',$,$,$,#1,(#8));\n\
#20=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,2.,1.);\n#21=IFCDIRECTION((0.,0.,1.));\n#22=IFCEXTRUDEDAREASOLID(#20,#4,#21,3.);\n\
#23=IFCSHAPEREPRESENTATION(#5,'Body','SweptSolid',(#22));\n#24=IFCPRODUCTDEFINITIONSHAPE($,$,(#23));\n\
#30=IFCCARTESIANPOINT((1.,0.,0.));\n#31=IFCPOLYLINE((#6,#30));\n#32=IFCSHAPEREPRESENTATION(#5,'Axis','Curve3D',(#31));\n#33=IFCPRODUCTDEFINITIONSHAPE($,$,(#32));\n\
#40=IFCEXTRUDEDAREASOLID(#99,#4,#21,3.);\n#41=IFCSHAPEREPRESENTATION(#5,'Body','SweptSolid',(#40));\n#42=IFCPRODUCTDEFINITIONSHAPE($,$,(#41));\n\
{data}ENDSEC;\nEND-ISO-10303-21;\n"
    )
    .into_bytes()
}

fn model_of(data: &str) -> Model {
    Model::from_bytes(file(data)).unwrap()
}

fn wall(id: u32, shape: &str) -> String {
    format!("#{id}=IFCWALL('00000000000000000000{id}',$,'W{id}',$,$,#7,{shape},$,$);\n")
}

fn stored(ids: &str) -> String {
    format!("#90=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000090',$,$,$,({ids}),#8);\n")
}

fn warnings(report: &Json) -> Vec<String> {
    report["warnings"].as_array().into_iter().flatten().map(|w| w.as_str().unwrap().to_string()).collect()
}

fn converted(m: &Model, options: Json) -> Vec<String> {
    let mut req = json!({"format": "glb"});
    req.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
    warnings(&serde_json::from_slice(&convert::run(m, "", &req).unwrap().json).unwrap())
}

#[test]
fn a_3d_file_says_what_it_leaves_out_and_why_it_is_empty() {
    let solid = model_of(&(wall(50, "#24") + &stored("#50")));
    assert!(converted(&solid, json!({})).is_empty());
    // lines only: with a solid next to it, and alone
    let both = converted(&model_of(&(wall(50, "#24") + &wall(51, "#33"))), json!({}));
    assert!(both.len() == 1 && both[0].starts_with("1 element has no solid or surface") && both[0].ends_with("written: #51 IFCWALL"), "{both:?}");
    let lines = converted(&model_of(&wall(51, "#33")), json!({}));
    assert!(lines.len() == 1 && lines[0].contains("the file is empty: #51 IFCWALL"), "{lines:?}");
    // the shape is only on a type
    let library = "#60=IFCREPRESENTATIONMAP(#4,#23);\n#61=IFCWINDOWTYPE('0000000000000000000061',$,'T',$,$,$,(#60),$,$,.WINDOW.,.NOTDEFINED.,$,$);\n";
    let library = converted(&model_of(library), json!({}));
    assert!(library.len() == 1 && library[0].contains("a product library") && library[0].ends_with("#61 IFCWINDOWTYPE"), "{library:?}");
    let failed = converted(&model_of(&wall(52, "#42")), json!({}));
    assert!(failed.iter().any(|w| w == "the only element could not be built: the file is empty"), "{failed:?}");
    // options and classes that are not known; a null is an option not given
    let slips = converted(&solid, json!({"centre": true, "exclude": ["IfcWal"], "nothing": null}));
    assert_eq!(slips, ["options: \"centre\" is not known and was ignored. Did you mean center?", "exclude: the model has no IfcWal. Did you mean IFCWALL?"]);
}

#[test]
fn elements_without_a_place_are_told() {
    let m = model_of(&(wall(50, "#24") + &wall(51, "#24") + &stored("#50")));
    assert_eq!(model::tree(&m)[0]["unplaced"], json!([{"id": 51, "type": "IFCWALL", "name": "W51", "guid": "0000000000000000000051"}]));
    let w = warnings(&validate::run(&m, &json!({"rules": "schema"})).unwrap());
    assert!(w.len() == 1 && w[0].starts_with("1 element is in no storey") && w[0].contains("#51 IFCWALL \"W51\""), "{w:?}");
    // rules of the user say what they check
    assert!(warnings(&validate::run(&m, &json!({"rules": ["[Name] <> ''"]})).unwrap()).is_empty());
    let all = model_of(&(wall(50, "#24") + &stored("#50")));
    assert!(model::tree(&all)[0].get("unplaced").is_none());
    assert!(model::unplaced_warning(&all).is_none());
}

#[test]
fn clash_tests_that_check_nothing_say_so() {
    let m = model_of(&(wall(50, "#24") + &wall(51, "#24")));
    let run = |tests: Json| warnings(&clash::run(&[("house", &m)], &json!({"tests": tests})).unwrap());
    assert!(run(json!([{"kind": "hard", "a": {"types": ["IfcWall"], "where": ["name=W50"]}, "b": {"models": ["HOUSE"]}, "ignore": {"same": ["storey"]}, "_note": "x"}])).is_empty());
    // that the building has none is an answer, and that nothing was checked is said
    assert_eq!(run(json!([{"name": "T", "a": {"types": ["IfcPipeSegment"]}}])), ["test \"T\": a selects no element with a shape, so there was nothing to check"]);
    let w = run(json!([{"name": "T", "type": "clearance", "tolrance": 0.1, "a": {"types": ["IfcWal"], "wher": []}, "b": {"models": ["hause"], "where": ["nam=W50"]}, "ignore": {"same": ["storeys"]}}]));
    for part in [
        "test \"T\": a selects no element",
        "test \"T\": b selects no element",
        "test 1: \"tolrance\" is not known and was ignored. Did you mean tolerance?",
        "test 1: \"type\" is not known",
        "test 1, a: \"wher\" is not known and was ignored. Did you mean where?",
        "test \"T\", a: the model has no IfcWal. Did you mean IFCWALL?",
        "test \"T\", b: there is no model \"hause\" (models: house)",
        "test \"T\", ignore.same: there is no field storeys. Did you mean storey?",
    ] {
        assert!(w.iter().any(|x| x.starts_with(part)), "{part}: {w:#?}");
    }
    assert!(run(json!({"a": {"where": ["nam=W50"]}}))[1].contains("there is no field nam. Did you mean name"));
}

#[test]
fn the_writer_and_the_editor_name_keys_they_do_not_read() {
    let d = dir("write");
    let path = d.join("a.ifc");
    let wall = json!({"op": "wall", "start": [0, 0], "end": [4, 0], "thickness": 0.2, "height": 3, "openings": [{"offset": 1, "width": 1, "height": 1, "sil": 0.9}]});
    let spec = json!({"path": path.to_string_lossy(), "unit": "mm", "ops": [{"op": "storey", "name": "L1"}, wall, wall]});
    let r = write::create(&spec).unwrap();
    assert_eq!(
        r["summary"]["warnings"],
        json!(["options: \"unit\" is not known and was ignored. Did you mean units?", "wall.openings: \"sil\" is not known and was ignored. Did you mean sill?"])
    );
    let wall_id = r["results"][1]["id"].clone();
    let ops = json!([{"op": "set_property", "element": wall_id, "pset": "Pset_X", "name": "A", "value": 1, "unit": "mm"}, {"op": "set_material", "element": wall_id, "material": "Brick", "categry": "brick"}, {"op": "box", "min": [0, 0, 0], "max": [1, 1, 1], "colour": "#ffffff"}]);
    let r = edit::edit_at(Path::new(&path), None, &json!({"ops": ops}), true).unwrap();
    assert_eq!(r["saved"]["warnings"], json!(["set_property: \"unit\" is not known and was ignored.", "set_material: \"categry\" is not known and was ignored. Did you mean category?", "box: \"colour\" is not known and was ignored. Did you mean color?"]));
    std::fs::remove_dir_all(&d).unwrap();
}
