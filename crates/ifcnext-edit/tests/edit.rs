use ifcnext::{Model, Value};
use ifcnext_edit::Editor;
use serde_json::{json, Value as Json};
use std::path::PathBuf;

fn tmp(name: &str) -> PathBuf {
    // Windows reuses process ids: start from an empty folder, or files left by
    // an earlier run (stray .tmp files, existing outputs) fail the checks
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let d = DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("ifcnext_edit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    });
    d.join(name)
}

/// A small building written by ifcnext-write: one storey, a wall with a door
/// and a window, a slab, a second wall.
fn sample(name: &str, schema: &str) -> PathBuf {
    let spec = json!({"schema": schema, "units": "mm", "seed": "edit-tests", "timestamp": 0, "ops": [
        {"op": "storey", "name": "Level 1", "elevation": 0},
        {"op": "storey", "name": "Level 2", "elevation": 3000},
        {"op": "material", "name": "Concrete", "color": "#999999"},
        {"op": "wall", "storey": "Level 1", "name": "W1", "start": [0, 0], "end": [6000, 0], "thickness": 200, "height": 3000, "external": true, "material": "Concrete",
         "openings": [{"offset": 1000, "width": 900, "height": 2100}, {"offset": 3500, "width": 1200, "height": 1200, "sill": 900}]},
        {"op": "wall", "storey": "Level 1", "name": "W2", "start": [6000, 0], "end": [6000, 4000], "thickness": 200, "height": 3000},
        {"op": "slab", "storey": "Level 1", "name": "S1", "rect": [0, 0, 6000, 4000], "thickness": 200},
    ]});
    let p = tmp(name);
    let f = std::fs::File::create(&p).unwrap();
    ifcnext_write::json::build(f, &spec).unwrap();
    p
}

/// `ifcnext validate`: every entity parses and every reference resolves.
fn validate(m: &Model) -> Vec<String> {
    let mut problems = m.duplicates.iter().map(|d| format!("duplicate #{d}")).collect::<Vec<_>>();
    for e in m.iter() {
        match e.args() {
            Err(er) => problems.push(er.0),
            Ok(a) => {
                fn walk(v: &Value, m: &Model, id: u64, out: &mut Vec<String>) {
                    match v {
                        Value::Ref(r) if !m.contains(*r) => out.push(format!("#{id}: dangling #{r}")),
                        Value::List(l) => l.iter().for_each(|x| walk(x, m, id, out)),
                        Value::Typed(_, x) => walk(x, m, id, out),
                        _ => {}
                    }
                }
                a.iter().for_each(|v| walk(v, m, e.id(), &mut problems));
            }
        }
    }
    problems
}

fn by_name(m: &Model, ty: &str, name: &str) -> u64 {
    m.by_type(ty).find(|e| e.args().unwrap()[2].as_str().as_deref() == Some(name)).unwrap_or_else(|| panic!("no {ty} {name}")).id()
}

/// Property `pset.name` of `obj` in a saved model.
fn prop(m: &Model, obj: u64, pset: &str, name: &str) -> Option<String> {
    let idx = ifcnext::meta::pset_index(m);
    let j: Json = serde_json::from_str(&ifcnext::meta::properties_json(m, &idx, obj)).unwrap();
    j.get(pset).and_then(|p| p.get(name)).map(|v| v.to_string())
}

#[test]
fn edits_round_trip_and_validate() {
    let src = sample("round.ifc", "IFC4");
    let original = std::fs::read(&src).unwrap();
    let m0 = Model::open(&src).unwrap();
    let max0 = m0.max_id();
    let w1 = by_name(&m0, "IFCWALL", "W1");
    let w2 = by_name(&m0, "IFCWALL", "W2");
    let slab = by_name(&m0, "IFCSLAB", "S1");
    let l1 = by_name(&m0, "IFCBUILDINGSTOREY", "Level 1");
    let w2_guid = m0.args(w2).unwrap()[0].as_str().unwrap().into_owned();
    let doors: Vec<u64> = m0.by_type("IFCDOOR").map(|e| e.id()).collect();
    let windows: Vec<u64> = m0.by_type("IFCWINDOW").map(|e| e.id()).collect();
    let openings: Vec<u64> = m0.by_type("IFCOPENINGELEMENT").map(|e| e.id()).collect();
    assert_eq!((doors.len(), windows.len(), openings.len()), (1, 1, 2));
    drop(m0);

    let mut ed = Editor::open(&src).unwrap();
    // attributes
    ed.call("set_attribute", &json!({"id": slab, "attributes": {"Name": "Ground slab", "Description": "edited", "Tag": "S-01"}}), &[]).unwrap();
    ed.call("set_attribute", &json!({"id": l1, "attribute": "Elevation", "value": 0}), &[]).unwrap();
    ed.call("set_attribute", &json!({"id": slab, "attribute": "PredefinedType", "value": "floor"}), &[]).unwrap();
    assert!(ed.call("set_attribute", &json!({"id": slab, "attribute": "GlobalId", "value": "nope"}), &[]).is_err());
    assert!(ed.call("set_attribute", &json!({"id": slab, "attribute": "Bogus", "value": 1}), &[]).is_err());
    // properties: existing value, new value in an existing set, new set; by GlobalId
    ed.call("set_property", &json!({"element": w2_guid, "pset": "Pset_WallCommon", "name": "IsExternal", "value": true}), &[]).unwrap();
    ed.call("set_property", &json!({"element": w2, "pset": "Pset_WallCommon", "properties": {"FireRating": "REI60", "AcousticRating": "45dB"}}), &[]).unwrap();
    let r = ed.call("set_property", &json!({"element": slab, "pset": "Custom", "properties": {"Code": "S-01", "Weight": {"type": "IfcMassMeasure", "value": 1200.5}, "Count": 3}}), &[]).unwrap();
    assert_eq!(r["created"], true);
    ed.call("set_property", &json!({"element": w2, "pset": "Pset_WallCommon", "name": "AcousticRating", "value": null}), &[]).unwrap();
    // quantities
    ed.call("set_quantity", &json!({"element": w2, "qto": "Qto_WallBaseQuantities", "name": "Length", "value": 4100}), &[]).unwrap();
    ed.call("set_quantity", &json!({"element": slab, "qto": "Qto_Custom", "quantities": {"NetArea": 24.0, "Things": {"type": "count", "value": 7}}}), &[]).unwrap();
    // delete W1: its openings, door and window go too
    let d = ed.call("delete_element", &json!({"id": w1}), &[]).unwrap();
    let deleted: Vec<u64> = d["deleted"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
    for x in [w1].iter().chain(&doors).chain(&windows).chain(&openings) {
        assert!(deleted.contains(x), "#{x} should be deleted: {d}");
    }
    assert!(d["relationships"].as_u64().unwrap() >= 4, "{d}"); // voids x2, fills x2, psets/qtos of W1
    // new elements in the existing storey
    let r = ed.call("wall", &json!({"storey": "Level 1", "name": "W3", "start": [0, 4000], "end": [6000, 4000], "thickness": 200, "height": 3000,
        "openings": [{"offset": 2000, "width": 900, "height": 2100}], "material": "Concrete"}), &[]).unwrap();
    let w3 = r["id"].as_u64().unwrap();
    assert!(w3 > max0);
    let col = ed.call("column", &json!({"storey": "Level 2", "name": "C1", "at": [100, 100], "width": 300, "height": 3000}), &[]).unwrap()["id"].as_u64().unwrap();
    // edit a new element too
    ed.call("set_property", &json!({"element": w3, "pset": "Pset_WallCommon", "name": "FireRating", "value": "EI30"}), &[]).unwrap();
    let st = ed.call("status", &json!({}), &[]).unwrap();
    assert!(st["added"].as_u64().unwrap() > 10 && st["deleted"].as_u64().unwrap() > 5, "{st}");

    let out = tmp("round_out.ifc");
    let saved = ed.call("save", &json!({"path": out.to_string_lossy(), "overwrite": true}), &[]).unwrap();
    assert_eq!(saved["path"], out.to_string_lossy().as_ref());
    // the source is untouched
    assert_eq!(std::fs::read(&src).unwrap(), original);

    let m = Model::open(&out).unwrap();
    assert_eq!(validate(&m), Vec::<String>::new());
    assert_eq!(m.len() as u64, saved["entities"].as_u64().unwrap());
    // attributes
    let a = m.args(slab).unwrap();
    assert_eq!(a[2].as_str().unwrap(), "Ground slab");
    assert_eq!(a[3].as_str().unwrap(), "edited");
    assert_eq!(a[7].as_str().unwrap(), "S-01");
    assert_eq!(a[8].as_enum(), Some("FLOOR"));
    // properties and quantities
    assert_eq!(prop(&m, w2, "Pset_WallCommon", "IsExternal").as_deref(), Some("true"));
    assert_eq!(prop(&m, w2, "Pset_WallCommon", "FireRating").as_deref(), Some("\"REI60\""));
    assert_eq!(prop(&m, w2, "Pset_WallCommon", "AcousticRating"), None);
    assert_eq!(prop(&m, slab, "Custom", "Code").as_deref(), Some("\"S-01\""));
    assert_eq!(prop(&m, slab, "Custom", "Weight").as_deref(), Some("1200.5"));
    assert_eq!(prop(&m, w2, "Qto_WallBaseQuantities", "Length").as_deref(), Some("4100"));
    assert_eq!(prop(&m, slab, "Qto_Custom", "Things").as_deref(), Some("7"));
    assert_eq!(prop(&m, w3, "Pset_WallCommon", "FireRating").as_deref(), Some("\"EI30\""));
    // deletes
    for x in [w1].iter().chain(&doors).chain(&windows).chain(&openings) {
        assert!(!m.contains(*x));
    }
    // new elements are contained in their storeys, through the existing relationship
    let contained: Vec<(u64, Vec<u64>)> = m.by_type("IFCRELCONTAINEDINSPATIALSTRUCTURE").map(|e| {
        let a = e.args().unwrap();
        (a[5].as_ref().unwrap(), a[4].as_refs())
    }).collect();
    let in_l1: Vec<u64> = contained.iter().filter(|c| c.0 == l1).flat_map(|c| c.1.clone()).collect();
    assert!(in_l1.contains(&w3) && in_l1.contains(&w2) && !in_l1.contains(&w1));
    assert_eq!(contained.iter().filter(|c| c.0 == l1).count(), 1, "merged into the storey's relationship");
    assert!(contained.iter().any(|c| c.1.contains(&col)));
    assert_eq!(m.by_type("IFCDOOR").count(), 1, "W3's door");
    // untouched statements are byte-identical
    let text = std::fs::read_to_string(&out).unwrap();
    let orig = String::from_utf8(original).unwrap();
    let w2_stmt = orig.lines().find(|l| l.starts_with(&format!("#{w2}="))).unwrap();
    assert!(text.lines().any(|l| l == w2_stmt));
    assert!(text.starts_with(&orig[..orig.find("DATA;").unwrap()]), "header copied as is");
    assert!(text.trim_end().ends_with("END-ISO-10303-21;"));
}

#[test]
fn shared_property_set_is_copied() {
    let ifc = "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n\
#1=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,'A',$,$,$,$,$,$);\n\
#2=IFCWALL('1aS3BCk291UvhgP2a6eflL',$,'B',$,$,$,$,$,$);\n\
#3=IFCPROPERTYSINGLEVALUE('Width',$,IFCLENGTHMEASURE(200.),$);\n\
#4=IFCPROPERTYSINGLEVALUE('Mark',$,IFCLABEL('x'),$);\n\
#5=IFCPROPERTYSET('2aS3BCk291UvhgP2a6eflL',$,'Dims',$,(#3,#4));\n\
#6=IFCRELDEFINESBYPROPERTIES('3aS3BCk291UvhgP2a6eflL',$,$,$,(#1,#2),#5);\n\
ENDSEC;\nEND-ISO-10303-21;\n";
    let mut ed = Editor::from_bytes(tmp("shared.ifc"), ifc.as_bytes().to_vec()).unwrap();
    ed.call("set_property", &json!({"element": 1, "pset": "Dims", "name": "Width", "value": 250}), &[]).unwrap();
    let out = ed.to_bytes().unwrap();
    let m = Model::from_bytes(out.clone()).unwrap();
    assert_eq!(validate(&m), Vec::<String>::new());
    // B keeps the shared set and its old value; A has its own copy
    assert_eq!(prop(&m, 2, "Dims", "Width").as_deref(), Some("200"));
    assert_eq!(prop(&m, 1, "Dims", "Width").as_deref(), Some("250"));
    assert_eq!(prop(&m, 1, "Dims", "Mark").as_deref(), Some("\"x\""));
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("#6=IFCRELDEFINESBYPROPERTIES('3aS3BCk291UvhgP2a6eflL',$,$,$,(#2),#5);"), "{text}");
    // the measure type of the old value is kept
    assert!(text.contains("IFCLENGTHMEASURE(250.)"), "{text}");
    assert!(text.contains("#3=IFCPROPERTYSINGLEVALUE('Width',$,IFCLENGTHMEASURE(200.),$);"));
    // owner history is optional in IFC4: none was invented
    assert!(!text.contains("IFCOWNERHISTORY"));
    // deleting both walls removes the relationship and the now unused set
    let mut ed = Editor::from_bytes(tmp("shared.ifc"), ifc.as_bytes().to_vec()).unwrap();
    let d = ed.call("delete_element", &json!({"ids": [1, 2]}), &[]).unwrap();
    assert_eq!(d["property_sets"], 1);
    let m = Model::from_bytes(ed.to_bytes().unwrap()).unwrap();
    assert_eq!(m.len(), 0, "everything went: walls, rel, set, properties");
}

#[test]
fn save_in_place_is_atomic_and_continues() {
    // a folder of its own: the other tests write their temporary files in the shared one
    std::fs::create_dir_all(tmp("inplace_dir")).unwrap();
    let src = sample("inplace_dir/inplace.ifc", "IFC4");
    let m0 = Model::open(&src).unwrap();
    let w2 = by_name(&m0, "IFCWALL", "W2");
    let n0 = m0.len();
    drop(m0);
    let mut ed = Editor::open(&src).unwrap();
    ed.call("set_attribute", &json!({"id": w2, "attribute": "Name", "value": "Renamed"}), &[]).unwrap();
    ed.call("save", &json!({}), &[]).unwrap();
    // continue editing the saved file
    ed.call("set_attribute", &json!({"id": w2, "attribute": "Description", "value": "twice"}), &[]).unwrap();
    ed.call("save", &json!({}), &[]).unwrap();
    drop(ed);
    let m = Model::open(&src).unwrap();
    assert_eq!(m.len(), n0);
    let a = m.args(w2).unwrap();
    assert_eq!((a[2].as_str().unwrap().as_ref(), a[3].as_str().unwrap().as_ref()), ("Renamed", "twice"));
    let dir = src.parent().unwrap();
    assert!(!std::fs::read_dir(dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
    // saving over another existing file needs overwrite
    let other = sample("other.ifc", "IFC4");
    let mut ed = Editor::open(&src).unwrap();
    let e = ed.call("save", &json!({"path": other.to_string_lossy()}), &[]).unwrap_err();
    assert!(e.message.contains("overwrite"), "{e}");
}

#[test]
fn ifc2x3_and_units() {
    let src = sample("x3.ifc", "IFC2X3");
    let mut ed = Editor::open(&src).unwrap();
    let r = ed.call("slab", &json!({"storey": "Level 2", "name": "Roof", "rect": [0, 0, 6000, 4000], "thickness": 250, "elevation": 3000}), &[]).unwrap();
    let id = r["id"].as_u64().unwrap();
    ed.call("set_property", &json!({"element": id, "pset": "Pset_SlabCommon", "name": "IsExternal", "value": true}), &[]).unwrap();
    let w1 = by_name(ed.model(), "IFCWALL", "W1");
    ed.call("delete_element", &json!({"id": w1}), &[]).unwrap();
    let out = tmp("x3_out.ifc");
    ed.save(Some(&out)).unwrap();
    let m = Model::open(&out).unwrap();
    assert_eq!(validate(&m), Vec::<String>::new());
    assert_eq!(m.schema(), "IFC2X3");
    // millimetres: the slab profile is 6000 x 4000
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("IFCCARTESIANPOINT((6000.,4000.))"), "slab outline in file units");
    assert_eq!(prop(&m, id, "Pset_SlabCommon", "IsExternal").as_deref(), Some("true"));
}

#[test]
fn errors_change_nothing_they_should_not() {
    let src = sample("errors.ifc", "IFC4");
    let mut ed = Editor::open(&src).unwrap();
    assert!(ed.call("set_attribute", &json!({"id": 999999, "attribute": "Name", "value": "x"}), &[]).is_err());
    assert!(ed.call("delete_element", &json!({"id": 999999}), &[]).is_err());
    let project = ed.ids_of("IFCPROJECT")[0];
    assert!(ed.call("delete_element", &json!({"id": project}), &[]).is_err());
    assert!(ed.call("set_property", &json!({"element": "0000000000000000000000", "pset": "P", "name": "a", "value": 1}), &[]).is_err());
    assert!(ed.call("wall", &json!({"storey": "Nope", "start": [0, 0], "end": [1, 0], "thickness": 1, "height": 1}), &[]).is_err());
    assert!(ed.call("bogus", &json!({}), &[]).is_err());
    assert_eq!(ed.counts(), (0, 0, 0));
    // one-shot edit: a failing op writes nothing
    let spec = json!({"ops": [{"op": "set_attribute", "id": project, "attribute": "Name", "value": "P2"}, {"op": "delete_element", "id": 999999}]});
    let before = std::fs::read(&src).unwrap();
    let e = ifcnext_edit::json::edit(&src, None, &spec).unwrap_err();
    assert!(e.message.starts_with("ops[1] (delete_element)"), "{e}");
    assert_eq!(std::fs::read(&src).unwrap(), before);
    let ok = json!({"ops": [{"op": "set_attribute", "id": project, "attribute": "LongName", "value": "Edited project"}]});
    let r = ifcnext_edit::json::edit(&src, None, &ok).unwrap();
    assert_eq!(r["saved"]["changed"], 1);
    let m = Model::open(&src).unwrap();
    assert_eq!(m.args(project).unwrap()[5].as_str().unwrap(), "Edited project");
}

/// GlobalIds of all rooted entities of a saved file.
fn all_guids(m: &Model) -> Vec<String> {
    m.iter()
        .filter_map(|e| {
            let a = e.raw_args();
            (a.len() > 25 && a[1] == b'\'' && a[24] == b'\'').then(|| String::from_utf8_lossy(&a[2..24]).into_owned())
        })
        .collect()
}

#[test]
fn duplicate_global_ids_are_refused() {
    let src = sample("guids.ifc", "IFC4");
    let m = Model::open(&src).unwrap();
    let w1 = by_name(&m, "IFCWALL", "W1");
    let w2 = by_name(&m, "IFCWALL", "W2");
    let g1 = m.args(w1).unwrap()[0].as_str().unwrap().into_owned();
    drop(m);
    let mut ed = Editor::open(&src).unwrap();
    // a new element with the GlobalId of an existing one
    let e = ed.call("wall", &json!({"storey": "Level 1", "start": [0, 0], "end": [1000, 0], "thickness": 200, "height": 3000, "guid": g1}), &[]).unwrap_err();
    assert!(e.message.contains("duplicate GlobalId"), "{e}");
    // a key used twice
    let w = json!({"storey": "Level 1", "start": [0, 0], "end": [1000, 0], "thickness": 200, "height": 3000, "key": "k"});
    ed.call("wall", &w, &[]).unwrap();
    assert!(ed.call("column", &json!({"storey": "Level 1", "at": [0, 0], "width": 300, "height": 3000, "key": "k"}), &[]).unwrap_err().message.contains("duplicate GlobalId"));
    // and the session goes on
    ed.call("slab", &json!({"storey": "Level 1", "rect": [0, 0, 100, 100], "thickness": 200, "name": "S2"}), &[]).unwrap();
    // setting a GlobalId that another object has
    let e = ed.call("set_attribute", &json!({"id": w2, "attribute": "GlobalId", "value": g1}), &[]).unwrap_err();
    assert!(e.message.contains("duplicate GlobalId") && e.message.contains(&format!("#{w1}")), "{e}");
    assert!(ed.call("set_attribute", &json!({"id": w2, "attribute": 0, "value": {"step": format!("'{g1}'")}}), &[]).is_err());
    // its own GlobalId is fine, and a GlobalId freed by a delete can be reused
    ed.call("set_attribute", &json!({"id": w1, "attribute": "GlobalId", "value": g1}), &[]).unwrap();
    ed.call("delete_element", &json!({"id": w1}), &[]).unwrap();
    ed.call("set_attribute", &json!({"id": w2, "attribute": "GlobalId", "value": g1}), &[]).unwrap();
    let out = tmp("guids_dir").join("out.ifc");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    ed.save(Some(&out)).unwrap();
    let all = all_guids(&Model::open(&out).unwrap());
    let unique: std::collections::HashSet<&String> = all.iter().collect();
    assert_eq!(unique.len(), all.len());
    // the one-call edit names the op
    let e = ifcnext_edit::json::edit(&out, None, &json!({"ops": [{"op": "wall", "storey": "Level 1", "start": [0, 0], "end": [1, 0], "thickness": 200, "height": 3000, "guid": g1}]})).unwrap_err();
    assert!(e.message.starts_with("ops[0] (wall): duplicate GlobalId"), "{e}");
}

#[test]
fn concurrent_saves_to_one_path() {
    let src = sample("concurrent.ifc", "IFC4");
    let out = tmp("concurrent_dir").join("out.ifc");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let threads: Vec<_> = (0..6)
        .map(|i| {
            let (src, out) = (src.clone(), out.clone());
            std::thread::spawn(move || {
                for j in 0..5 {
                    let mut ed = Editor::open(&src).unwrap();
                    let n = format!("T{i}-{j}");
                    ed.call("slab", &json!({"storey": "Level 1", "rect": [0, 0, 100, 100], "thickness": 200, "name": n}), &[]).unwrap();
                    ed.save(Some(&out)).unwrap();
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    // one whole file of one of the saves, and no temporary file left behind
    let m = Model::open(&out).unwrap();
    assert!(validate(&m).is_empty());
    assert_eq!(m.count_of("IFCSLAB"), 2);
    let dir = out.parent().unwrap();
    let left: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tmp")).collect();
    assert!(left.is_empty(), "{left:?}");
}

/// The `IfcRelAssociatesMaterial` of the file: (material, objects).
fn materials(m: &Model) -> Vec<(u64, Vec<u64>)> {
    m.by_type("IFCRELASSOCIATESMATERIAL")
        .map(|e| {
            let a = e.args().unwrap();
            (a[5].as_ref().unwrap(), a[4].as_refs())
        })
        .collect()
}

#[test]
fn set_material() {
    for schema in ["IFC4", "IFC2X3"] {
        let p = sample(&format!("set-material-{schema}.ifc"), schema);
        let m = Model::open(&p).unwrap();
        let (w1, w2, slab) = (by_name(&m, "IFCWALL", "W1"), by_name(&m, "IFCWALL", "W2"), by_name(&m, "IFCSLAB", "S1"));
        let (concrete, opening) = (m.by_type("IFCMATERIAL").next().unwrap().id(), m.by_type("IFCOPENINGELEMENT").next().unwrap().id());
        let mut ed = Editor::open(&p).unwrap();
        // a name the file has: that material, in its relationship
        let r = ed.call("set_material", &json!({"element": w2, "material": "Concrete"}), &[]).unwrap();
        assert_eq!(r, json!({"elements": [w2], "material": concrete, "created": false}));
        // a new name: written once, the others keep theirs
        let r = ed.call("set_material", &json!({"elements": [w1, slab], "material": "Brick"}), &[]).unwrap();
        let brick = r["material"].as_u64().unwrap();
        assert_eq!(r["created"], true);
        assert_eq!(ed.call("set_material", &json!({"element": slab, "material": brick}), &[]).unwrap()["created"], false);
        // refused, and nothing changes
        for (req, why) in [
            (json!({"element": opening, "material": "Brick"}), "IFCOPENINGELEMENT"),
            (json!({"elements": [w1, opening], "material": "Glass"}), "IFCOPENINGELEMENT"),
            (json!({"element": w1, "material": w2}), "not a material"),
            (json!({"element": w1}), "needs \"material\""),
            (json!({"element": w1, "material": " "}), "empty"),
        ] {
            assert!(ed.call("set_material", &req, &[]).unwrap_err().message.contains(why), "{req}");
        }
        ed.call("save", &json!({}), &[]).unwrap();
        let m = Model::open(&p).unwrap();
        assert_eq!(validate(&m), Vec::<String>::new());
        assert_eq!(m.by_type("IFCMATERIAL").count(), 2);
        let mut got = materials(&m);
        got.iter_mut().for_each(|(_, o)| o.sort_unstable());
        got.sort_unstable();
        let mut want = vec![(concrete, vec![w2]), (brick, vec![w1.min(slab), w1.max(slab)])];
        want.sort_unstable();
        assert_eq!(got, want, "{schema}");
        // null takes it off: a relationship without objects goes
        let mut ed = Editor::open(&p).unwrap();
        ed.call("set_material", &json!({"elements": [w2, slab], "remove": true}), &[]).unwrap();
        assert!(ed.call("set_material", &json!({"element": slab, "material": null}), &[]).unwrap()["material"].is_null());
        ed.call("save", &json!({}), &[]).unwrap();
        assert_eq!(materials(&Model::open(&p).unwrap()), [(brick, vec![w1])]);
    }
}
