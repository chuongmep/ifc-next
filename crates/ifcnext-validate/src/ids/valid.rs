//! Mistakes in a facet that no model could ever meet: an empty name, an
//! attribute the classes do not have, a value the attribute or data type
//! cannot hold. The IDS documentation calls such files invalid. The schemas
//! are taken together, as the version of a specification does not decide.

use super::check::{occurrence_2x3, EntitySpec, Facet};
use super::entity_types;
use super::temporal::Temporal;
use super::value::{is_integer, is_number, ModelValue, Val};
use ifcnext_write::schema::tables::{self, Found, Kind, Tables};
use std::collections::BTreeMap;
use std::sync::LazyLock;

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
            let kinds: Vec<Holds> = tables::all().iter().filter_map(|t| t.type_def(ty)).map(|t| Holds::new(t.kind, Some(ty))).collect();
            if kinds.is_empty() {
                return Err(format!("the dataType {ty} is no type of IFC"));
            }
            fits(value.as_ref(), &kinds, ty)
        }
        Facet::Classification { .. } | Facet::Material { .. } | Facet::PartOf { .. } => Ok(()),
    }
}

/// What an attribute or a data type holds.
#[derive(Clone, Copy, PartialEq)]
struct Holds {
    kind: Kind,
    /// Which text it is, for a date, a time or a duration.
    temporal: Option<Temporal>,
}

impl Holds {
    fn new(kind: Kind, ty: Option<&str>) -> Holds {
        Holds { kind, temporal: ty.filter(|_| kind == Kind::Text).and_then(Temporal::of_ifc) }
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
    let found: Vec<Holds> = match known {
        None => every_attribute().iter().filter(|(n, _)| name.matches_name(n)).flat_map(|(_, kinds)| kinds).copied().collect(),
        Some(known) => of_classes(known).flat_map(|(schema, ty)| schema.attributes(ty)).filter(|(_, a)| name.matches_name(a.name)).map(|(_, a)| Holds::new(a.kind, a.ty)).collect(),
    };
    let shown = super::say_names(name);
    if found.is_empty() {
        let not_stored = name.simple().is_some_and(|n| match known {
            None => tables::all().iter().any(|schema| schema.names().any(|ty| matches!(schema.find(ty, n), Some(Found::NotStored)))),
            Some(known) => of_classes(known).any(|(schema, ty)| matches!(schema.find(ty, n), Some(Found::NotStored))),
        });
        let of = known.map(|k| format!(" of {}", super::say_names(k))).unwrap_or_default();
        return Err(if not_stored {
            format!("the attribute {shown}{of} is derived or inverse: a file holds no value for it")
        } else {
            format!("there is no attribute {shown}{of}")
        });
    }
    let mut kinds = found;
    kinds.dedup();
    fits(value, &kinds, &format!("attribute {shown}"))
}

/// Every attribute name of the three schemas with each kind it has. Going
/// through all classes takes some milliseconds, and an IDS may have hundreds
/// of attribute facets without a class.
fn every_attribute() -> &'static BTreeMap<&'static str, Vec<Holds>> {
    static ALL: LazyLock<BTreeMap<&'static str, Vec<Holds>>> = LazyLock::new(|| {
        let mut all: BTreeMap<_, Vec<Holds>> = BTreeMap::new();
        for schema in tables::all() {
            for (_, a) in schema.names().flat_map(|ty| schema.attributes(ty)) {
                let kinds = all.entry(a.name).or_default();
                let holds = Holds::new(a.kind, a.ty);
                if !kinds.contains(&holds) {
                    kinds.push(holds);
                }
            }
        }
        all
    });
    &ALL
}

/// The classes `known` matches, in each schema.
fn of_classes(known: &Val) -> impl Iterator<Item = (&'static Tables, &'static str)> + '_ {
    tables::all().into_iter().flat_map(move |schema| schema.names().filter(move |ty| known.matches_name(ty) || entity_mapped(known, ty)).map(move |ty| (schema, ty)))
}

/// Whether `ty` stands for a class of the IFC2X3 mapping table that `name` gives.
fn entity_mapped(name: &Val, ty: &str) -> bool {
    match name {
        Val::Simple(s) => occurrence_2x3(s) == Some(ty),
        Val::Restriction(r) => r.enumeration.iter().any(|s| occurrence_2x3(s) == Some(ty)),
    }
}

/// Whether a value of one of `kinds` could match `value`.
fn fits(value: Option<&Val>, kinds: &[Holds], what: &str) -> Result<(), String> {
    let Some(value) = value else { return Ok(()) };
    let mut wrong = None;
    for kind in kinds {
        match misfit(value, *kind) {
            None => return Ok(()),
            // a schema where it is a reference says less than one where it is a value
            Some(why) if wrong.is_none() || !matches!(kind.kind, Kind::Entity | Kind::Aggregate | Kind::Select) => wrong = Some(why),
            Some(_) => {}
        }
    }
    wrong.map_or(Ok(()), |why| Err(format!("the value of {what} {why}")))
}

/// Why no value of `kind` can match `value`.
fn misfit(value: &Val, Holds { kind, temporal }: Holds) -> Option<String> {
    if let (Val::Restriction(r), Some(ty)) = (value, temporal) {
        if !r.bounds.is_empty() && r.temporal() != temporal {
            return Some(format!("must be {}, not a range of {}", ty.example(), r.base));
        }
    }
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
