//! Non-geometric data: spatial decomposition tree and property sets.

use rayon::prelude::*;
use crate::units::UnitOf;
use crate::{attr, FxMap, FxSet, Model, Value};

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
            // an unknown logical
            None if v.as_enum() == Some("U") => json_str("UNKNOWN"),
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
    /// Aggregated, nested and contained objects, and referenced ones without another place, sorted by id.
    pub children: Vec<Node>,
}

fn rel_children(m: &Model) -> FxMap<u64, Vec<u64>> {
    let mut map: FxMap<u64, Vec<u64>> = FxMap::default();
    for rel in attr::SPATIAL_RELS {
        for e in m.by_type(rel.ty) {
            let Ok(a) = e.args() else { continue };
            if let Some(parent) = a.get(rel.parent).and_then(|v| v.as_ref()) {
                map.entry(parent).or_default().extend(a.get(rel.children).map(|v| v.as_refs()).unwrap_or_default());
            }
        }
    }
    let placed: FxSet<u64> = map.values().flatten().copied().collect();
    for (object, place) in crate::query::referenced_pairs(m, |o| placed.contains(&o)) {
        map.entry(place).or_default().push(object);
    }
    map
}

/// Maximum depth of the spatial tree (deeper children are left out).
const MAX_TREE_DEPTH: usize = 64;

/// Builds the node for `id`. Every id is expanded at most once across the whole
/// walk (`seen`), so cyclic or shared aggregation relations stay linear in size
/// and cannot loop; the depth cap still bounds recursion.
fn node(m: &Model, id: u64, kids: &FxMap<u64, Vec<u64>>, depth: usize, seen: &mut FxSet<u64>) -> Node {
    let e = m.get(id);
    let a = e.and_then(|e| e.args().ok()).unwrap_or_default();
    let s = |i: usize| attr::text(&a, i).unwrap_or_default();
    let mut children: Vec<Node> = Vec::new();
    if depth < MAX_TREE_DEPTH {
        if let Some(c) = kids.get(&id) {
            for &k in c {
                if seen.insert(k) {
                    children.push(node(m, k, kids, depth + 1, seen));
                }
            }
        }
    }
    children.sort_by_key(|n| n.id);
    Node { id, ty: e.map(|e| e.type_name().to_string()).unwrap_or_default(), name: s(attr::NAME), guid: s(attr::GLOBAL_ID), children }
}

/// The ids of the objects in the [`spatial_tree`]s, sorted: what a check of all elements needs,
/// without the names and the nodes of the trees.
pub fn placed_ids(m: &Model) -> Vec<u64> {
    let mut pairs: Vec<(u64, u64)> = attr::SPATIAL_RELS.into_iter().flat_map(|rel| crate::query::rel_pairs(m, rel)).map(|(child, parent)| (parent, child)).collect();
    if m.count_of(attr::REFERENCED.ty) > 0 {
        let placed: FxSet<u64> = pairs.iter().map(|p| p.1).collect();
        pairs.extend(crate::query::referenced_pairs(m, |o| placed.contains(&o)).into_iter().map(|(object, place)| (place, object)));
    }
    pairs.par_sort_unstable();
    // few objects have children: only these are looked up
    let mut children: FxMap<u64, &[(u64, u64)]> = pairs.chunk_by(|a, b| a.0 == b.0).map(|c| (c[0].0, c)).collect();
    let mut level: Vec<u64> = m.by_type("IFCPROJECT").map(|p| p.id()).collect();
    let mut placed = level.clone();
    for _ in 0..MAX_TREE_DEPTH {
        // taken out, so that a cycle ends
        let below: Vec<&[(u64, u64)]> = level.iter().filter_map(|id| children.remove(id)).collect();
        level = below.into_iter().flatten().map(|p| p.1).collect();
        if level.is_empty() {
            break;
        }
        placed.extend(&level);
    }
    placed.par_sort_unstable();
    placed.dedup();
    placed
}

/// Spatial trees rooted at each `IfcProject`. Each object appears at most once; one that a
/// place only refers to (`IfcRelReferencedInSpatialStructure`) is there when it has no other.
pub fn spatial_tree(m: &Model) -> Vec<Node> {
    let kids = rel_children(m);
    let mut seen = FxSet::default();
    let roots: Vec<u64> = m.by_type("IFCPROJECT").map(|p| p.id()).filter(|&id| seen.insert(id)).collect();
    roots.into_iter().map(|id| node(m, id, &kids, 0, &mut seen)).collect()
}

impl Model {
    /// The spatial structure: project, site, building, storeys, spaces and the elements in
    /// them, one root per `IfcProject` (the same as [`spatial_tree`]).
    ///
    /// ```no_run
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let m = ifcnext_core::Model::open("model.ifc")?;
    /// for root in m.tree() {
    ///     println!("{} {}", root.ty, root.name);
    /// }
    /// # Ok(()) }
    /// ```
    pub fn tree(&self) -> Vec<Node> {
        spatial_tree(self)
    }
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

/// Object id → property set ids (occurrence and type-inherited).
pub fn pset_index(m: &Model) -> FxMap<u64, Vec<u64>> {
    let mut map: FxMap<u64, Vec<u64>> = FxMap::default();
    let rel = attr::DEFINES_BY_PROPERTIES;
    for e in m.by_type(rel.ty) {
        let Ok(a) = e.args() else { continue };
        // RelatingPropertyDefinition: one set, or in IFC4 a set of sets
        // (IfcPropertySetDefinitionSet)
        let defs = match a.get(rel.parent) {
            Some(v) if v.as_list().is_some() => v.as_refs(),
            Some(v) => v.as_ref().into_iter().collect(),
            None => continue,
        };
        if defs.is_empty() {
            continue;
        }
        for o in a.get(rel.children).map(|v| v.as_refs()).unwrap_or_default() {
            map.entry(o).or_default().extend_from_slice(&defs);
        }
    }
    let rel = attr::DEFINES_BY_TYPE;
    for e in m.by_type(rel.ty) {
        let Ok(a) = e.args() else { continue };
        let Some(t) = a.get(rel.parent).and_then(|v| v.as_ref()) else { continue };
        let tps = m.get(t).and_then(|te| te.args().ok()).and_then(|ta| ta.get(attr::TYPE_PSETS).map(|v| v.as_refs())).unwrap_or_default();
        for o in a.get(rel.children).map(|v| v.as_refs()).unwrap_or_default() {
            // occurrence values override type values: put type psets first
            let entry = map.entry(o).or_default();
            let mut merged = tps.clone();
            merged.append(entry);
            *entry = merged;
        }
    }
    // the properties of materials name their material themselves
    for (ty, material_at) in crate::pset::MATERIAL_PROPERTIES {
        for e in m.by_type(ty) {
            if let Some(material) = e.args().ok().and_then(|a| a.get(material_at)?.as_ref()) {
                map.entry(material).or_default().push(e.id());
            }
        }
    }
    map
}

/// The GlobalId and the name of an entity of the type `ty` with the arguments `a`.
pub fn guid_and_name(ty: &str, a: &[crate::Value]) -> (Option<String>, Option<String>) {
    let (guid, name, _) = attr::identity(ty);
    (guid.and_then(|i| attr::text(a, i)), name.and_then(|i| attr::text(a, i)))
}

/// JSON object `{"Pset": {"Prop": value}}` for one object.
pub fn properties_json(m: &Model, index: &FxMap<u64, Vec<u64>>, id: u64) -> String {
    let sets = crate::pset::merged(m, &crate::pset::sets_of(m, index, id), |v| v.to_json(value_json));
    let body: Vec<String> = sets
        .iter()
        .map(|(n, p)| format!("{}:{{{}}}", json_str(n), p.iter().map(|(k, v)| format!("{}:{}", json_str(k), v)).collect::<Vec<_>>().join(",")))
        .collect();
    format!("{{{}}}", body.join(","))
}

/// The units of a product's property values, as [`properties_json`] gives
/// the values: `{"Qto_WallBaseQuantities":{"Length":"mm"}, ..}`; only values
/// with a unit are listed.
pub fn property_units_json(m: &Model, index: &FxMap<u64, Vec<u64>>, units: &crate::units::Units, id: u64) -> String {
    units_json(m, index, id, |u| units.resolve(m, u))
}

/// As [`property_units_json`], only the values that [`properties_json`] gives in
/// another unit than [`field_units`] names: those with a unit of their own that is
/// not the one of the project, also when it cannot be converted to it (another
/// currency, `pieces`). `{}` for most products.
pub fn own_units_json(m: &Model, index: &FxMap<u64, Vec<u64>>, units: &crate::units::Units, id: u64) -> String {
    let apart = |u: &UnitOf| matches!(u, UnitOf::Explicit(own) if units.stays_apart(m, *own));
    units_json(m, index, id, |u| units.resolve(m, u).filter(|unit| apart(u) || units.resolve_shown(m, u).as_ref() != Some(unit)))
}

/// The unit that a record gives each property value of a product in, as `(set, property,
/// unit)`: the project's, or its own when it cannot be converted to that.
pub fn given_units(m: &Model, index: &FxMap<u64, Vec<u64>>, units: &crate::units::Units, id: u64) -> Vec<(String, String, String)> {
    let sets = crate::pset::merged_with_units(m, &crate::pset::sets_of(m, index, id), |_, u| units.resolve_shown(m, &u));
    sets.into_iter().flat_map(|(set, props)| props.into_iter().filter_map(move |(prop, unit)| Some((set.clone(), prop, unit?)))).collect()
}

/// Whether a property may have a value in a unit that cannot be converted to the
/// project's: a currency (there is no rate), a unit that is only a name.
pub fn has_units_apart(m: &Model, units: &crate::units::Units) -> bool {
    ["IFCMONETARYUNIT", "IFCCONTEXTDEPENDENTUNIT", "IFCCONVERSIONBASEDUNIT", "IFCCONVERSIONBASEDUNITWITHOFFSET", "IFCDERIVEDUNIT"].iter().flat_map(|t| m.by_type(t)).any(|e| units.stays_apart(m, e.id()))
}

/// The `Pset.Property` fields whose values are in several units because these cannot be
/// converted to one, with the units: `("Pset_Cost.Price", ["EUR", "USD"])`. Of all
/// fields, or of `only` (ignoring case).
pub fn mixed_units(m: &Model, units: &crate::units::Units, only: Option<&[String]>) -> Vec<(String, Vec<String>)> {
    if only.is_some_and(|fields| fields.iter().all(|f| !f.contains('.'))) || !has_units_apart(m, units) {
        return vec![];
    }
    let wanted: Option<Vec<String>> = only.map(|fields| fields.iter().map(|f| f.to_ascii_lowercase()).collect());
    let sets: Vec<u64> = ["IFCELEMENTQUANTITY", "IFCPROPERTYSET"].into_iter().flat_map(|t| m.by_type(t)).map(|e| e.id()).collect();
    let in_set = |&id: &u64| -> Vec<(String, String)> {
        let Some(view) = crate::pset::read_pset(m, id) else { return vec![] };
        let set = view.name;
        let fields = view.props.iter().filter(|(_, value, _)| !value.is_blank()).filter_map(|(prop, _, unit)| {
            let field = format!("{set}.{prop}");
            let asked = wanted.as_ref().is_none_or(|w| w.contains(&field.to_ascii_lowercase()));
            asked.then(|| Some((field, units.resolve_shown(m, unit)?))).flatten()
        });
        fields.collect()
    };
    let mut found: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> = Default::default();
    for (field, unit) in sets.par_iter().map(in_set).collect::<Vec<_>>().into_iter().flatten() {
        found.entry(field).or_default().insert(unit);
    }
    found.into_iter().filter(|(_, units)| units.len() > 1).map(|(field, units)| (field, units.into_iter().collect())).collect()
}

/// `{"Pset": {"Prop": unit}}` of the values that `unit` has one for.
fn units_json(m: &Model, index: &FxMap<u64, Vec<u64>>, id: u64, unit: impl Fn(&crate::units::UnitOf) -> Option<String>) -> String {
    let sets = crate::pset::merged_with_units(m, &crate::pset::sets_of(m, index, id), |_, u| unit(&u));
    let body: Vec<String> = sets
        .iter()
        .filter_map(|(n, p)| {
            let p: Vec<String> = p.iter().filter_map(|(k, u)| Some(format!("{}:{}", json_str(k), json_str(u.as_deref()?)))).collect();
            (!p.is_empty()).then(|| format!("{}:{{{}}}", json_str(n), p.join(",")))
        })
        .collect();
    format!("{{{}}}", body.join(","))
}

/// The unit that records give each `Pset.Property` field in (a value with a unit
/// of its own is converted to the project's), from the first property set in the
/// file that has it with a value (exact names first, then ignoring case): `{"Qto_WallBaseQuantities.Length": "mm"}`.
/// Fields without a unit, or not found, are left out.
pub fn field_units(m: &Model, units: &crate::units::Units, fields: &[String]) -> Vec<(String, String)> {
    /// Sets read at a time: what is found in them need not be looked for in the next.
    const BATCH: usize = 1 << 12;
    // the fields each set may have, by its name in lower case: a set is not
    // compared with every field (a set or a property may have dots in its name)
    let mut of_set: FxMap<String, Vec<(usize, &str)>> = FxMap::default();
    for (i, field) in fields.iter().enumerate() {
        for (dot, _) in field.match_indices('.') {
            of_set.entry(field[..dot].to_ascii_lowercase()).or_default().push((i, &field[dot + 1..]));
        }
    }
    let mut found: Vec<Option<Option<String>>> = vec![None; fields.len()];
    for t in ["IFCELEMENTQUANTITY", "IFCPROPERTYSET"].into_iter().chain(crate::pset::PREDEFINED) {
        let sets: Vec<u64> = m.by_type(t).map(|e| e.id()).collect();
        for sets in sets.chunks(BATCH) {
            if (0..fields.len()).all(|i| found[i].is_some() || !fields[i].contains('.')) {
                break;
            }
            let units_in = |&id: &u64| -> Vec<(usize, Option<String>)> {
                let Some(view) = crate::pset::read_pset(m, id) else { return vec![] };
                let Some(wanted) = of_set.get(&view.name.to_ascii_lowercase()) else { return vec![] };
                let unit = |prop: &str| view.props.iter().find(|x| x.0 == prop).or_else(|| view.props.iter().find(|x| x.0.eq_ignore_ascii_case(prop))).filter(|x| !x.1.is_blank()).map(|x| units.resolve_shown(m, &x.2));
                wanted.iter().filter(|w| found[w.0].is_none()).filter_map(|&(i, prop)| Some((i, unit(prop)?))).collect()
            };
            let hits: Vec<Vec<(usize, Option<String>)>> = sets.par_iter().map(units_in).collect();
            // in the order of the file: the first set counts
            for (i, unit) in hits.into_iter().flatten() {
                found[i].get_or_insert(unit);
            }
        }
    }
    fields.iter().zip(found).filter_map(|(f, u)| Some((f.clone(), u??))).collect()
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

    #[test]
    fn placed_ids_are_those_of_the_tree() {
        fn ids(n: &Node, out: &mut Vec<u64>) {
            out.push(n.id);
            n.children.iter().for_each(|c| ids(c, out));
        }
        // a storey with a wall that has a part, a cycle back to the storey, a zone it only refers
        // to, one that the building has already, and a wall and a part of it in no place
        let data = "#1=IFCPROJECT('p',$,'P',$,$,$,$,$,$);\n#2=IFCBUILDINGSTOREY('s',$,'S',$,$,$,$,$,$,$);\n#3=IFCWALL('w',$,'W',$,$,$,$,$,$);\n\
            #4=IFCBUILDINGELEMENTPART('a',$,'A',$,$,$,$,$,$);\n#5=IFCSPATIALZONE('z',$,'Z',$,$,$,$,$,$);\n#6=IFCWALL('u',$,'U',$,$,$,$,$,$);\n#7=IFCBUILDINGELEMENTPART('v',$,'V',$,$,$,$,$,$);\n\
            #10=IFCRELAGGREGATES('r0',$,$,$,#1,(#2));\n#11=IFCRELCONTAINEDINSPATIALSTRUCTURE('r1',$,$,$,(#3),#2);\n#12=IFCRELAGGREGATES('r2',$,$,$,#3,(#4));\n#13=IFCRELNESTS('r3',$,$,$,#4,(#2,#3));\n\
            #14=IFCRELREFERENCEDINSPATIALSTRUCTURE('r4',$,$,$,(#5,#3,#7),#2);\n#15=IFCRELAGGREGATES('r5',$,$,$,#6,(#7));\n";
        let m = Model::from_bytes(format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap();
        let mut in_tree = vec![];
        spatial_tree(&m).iter().for_each(|r| ids(r, &mut in_tree));
        in_tree.sort_unstable();
        assert_eq!(in_tree, [1, 2, 3, 4, 5]);
        assert_eq!(placed_ids(&m), in_tree);
    }

    /// Cyclic and heavily shared aggregation relations must stay linear:
    /// every object appears once and the walk terminates quickly.
    #[test]
    fn spatial_tree_handles_cycles_and_sharing() {
        let mut s = String::from("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n");
        s.push_str("#1=IFCPROJECT('p',$,'P',$,$,$,$,$,$);\n");
        // 40 layers of 2 nodes; each node aggregates both nodes of the next
        // layer (2^40 paths without dedup), and the last layer points back at #1.
        let layers = 40u64;
        let id = |l: u64, k: u64| 10 + l * 2 + k;
        s.push_str(&format!("#2=IFCRELAGGREGATES('r0',$,$,$,#1,(#{},#{}));\n", id(0, 0), id(0, 1)));
        let mut rel = 1000;
        for l in 0..layers {
            for k in 0..2 {
                s.push_str(&format!("#{}=IFCBUILDINGSTOREY('g{l}{k}',$,'S',$,$,$,$,$,$,$);\n", id(l, k)));
                let kids = if l + 1 < layers { format!("#{},#{}", id(l + 1, 0), id(l + 1, 1)) } else { "#1".into() };
                s.push_str(&format!("#{rel}=IFCRELAGGREGATES('r{rel}',$,$,$,#{},({kids}));\n", id(l, k)));
                rel += 1;
            }
        }
        s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        let m = Model::from_bytes(s.into_bytes()).unwrap();
        let t = std::time::Instant::now();
        let tree = spatial_tree(&m);
        assert!(t.elapsed().as_secs() < 5);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].count(), 1 + 2 * layers as usize);
    }
}
