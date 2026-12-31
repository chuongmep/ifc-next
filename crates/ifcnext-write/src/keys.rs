//! The keys each operation reads (feature `json`). A key that none of them reads
//! changes nothing in the file, so the writer and the editor say so: a window
//! whose `sill` is misspelt would otherwise stand on the floor without a word.

use crate::names::unknown_keys;
use serde_json::Value as Json;

const GEOMETRY: &[&str] = &["items", "mesh", "meshes", "extrusion", "extrusions", "placement"];
const ELEMENT: &[&str] = &[
    "class", "name", "description", "object_type", "tag", "predefined_type", "long_name", "guid", "key", "storey", "type", "material", "color", "overall_height", "overall_width", "attributes", "psets",
    "quantities",
];
const MESH: &[&str] = &["vertices", "triangles", "float", "offset", "positions", "indices", "color"];
const EXTRUSION: &[&str] = &["profile", "depth", "position", "direction", "color"];
const PROFILE: &[&str] = &["type", "x", "y", "radius", "points", "holes"];
const PLACEMENT: &[&str] = &["origin", "x_axis", "z_axis", "matrix"];
/// An opening in the `openings` of a `wall`.
const WALL_OPENING: &[&str] = &["offset", "width", "height", "sill", "kind", "name", "fill", "panel", "material", "color", "type", "tag"];

/// The keys of `writer.new` and of a `create` spec that describe the file.
const FILE: &[&str] = &[
    "schema", "units", "length_unit", "project", "site", "building", "file_name", "author", "organization", "application", "application_version", "timestamp", "seed", "project_key",
];
/// Those that say what to do with it, read by the callers of [`crate::json::build`].
const REQUEST: &[&str] = &["op", "path", "overwrite", "ops", "output", "model", "dry_run"];

/// What the building operation `op` reads besides the keys of an element.
fn shape_keys(op: &str) -> Option<&'static [&'static str]> {
    Some(match op {
        "wall" => &["start", "end", "thickness", "width", "height", "base", "extend_start", "extend_end", "external", "load_bearing", "openings"],
        "slab" => &["outline", "rect", "thickness", "elevation", "holes"],
        "space" => &["outline", "rect", "height", "base"],
        "column" => &["at", "height", "base", "rotation", "diameter", "width", "depth"],
        "beam" => &["start", "end", "width", "height", "justify"],
        "box" => &["min", "max"],
        _ => return None,
    })
}

struct Check(Vec<String>);

impl Check {
    fn keys(&mut self, place: &str, v: &Json, known: &[&[&str]]) {
        if let Some(o) = v.as_object() {
            self.0.extend(unknown_keys(place, o.keys().map(String::as_str), &known.concat()));
        }
    }

    /// `check` on the object, or on each object of the list, that `v` has as `key`.
    fn each(&mut self, v: &Json, key: &str, check: impl Fn(&mut Check, &Json)) {
        match v.get(key) {
            Some(Json::Array(a)) => a.iter().for_each(|x| check(self, x)),
            Some(x) => check(self, x),
            None => {}
        }
    }

    fn extrusion(&mut self, place: &str, v: &Json) {
        self.keys(place, v, &[EXTRUSION]);
        self.each(v, "profile", |c, p| c.keys(&format!("{place}.profile"), p, &[PROFILE]));
        self.each(v, "position", |c, p| c.keys(&format!("{place}.position"), p, &[PLACEMENT]));
    }

    fn geometry(&mut self, place: &str, v: &Json) {
        self.each(v, "placement", |c, p| c.keys(&format!("{place}.placement"), p, &[PLACEMENT]));
        for key in ["mesh", "meshes"] {
            self.each(v, key, |c, m| c.keys(&format!("{place}.{key}"), m, &[MESH]));
        }
        for key in ["extrusion", "extrusions"] {
            self.each(v, key, |c, x| c.extrusion(&format!("{place}.{key}"), x));
        }
    }

    fn element(&mut self, place: &str, v: &Json) {
        self.keys(place, v, &[&["op", "openings"], ELEMENT, GEOMETRY]);
        self.geometry(place, v);
        self.each(v, "openings", |c, o| c.opening(&format!("{place}.openings"), o));
    }

    fn opening(&mut self, place: &str, v: &Json) {
        self.keys(place, v, &[&["op", "host", "name", "guid", "key", "fill"], GEOMETRY]);
        self.geometry(place, v);
        self.each(v, "fill", |c, f| c.element(&format!("{place}.fill"), f));
    }

    fn shape(&mut self, op: &str, v: &Json, own: &[&str]) {
        self.keys(op, v, &[&["op"], own, ELEMENT, GEOMETRY]);
        self.geometry(op, v);
        if op == "wall" {
            self.each(v, "openings", |c, o| {
                c.keys("wall.openings", o, &[WALL_OPENING]);
                c.each(o, "fill", |c, f| c.element("wall.openings.fill", f));
            });
        }
    }
}

/// A warning for each key of the request `req` of the writer operation `op` that nothing reads.
pub fn unread(op: &str, req: &Json) -> Vec<String> {
    let mut c = Check(Vec::new());
    let plain: &[&str] = match op {
        "storey" => &["op", "name", "elevation", "long_name", "guid", "key", "psets"],
        "material" => &["op", "name", "color", "category"],
        "type" => &["op", "class", "name", "description", "predefined_type", "element_type", "tag", "attributes", "guid", "key", "material", "psets"],
        "pset" => &["op", "element", "name", "properties", "quantities"],
        "mesh" => {
            c.keys(op, req, &[&["op"], MESH]);
            return c.0;
        }
        "extrusion" => {
            let mut plain = req.clone();
            if let Some(o) = plain.as_object_mut() {
                o.remove("op");
            }
            c.extrusion(op, &plain);
            return c.0;
        }
        "element" => {
            c.element(op, req);
            return c.0;
        }
        "opening" => {
            c.opening(op, req);
            return c.0;
        }
        _ => {
            if let Some(own) = shape_keys(op) {
                c.shape(op, req, own);
            }
            return c.0;
        }
    };
    c.keys(op, req, &[plain]);
    c.0
}

/// A warning when a text of the request `req` has line breaks, tabs or other control
/// characters, for which a STEP file has no place: they are written as spaces.
pub fn line_breaks(op: &str, req: &Json) -> Option<String> {
    let text = first_text(req, &|s| s.chars().any(|c| c.is_ascii_control()))?;
    let start: String = text.chars().take(40).collect();
    Some(format!("{op}: line breaks and tabs in a text are written as spaces: {start:?}{}", if start.len() < text.len() { "..." } else { "" }))
}

/// The first text in `v` that is `wanted`.
fn first_text<'a>(v: &'a Json, wanted: &impl Fn(&str) -> bool) -> Option<&'a str> {
    match v {
        Json::String(s) => wanted(s).then_some(s.as_str()),
        Json::Array(a) => a.iter().find_map(|x| first_text(x, wanted)),
        Json::Object(o) => o.values().find_map(|x| first_text(x, wanted)),
        _ => None,
    }
}

/// The same for the options of a new file (`writer.new`, or a `create` spec).
pub fn unread_options(v: &Json) -> Vec<String> {
    let mut c = Check(Vec::new());
    c.keys("options", v, &[FILE, REQUEST]);
    c.0
}

/// The same for the metadata file of `ifcnext write`, whose elements are those of the source.
pub fn unread_sidecar(v: &Json) -> Vec<String> {
    let mut c = Check(Vec::new());
    c.keys("--meta", v, &[FILE, &["storeys", "materials", "types", "default", "elements"]]);
    c.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_that_nothing_reads_are_named_where_they_are() {
        let wall = json!({"op": "wall", "start": [0, 0], "end": [4, 0], "thickness": 0.2, "height": 3, "colour": "#fff", "storey": "L1", "_note": "x",
            "openings": [{"offset": 1, "width": 1, "height": 1, "sil": 0.9, "fill": {"nam": "W", "psets": {"Any": {"thing": 1}}}}, {"offset": 2, "width": 1, "height": 1, "fill": false}]});
        assert_eq!(
            unread("wall", &wall),
            [
                "wall: \"colour\" is not known and was ignored. Did you mean color?",
                "wall.openings: \"sil\" is not known and was ignored. Did you mean sill?",
                "wall.openings.fill: \"nam\" is not known and was ignored. Did you mean name?"
            ]
        );
        // read by a wall, but not by a slab
        assert_eq!(unread("slab", &json!({"rect": [0, 0, 1, 1], "thickness": 0.2, "openings": []})), ["slab: \"openings\" is not known and was ignored."]);
        let box_ = json!({"profile": {"type": "rectangle", "x": 1, "y": 1, "z": 1}, "depth": 1, "position": {"orign": [0, 0, 0]}});
        assert_eq!(unread("element", &json!({"class": "IfcWall", "extrusions": [box_], "placement": {"origin": [0, 0, 0]}})).len(), 2);
        assert_eq!(unread("extrusion", &box_).len(), 2);
        assert_eq!(line_breaks("set_property", &json!({"value": ["a", "b\nc"]})).unwrap(), "set_property: line breaks and tabs in a text are written as spaces: \"b\\nc\"");
        assert_eq!(line_breaks("wall", &wall), None);
        assert!(unread("status", &json!({"x": 1})).is_empty());
        assert_eq!(unread_options(&json!({"path": "x.ifc", "unit": "mm", "ops": []})), ["options: \"unit\" is not known and was ignored. Did you mean units?"]);
    }
}
