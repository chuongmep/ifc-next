//! Reading the fields of an element: attributes by name or position,
//! built-in fields, properties, the predefined type.

use super::{Env, EvalResult};
use crate::compile::{Access, BuiltinField};
use crate::graph::Rel;
use crate::value::Value;
use ifcnext::query::{Record, FieldValue};
use ifcnext_write::schema::{self as s, tables};
use ifcnext_write::Schema;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// Named attributes of entity types that are not `IfcRoot` fields, or that
/// are read by position: `(entity type, name, attribute)`.
const NAMED_ATTRS: &[(&str, &str, usize)] = &[
    ("IFCBUILDINGSTOREY", "elevation", 9),
    ("IFCBUILDINGSTOREY", "longname", 7),
    ("IFCSPACE", "longname", 7),
    ("IFCSITE", "longname", 7),
    ("IFCSITE", "refelevation", 11),
    ("IFCBUILDING", "longname", 7),
    ("IFCBUILDING", "elevationofrefheight", 9),
    ("IFCPROJECT", "longname", 5),
    ("IFCPROJECT", "phase", 6),
    ("IFCDOOR", "overallheight", 8),
    ("IFCDOOR", "overallwidth", 9),
    ("IFCWINDOW", "overallheight", 8),
    ("IFCWINDOW", "overallwidth", 9),
    ("IFCDISTRIBUTIONPORT", "flowdirection", 7),
    ("IFCCLASSIFICATIONREFERENCE", "location", 0),
    ("IFCCLASSIFICATIONREFERENCE", "identification", 1),
    ("IFCCLASSIFICATIONREFERENCE", "itemreference", 1),
    ("IFCCLASSIFICATIONREFERENCE", "code", 1),
    ("IFCCLASSIFICATIONREFERENCE", "name", 2),
    ("IFCCLASSIFICATIONREFERENCE", "source", 3),
    ("IFCCLASSIFICATIONREFERENCE", "referencedsource", 3),
    ("IFCCLASSIFICATIONREFERENCE", "description", 4),
    ("IFCCLASSIFICATION", "source", 0),
    ("IFCCLASSIFICATION", "edition", 1),
    ("IFCCLASSIFICATION", "editiondate", 2),
    ("IFCCLASSIFICATION", "name", 3),
    ("IFCCLASSIFICATION", "description", 4),
    ("IFCCLASSIFICATION", "location", 5),
    ("IFCMATERIAL", "name", 0),
    ("IFCMATERIAL", "description", 1),
    ("IFCMATERIAL", "category", 2),
];

fn named_attr(ty: &str, lower: &str) -> Option<usize> {
    let key: String = lower.chars().filter(|c| *c != ' ' && *c != '_').collect();
    NAMED_ATTRS.iter().find(|(t, n, _)| *t == ty && *n == key).map(|x| x.2)
}

/// Attribute names a rule may misspell, for "did you mean".
const COMMON_ATTRS: &[&str] = &[
    "GlobalId", "Name", "Description", "ObjectType", "Tag", "LongName", "PredefinedType", "OverallWidth", "OverallHeight", "OperationType", "PartitioningType", "UserDefinedOperationType", "UserDefinedPartitioningType",
    "Elevation", "ElevationWithFlooring", "ElevationOfRefHeight", "ElevationOfTerrain", "RefElevation", "LandTitleNumber", "CompositionType", "ElementType", "ApplicableOccurrence", "ParameterTakesPrecedence",
];

/// The attributes of COMMON_ATTRS an entity of type `ty` has.
pub(crate) fn known_attrs(ty: &str, schema: &str) -> Vec<&'static str> {
    COMMON_ATTRS.iter().copied().filter(|a| a.eq_ignore_ascii_case("predefinedtype") || named_attr(ty, &a.to_lowercase()).is_some() || schema_attr(ty, &a.to_lowercase(), true, schema).is_some()).collect()
}

/// Position of the attribute `lower` (lower case) of an entity of type `ty`,
/// from the schema.
fn schema_attr(ty: &str, lower: &str, rooted: bool, schema: &str) -> Option<usize> {
    s::attribute(ty, s::family(ty, rooted, true), lower, Schema::of_file(schema)).map(|x| x.0)
}

/// Position of the `PredefinedType` attribute of an entity of type `ty`
/// with `n` attributes: from the schema, or for an entity of no schema the
/// last attribute (where most elements and types have it).
fn predefined_index(ty: &str, n: usize, schema: &str) -> Option<usize> {
    if tables::all().iter().any(|t| t.has(ty)) {
        schema_attr(ty, "predefinedtype", true, schema)
    } else {
        n.checked_sub(1)
    }
}

/// Whether an entity of type `ty` whose first attribute is `first` has the
/// `IfcRoot` attributes (GlobalId first), valid or not: non-rooted entities
/// (materials, classification references) have no record fields but `id` and
/// `class`.
fn rooted(ty: &str, first: Option<&str>) -> bool {
    first.is_some_and(|g| g.len() == 22) || tables::all().iter().any(|t| t.is_a(ty, "IFCROOT"))
}

/// An attribute as the STEP file has it: references, also inside lists, are elements.
fn from_step(v: &ifcnext::Value) -> Value {
    if let ifcnext::Value::Ref(id) = v {
        return Value::Elem(*id);
    }
    match v.as_list() {
        Some(items) => Value::list(items.iter().map(from_step).collect()),
        None => from_val(&FieldValue::from_value(v)),
    }
}

/// A record value as a formula value. Lists become lists; a bounded value
/// becomes the list `(lower, upper)`, with its set point last if it has one.
fn from_val(v: &FieldValue) -> Value {
    match v {
        FieldValue::Null => Value::Null,
        FieldValue::Bool(b) => Value::Bool(*b),
        FieldValue::Num(n) => Value::Num(*n),
        // more digits than a number has: text keeps them all, and still counts as a number
        FieldValue::Int(i) => Value::str(i.to_string()),
        FieldValue::Str(s) => Value::str(s.as_str()),
        FieldValue::Json(j) => match serde_json::from_str::<serde_json::Value>(j) {
            Ok(serde_json::Value::Object(o)) if o.contains_key("upper") || o.contains_key("lower") => {
                let bounds = ["lower", "upper"].map(|k| from_json(o.get(k).unwrap_or(&serde_json::Value::Null)));
                Value::list(bounds.into_iter().chain(o.get("set_point").map(from_json)).collect())
            }
            Ok(x) => from_json(&x),
            Err(_) => Value::str(j.as_str()),
        },
    }
}

fn from_json(j: &serde_json::Value) -> Value {
    use serde_json::Value as J;
    match j {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => n.as_f64().map(Value::Num).unwrap_or(Value::Null),
        J::String(s) => Value::str(s.as_str()),
        J::Array(a) => Value::list(a.iter().map(from_json).collect()),
        J::Object(_) => Value::str(j.to_string()),
    }
}

impl Env<'_, '_> {
    /// The record of entity `id`, from the per-thread cache.
    pub fn record(&self, id: u64) -> Result<Arc<Record>, String> {
        if let Some(r) = self.cache.recs.borrow().get(&id) {
            return Ok(r.clone());
        }
        let e = self.cx.model.get(id).ok_or_else(|| format!("#{id} is not in the model"))?;
        let r = Arc::new(self.cx.index.record(&e));
        self.cache.recs.borrow_mut().insert(id, r.clone());
        Ok(r)
    }

    pub(super) fn raw(&self, id: u64, i: usize) -> EvalResult {
        let a = self.cx.model.args(id).map_err(|e| e.to_string())?;
        Ok(a.get(i).map_or(Value::Null, from_step))
    }

    /// Read a field of entity `id`.
    pub(super) fn get(&self, id: u64, a: &Access) -> EvalResult {
        let v = self.lookup(id, a)?;
        if !v.is_null() {
            if let Some(f) = self.found.and_then(|f| f.get(a.slot)) {
                f.store(true, Ordering::Relaxed);
            }
        }
        Ok(v)
    }

    fn lookup(&self, id: u64, a: &Access) -> EvalResult {
        let ty = self.cx.model.type_of(id).unwrap_or("");
        if a.pset.is_none() && a.lower == "predefinedtype" {
            return self.predefined_type(id, true);
        }
        if a.pset.is_none() {
            if let Some(i) = named_attr(ty, &a.lower) {
                return self.raw(id, i);
            }
        }
        let r = self.record(id)?;
        if let Some(f) = a.builtin {
            let guid = if let Some(FieldValue::Str(s)) = r.get("guid") { Some(s.as_str()) } else { None };
            if !matches!(f, BuiltinField::Id | BuiltinField::Class) && !rooted(ty, guid) {
                return Ok(Value::Null);
            }
            return Ok(r.get(f.record_key()).map(from_val).unwrap_or(Value::Null));
        }
        let props = &r.props;
        if let Some((set, p)) = &a.pset {
            let hit = props.iter().find(|x| x.0 == *set && x.1 == *p).or_else(|| props.iter().find(|x| x.0.eq_ignore_ascii_case(set) && x.1.eq_ignore_ascii_case(p)));
            if let Some(x) = hit {
                return Ok(from_val(&x.2));
            }
            // no such set: `[Source].[Name]` where Source is an attribute that
            // points at another entity (a classification reference's source)
            if let Value::Elem(e) = self.attr_by_name(id, &set.to_ascii_lowercase())? {
                let sub = Access { name: p.clone(), lower: p.to_lowercase(), pset: None, builtin: BuiltinField::named(p), slot: a.slot };
                return self.lookup(e, &sub);
            }
            return Ok(Value::Null);
        }
        // `Set.Property` with the dot anywhere (set names may hold dots), then the property in any set
        let n = &a.name;
        let full = |x: &(String, String, FieldValue), ci: bool| {
            let (s, p) = (&x.0, &x.1);
            n.len() == s.len() + 1 + p.len() && n.as_bytes().get(s.len()) == Some(&b'.') && {
                let (ns, np) = (&n[..s.len()], &n[s.len() + 1..]);
                if ci {
                    ns.eq_ignore_ascii_case(s) && np.eq_ignore_ascii_case(p)
                } else {
                    ns == s && np == p
                }
            }
        };
        let hit = props
            .iter()
            .find(|x| n.is_char_boundary(x.0.len().min(n.len())) && full(x, false))
            .or_else(|| props.iter().find(|x| n.is_char_boundary(x.0.len().min(n.len())) && full(x, true)))
            // occurrence sets come after type sets: the last match wins
            .or_else(|| props.iter().rev().find(|x| x.1 == *n))
            .or_else(|| props.iter().rev().find(|x| x.1.eq_ignore_ascii_case(n)));
        Ok(hit.map(|x| from_val(&x.2)).unwrap_or(Value::Null))
    }

    /// An attribute by its (lower-case) name: the named attributes of
    /// storeys, doors, ports, ..., `PredefinedType`, and the `IfcRoot` /
    /// `IfcObject` / `IfcElement` / `IfcTypeObject` ones by position. Null
    /// for a name it does not know.
    pub(super) fn attr_by_name(&self, id: u64, lower: &str) -> EvalResult {
        let ty = self.cx.model.type_of(id).unwrap_or("");
        if lower == "predefinedtype" {
            return self.predefined_type(id, false);
        }
        if let Some(i) = named_attr(ty, lower) {
            return self.raw(id, i);
        }
        let a = self.cx.model.args(id).map_err(|e| e.to_string())?;
        let rooted = rooted(ty, a.first().and_then(|v| v.as_str()).as_deref());
        match schema_attr(ty, lower, rooted, &self.cx.schema) {
            Some(i) => self.raw(id, i),
            None => Ok(Value::Null),
        }
    }

    /// `[PredefinedType]`: the element's predefined type (its last
    /// attribute, an enumeration); `USERDEFINED` gives the ObjectType (of a
    /// type object: its ElementType), and `NOTDEFINED` or none the type
    /// object's, as IDS reads it.
    fn predefined_type(&self, id: u64, from_type: bool) -> EvalResult {
        let a = self.cx.model.args(id).map_err(|e| e.to_string())?;
        let ty = self.cx.model.type_of(id).unwrap_or("");
        let own = match predefined_index(ty, a.len(), &self.cx.schema).and_then(|i| a.get(i)) {
            Some(ifcnext::Value::Enum(e)) => Some(String::from_utf8_lossy(e).into_owned()),
            _ => None,
        };
        match own.as_deref() {
            Some("USERDEFINED") => {
                let ty = self.cx.model.type_of(id).unwrap_or("");
                // IfcObject.ObjectType is attribute 4; IfcElementType.ElementType is 8
                let i = if ty.ends_with("TYPE") || ty.ends_with("STYLE") { 8 } else { 4 };
                let v = self.raw(id, i)?;
                Ok(if v.is_empty() { Value::str("USERDEFINED") } else { v })
            }
            Some("NOTDEFINED") | None if from_type => {
                let t = self.cx.graph.follow(self.cx.model, id, Rel::Type);
                match t.first() {
                    Some(&t) => match self.predefined_type(t, false)? {
                        Value::Null => Ok(own.map_or(Value::Null, Value::str)),
                        v => Ok(v),
                    },
                    None => Ok(own.map_or(Value::Null, Value::str)),
                }
            }
            Some(s) => Ok(Value::str(s)),
            None => Ok(Value::Null),
        }
    }

    /// Name of an entity: its Name attribute (materials, classification
    /// references: their own name attribute, else the identification).
    pub fn elem_name(&self, id: u64) -> String {
        let ty = self.cx.model.type_of(id).unwrap_or("");
        if let Some(i) = named_attr(ty, "name") {
            let v = self.raw(id, i).unwrap_or(Value::Null);
            if !v.is_empty() {
                return v.to_string();
            }
            if let Some(j) = named_attr(ty, "identification") {
                return self.raw(id, j).unwrap_or(Value::Null).to_string();
            }
            return String::new();
        }
        self.cx.model.args(id).ok().and_then(|a| a.get(2).and_then(|v| v.as_str()).map(|s| s.into_owned())).unwrap_or_default()
    }
}
