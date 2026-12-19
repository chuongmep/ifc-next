//! Reading the fields of an element: attributes by name or position,
//! built-in fields, properties, the predefined type.

use super::{Env, EvalResult};
use crate::compile::{Access, BuiltinField};
use crate::graph::Rel;
use crate::value::Value;
use ifcnext::query::{Record, Val};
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
/// from the schema tables (the `IfcRoot` / `IfcObject` / `IfcElement` /
/// `IfcTypeObject` attributes, spatial elements, materials, ...), plus the
/// IFC4 door and window operation types the tables leave out.
fn schema_attr(ty: &str, lower: &str, rooted: bool, schema: &str) -> Option<usize> {
    use ifcnext_write::schema as s;
    let sch = ifcnext_write::Schema::parse(schema).unwrap_or_default();
    if let Some((i, _)) = s::attribute(ty, s::family(ty, rooted, true), lower, sch) {
        return Some(i);
    }
    if sch != ifcnext_write::Schema::Ifc4 {
        return None;
    }
    match (ty, lower) {
        ("IFCDOOR", "operationtype") | ("IFCWINDOW", "partitioningtype") => Some(11),
        ("IFCDOOR", "userdefinedoperationtype") | ("IFCWINDOW", "userdefinedpartitioningtype") => Some(12),
        ("IFCDOORTYPE", "operationtype") | ("IFCWINDOWTYPE", "partitioningtype") => Some(10),
        ("IFCDOORTYPE" | "IFCWINDOWTYPE", "parametertakesprecedence") => Some(11),
        ("IFCDOORTYPE", "userdefinedoperationtype") | ("IFCWINDOWTYPE", "userdefinedpartitioningtype") => Some(12),
        _ => None,
    }
}

/// Position of the `PredefinedType` attribute of an entity of type `ty`
/// with `n` attributes: from the schema tables where they know the entity,
/// else the last attribute (where IFC4 puts it for most elements and types).
fn predefined_index(ty: &str, n: usize, schema: &str) -> Option<usize> {
    use ifcnext_write::schema::{self as s, Family};
    let sch = ifcnext_write::Schema::parse(schema).unwrap_or_default();
    let fam = if s::SPATIAL.contains(&ty) {
        Family::Spatial
    } else if s::is_type_name(ty) {
        Family::TypeObject
    } else {
        Family::Element
    };
    if let Some((i, _)) = s::attribute(ty, fam, "PredefinedType", sch) {
        return Some(i);
    }
    match ty {
        // spatial elements without one (storeys, buildings, sites in IFC4)
        _ if fam == Family::Spatial => None,
        // FlowDirection, PredefinedType, SystemType
        "IFCDISTRIBUTIONPORT" => Some(8),
        // PredefinedType, then OperationType / PartitioningType, ...
        "IFCDOOR" | "IFCWINDOW" => Some(10),
        "IFCDOORTYPE" | "IFCWINDOWTYPE" => Some(9),
        _ => n.checked_sub(1),
    }
}

/// Whether entities of this type have the `IfcRoot` attributes (GlobalId
/// first): non-rooted entities (materials, classification references) have
/// no record fields but `id` and `class`.
fn rooted(r: &Record) -> bool {
    matches!(r.get("guid"), Some(Val::Str(s)) if s.len() == 22)
}

/// A record value as a formula value. Lists become lists; a bounded value
/// becomes the list `(lower, upper)`.
fn from_val(v: &Val) -> Value {
    match v {
        Val::Null => Value::Null,
        Val::Bool(b) => Value::Bool(*b),
        Val::Num(n) => Value::Num(*n),
        Val::Str(s) => Value::str(s.as_str()),
        Val::Json(j) => match serde_json::from_str::<serde_json::Value>(j) {
            Ok(serde_json::Value::Object(o)) if o.contains_key("upper") || o.contains_key("lower") => {
                Value::list(vec![from_json(o.get("lower").unwrap_or(&serde_json::Value::Null)), from_json(o.get("upper").unwrap_or(&serde_json::Value::Null))])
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
        J::String(s) => match s.strip_prefix('#').and_then(|d| d.parse::<u64>().ok()) {
            Some(id) => Value::Elem(id),
            None => Value::str(s.as_str()),
        },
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
        let e = self.cx.m.get(id).ok_or_else(|| format!("#{id} is not in the model"))?;
        let r = Arc::new(self.cx.ix.record(&e));
        self.cache.recs.borrow_mut().insert(id, r.clone());
        Ok(r)
    }

    pub(super) fn raw(&self, id: u64, i: usize) -> EvalResult {
        let a = self.cx.m.args(id).map_err(|e| e.to_string())?;
        Ok(match a.get(i) {
            None => Value::Null,
            Some(v) => match v {
                ifcnext::Value::Ref(r) => Value::Elem(*r),
                v if v.as_list().is_some() => {
                    let refs = v.as_refs();
                    if !refs.is_empty() && refs.len() == v.as_list().map_or(0, |l| l.len()) {
                        Value::list(refs.into_iter().map(Value::Elem).collect())
                    } else {
                        from_val(&Val::from_value(v))
                    }
                }
                v => from_val(&Val::from_value(v)),
            },
        })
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
        let ty = self.cx.m.type_of(id).unwrap_or("");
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
            if !matches!(f, BuiltinField::Id | BuiltinField::Class) && !rooted(&r) {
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
        let full = |x: &(String, String, Val), ci: bool| {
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
        let ty = self.cx.m.type_of(id).unwrap_or("");
        if lower == "predefinedtype" {
            return self.predefined_type(id, false);
        }
        if let Some(i) = named_attr(ty, lower) {
            return self.raw(id, i);
        }
        let a = self.cx.m.args(id).map_err(|e| e.to_string())?;
        let rooted = matches!(a.first().and_then(|v| v.as_str()), Some(g) if g.len() == 22);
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
        let a = self.cx.m.args(id).map_err(|e| e.to_string())?;
        let ty = self.cx.m.type_of(id).unwrap_or("");
        let own = match predefined_index(ty, a.len(), &self.cx.schema).and_then(|i| a.get(i)) {
            Some(ifcnext::Value::Enum(e)) => Some(String::from_utf8_lossy(e).into_owned()),
            _ => None,
        };
        match own.as_deref() {
            Some("USERDEFINED") => {
                let ty = self.cx.m.type_of(id).unwrap_or("");
                // IfcObject.ObjectType is attribute 4; IfcElementType.ElementType is 8
                let i = if ty.ends_with("TYPE") || ty.ends_with("STYLE") { 8 } else { 4 };
                let v = self.raw(id, i)?;
                Ok(if v.is_empty() { Value::str("USERDEFINED") } else { v })
            }
            Some("NOTDEFINED") | None if from_type => {
                let t = self.cx.g.follow(self.cx.m, id, Rel::Type);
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
        let ty = self.cx.m.type_of(id).unwrap_or("");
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
        self.cx.m.args(id).ok().and_then(|a| a.get(2).and_then(|v| v.as_str()).map(|s| s.into_owned())).unwrap_or_default()
    }
}
