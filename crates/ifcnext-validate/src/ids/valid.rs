//! Mistakes in a facet that no model could ever meet: an empty name, an
//! attribute the classes do not have, a value the attribute or data type
//! cannot hold. The IDS documentation calls such files invalid. The schemas
//! are taken together, as the version of a specification does not decide.

use super::check::{occurrence_2x3, EntitySpec, Facet};
use super::entity_types;
use super::value::{is_integer, is_number, ModelValue, Val};
use ifcnext_write::schema::tables::{self, Attr, Found, Kind};

/// What is wrong with a facet on elements of `classes` (the entity facet of
/// the applicability; `None`: any class).
pub fn facet(facet: &Facet, classes: Option<&EntitySpec>) -> Result<(), String> {
    match facet {
        Facet::Entity(wanted) => classes.map_or(Ok(()), |c| entity(wanted, c)),
        Facet::Attribute { name, value } => {
            named(name, "an attribute facet with an empty <name>")?;
            attribute(name, value.as_ref(), classes)
        }
        Facet::Property { set, name, data_type, value } => {
            named(set, "a property facet with an empty <propertySet>")?;
            named(name, "a property facet with an empty <baseName>")?;
            let Some(ty) = data_type else { return Ok(()) };
            let kinds: Vec<Kind> = tables::all().iter().filter_map(|t| t.type_def(ty)).map(|t| t.kind).collect();
            if kinds.is_empty() {
                return Err(format!("the dataType {ty} is no type of IFC"));
            }
            fits(value.as_ref(), &kinds, ty)
        }
        Facet::Classification { .. } | Facet::Material { .. } | Facet::PartOf { .. } => Ok(()),
    }
}

/// An empty name matches nothing.
fn named(name: &Val, message: &str) -> Result<(), String> {
    match name.simple() {
        Some(s) if s.trim().is_empty() => Err(message.to_string()),
        _ => Ok(()),
    }
}

/// A required class none of the specification's elements can have.
fn entity(wanted: &EntitySpec, classes: &EntitySpec) -> Result<(), String> {
    let have = entity_types(classes);
    // the classes of the IFC2X3 mapping table are found by their type object
    let mapped = |names: &[String]| names.iter().any(|n| occurrence_2x3(n).is_some());
    if have.is_empty() || mapped(&have) || mapped(&entity_types(wanted)) || have.iter().any(|c| wanted.name.matches_name(c)) {
        return Ok(());
    }
    Err(format!("the requirements ask for the class {}, which no {} is (a subclass does not count)", super::say_names(&wanted.name), have.join(" or ")))
}

/// An attribute the classes do not have, or whose values cannot match.
fn attribute(name: &Val, value: Option<&Val>, classes: Option<&EntitySpec>) -> Result<(), String> {
    let known = classes.map(|c| &c.name);
    let mut found: Vec<Attr> = Vec::new();
    let mut not_stored = false;
    for schema in tables::all() {
        let of_the_rule = |ty: &&str| known.is_none_or(|k| k.matches_name(ty) || entity_mapped(k, ty));
        for ty in schema.names().filter(of_the_rule) {
            found.extend(schema.attributes(ty).into_iter().map(|(_, a)| a).filter(|a| name.matches_name(a.name)));
            not_stored |= name.simple().is_some_and(|n| matches!(schema.find(ty, n), Some(Found::NotStored)));
        }
    }
    let shown = super::say_names(name);
    if found.is_empty() {
        let of = known.map(|k| format!(" of {}", super::say_names(k))).unwrap_or_default();
        return Err(if not_stored {
            format!("the attribute {shown}{of} is derived or inverse: a file holds no value for it")
        } else {
            format!("there is no attribute {shown}{of}")
        });
    }
    let mut kinds: Vec<Kind> = found.iter().map(|a| a.kind).collect();
    kinds.dedup();
    fits(value, &kinds, &format!("attribute {shown}"))
}

/// Whether `ty` stands for a class of the IFC2X3 mapping table that `name` gives.
fn entity_mapped(name: &Val, ty: &str) -> bool {
    match name {
        Val::Simple(s) => occurrence_2x3(s) == Some(ty),
        Val::Restriction(r) => r.enumeration.iter().any(|s| occurrence_2x3(s) == Some(ty)),
    }
}

/// Whether a value of one of `kinds` could match `value`.
fn fits(value: Option<&Val>, kinds: &[Kind], what: &str) -> Result<(), String> {
    let Some(value) = value else { return Ok(()) };
    let mut wrong = None;
    for kind in kinds {
        match misfit(value, *kind) {
            None => return Ok(()),
            Some(why) => wrong = Some(why),
        }
    }
    wrong.map_or(Ok(()), |why| Err(format!("the value of {what} {why}")))
}

/// Why no value of `kind` can match `value`.
fn misfit(value: &Val, kind: Kind) -> Option<String> {
    let (ok, wanted): (fn(&str) -> bool, &str) = match kind {
        Kind::Text | Kind::Enumeration | Kind::Binary => return None,
        Kind::Entity | Kind::Aggregate | Kind::Select => return Some("cannot be checked: it is a reference, a list or one of several types".into()),
        Kind::Real => (is_number, "a number (write 4.2, not 4,2)"),
        Kind::Integer => (is_integer, "a whole number (write 42, not 42.0)"),
        Kind::Boolean | Kind::Logical => (|s| matches!(s, "true" | "false" | "1" | "0"), "true or false, in lower case"),
    };
    let texts = match value {
        Val::Simple(s) => std::slice::from_ref(s),
        Val::Restriction(r) if !r.patterns.is_empty() => {
            return match kind {
                Kind::Boolean | Kind::Logical if [true, false].into_iter().any(|b| value.matches(&ModelValue::Bool(b))) => None,
                Kind::Boolean | Kind::Logical => Some("matches neither true nor false".into()),
                _ => Some(format!("must be {wanted}: a pattern does not apply to numbers")),
            }
        }
        Val::Restriction(r) if !r.lengths.is_empty() => return Some(format!("must be {wanted}: a length is for text only")),
        Val::Restriction(r) if !r.bounds.is_empty() && r.temporal().is_some() => return Some(format!("must be {wanted}, not a range of {}", r.base)),
        Val::Restriction(r) => &r.enumeration,
    };
    texts.iter().find(|s| !ok(s)).map(|s| format!("must be {wanted}, not {s:?}"))
}
