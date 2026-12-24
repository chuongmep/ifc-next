//! What the writer writes, checked entity by entity against the complete
//! schema tables: the entity exists and is not abstract, it has the right
//! number of attributes, no mandatory one is missing, enumeration values
//! exist, and references point at the type the schema asks for.
#![cfg(feature = "json")]

use ifcnext::{Model, Value};
use ifcnext_write::schema::tables::{Attr, Kind, Tables};
use ifcnext_write::*;
use serde_json::json;

/// Whether an entity of type `ty` may stand where the schema says `target`
/// (an entity, or a select that has it as a member, at any depth).
fn accepts(t: &Tables, target: &str, ty: &str) -> bool {
    match t.type_def(target) {
        Some(select) if select.kind == Kind::Select => select.items.iter().any(|item| accepts(t, item, ty)),
        _ => target == ty || t.is_a(ty, target),
    }
}

/// What is wrong with `v` as a value of kind `kind` and type `ty`.
fn value_problem(m: &Model, t: &Tables, v: &Value, kind: Kind, ty: Option<&str>) -> Option<String> {
    let wrong = || Some(format!("{v:?} is not a {kind:?} {ty:?}"));
    match (kind, v) {
        (Kind::Text, Value::Str(_)) | (Kind::Real, Value::Real(_)) | (Kind::Integer, Value::Int(_)) | (Kind::Binary, Value::Binary(_)) => None,
        (Kind::Boolean, Value::Enum(e)) if matches!(&e[..], b"T" | b"F") => None,
        (Kind::Logical, Value::Enum(e)) if matches!(&e[..], b"T" | b"F" | b"U") => None,
        (Kind::Enumeration, Value::Enum(e)) if t.enumeration(ty?)?.contains(&std::str::from_utf8(e).unwrap()) => None,
        (Kind::Entity | Kind::Select, Value::Ref(id)) => {
            let target = m.type_of(*id).unwrap_or("(missing)");
            if accepts(t, ty?, target) { None } else { Some(format!("#{id} is a {target}, not a {ty:?}")) }
        }
        (Kind::Select, Value::Typed(name, inner)) => {
            let name = std::str::from_utf8(name).unwrap();
            let Some(def) = t.type_def(name) else { return Some(format!("no type {name}")) };
            if !accepts(t, ty?, name) {
                return Some(format!("{name} is not a member of {ty:?}"));
            }
            value_problem(m, t, inner, def.kind, Some(name))
        }
        // items are checked where the tables name their type; plain numbers and nested lists are not
        (Kind::Aggregate, Value::List(items)) => {
            let item = ty?;
            let kind = t.type_def(item).map_or(Kind::Entity, |def| def.kind);
            items.iter().filter(|i| !matches!(i, Value::List(_)) && kind != Kind::Aggregate).find_map(|i| value_problem(m, t, i, kind, Some(item)))
        }
        _ => wrong(),
    }
}

fn attribute_problem(m: &Model, t: &Tables, v: &Value, a: &Attr) -> Option<String> {
    let problem = match v {
        Value::Null if a.optional => None,
        Value::Null => Some("is mandatory".to_string()),
        _ => value_problem(m, t, v, a.kind, a.ty),
    };
    problem.map(|p| format!("{}: {p}", a.name))
}

/// Everything in `m` its schema does not allow.
fn problems(m: &Model, schema: Schema) -> Vec<String> {
    let t = schema.tables();
    let mut out = Vec::new();
    for e in m.iter() {
        let ty = e.type_name();
        if !t.is_concrete(ty) {
            out.push(format!("#{}: {} has no entity {ty}", e.id(), schema.name()));
            continue;
        }
        let args = e.args().unwrap();
        if args.len() != t.attribute_count(ty) {
            out.push(format!("#{}={ty} has {} attributes, not {}", e.id(), args.len(), t.attribute_count(ty)));
            continue;
        }
        out.extend(t.attributes(ty).iter().filter_map(|(i, a)| attribute_problem(m, t, &args[*i], a)).map(|p| format!("#{}={ty}.{p}", e.id())));
    }
    out.sort();
    out.dedup_by_key(|p| p.split_once('=').map(|x| x.1.to_string()));
    out
}

fn open(name: &str, bytes: &[u8]) -> Model {
    let path = std::env::temp_dir().join(format!("ifcnext-conformance-{}-{name}.ifc", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    let m = Model::open(&path).unwrap();
    std::fs::remove_file(&path).ok();
    m
}

const SCHEMAS: [Schema; 3] = [Schema::Ifc2x3, Schema::Ifc4, Schema::Ifc4x3];

/// Every element class with its type, a mesh and every predefined type.
#[test]
fn every_element_class_is_valid() {
    let positions = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let indices = [0, 2, 1, 0, 1, 3, 1, 2, 3, 0, 3, 2];
    for schema in SCHEMAS {
        let mut buf = Vec::new();
        let mut w = Writer::new(&mut buf, Options { schema, ..Default::default() }).unwrap();
        let storey = w.add_storey(&StoreyDef { name: "L1".into(), ..Default::default() }).unwrap();
        let classes = schema::classes(schema);
        for class in &classes {
            let item = w.add_mesh(&Mesh { positions: &positions, indices: &indices, color: Some([1.0, 0.5, 0.0, 0.5]) }).unwrap();
            let demanding = schema::needs_attributes(class, schema);
            let def = demanding.unwrap_or_else(|| schema::resolve(class, schema).0);
            let attributes: Vec<_> = def.missing(std::iter::empty()).into_iter().map(|name| (name.to_string(), PropValue::Real(0.01))).collect();
            let values = def.slots.iter().find_map(|s| if let schema::Slot::Pt(ty) = s { schema.tables().enumeration(ty) } else { None });
            let ty = w.add_type(&TypeDef { class: class.to_string(), name: Some("T".into()), ..Default::default() }).unwrap();
            w.add_element(&ElementDef { class: class.to_string(), storey: Some(storey), items: vec![item], type_id: Some(ty), attributes: attributes.clone(), ..Default::default() }).unwrap();
            for value in values.unwrap_or_default() {
                w.add_element(&ElementDef { class: class.to_string(), predefined_type: Some(value.to_string()), attributes: attributes.clone(), ..Default::default() }).unwrap();
            }
        }
        w.finish().unwrap();
        let m = open(&format!("classes-{}", schema.name()), &buf);
        assert!(classes.iter().all(|c| m.count_of(c) > 0));
        assert_eq!(problems(&m, schema), Vec::<String>::new(), "{}", schema.name());
    }
}

/// The building operations, sets, quantities, materials and units.
#[test]
fn buildings_are_valid() {
    for schema in SCHEMAS {
        for units in ["m", "mm", "ft"] {
            let spec = json!({
                "schema": schema.name(), "units": units, "project": "P",
                "ops": [
                    {"op": "storey", "name": "L1", "elevation": 0, "psets": {"S": {"A": 1}}},
                    {"op": "material", "name": "Brick", "color": "#EDE6DA", "category": "masonry"},
                    {"op": "slab", "name": "Floor", "rect": [0, 0, 8, 6], "thickness": 0.2, "material": "Brick"},
                    {"op": "wall", "name": "W", "start": [0, 0], "end": [8, 0], "thickness": 0.2, "height": 3, "external": true, "material": "Brick",
                     "openings": [{"offset": 1, "width": 0.9, "height": 2.1, "name": "D1"}, {"offset": 3, "width": 1.5, "height": 1.2, "sill": 0.9, "name": "W1"},
                                  {"offset": 6, "width": 0.8, "height": 2, "kind": "opening"}]},
                    {"op": "space", "name": "1", "rect": [0.2, 0.2, 4, 5], "height": 3, "predefined_type": "not a value"},
                    {"op": "column", "name": "C", "at": [7, 5], "width": 0.3, "height": 3},
                    {"op": "beam", "name": "B", "start": [0, 6, 3], "end": [8, 6, 3], "width": 0.2, "height": 0.4},
                    {"op": "type", "name": "T", "class": "IfcPump", "predefined_type": "not a value", "psets": {"P": {"B": true}}},
                    {"op": "box", "class": "IfcPump", "name": "P", "min": [5, 3, 0], "max": [7, 5, 0.5], "predefined_type": "CIRCULATOR",
                     "psets": {"P": {"Text": "x", "Flag": true, "Whole": 3, "Real": 0.5, "Count": {"type": "IfcCountMeasure", "value": 3},
                                     "Length": {"type": "IfcLengthMeasure", "value": 2}, "Unknown": {"type": "IfcLogical", "value": true}}},
                     "quantities": {"Q": {"Length": 1, "NetArea": 2, "NetVolume": 3, "Count": 4, "GrossWeight": 5, "Duration": {"type": "time", "value": 6}}}}
                ]
            });
            let mut buf = Vec::new();
            json::build(&mut buf, &spec).unwrap();
            let m = open(&format!("building-{}-{units}", schema.name()), &buf);
            assert_eq!(problems(&m, schema), Vec::<String>::new(), "{} {units}", schema.name());
        }
    }
}

/// A class or a predefined type the schema does not have is kept as text.
#[test]
fn what_the_schema_does_not_have_is_named() {
    let write = |schema: Schema, class: &str, predefined: Option<&str>| {
        let mut buf = Vec::new();
        let mut w = Writer::new(&mut buf, Options { schema, ..Default::default() }).unwrap();
        w.add_element(&ElementDef { class: class.into(), predefined_type: predefined.map(Into::into), ..Default::default() }).unwrap();
        let warnings = w.finish().unwrap().warnings;
        (String::from_utf8(buf).unwrap(), warnings)
    };
    let (s, warnings) = write(Schema::Ifc4, "IfcPavement", Some("RIGID"));
    assert!(s.contains("=IFCBUILDINGELEMENTPROXY(") && s.contains("'IfcPavement'"), "{s}");
    assert!(warnings[0].contains("IFC4 has no class \"IfcPavement\""), "{warnings:?}");
    let (s, warnings) = write(Schema::Ifc4x3, "IfcPavement", Some("RIGID"));
    assert!(s.contains("=IFCPAVEMENT(") && s.contains(",.RIGID.);") && warnings.is_empty(), "{s} {warnings:?}");
    let (s, _) = write(Schema::Ifc2x3, "IfcDuctSegment", None);
    assert!(s.contains("=IFCFLOWSEGMENT(") && s.contains("'IfcDuctSegment'"), "without a type object: {s}");
    let (s, warnings) = write(Schema::Ifc4, "IfcWall", Some("Curved"));
    assert!(s.contains("'Curved',#") && s.contains(",.USERDEFINED.);"), "{s}");
    assert!(warnings[0].contains("SOLIDWALL"), "{warnings:?}");
}

/// The attributes only one class has, given by name.
#[test]
fn attributes_by_name() {
    let element = |schema: Schema, op: serde_json::Value| {
        let mut op = op;
        op["op"] = json!("element");
        let mut buf = Vec::new();
        let r = json::build(&mut buf, &json!({"schema": schema.name(), "ops": [op]}));
        r.map(|r| (String::from_utf8(buf).unwrap(), r["summary"]["warnings"].to_string())).map_err(|e| e.to_string())
    };
    let bar = json!({"class": "IfcReinforcingBar", "name": "B", "predefined_type": "main",
                     "attributes": {"NominalDiameter": 0.016, "crosssectionarea": 0.000201, "SteelGrade": "B500B", "BarSurface": "textured"}});
    for schema in SCHEMAS {
        let (s, warnings) = element(schema, bar.clone()).unwrap();
        assert!(s.contains("=IFCREINFORCINGBAR(") && s.contains("'B500B',0.016,0.000201,$,.MAIN.,.TEXTURED.);"), "{} {s}", schema.name());
        assert_eq!(warnings, "[]");
    }
    // without the mandatory ones: a proxy, and what to give
    let (s, warnings) = element(Schema::Ifc2x3, json!({"class": "IfcTendon", "attributes": {"NominalDiameter": 0.015}})).unwrap();
    assert!(s.contains("=IFCBUILDINGELEMENTPROXY(") && s.contains("'IfcTendon'"), "{s}");
    assert!(warnings.contains("IfcTendon needs the attributes CrossSectionArea in IFC2X3"), "{warnings}");
    assert!(warnings.contains("has no NominalDiameter"), "{warnings}");
    // an attribute another schema has is left out, an unknown one is refused
    let door = |name: &str, value: serde_json::Value| json!({"class": "IfcDoor", "attributes": {name: value}});
    let (s, _) = element(Schema::Ifc4, door("OperationType", json!("single_swing_left"))).unwrap();
    assert!(s.contains(".SINGLE_SWING_LEFT.,$);"), "{s}");
    let (_, warnings) = element(Schema::Ifc2x3, door("OperationType", json!("single_swing_left"))).unwrap();
    assert!(warnings.contains("IFCDOOR has no OperationType in IFC2X3"), "{warnings}");
    for (request, message) in [
        (door("Colour", json!("red")), "no element has the attribute \"Colour\""),
        (door("OperationType", json!("sideways")), "\"sideways\" is not a value of OperationType"),
        (door("OverallWidth", json!(1)), "is given by overall_width"),
        (json!({"class": "IfcReinforcingBar", "attributes": {"NominalDiameter": 0}}), "must be greater than zero"),
        (json!({"class": "IfcReinforcingBar", "attributes": {"NominalDiameter": "16"}}), "needs a number"),
        (json!({"class": "IfcSpace", "attributes": {"ElevationWithFlooring": 1}}), "a space takes no attributes"),
        (json!({"class": "IfcDoor", "attributes": [1]}), "attributes must be an object"),
    ] {
        let e = element(Schema::Ifc4, request).unwrap_err();
        assert!(e.contains(message), "{e}");
    }
    let e = element(Schema::Ifc2x3, json!({"class": "IfcStair", "attributes": {"ShapeType": "SPIRAL_STAIR"}})).unwrap_err();
    assert!(e.contains("is given by predefined_type"), "{e}");
}
