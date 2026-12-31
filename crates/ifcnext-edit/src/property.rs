//! The value of one property as `set_property` takes it, and the entity it is
//! written as: a property keeps the kind it has in the file.

use crate::{bail, Error, Result};
use ifcnext::Value;
use ifcnext_write::json::{check_value_object, prop_value};
use ifcnext_write::schema::{self, Schema};
use ifcnext_write::{layout, step, PropValue};
use serde_json::Value as Json;

const SINGLE: &str = "IFCPROPERTYSINGLEVALUE";
const LIST: &str = "IFCPROPERTYLISTVALUE";
const ENUMERATED: &str = "IFCPROPERTYENUMERATEDVALUE";
const BOUNDED: &str = "IFCPROPERTYBOUNDEDVALUE";

/// Where the value of a single, list or enumerated property is.
const VALUE: usize = 2;
/// The bounds in the JSON of a value, and where they are in an
/// `IfcPropertyBoundedValue` (SetPointValue is there since IFC4).
const BOUNDS: [(&str, usize); 3] = [("upper", 2), ("lower", 3), ("set_point", 5)];

/// A value to set.
#[derive(Debug)]
pub(crate) enum NewValue {
    One(PropValue),
    /// Not empty.
    List(Vec<PropValue>),
    /// The bounds given, by their place in [`BOUNDS`]; `None` takes one away.
    Bounded(Vec<(usize, Option<PropValue>)>),
}

/// An entity to write: what to change in the one it replaces when that has the
/// same type, or all of its arguments.
pub(crate) struct Member {
    /// Upper-case entity name.
    pub(crate) entity: String,
    pub(crate) args: String,
    /// Which arguments hold its value, and that value (STEP).
    pub(crate) changes: Vec<(usize, String)>,
    /// Said of a value that is of another type than the one it replaces, though nobody asked for that.
    pub(crate) retyped: Option<String>,
}

impl NewValue {
    /// The value in `v`; `None` for null, which removes the property.
    pub(crate) fn from_json(v: &Json) -> Result<Option<NewValue>> {
        let new = match v {
            Json::Array(items) => NewValue::list(items, None)?,
            Json::Object(o) if o.get("value").is_some_and(Json::is_array) => {
                check_value_object(o, &["type", "value"])?;
                NewValue::list(o["value"].as_array().expect("just checked"), o.get("type"))?
            }
            Json::Object(o) if BOUNDS.iter().any(|(k, _)| o.contains_key(*k)) => {
                if let Some(k) = o.keys().find(|k| *k != "type" && !BOUNDS.iter().any(|b| b.0 == k.as_str())) {
                    bail!("{k:?} is not a part of a bounded value (upper, lower, set_point, type)");
                }
                let given = BOUNDS.iter().enumerate().filter_map(|(i, (k, _))| Some((i, o.get(*k)?)));
                NewValue::Bounded(given.map(|(i, x)| Ok((i, one(x, o.get("type"))?))).collect::<Result<_>>()?)
            }
            _ => return Ok(prop_value(v)?.map(NewValue::One)),
        };
        Ok(Some(new))
    }

    fn list(items: &[Json], ty: Option<&Json>) -> Result<NewValue> {
        if items.is_empty() {
            bail!("a list needs at least one value (null removes the property)");
        }
        items.iter().map(|x| one(x, ty)?.ok_or_else(|| Error::refused("a list cannot hold null"))).collect::<Result<_>>().map(NewValue::List)
    }

    fn values(&self) -> Vec<&PropValue> {
        match self {
            NewValue::One(v) => vec![v],
            NewValue::List(l) => l.iter().collect(),
            NewValue::Bounded(b) => b.iter().filter_map(|x| x.1.as_ref()).collect(),
        }
    }

    /// Refuse a value that cannot be written, before anything changes.
    pub(crate) fn check(&self) -> Result<()> {
        self.values().into_iter().try_for_each(|v| v.to_step().map(|_| ()))?;
        Ok(())
    }

    /// The property `name` with this value, in place of `old` (its type and arguments).
    pub(crate) fn member(self, name: &str, old: Option<(&str, &[Value])>, schema: Schema) -> Result<Member> {
        let old_type = old.map(|o| o.0);
        let old_values = |at: usize| old.and_then(|(_, a)| a.get(at)).map(|v| v.as_list().unwrap_or(std::slice::from_ref(v)).to_vec()).unwrap_or_default();
        // a type that is given is meant
        let given = match &self {
            NewValue::One(PropValue::Typed(..)) => None,
            NewValue::One(_) => old_values(VALUE).first().and_then(|v| Some((value_type(v)?, old_type?))).map(|(ty, _)| ty),
            _ => None,
        };
        let (entity, changes) = match (self, old_type) {
            (NewValue::One(v), None | Some(SINGLE)) => (SINGLE, vec![(VALUE, step_values(vec![v], &old_values(VALUE), schema)?.remove(0))]),
            (NewValue::One(v), Some(ty @ (LIST | ENUMERATED))) => (ty, vec![(VALUE, format!("({})", step_values(vec![v], &old_values(VALUE), schema)?.join(",")))]),
            (NewValue::List(l), None | Some(SINGLE | LIST | ENUMERATED)) => {
                let entity = if old_type == Some(ENUMERATED) { ENUMERATED } else { LIST };
                (entity, vec![(VALUE, format!("({})", step_values(l, &old_values(VALUE), schema)?.join(",")))])
            }
            (NewValue::Bounded(b), None | Some(SINGLE | BOUNDED)) => {
                // the bounds, and the value of a single one, are of one measure
                let like = if old_type == Some(SINGLE) { old_values(VALUE) } else { BOUNDS.iter().flat_map(|b| old_values(b.1)).filter(|v| !v.is_null()).collect() };
                let (at, values): (Vec<usize>, Vec<Option<PropValue>>) = b.into_iter().unzip();
                let mut given = step_values(values.iter().flatten().cloned().collect(), &like, schema)?.into_iter();
                let changes: Vec<(usize, String)> = at.iter().zip(&values).map(|(&i, v)| (BOUNDS[i].1, v.as_ref().and_then(|_| given.next()).unwrap_or_else(|| "$".into()))).collect();
                if schema == Schema::Ifc2x3 && changes.iter().any(|c| c.0 == BOUNDS[2].1) {
                    bail!("property {name:?}: a bounded value has no set point in IFC2X3");
                }
                (BOUNDED, changes)
            }
            (_, Some(ty)) => {
                let hint = if ty == BOUNDED { "; give {\"lower\": .., \"upper\": .., \"set_point\": ..}" } else { "" };
                bail!("property {name:?} is an {ty}, which this value does not fit{hint} (null removes the property)");
            }
        };
        let args = if entity == BOUNDED {
            let n = if schema == Schema::Ifc2x3 { 5 } else { 6 };
            let mut a = vec!["$".to_string(); n];
            a[0] = step::string(name);
            changes.iter().for_each(|(i, v)| a[*i] = v.clone());
            format!("({})", a.join(","))
        } else {
            // the same layout for all: Name, Description, the value, Unit or EnumerationReference
            layout::property_single_value(name, &changes[0].1)
        };
        let retyped = given.filter(|_| entity != BOUNDED).and_then(|old| retyped(&old, changes[0].1.trim_start_matches('(')));
        Ok(Member { entity: entity.into(), args, changes, retyped })
    }
}

/// The type of `IFCBOOLEAN(.T.)`.
fn value_type(v: &Value) -> Option<String> {
    if let Value::Typed(ty, _) = v { Some(String::from_utf8_lossy(ty).to_ascii_uppercase()) } else { None }
}

/// What to say when the value `new` (STEP) is of another type than `old`; a label that
/// became too long for one is still a text.
fn retyped(old: &str, new: &str) -> Option<String> {
    const TEXTS: [&str; 3] = ["IFCLABEL", "IFCTEXT", "IFCIDENTIFIER"];
    let ty = new.split('(').next().unwrap_or_default();
    let same = old == ty || (TEXTS.contains(&old) && TEXTS.contains(&ty));
    (!same).then(|| format!("was an {old} and is now an {ty}: give {{\"type\": .., \"value\": ..}} if that is not meant"))
}

/// One value of a list or a bound, of the type `ty` given for all of them.
fn one(v: &Json, ty: Option<&Json>) -> Result<Option<PropValue>> {
    if v.is_array() {
        bail!("a list within a value is not supported");
    }
    match ty.filter(|t| !t.is_null() && !v.is_object()) {
        Some(t) => Ok(prop_value(&serde_json::json!({"type": t, "value": v}))?),
        None => Ok(prop_value(v)?),
    }
}

/// `new` as STEP text: with the measure of the `old` values where it fits, and
/// all of one type, as the schema asks.
fn step_values(mut new: Vec<PropValue>, old: &[Value], schema: Schema) -> Result<Vec<String>> {
    if new.iter().any(|v| matches!(v, PropValue::Real(_))) {
        for v in &mut new {
            if let PropValue::Integer(i) = *v {
                *v = PropValue::Real(i as f64);
            }
        }
    }
    if new.iter().any(|v| matches!(v, PropValue::Text(_))) {
        for v in &mut new {
            if let PropValue::Label(s) = v {
                *v = PropValue::Text(std::mem::take(s));
            }
        }
    }
    let kept: Vec<PropValue> = new.iter().map(|v| keep_measure(old.first(), v.clone(), schema)).collect();
    // all of them or none
    let fits = kept.iter().all(|v| matches!(v, PropValue::Typed(..)));
    let steps = if fits { kept } else { new }.iter().map(|v| v.to_step_in(schema)).collect::<Result<Vec<String>>>()?;
    let ty = |s: &String| s.split('(').next().unwrap_or_default().to_string();
    if let Some(other) = steps.iter().find(|s| ty(s) != ty(&steps[0])) {
        bail!("the values must be of one type, not {} and {other}", steps[0]);
    }
    Ok(steps)
}

/// Keep the measure type of the old value (`IFCLENGTHMEASURE(2.5)`) when the
/// new value is of the same kind (number, text or boolean). An integer type
/// does not keep a fraction: that value is written as a real.
fn keep_measure(old: Option<&Value>, new: PropValue, schema: Schema) -> PropValue {
    let Some(Value::Typed(t, inner)) = old else { return new };
    if matches!(new, PropValue::Typed(..)) {
        return new;
    }
    let ty = String::from_utf8_lossy(t).to_string();
    if matches!(new, PropValue::Real(number) if number.fract() != 0.0) && schema::is_integer_in(&ty.to_ascii_uppercase(), schema) {
        return new;
    }
    let same = matches!(
        (inner.as_ref(), &new),
        (Value::Int(_) | Value::Real(_), PropValue::Integer(_) | PropValue::Real(_))
            | (Value::Str(_), PropValue::Label(_) | PropValue::Text(_))
            | (Value::Enum(_), PropValue::Bool(_))
    );
    if same {
        PropValue::Typed(ty, Box::new(new))
    } else {
        new
    }
}
