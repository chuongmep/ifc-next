//! The structure of an instance: does the file give every attribute a value
//! of the type the schema declares?

use super::eval::{Evaluator, V};
use super::rules::{Rules, Type, Where};
use ifcnext::{Model, Value};
use ifcnext_write::schema::tables::Kind;
use std::collections::HashMap;

/// How one attribute of an entity must be.
struct Attribute {
    name: &'static str,
    /// The entity that declares it.
    owner: &'static str,
    /// `None`: a subtype computes it, the file has `*`.
    ty: Option<Type>,
    optional: bool,
}

/// What is checked on every instance of an entity.
pub struct Plan {
    attributes: Vec<Attribute>,
    /// The WHERE rules of the entity and its supertypes.
    pub wheres: Vec<&'static Where>,
}

/// A problem of one attribute.
pub enum Problem {
    /// The value is not of the declared type.
    Attribute { owner: &'static str, name: &'static str, message: String },
    /// The value breaks the WHERE rule of its type.
    Rule { rule: &'static Where, name: &'static str },
}

impl Plan {
    /// The plan of `entity`; `None` when the schema does not have it or it is abstract.
    pub fn new(rules: &'static Rules, entity: &str) -> Option<Plan> {
        let t = rules.tables;
        if !t.is_concrete(entity) {
            return None;
        }
        let chain = t.chain(entity);
        let stored: HashMap<usize, _> = t.attributes(entity).into_iter().collect();
        let mut attributes = vec![];
        for (at, owner) in chain.iter().enumerate().rev() {
            // the attributes the owner itself has: those its supertype does not
            let before = attributes.len();
            for i in before..t.attribute_count(chain[at]) {
                attributes.push(match stored.get(&i) {
                    Some(a) => {
                        let ty = rules.declared(entity, a.name).cloned().unwrap_or_else(|| match a.kind {
                            // a list, unless the type itself is one (IfcCompoundPlaneAngleMeasure)
                            Kind::Aggregate if !a.ty.is_some_and(|ty| matches!(rules.types.get(ty), Some(Type::Aggregate { .. }))) => Type::Items(a.ty),
                            kind => Type::Named(a.ty.unwrap_or(simple_name(kind))),
                        });
                        Attribute { name: a.name, owner, ty: Some(ty), optional: a.optional }
                    }
                    None => {
                        let name = t.attributes(owner).into_iter().find(|(at, _)| *at == i).map_or("", |(_, a)| a.name);
                        Attribute { name, owner, ty: None, optional: false }
                    }
                });
            }
        }
        let wheres = chain.iter().rev().flat_map(|ty| rules.wheres.get(ty).into_iter().flatten()).collect();
        Some(Plan { attributes, wheres })
    }

    /// Check the values of one instance.
    pub fn check<'m>(&self, args: &[Value<'m>], evaluator: &Evaluator<'m>, out: &mut Vec<Problem>) {
        for (a, v) in self.attributes.iter().zip(args) {
            let message = match (&a.ty, v) {
                (None, Value::Derived) => None,
                (None, _) => Some("a computed attribute is written, where the file must have *".to_string()),
                (Some(_), Value::Derived) => Some("is *, but no subtype computes it".to_string()),
                (Some(_), Value::Null) if a.optional => None,
                (Some(_), Value::Null) => Some("has no value, but is not optional".to_string()),
                (Some(ty), v) => {
                    let mut check = Check { evaluator, name: a.name, broken: out };
                    check.value(ty, v).err()
                }
            };
            if let Some(message) = message {
                out.push(Problem::Attribute { owner: a.owner, name: a.name, message });
            }
        }
    }

    /// How many attributes an instance has in the file.
    pub fn len(&self) -> usize {
        self.attributes.len()
    }
}

/// What EXPRESS calls a value without a type of its own.
fn simple_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "STRING",
        Kind::Real => "REAL",
        Kind::Integer => "INTEGER",
        Kind::Boolean => "BOOLEAN",
        Kind::Logical => "LOGICAL",
        Kind::Binary => "BINARY",
        Kind::Enumeration => "ENUMERATION",
        Kind::Entity => "ENTITY",
        Kind::Select => "SELECT",
        Kind::Aggregate => "LIST",
    }
}

/// The check of one attribute.
struct Check<'a, 'm> {
    evaluator: &'a Evaluator<'m>,
    name: &'static str,
    /// Rules of types the values break.
    broken: &'a mut Vec<Problem>,
}

impl<'m> Check<'_, 'm> {
    fn value(&mut self, ty: &Type, v: &Value<'m>) -> Result<(), String> {
        match ty {
            Type::Named(name) => self.named(name, v),
            Type::Text { length, fixed } => {
                let (Value::Str(raw), Some(text)) = (v, v.as_str()) else { return Err(format!("is {}, not a string", shown(v))) };
                // encoded characters only make it longer
                if raw.len() <= *length && !fixed {
                    return Ok(());
                }
                match text.chars().count() {
                    n if n == 22 && *fixed && !is_global_id(&text) => Err(format!("is {}, not a GlobalId: 22 characters of 0-9 A-Z a-z _ $, the first of 0 to 3", shown(v))),
                    n if n == *length || n < *length && !fixed => Ok(()),
                    n if *fixed => Err(format!("has {n} characters, not {length}")),
                    n => Err(format!("has {n} characters, more than {length}")),
                }
            }
            Type::Items(item) => {
                let Value::List(items) = v else { return Err(format!("is {}, not a list", shown(v))) };
                items.iter().try_for_each(|x| match (x, item) {
                    (Value::List(_), _) => self.value(ty, x),
                    (_, Some(item)) => self.named(item, x),
                    (_, None) => Ok(()),
                })
            }
            Type::Aggregate { kind, low, high, unique, item } => {
                let Value::List(items) = v else { return Err(format!("is {}, not a {kind}", shown(v))) };
                if items.len() < *low || high.is_some_and(|h| items.len() > h) {
                    let size = match high {
                        Some(high) if high == low => low.to_string(),
                        Some(high) => format!("{low} to {high}"),
                        None => format!("at least {low}"),
                    };
                    return Err(format!("has {} items, not {size}", items.len()));
                }
                if *unique {
                    if let Some(id) = repeated(items) {
                        return Err(format!("has #{id} more than once"));
                    }
                }
                items.iter().try_for_each(|x| self.value(item, x))
            }
        }
    }

    fn named(&mut self, ty: &'static str, v: &Value<'m>) -> Result<(), String> {
        let rules = self.evaluator.rules;
        let t = rules.tables;
        let wrong = |what: &str| Err(format!("is {}, not {what}", shown(v)));
        let Some(def) = t.type_def(ty) else {
            return match (ty, v) {
                ("REAL", Value::Real(_)) | ("NUMBER", Value::Real(_) | Value::Int(_)) | ("INTEGER", Value::Int(_)) => Ok(()),
                ("STRING", Value::Str(_)) | ("BINARY", Value::Binary(_)) => Ok(()),
                ("BOOLEAN" | "LOGICAL", Value::Enum(b"T" | b"F")) | ("LOGICAL", Value::Enum(b"U")) => Ok(()),
                ("REAL", Value::Int(i)) => Err(format!("is {i}, not a real number ({i}.)")),
                (_, Value::Ref(id)) if t.has(ty) => self.instance(ty, *id),
                _ => wrong(ty),
            };
        };
        match def.kind {
            Kind::Enumeration => match v {
                Value::Enum(e) if std::str::from_utf8(e).is_ok_and(|e| def.items.contains(&e)) => Ok(()),
                _ => wrong(&format!("a value of {ty}")),
            },
            Kind::Select => match v {
                Value::Ref(id) => self.instance(ty, *id),
                Value::Typed(name, inner) => {
                    let name = std::str::from_utf8(name).ok().and_then(|n| t.bases(n).first().copied());
                    match name {
                        Some(name) if t.accepts(ty, name) => self.named(name, inner),
                        _ => wrong(ty),
                    }
                }
                _ => wrong(&format!("an instance or a typed value of {ty}")),
            },
            _ => {
                match (rules.types.get(ty), def.base) {
                    (Some(declared), _) => self.value(declared, v)?,
                    (None, Some(base)) => self.named(base, v)?,
                    (None, None) => self.named(simple_name(def.kind), v)?,
                }
                for rule in rules.wheres.get(ty).into_iter().flatten() {
                    if self.evaluator.violated(&rule.check, &V::of(v)) {
                        self.broken.push(Problem::Rule { rule, name: self.name });
                    }
                }
                Ok(())
            }
        }
    }

    fn instance(&self, ty: &str, id: u64) -> Result<(), String> {
        let m: &Model = self.evaluator.m;
        match m.type_of(id) {
            None => Err(format!("refers to #{id}, which the file does not have")),
            Some(of) if self.evaluator.rules.tables.accepts(ty, of) => Ok(()),
            Some(of) => Err(format!("refers to #{id}, an {of}, not an {ty}")),
        }
    }
}

/// Whether 22 characters hold the 128 bits of a GUID, as IFC encodes them
/// (the only string of fixed length in the schemas).
fn is_global_id(s: &str) -> bool {
    s.starts_with(['0', '1', '2', '3']) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

/// An instance that is in `items` twice.
fn repeated(items: &[Value]) -> Option<u64> {
    let mut ids: Vec<u64> = items.iter().filter_map(|v| if let Value::Ref(id) = v { Some(*id) } else { None }).collect();
    ids.sort_unstable();
    ids.windows(2).find(|w| w[0] == w[1]).map(|w| w[0])
}

/// A value for a message: short, whatever the file holds.
fn shown(v: &Value) -> String {
    match v {
        Value::Null => "$".into(),
        Value::Derived => "*".into(),
        Value::Int(i) => i.to_string(),
        Value::Real(r) => format!("{r:?}"),
        Value::Str(_) => {
            let s = v.as_str().unwrap_or_default();
            let short: String = s.chars().take(40).collect();
            if short.len() < s.len() { format!("'{short}...'") } else { format!("'{short}'") }
        }
        Value::Enum(e) => format!(".{}.", String::from_utf8_lossy(e)),
        Value::Binary(_) => "binary data".into(),
        Value::Ref(id) => format!("#{id}"),
        Value::List(l) => format!("a list of {}", l.len()),
        Value::Typed(name, _) => format!("an {}", String::from_utf8_lossy(name)),
    }
}
