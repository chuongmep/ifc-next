//! Mistakes in a specification that do not stop the check: a class or a
//! property the schemas it names do not have, a requirement nothing can meet,
//! an attribute of the XML nobody reads. They become notes of the rule, never
//! a result: many IDS files list every version of IFC for one that fits, and
//! `ifcVersion` does not decide whether an element passes. So only what is
//! wrong in all the versions of a specification is said.

use super::check::{occurrence_2x3, Card, Check, EntitySpec, Facet};
use super::value::Val;
use super::say_names;
use crate::schema::psets::{near, templates, Property, Template, Templates};
use ifcnext_write::schema::tables::{self, Kind, Tables};
use ifcnext_write::schema::Schema;
use roxmltree::Node;
use std::collections::BTreeSet;

/// The XML types a value of IFC can have in a restriction.
const XML_TYPES: &[&str] =
    &["string", "normalizedString", "token", "anyURI", "boolean", "integer", "int", "long", "short", "decimal", "double", "float", "date", "dateTime", "time", "duration"];

/// The notes on `spec`, whose applicability and requirements were read as
/// `applicability` and `requirements`.
pub fn notes(spec: Node, applicability: &[Facet], requirements: &[Check]) -> Vec<String> {
    let mut notes = Notes { out: Vec::new() };
    let versions = Versions::read(spec, &mut notes);
    structure(spec, &mut notes);
    let classes = applicability.iter().find_map(|f| match f {
        Facet::Entity(e) => Some(e),
        _ => None,
    });
    for facet in applicability {
        // the class of the applicability itself is looked at on its own
        let of = if matches!(facet, Facet::Entity(_)) { None } else { classes };
        versions.facet(facet, Card::Required, of, &mut notes);
    }
    for check in requirements {
        versions.facet(&check.facet, check.card, classes, &mut notes);
        cardinality(check, &mut notes);
    }
    notes.out
}

/// The notes found, each once.
struct Notes {
    out: Vec<String>,
}

impl Notes {
    fn add(&mut self, note: String) {
        if !self.out.contains(&note) {
            self.out.push(note);
        }
    }
}

// ---------------------------------------------------------------- the XML

/// The attributes and elements IDS 1.0 defines for `tag`; `None`: not looked at.
fn defined(tag: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match tag {
        // before IDS 1.0 the occurrences were here; they are still read
        "specification" => (&["name", "ifcVersion", "identifier", "description", "instructions", "minOccurs", "maxOccurs"], &["applicability", "requirements"]),
        "applicability" => (&["minOccurs", "maxOccurs"], &["entity", "partOf", "classification", "attribute", "property", "material"]),
        "requirements" => (&["description"], &["entity", "partOf", "classification", "attribute", "property", "material"]),
        "entity" => (&["instructions"], &["name", "predefinedType"]),
        "partOf" => (&["relation", "cardinality", "instructions"], &["entity"]),
        "classification" => (&["uri", "cardinality", "instructions"], &["value", "system"]),
        "attribute" => (&["cardinality", "instructions"], &["name", "value"]),
        "property" => (&["dataType", "uri", "cardinality", "instructions"], &["propertySet", "baseName", "value"]),
        "material" => (&["uri", "cardinality", "instructions"], &["value"]),
        "name" | "predefinedType" | "value" | "system" | "propertySet" | "baseName" => (&[], &["simpleValue", "restriction"]),
        _ => return None,
    })
}

/// What is written in the specification and not read.
fn structure(node: Node, notes: &mut Notes) {
    let tag = node.tag_name().name();
    if tag == "restriction" {
        let base = node.attribute("base").unwrap_or("xs:string");
        if !XML_TYPES.contains(&base.rsplit(':').next().unwrap_or(base)) {
            notes.add(format!("the base {base} of a restriction is no XML type for a value of IFC"));
        }
    }
    if tag == "restriction" {
        for p in node.children().filter(|c| c.tag_name().name() == "pattern").filter_map(|c| c.attribute("value")) {
            if p.starts_with('^') || p.ends_with('$') && !p.ends_with("\\$") {
                notes.add(format!("the pattern {p} matches the characters ^ and $ themselves: a pattern of IDS always is for the whole value, so leave them out"));
            }
        }
    }
    let Some((attributes, children)) = defined(tag) else { return };
    for a in node.attributes().filter(|a| a.namespace().is_none() && !attributes.contains(&a.name())) {
        let instead = if matches!(a.name(), "minOccurs" | "maxOccurs") { ": IDS 1.0 has cardinality=\"required\", \"optional\" or \"prohibited\"" } else { "" };
        notes.add(format!("{}=\"{}\" of <{tag}> is not read{instead}", a.name(), a.value()));
    }
    for (name, known) in [("minOccurs", ["0", "1"]), ("maxOccurs", ["0", "unbounded"])] {
        if let Some(n) = node.attribute(name).filter(|n| attributes.contains(&name) && !known.contains(n)) {
            // maxOccurs="1" was the way to say "at least one"
            notes.add(format!("{name}=\"{n}\" is read as \"{}\": IDS 1.0 does not count the elements", known[1]));
        }
    }
    for child in node.children().filter(Node::is_element) {
        if children.contains(&child.tag_name().name()) {
            structure(child, notes);
        } else if !matches!(child.tag_name().name(), "annotation" | "documentation") {
            notes.add(format!("<{}> in <{tag}> is not read", child.tag_name().name()));
        }
    }
}

// --------------------------------------------------------- the cardinality

/// What IDS does not allow with the cardinality of a requirement.
fn cardinality(check: &Check, notes: &mut Notes) {
    let given = |v: &Option<Val>| v.as_ref().is_some_and(|v| !is_empty(v));
    if let Facet::Property { data_type: None, value: Some(_), name, .. } = &check.facet {
        notes.add(format!("the property {} has a value but no dataType: IDS wants both", say_names(name)));
    }
    if check.card != Card::Optional {
        return;
    }
    notes.add(match &check.facet {
        Facet::Attribute { value, name } if !given(value) => format!("the optional attribute {} has no value to check", say_names(name)),
        Facet::Material { value } if !given(value) => "the optional material has no value to check".into(),
        Facet::Classification { value, .. } if !given(value) => "the optional classification has no value to check".into(),
        Facet::Property { data_type: None, name, .. } => format!("the optional property {} has no dataType to check", say_names(name)),
        Facet::PartOf { .. } => "IDS has no optional partOf: use required or prohibited".into(),
        _ => return,
    });
}

/// A value nothing can match: no text, or the pattern of no text.
fn is_empty(v: &Val) -> bool {
    match v {
        Val::Simple(s) => s.is_empty(),
        Val::Restriction(r) => !r.patterns.is_empty() && r.patterns.iter().all(String::is_empty),
    }
}

// ------------------------------------------------------------- the schemas

/// The versions of IFC a specification is for.
struct Versions {
    /// As text, for the notes.
    said: String,
    all: Vec<(&'static Tables, &'static Templates)>,
}

/// The texts a value lists; none for a pattern or a range.
fn listed(v: &Val) -> &[String] {
    match v {
        Val::Simple(s) => std::slice::from_ref(s),
        Val::Restriction(r) if r.patterns.is_empty() => &r.enumeration,
        Val::Restriction(_) => &[],
    }
}

impl Versions {
    /// The versions `ifcVersion` lists; every one when it lists none.
    fn read(spec: Node, notes: &mut Notes) -> Versions {
        let of = |s: Schema| (tables::of(s.name()), templates(s));
        let mut said = Vec::new();
        let mut all = Vec::new();
        let listed = spec.attribute("ifcVersion").unwrap_or("");
        for name in listed.split_whitespace() {
            let schema = match name {
                "IFC2X3" => Schema::Ifc2x3,
                "IFC4" => Schema::Ifc4,
                "IFC4X3_ADD2" | "IFC4X3" => Schema::Ifc4x3,
                _ => {
                    notes.add(format!("ifcVersion {name:?} is not IFC2X3, IFC4 or IFC4X3_ADD2"));
                    continue;
                }
            };
            said.push(name);
            all.push(of(schema));
        }
        if listed.trim().is_empty() {
            notes.add("ifcVersion is missing: IDS wants the versions of IFC it is for (IFC2X3, IFC4, IFC4X3_ADD2)".into());
        }
        if all.is_empty() {
            return Versions { said: "any version of IFC".into(), all: [Schema::Ifc2x3, Schema::Ifc4, Schema::Ifc4x3].map(of).to_vec() };
        }
        Versions { said: said.join(", "), all }
    }

    /// The classes `entity` matches, each with its schema.
    fn classes<'a>(&'a self, entity: &'a EntitySpec) -> impl Iterator<Item = (&'static Tables, &'static str)> + 'a {
        let mapped = move |ty: &str| listed(&entity.name).iter().any(|n| occurrence_2x3(n) == Some(ty));
        self.all.iter().flat_map(move |(t, _)| t.names().filter(move |ty| entity.name.matches_name(ty) || mapped(ty)).map(move |ty| (*t, ty)))
    }

    /// The classes of `entity` in words: those it lists, or the first of those
    /// its pattern matches.
    fn name(&self, entity: &EntitySpec) -> String {
        let names = listed(&entity.name);
        if !names.is_empty() {
            return names.join(", ");
        }
        let all: BTreeSet<&str> = self.classes(entity).map(|(_, ty)| ty).collect();
        let more = if all.len() > 3 { ", ..." } else { "" };
        match all.len() {
            0 => say_names(&entity.name),
            _ => format!("{}{more}", all.into_iter().take(3).collect::<Vec<_>>().join(", ")),
        }
    }

    /// Whether a class of `entity` is one of `kinds` or a subclass; also when
    /// no version has the class, which is said elsewhere.
    fn may_be(&self, entity: &EntitySpec, kinds: &[&str]) -> bool {
        let mut classes = self.classes(entity).peekable();
        classes.peek().is_none() || classes.any(|(t, ty)| kinds.iter().any(|k| t.accepts(k, ty)))
    }

    /// Whether `ty` is a select (`IFCVALUE`): no value has it as its type.
    fn is_select(&self, ty: &str) -> bool {
        self.all.iter().any(|(t, _)| t.type_def(ty).is_some_and(|d| d.kind == Kind::Select))
    }

    fn facet(&self, facet: &Facet, card: Card, of: Option<&EntitySpec>, notes: &mut Notes) {
        let mut value = |v: &Option<Val>, what: &str| {
            if card != Card::Optional && v.as_ref().is_some_and(is_empty) {
                notes.add(format!("an empty {what} matches nothing"));
            }
        };
        match facet {
            Facet::Entity(entity) => self.entity(entity, notes),
            Facet::Attribute { value: v, .. } => value(v, "value of an attribute"),
            Facet::Material { value: v } => value(v, "material"),
            Facet::Property { set, name, data_type, value: v } => {
                value(v, "value of a property");
                if let Some(ty) = data_type.as_deref().filter(|ty| self.is_select(ty)) {
                    return notes.add(format!("the dataType {ty} is a choice of types: write the one the values have, such as IFCLABEL"));
                }
                self.property(set, name, data_type.as_deref(), of, notes);
            }
            Facet::Classification { system, value: v } => {
                value(system, "system of a classification");
                value(v, "value of a classification");
                let classified = ["IFCROOT", "IFCMATERIAL", "IFCDEFINITIONSELECT", "IFCRESOURCEOBJECTSELECT"];
                if let Some(of) = of.filter(|of| card == Card::Required && !self.may_be(of, &classified)) {
                    notes.add(format!("{} cannot have a classification", self.name(of)));
                }
            }
            Facet::PartOf { relation, entity } => {
                self.entity(entity, notes);
                self.part_of(relation.as_deref(), entity, of.filter(|_| card == Card::Required), notes);
            }
        }
    }

    fn entity(&self, entity: &EntitySpec, notes: &mut Notes) {
        let name = self.name(entity);
        let classes: Vec<_> = self.classes(entity).collect();
        if classes.is_empty() {
            return notes.add(format!("there is no class {name} in {}", self.said));
        }
        if classes.iter().all(|(t, ty)| !t.is_concrete(ty)) {
            return notes.add(format!("{name} is abstract: no element has this class, and a subclass does not count"));
        }
        let Some(wanted) = &entity.predefined else { return };
        // the class's own, or that of its type object: in IFC2X3 IFCWALL and
        // IFCAIRTERMINAL have theirs in IfcWallType and IfcAirTerminalType
        let types = classes.iter().map(|(_, ty)| *ty).chain(listed(&entity.name).iter().map(String::as_str)).map(|ty| format!("{ty}TYPE"));
        let names: BTreeSet<String> = classes.iter().map(|(_, ty)| ty.to_string()).chain(types).collect();
        let mut known: Vec<&str> = Vec::new();
        for (t, _) in &self.all {
            for ty in &names {
                let predefined = t.attributes(ty).into_iter().find(|(_, a)| a.name == "PredefinedType");
                known.extend(predefined.and_then(|(_, a)| t.enumeration(a.ty?)).into_iter().flatten());
            }
        }
        let wrong = match listed(wanted) {
            [] if is_empty(wanted) || known.iter().any(|k| wanted.matches_name(k)) => return,
            [] => say_names(wanted),
            texts => texts.iter().filter(|t| !t.is_empty() && !known.contains(&t.as_str())).cloned().collect::<Vec<_>>().join(", "),
        };
        if !wrong.is_empty() {
            let upper = listed(wanted).iter().map(|t| t.to_ascii_uppercase()).find(|t| wrong != *t && !wanted.matches_name(t) && known.contains(&t.as_str()));
            let upper = upper.map(|t| format!(" (did you mean {t}?)")).unwrap_or_default();
            notes.add(format!("{name} has no PredefinedType {wrong} in {}{upper}: only a user-defined type can match", self.said));
        }
    }

    /// Whether the whole, and the part, can be in the relation.
    fn part_of(&self, relation: Option<&str>, whole: &EntitySpec, part: Option<&EntitySpec>, notes: &mut Notes) {
        let object = "IFCOBJECTDEFINITION";
        let (parts, wholes): (&[&str], &[&str]) = match relation {
            Some("IFCRELASSIGNSTOGROUP") => (&[object], &["IFCGROUP"]),
            Some("IFCRELCONTAINEDINSPATIALSTRUCTURE") => (&["IFCPRODUCT"], &["IFCSPATIALELEMENT", "IFCSPATIALSTRUCTUREELEMENT"]),
            Some("IFCRELAGGREGATES" | "IFCRELNESTS") | None => (&[object], &[object]),
            Some(_) => (&["IFCELEMENT"], &["IFCELEMENT"]),
        };
        let through = relation.map(|r| format!(" through {r}")).unwrap_or_default();
        if !self.may_be(whole, wholes) {
            notes.add(format!("nothing can be part of {}{through}", self.name(whole)));
        }
        if let Some(part) = part.filter(|p| !self.may_be(p, parts)) {
            notes.add(format!("{} cannot be part of anything{through}", self.name(part)));
        }
    }

    /// The standard property and quantity sets: their names, properties,
    /// classes and types.
    fn property(&self, set: &Val, name: &Val, data_type: Option<&str>, of: Option<&EntitySpec>, notes: &mut Notes) {
        for set in listed(set) {
            let found: Vec<(&Tables, &Template)> = self.all.iter().filter_map(|(t, sets)| Some((*t, sets.get(set)?))).collect();
            if found.is_empty() {
                if let Some((_, sets)) = self.all.iter().find(|(_, sets)| sets.reserves(set)) {
                    let near = near(set, sets.all().iter().map(|t| t.name));
                    notes.add(format!("{set} is no standard set of {}{near}: Pset_ and Qto_ are reserved for them", self.said));
                }
                continue;
            }
            if let Some(of) = of {
                let on = |sets: &Template| self.classes(of).any(|(t, ty)| sets.is_for(t, ty));
                if self.classes(of).next().is_some() && !found.iter().any(|(_, sets)| on(sets)) {
                    notes.add(format!("{set} is not for {}, but for {}", self.name(of), found[0].1.classes.join(", ")));
                }
            }
            for name in listed(name) {
                let properties: Vec<(&Tables, &Property)> = found.iter().filter_map(|(t, s)| Some((*t, s.properties.iter().find(|p| p.name == name)?))).collect();
                if properties.is_empty() {
                    notes.add(format!("{set} has no {name}{} in {}", near(name, found.iter().flat_map(|(_, s)| &s.properties).map(|p| p.name)), self.said));
                    continue;
                }
                let Some(ty) = data_type else { continue };
                if !properties.iter().any(|(t, p)| types(p).is_none_or(|types| types.iter().any(|wanted| t.accepts(wanted, ty)))) {
                    let wanted = types(properties[0].1).unwrap_or_default();
                    notes.add(format!("{set}.{name} is an {}, not an {ty}", wanted.join(" or ")));
                }
            }
        }
    }
}

/// The types the values of a standard property have, in upper case; `None`
/// when any may do.
fn types(p: &Property) -> Option<Vec<String>> {
    let quantity = |ty: &str| Some(vec![ty.to_string()]);
    match p.kind {
        // some have no type in the published sets
        "single" | "bounded" | "list" | "table" if p.items.iter().all(|ty| !ty.is_empty()) && !p.items.is_empty() => Some(p.items.iter().map(|ty| ty.to_ascii_uppercase()).collect()),
        "length" => quantity("IFCLENGTHMEASURE"),
        "area" => quantity("IFCAREAMEASURE"),
        "volume" => quantity("IFCVOLUMEMEASURE"),
        "weight" => quantity("IFCMASSMEASURE"),
        "count" => quantity("IFCCOUNTMEASURE"),
        "time" => quantity("IFCTIMEMEASURE"),
        _ => None,
    }
}
