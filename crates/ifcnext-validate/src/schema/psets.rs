//! The standard property and quantity sets (`Pset_*`, `Qto_*`) buildingSMART
//! publishes with each schema, and how a model uses these names. The tables
//! are written by `tools/gen_psets.py`.
//!
//! The prefixes are reserved: a set named so must be a standard one, on the
//! classes it is for, with properties of the names and types it defines.

use crate::compile::distance;
use ifcnext::{Entity, Model, Value};
use ifcnext_write::schema::tables::Tables;
use ifcnext_write::schema::Schema;
use std::collections::HashMap;
use std::sync::LazyLock;

/// A standard property set or quantity set.
#[derive(Debug, Clone)]
pub struct Template {
    pub name: &'static str,
    /// The classes it is for, in upper case; empty when none are given.
    pub classes: Vec<&'static str>,
    pub properties: Vec<Property>,
}

/// A property or quantity of a [`Template`].
#[derive(Debug, Clone)]
pub struct Property {
    pub name: &'static str,
    /// `single`, `bounded`, `list`, `table`, `enum`, `reference`, `complex`
    /// or `any`; of a quantity `length`, `area`, `volume`, `weight`, `count`
    /// or `time`.
    pub kind: &'static str,
    /// What goes with the kind: the type of the value (two for a table), the
    /// values of an `enum`, the entity of a `reference`.
    pub items: Vec<&'static str>,
}

/// The standard sets of a schema, by name.
#[derive(Debug, Default)]
pub struct Templates {
    sets: HashMap<&'static str, Template>,
}

impl Templates {
    fn parse(source: &'static str) -> Templates {
        let mut sets = HashMap::new();
        let mut current = "";
        for line in source.lines().filter(|l| !l.starts_with('#')) {
            let mut fields = line.split('\t');
            let first = fields.next().unwrap_or_default();
            if first.is_empty() {
                let property = Property { name: fields.next().unwrap_or_default(), kind: fields.next().unwrap_or("any"), items: fields.collect() };
                sets.entry(current).and_modify(|t: &mut Template| t.properties.push(property));
            } else {
                current = first;
                let classes = fields.next().unwrap_or_default().split_whitespace().collect();
                sets.insert(first, Template { name: first, classes, properties: vec![] });
            }
        }
        Templates { sets }
    }

    /// The set called `name` (exact case).
    pub fn get(&self, name: &str) -> Option<&Template> {
        self.sets.get(name)
    }

    /// Every set, by name.
    pub fn all(&self) -> Vec<&Template> {
        let mut all: Vec<&Template> = self.sets.values().collect();
        all.sort_unstable_by_key(|t| t.name);
        all
    }

    /// Whether the schema defines names that start as `name` does: IFC2X3 has no `Qto_` sets.
    pub(crate) fn reserves(&self, name: &str) -> bool {
        let prefix = ["Pset_", "Qto_"].into_iter().find(|p| name.get(..p.len()).is_some_and(|start| start.eq_ignore_ascii_case(p)));
        prefix.is_some_and(|p| self.sets.keys().any(|set| set.starts_with(p)))
    }
}

/// The standard property and quantity sets of `schema`.
pub fn templates(schema: Schema) -> &'static Templates {
    static IFC2X3: LazyLock<Templates> = LazyLock::new(|| Templates::parse(include_str!("psets/ifc2x3.txt")));
    static IFC4: LazyLock<Templates> = LazyLock::new(|| Templates::parse(include_str!("psets/ifc4.txt")));
    static IFC4X3: LazyLock<Templates> = LazyLock::new(|| Templates::parse(include_str!("psets/ifc4x3.txt")));
    match schema {
        Schema::Ifc2x3 => &IFC2X3,
        Schema::Ifc4 => &IFC4,
        Schema::Ifc4x3 => &IFC4X3,
    }
}

/// A wrong use of a standard set.
pub(super) struct Misuse {
    pub set: String,
    /// Empty: the set as a whole.
    pub property: String,
    pub id: u64,
    pub message: String,
}

/// The closest of `names`, for "did you mean".
pub(crate) fn near<'a>(name: &str, names: impl Iterator<Item = &'a str>) -> String {
    let lower = name.to_ascii_lowercase();
    let len = name.chars().count();
    // a name more than 2 longer or shorter is more than 2 away
    match names.filter(|n| n.chars().count().abs_diff(len) <= 2).map(|n| (distance(&lower, &n.to_ascii_lowercase()), n)).min() {
        Some((d, n)) if d <= 2 && d < name.len() => format!(" (did you mean {n:?}?)"),
        _ => String::new(),
    }
}

/// Where `m` uses the names of the standard sets for something else.
pub(super) fn misuses(m: &Model, tables: &Tables, templates: &Templates) -> Vec<Misuse> {
    fn read<'m>(tables: &Tables, e: &Entity<'m>, name: &str) -> Option<Value<'m>> {
        e.args().ok()?.into_iter().nth(tables.position(e.type_name(), name)?)
    }
    let of_type = |entity: &'static str| m.type_names().iter().filter(move |ty| tables.is_a(ty, entity)).flat_map(|ty| m.by_type(ty));
    let mut out = vec![];
    let mut standard: HashMap<u64, &Template> = HashMap::new();
    // IfcExtendedProperties: the sets of materials and profiles, from IFC4 on
    for (entity, members) in [("IFCPROPERTYSET", "HasProperties"), ("IFCELEMENTQUANTITY", "Quantities"), ("IFCEXTENDEDPROPERTIES", "Properties")] {
        for set in of_type(entity) {
            let Some(name) = read(tables, &set, "Name").and_then(|v| v.as_str().map(|s| s.into_owned())) else { continue };
            if !templates.reserves(&name) {
                continue;
            }
            let Some(template) = templates.get(&name) else {
                let message = format!("{name} is not a standard set{}: Pset_ and Qto_ are reserved for them", near(&name, templates.sets.keys().copied()));
                out.push(Misuse { set: name, property: String::new(), id: set.id(), message });
                continue;
            };
            standard.insert(set.id(), template);
            for id in references(read(tables, &set, members).as_ref()) {
                let Some(property) = m.get(id) else { continue };
                let Some(called) = read(tables, &property, "Name").and_then(|v| v.as_str().map(|s| s.into_owned())) else { continue };
                let problem = match template.properties.iter().find(|p| p.name == called) {
                    Some(p) => p.problem(m, tables, &property).map(|why| format!("{called} {why}")),
                    None => Some(format!("{name} has no {called:?}{}", near(&called, template.properties.iter().map(|p| p.name)))),
                };
                out.extend(problem.map(|message| Misuse { set: name.clone(), property: called, id: set.id(), message }));
            }
        }
    }
    // what each set is on: through a relation, or as the set of a type
    let mut wrong: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut on = |set: u64, object: u64| {
        if let (Some(template), Some(class)) = (standard.get(&set), m.type_of(object)) {
            if !template.is_for(tables, class) {
                wrong.entry(set).or_default().push(object);
            }
        }
    };
    for relation in of_type("IFCRELDEFINESBYPROPERTIES") {
        let sets = references(read(tables, &relation, "RelatingPropertyDefinition").as_ref());
        for object in references(read(tables, &relation, "RelatedObjects").as_ref()) {
            sets.iter().for_each(|set| on(*set, object));
        }
    }
    for ty in of_type("IFCTYPEOBJECT") {
        references(read(tables, &ty, "HasPropertySets").as_ref()).into_iter().for_each(|set| on(set, ty.id()));
    }
    for (set, objects) in wrong {
        let template = standard[&set];
        let more = if objects.len() > 1 { format!(" and {} more", objects.len() - 1) } else { String::new() };
        let message = format!("is on #{} {}{more}, but is for {}", objects[0], m.type_of(objects[0]).unwrap_or_default(), template.classes.join(", "));
        out.push(Misuse { set: template.name.into(), property: String::new(), id: set, message });
    }
    out.sort_by(|a, b| (a.id, &a.property).cmp(&(b.id, &b.property)));
    out
}

/// The instances a value refers to: one, or those of a list.
fn references(v: Option<&Value>) -> Vec<u64> {
    match v {
        Some(Value::Ref(id)) => vec![*id],
        Some(Value::List(all)) => all.iter().filter_map(Value::as_ref).collect(),
        Some(Value::Typed(_, v)) => references(Some(v)),
        _ => vec![],
    }
}

impl Template {
    /// Whether the set may be on a `class`: one it is for, or the type object
    /// (`IfcWallType` of `IfcWall`) or the occurrence of one. Where the schema has
    /// no such counterpart (`IfcActuatorType` in IFC2X3) nothing is known.
    pub(crate) fn is_for(&self, tables: &Tables, class: &str) -> bool {
        let is_type = tables.is_a(class, "IFCTYPEOBJECT");
        self.classes.is_empty()
            || self.classes.iter().any(|c| {
                if !tables.has(c) || tables.is_a(class, c) {
                    return true;
                }
                if tables.is_a(c, "IFCTYPEOBJECT") == is_type {
                    return false;
                }
                let other: Vec<String> = match (is_type, *c) {
                    (true, "IFCOBJECT") => vec!["IFCTYPEOBJECT".into()],
                    (true, "IFCPRODUCT") => vec!["IFCTYPEPRODUCT".into()],
                    (true, c) => vec![format!("{c}TYPE"), format!("{c}STYLE")],
                    (false, c) => vec![c.trim_end_matches("TYPE").trim_end_matches("STYLE").into()],
                };
                let known: Vec<&String> = other.iter().filter(|c| tables.has(c)).collect();
                known.is_empty() || known.iter().any(|c| tables.is_a(class, c))
            })
    }
}

impl Property {
    /// Why `property` of a model is not what this one defines.
    fn problem(&self, m: &Model, tables: &Tables, property: &Entity) -> Option<String> {
        let (entity, values): (&str, &[&str]) = match self.kind {
            "single" => ("IFCPROPERTYSINGLEVALUE", &["NominalValue"]),
            "enum" => ("IFCPROPERTYENUMERATEDVALUE", &["EnumerationValues"]),
            "bounded" => ("IFCPROPERTYBOUNDEDVALUE", &["UpperBoundValue", "LowerBoundValue", "SetPointValue"]),
            "list" => ("IFCPROPERTYLISTVALUE", &["ListValues"]),
            "table" => ("IFCPROPERTYTABLEVALUE", &["DefiningValues", "DefinedValues"]),
            "reference" => ("IFCPROPERTYREFERENCEVALUE", &["PropertyReference"]),
            "complex" => ("IFCCOMPLEXPROPERTY", &[]),
            "length" => ("IFCQUANTITYLENGTH", &[]),
            "area" => ("IFCQUANTITYAREA", &[]),
            "volume" => ("IFCQUANTITYVOLUME", &[]),
            "weight" => ("IFCQUANTITYWEIGHT", &[]),
            "count" => ("IFCQUANTITYCOUNT", &[]),
            "time" => ("IFCQUANTITYTIME", &[]),
            _ => return None,
        };
        let class = property.type_name();
        if class != entity {
            return Some(format!("is an {class}, not an {entity}"));
        }
        let args = property.args().ok()?;
        values.iter().enumerate().find_map(|(i, name)| {
            let value = args.get(tables.position(class, name)?)?;
            let all = match value {
                Value::List(all) => all.as_slice(),
                one => std::slice::from_ref(one),
            };
            all.iter().find_map(|v| self.wrong_value(m, tables, v, self.items.get(if self.kind == "table" { i } else { 0 })?))
        })
    }

    /// Why `v` is not a value of `wanted`, a type; of an `enum`, one of its values.
    fn wrong_value(&self, m: &Model, tables: &Tables, v: &Value, wanted: &str) -> Option<String> {
        let wanted = wanted.to_ascii_uppercase();
        match v {
            Value::Typed(_, _) if self.kind == "enum" => {
                let text = v.as_str()?;
                let known = self.items.iter().any(|item| item.eq_ignore_ascii_case(&text));
                (!known).then(|| format!("is {text:?}, not one of {}", self.items.join(", ")))
            }
            Value::Typed(ty, _) => {
                let ty = String::from_utf8_lossy(ty).to_ascii_uppercase();
                let known = tables.type_def(&wanted).is_some();
                (known && !tables.accepts(&wanted, &ty)).then(|| format!("is an {ty}, not an {wanted}"))
            }
            Value::Ref(id) => {
                let ty = m.type_of(*id)?;
                let known = tables.has(&wanted) || tables.type_def(&wanted).is_some();
                (known && !tables.accepts(&wanted, ty)).then(|| format!("refers to #{id}, an {ty}, not an {wanted}"))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standard_sets() {
        let count = |s| (templates(s).sets.len(), templates(s).sets.values().map(|t| t.properties.len()).sum::<usize>());
        assert_eq!([Schema::Ifc2x3, Schema::Ifc4, Schema::Ifc4x3].map(count), [(317, 1832), (513, 2726), (760, 3988)]);
        let wall = templates(Schema::Ifc4).get("Pset_WallCommon").unwrap();
        assert_eq!(wall.classes, ["IFCWALL"]);
        let fire = wall.properties.iter().find(|p| p.name == "FireRating").unwrap();
        assert_eq!((fire.kind, fire.items.as_slice()), ("single", ["IfcLabel"].as_slice()));
        assert!(!templates(Schema::Ifc2x3).reserves("Qto_WallBaseQuantities"));
    }
}
