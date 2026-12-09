//! Non-geometric data: spatial decomposition tree and property sets.

use crate::{FxMap, Model, Value};
use std::fmt::Write;

/// JSON string literal.
pub fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// A STEP value as JSON (typed values are unwrapped, refs become "#id").
pub fn value_json(v: &Value) -> String {
    match v {
        Value::Null | Value::Derived => "null".into(),
        Value::Int(i) => i.to_string(),
        Value::Real(r) if r.is_finite() => format!("{r}"),
        Value::Real(_) => "null".into(),
        Value::Str(_) => json_str(&v.as_str().unwrap_or_default()),
        Value::Enum(_) => match v.as_bool() {
            Some(b) => b.to_string(),
            None => json_str(v.as_enum().unwrap_or("")),
        },
        Value::Binary(b) => json_str(&String::from_utf8_lossy(b)),
        Value::Ref(r) => json_str(&format!("#{r}")),
        Value::List(l) => format!("[{}]", l.iter().map(value_json).collect::<Vec<_>>().join(",")),
        Value::Typed(_, inner) => value_json(inner),
    }
}

/// Node of the spatial / decomposition tree.
#[derive(Debug, Clone)]
pub struct Node {
    /// STEP id (`#id`).
    pub id: u64,
    /// Upper-case entity type, e.g. `IFCBUILDINGSTOREY`.
    pub ty: String,
    /// Name attribute (empty when unset).
    pub name: String,
    /// GlobalId (empty when absent).
    pub guid: String,
    /// Aggregated, nested and contained objects, sorted by id.
    pub children: Vec<Node>,
}

fn rel_children(m: &Model) -> FxMap<u64, Vec<u64>> {
    let mut map: FxMap<u64, Vec<u64>> = FxMap::default();
    // (type, parent index, children index)
    for (ty, p, c) in [("IFCRELAGGREGATES", 4, 5), ("IFCRELNESTS", 4, 5), ("IFCRELCONTAINEDINSPATIALSTRUCTURE", 5, 4)] {
        for e in m.by_type(ty) {
            let Ok(a) = e.args() else { continue };
            if let Some(parent) = a.get(p).and_then(|v| v.as_ref()) {
                map.entry(parent).or_default().extend(a.get(c).map(|v| v.as_refs()).unwrap_or_default());
            }
        }
    }
    map
}

fn node(m: &Model, id: u64, kids: &FxMap<u64, Vec<u64>>, depth: usize) -> Node {
    let e = m.get(id);
    let a = e.and_then(|e| e.args().ok()).unwrap_or_default();
    let s = |i: usize| a.get(i).and_then(|v| v.as_str()).map(|s| s.into_owned()).unwrap_or_default();
    let mut children: Vec<Node> = if depth < 64 {
        kids.get(&id).map(|c| c.iter().map(|&k| node(m, k, kids, depth + 1)).collect()).unwrap_or_default()
    } else {
        vec![]
    };
    children.sort_by_key(|n| n.id);
    Node { id, ty: e.map(|e| e.type_name().to_string()).unwrap_or_default(), name: s(2), guid: s(0), children }
}

/// Spatial trees rooted at each `IfcProject`.
pub fn spatial_tree(m: &Model) -> Vec<Node> {
    let kids = rel_children(m);
    m.by_type("IFCPROJECT").map(|p| node(m, p.id(), &kids, 0)).collect()
}

impl Node {
    /// Indented text rendering.
    pub fn render(&self, out: &mut String, indent: usize) {
        let _ = writeln!(out, "{:indent$}{} #{} {}", "", self.ty, self.id, json_str(&self.name), indent = indent * 2);
        for c in &self.children {
            c.render(out, indent + 1);
        }
    }
    /// JSON object `{id, type, name, guid, children}`.
    pub fn to_json(&self) -> String {
        format!(
            r#"{{"id":{},"type":{},"name":{},"guid":{},"children":[{}]}}"#,
            self.id,
            json_str(&self.ty),
            json_str(&self.name),
            json_str(&self.guid),
            self.children.iter().map(|c| c.to_json()).collect::<Vec<_>>().join(",")
        )
    }
    /// Number of nodes in this subtree, including `self`.
    pub fn count(&self) -> usize {
        1 + self.children.iter().map(Node::count).sum::<usize>()
    }
}

/// Properties of a property set / element quantity as `(name, json value)`.
fn pset_props(m: &Model, id: u64) -> Option<(String, Vec<(String, String)>)> {
    let e = m.get(id)?;
    let a = e.args().ok()?;
    let name = a.get(2)?.as_str()?.into_owned();
    let list = match e.type_name() {
        "IFCPROPERTYSET" => a.get(4),
        "IFCELEMENTQUANTITY" => a.get(5),
        _ => return None,
    }?;
    let mut props = vec![];
    for p in list.as_refs() {
        let Some(pe) = m.get(p) else { continue };
        let Ok(pa) = pe.args() else { continue };
        let pname = pa.first().and_then(|v| v.as_str()).map(|s| s.into_owned()).unwrap_or_default();
        let val = match pe.type_name() {
            "IFCPROPERTYSINGLEVALUE" => pa.get(2).map(value_json),
            "IFCPROPERTYENUMERATEDVALUE" | "IFCPROPERTYLISTVALUE" => pa.get(2).map(value_json),
            "IFCPROPERTYBOUNDEDVALUE" => Some(format!(
                r#"{{"upper":{},"lower":{}}}"#,
                pa.get(2).map(value_json).unwrap_or("null".into()),
                pa.get(3).map(value_json).unwrap_or("null".into())
            )),
            t if t.starts_with("IFCQUANTITY") => pa.get(3).map(value_json),
            _ => None,
        };
        if let Some(v) = val {
            props.push((pname, v));
        }
    }
    Some((name, props))
}

/// Object id → property set ids (occurrence and type-inherited).
pub fn pset_index(m: &Model) -> FxMap<u64, Vec<u64>> {
    let mut map: FxMap<u64, Vec<u64>> = FxMap::default();
    for e in m.by_type("IFCRELDEFINESBYPROPERTIES") {
        let Ok(a) = e.args() else { continue };
        let Some(def) = a.get(5).and_then(|v| v.as_ref()) else { continue };
        for o in a.get(4).map(|v| v.as_refs()).unwrap_or_default() {
            map.entry(o).or_default().push(def);
        }
    }
    for e in m.by_type("IFCRELDEFINESBYTYPE") {
        let Ok(a) = e.args() else { continue };
        let Some(t) = a.get(5).and_then(|v| v.as_ref()) else { continue };
        let tps = m.get(t).and_then(|te| te.args().ok()).and_then(|ta| ta.get(5).map(|v| v.as_refs())).unwrap_or_default();
        for o in a.get(4).map(|v| v.as_refs()).unwrap_or_default() {
            // occurrence values override type values: put type psets first
            let entry = map.entry(o).or_default();
            let mut merged = tps.clone();
            merged.append(entry);
            *entry = merged;
        }
    }
    map
}

/// JSON object `{"Pset": {"Prop": value}}` for one object.
pub fn properties_json(m: &Model, index: &FxMap<u64, Vec<u64>>, id: u64) -> String {
    let mut sets: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for &p in index.get(&id).map(|v| v.as_slice()).unwrap_or(&[]) {
        if let Some((name, props)) = pset_props(m, p) {
            match sets.iter_mut().find(|s| s.0 == name) {
                Some(s) => {
                    for (k, v) in props {
                        match s.1.iter_mut().find(|x| x.0 == k) {
                            Some(x) => x.1 = v,
                            None => s.1.push((k, v)),
                        }
                    }
                }
                None => sets.push((name, props)),
            }
        }
    }
    let body: Vec<String> = sets
        .iter()
        .map(|(n, p)| format!("{}:{{{}}}", json_str(n), p.iter().map(|(k, v)| format!("{}:{}", json_str(k), v)).collect::<Vec<_>>().join(",")))
        .collect();
    format!("{{{}}}", body.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_escaping() {
        assert_eq!(json_str("a\"b\\c\n\u{1}"), r#""a\"b\\c\n\u0001""#);
        let a = crate::step::parse_args(b"(IFCLABEL('x'),.T.,.ELEMENT.,(1,2.5),$,#3)").unwrap();
        let j: Vec<String> = a.iter().map(value_json).collect();
        assert_eq!(j, vec![r#""x""#, "true", r#""ELEMENT""#, "[1,2.5]", "null", r##""#3""##]);
    }
}
