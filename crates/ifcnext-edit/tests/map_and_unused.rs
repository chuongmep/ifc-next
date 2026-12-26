//! `set_map_position` and `remove_unused`.

use ifcnext::georef::MapPosition;
use ifcnext::math::v3;
use ifcnext::Model;
use ifcnext_edit::Editor;
use serde_json::{json, Value as Json};

/// A building with two walls that share a material, in millimetres.
fn building(schema: &str) -> Vec<u8> {
    let spec = json!({"schema": schema, "units": "mm", "seed": "map", "timestamp": 0, "ops": [
        {"op": "storey", "name": "Level 1", "elevation": 0},
        {"op": "material", "name": "Concrete", "color": "#999999"},
        {"op": "wall", "name": "W1", "start": [0, 0], "end": [6000, 0], "thickness": 200, "height": 3000, "material": "Concrete", "color": "#ff0000"},
        {"op": "wall", "name": "W2", "start": [0, 4000], "end": [6000, 4000], "thickness": 200, "height": 3000, "material": "Concrete"},
    ]});
    let mut out = vec![];
    ifcnext_write::json::build(&mut out, &spec).unwrap();
    out
}

fn edited(file: Vec<u8>, ops: &[Json]) -> (Model, Vec<Json>) {
    let mut ed = Editor::from_bytes("test.ifc", file).unwrap();
    let replies = ops.iter().map(|o| ed.call(o["op"].as_str().unwrap(), o, &[]).unwrap()).collect();
    (Model::from_bytes(ed.to_bytes().unwrap()).unwrap(), replies)
}

/// `file` with more statements at the end of its data.
fn with(file: Vec<u8>, data: &str) -> Vec<u8> {
    let text = String::from_utf8(file).unwrap();
    let (head, tail) = text.rsplit_once("ENDSEC;").unwrap();
    format!("{head}{data}ENDSEC;{tail}").into_bytes()
}

fn bytes(m: &Model) -> Vec<u8> {
    m.bytes().to_vec()
}

fn place(east: f64, rotation: f64, crs: &str) -> Json {
    json!({"op": "set_map_position", "crs": crs, "east": east, "north": 5334000.25, "height": 512.5, "rotation": rotation})
}

fn check(m: &Model, east: f64, rotation: f64, crs: &str) {
    let p = MapPosition::of(m).unwrap();
    assert_eq!(p.crs.as_deref(), Some(crs));
    assert!((p.rotation().unwrap() - rotation).abs() < 1e-9, "{p:?}");
    let to_map = p.to_map.unwrap();
    assert!((to_map.t - v3(east, 5334000.25, 512.5)).len() < 1e-9, "{p:?}");
    assert!((to_map.x.len() - 1.0).abs() < 1e-12, "a metre stays a metre");
}

#[test]
fn a_model_gets_a_place_on_the_map() {
    for schema in ["IFC2X3", "IFC4", "IFC4X3_ADD2"] {
        let (m, replies) = edited(building(schema), &[place(691000.5, 30.0, "EPSG:25832")]);
        check(&m, 691000.5, 30.0, "EPSG:25832");
        assert_eq!(replies[0]["crs"], "EPSG:25832", "{schema}");
        assert_eq!(replies[0]["ids"], json!([MapPosition::of(&m).unwrap().id]), "{schema}");
        // again: the old place is replaced, and nothing is left of it
        let entities = m.len();
        let (m, _) = edited(bytes(&m), &[place(5.0, -90.0, "EPSG:31468")]);
        check(&m, 5.0, -90.0, "EPSG:31468");
        assert_eq!(m.len(), entities, "{schema}");
    }
}

#[test]
fn a_place_in_feet_is_replaced_by_one_in_metres() {
    // a place in feet, with a datum and one more conversion for plans
    let data = "#9001=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(0.3048),#9002);\n#9002=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#9003=IFCDIMENSIONALEXPONENTS(1,0,0,0,0,0,0);\n\
        #9004=IFCCONVERSIONBASEDUNIT(#9003,.LENGTHUNIT.,'FOOT',#9001);\n#9005=IFCPROJECTEDCRS('EPSG:25832','Survey','ETRS89',$,$,$,#9004);\n\
        #9006=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Plan',2,1.E-05,$,$);\n#9007=IFCMAPCONVERSION(#9006,#9005,1.,2.,3.,1.,0.,1.);\n";
    let (m, replies) = edited(with(building("IFC4"), data), &[place(691000.5, 0.0, "EPSG:25832")]);
    check(&m, 691000.5, 0.0, "EPSG:25832");
    assert_eq!(replies[0]["ids"], json!([9007]));
    let crs = m.get(9005).unwrap().args().unwrap();
    assert_eq!(crs[2].as_str().as_deref(), Some("ETRS89"), "the datum of the same system stays");
    // another system has another datum
    let (m, _) = edited(bytes(&m), &[place(691000.5, 0.0, "EPSG:31468")]);
    assert!(m.get(9005).unwrap().args().unwrap()[2].is_null());
}

#[test]
fn a_place_needs_a_system_and_numbers() {
    let mut ed = Editor::from_bytes("test.ifc", building("IFC4")).unwrap();
    for (req, says) in [
        (json!({"east": 1, "north": 2}), "crs"),
        (json!({"crs": " ", "east": 1, "north": 2}), "name"),
        (json!({"crs": "EPSG:25832", "north": 2}), "\"east\""),
        (json!({"crs": "EPSG:25832", "east": 1, "north": "x"}), "north must be a number"),
    ] {
        let e = ed.call("set_map_position", &req, &[]).unwrap_err().to_string();
        assert!(e.contains(says), "{e}");
    }
    assert_eq!(ed.counts(), (0, 0, 0));
}

#[test]
fn the_geometry_of_deleted_elements_goes() {
    for schema in ["IFC2X3", "IFC4", "IFC4X3_ADD2"] {
        let file = building(schema);
        let count = |m: &Model, ty: &str| m.by_type(ty).count();
        let before = Model::from_bytes(file.clone()).unwrap();
        let w1 = before.by_type("IFCWALLSTANDARDCASE").chain(before.by_type("IFCWALL")).find(|e| e.args().unwrap()[2].as_str().as_deref() == Some("W1")).unwrap().id();
        // a file as it was written has nothing to remove
        let (m, replies) = edited(file.clone(), &[json!({"op": "remove_unused"})]);
        assert_eq!((replies[0]["removed"].as_u64(), m.len()), (Some(0), before.len()), "{schema}: {}", replies[0]);
        let (m, replies) = edited(file, &[json!({"op": "delete_element", "id": w1}), json!({"op": "remove_unused"})]);
        assert_eq!(replies[1]["types"]["IFCEXTRUDEDAREASOLID"], 1, "{schema}: {}", replies[1]);
        assert_eq!(count(&m, "IFCEXTRUDEDAREASOLID"), count(&before, "IFCEXTRUDEDAREASOLID") - 1);
        // the red of W1 goes, the grey of the material stays
        assert_eq!(count(&m, "IFCSTYLEDITEM"), count(&before, "IFCSTYLEDITEM") - 1);
        assert_eq!(count(&m, "IFCMATERIAL"), 1);
        let shapes = |m: &Model| ifcnext::geom::Kernel::units(m).0 * m.by_type("IFCPRODUCTDEFINITIONSHAPE").count() as f64;
        assert!(shapes(&m) < shapes(&before));
        assert!(no_dangling(&m), "{schema}");
        let (_, replies) = edited(bytes(&m), &[json!({"op": "remove_unused"})]);
        assert_eq!(replies[0], json!({"removed": 0, "types": {}}), "{schema}");
    }
}

#[test]
fn layers_colour_maps_and_aspects_do_not_keep_geometry() {
    let data = "#9001=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));\n#9002=IFCTRIANGULATEDFACESET(#9001,$,$,((1,2,3)),$);\n\
        #9003=IFCCOLOURRGBLIST(((1.,0.,0.)));\n#9004=IFCINDEXEDCOLOURMAP(#9002,$,#9003,(1));\n#9005=IFCPRESENTATIONLAYERASSIGNMENT('A','',(#9002),$);\n\
        #9006=IFCCARTESIANPOINT((0.,0.));\n#9007=IFCPRODUCTDEFINITIONSHAPE($,$,());\n#9008=IFCSHAPEASPECT((),'part',$,.U.,#9007);\n\
        #9009=IFCRECTANGLEPROFILEDEF(.AREA.,'kept',$,1.,2.);\n#9010=IFCPROFILEPROPERTIES('p',$,(),#9009);\n";
    let (m, replies) = edited(with(building("IFC4"), data), &[json!({"op": "remove_unused"})]);
    assert_eq!(replies[0]["removed"], 8, "{}", replies[0]);
    assert!((9001..=9008).all(|id| m.get(id).is_none()));
    assert!(m.get(9009).is_some(), "its properties name the profile");
    assert!(no_dangling(&m));
    // a layer keeps the items that stay
    let solid = m.by_type("IFCEXTRUDEDAREASOLID").next().unwrap().id();
    let layered = with(bytes(&m), &format!("#9020=IFCSPHERE($,1.);\n#9021=IFCPRESENTATIONLAYERASSIGNMENT('A','',(#9020,#{solid}),$);\n"));
    let (m, _) = edited(layered, &[json!({"op": "remove_unused"})]);
    assert_eq!(m.get(9021).unwrap().args().unwrap()[2].as_refs(), [solid]);
    // and with them its styles; a layer without items left goes with its own
    let layer = |id: u64, item: u64| format!("#{id}=IFCPRESENTATIONLAYERWITHSTYLE('A','',(#{item}),$,.T.,.F.,.F.,(#{}));\n#{}=IFCCURVESTYLE('c',$,$,$,$);\n", id + 1, id + 1);
    let layered = with(bytes(&m), &format!("#9030=IFCSPHERE($,1.);\n{}{}", layer(9031, 9030), layer(9033, solid)));
    let (m, replies) = edited(layered, &[json!({"op": "remove_unused"})]);
    assert_eq!(replies[0]["types"], json!({"IFCSPHERE": 1, "IFCCURVESTYLE": 1, "IFCPRESENTATIONLAYERWITHSTYLE": 1}));
    assert!(m.get(9034).is_some() && no_dangling(&m));
}

fn no_dangling(m: &Model) -> bool {
    m.iter().all(|e| {
        let mut good = true;
        ifcnext_edit::raw::each_reference(e.raw_args(), |r| good &= m.contains(r));
        good
    })
}
