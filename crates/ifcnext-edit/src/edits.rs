//! The edits: attributes, properties, quantities, deletes.

use crate::attr::{NAME, PLACEMENT_RELATIVE_TO, PRODUCT_PLACEMENT, PRODUCT_SHAPE, QUANTITY_VALUE, REL_DEFS, REL_OBJECTS, REL_RELATED, REL_RELATING, ROOT_GUID, ROOT_NAME, ROOT_OWNER_HISTORY, SHAPE_REPRESENTATIONS, TYPE_PSETS};
use crate::indexes::{type_psets, MEMBER_LISTS};
use crate::overlay::Operation;
use crate::property::{Member, NewValue};
use crate::{bail, raw, Editor, Error, Result};
use ifcnext::common::is_product_shape;
use ifcnext::units::{measure_unit_type, own_unit, unit_symbol, Units};
use ifcnext::Value;
use ifcnext_write::schema::{self, AttrKind as Kind, Family, Schema};
use ifcnext_write::{layout, step, QuantityKind};
use serde_json::Value as Json;
use std::collections::HashSet;

/// The property definitions of an `IfcRelDefinesByProperties`
/// (RelatingPropertyDefinition): one set, or in IFC4 a list of them, plain
/// `(#1,#2)` or wrapped as `IFCPROPERTYSETDEFINITIONSET((#1,#2))`.
pub(crate) fn rel_defs(v: Option<&Value>) -> Vec<u64> {
    match v {
        Some(Value::Ref(r)) => vec![*r],
        Some(l @ Value::List(_)) => l.as_refs(),
        Some(Value::Typed(_, inner)) => rel_defs(Some(inner)),
        _ => vec![],
    }
}

/// The numbers in `v` changed by `to_own`, as STEP text; `None` when that changes
/// nothing, or `v` is not made of numbers.
fn converted_step(v: &Value, to_own: &impl Fn(f64) -> Option<f64>) -> Option<String> {
    fn numbers(v: &Value, out: &mut Vec<f64>) -> Option<()> {
        match v {
            Value::Typed(_, inner) => numbers(inner, out),
            Value::List(items) => items.iter().try_for_each(|v| numbers(v, out)),
            v => v.as_f64().map(|x| out.push(x)),
        }
    }
    /// `whole`: an integer stays one, else all of them become reals (a list is of one type).
    fn write(v: &Value, whole: bool, new: &mut impl Iterator<Item = f64>) -> Option<String> {
        Some(match v {
            Value::List(items) => format!("({})", items.iter().map(|v| write(v, whole, new)).collect::<Option<Vec<_>>>()?.join(",")),
            Value::Typed(_, inner) if matches!(**inner, Value::Int(_)) && !whole => format!("IFCREAL({})", step::real(new.next()?)),
            Value::Typed(ty, inner) => format!("{}({})", String::from_utf8_lossy(ty), write(inner, whole, new)?),
            Value::Int(_) if whole => format!("{:.0}", new.next()?),
            _ => step::real(new.next()?),
        })
    }
    let mut given = Vec::new();
    numbers(v, &mut given)?;
    let new: Vec<f64> = given.iter().map(|&x| to_own(x)).collect::<Option<_>>()?;
    let whole = new.iter().all(|x| x.fract() == 0.0 && x.abs() < 9e15);
    (new != given).then(|| write(v, whole, &mut new.iter().copied())).flatten()
}

/// Deepest nesting of complex properties that is read (as in the reader of property sets).
const MAX_COMPLEX_DEPTH: usize = 4;

/// The unit type of what a value written as STEP measures, a list by its first item.
fn value_unit_type(v: &Value) -> Option<String> {
    match v {
        Value::Typed(..) => measure_unit_type(v.type_name()?),
        Value::List(items) => items.iter().find_map(value_unit_type),
        _ => None,
    }
}

/// The attribute `Unit` of a property of type `ty`, where it is in the property itself.
fn unit_at(ty: &str) -> Option<usize> {
    match ty {
        "IFCPROPERTYSINGLEVALUE" | "IFCPROPERTYLISTVALUE" => Some(3),
        "IFCPROPERTYBOUNDEDVALUE" => Some(4),
        _ => None,
    }
}

/// The two kinds of sets the editor changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SetKind {
    /// `IfcPropertySet`: HasProperties is argument 4.
    Properties,
    /// `IfcElementQuantity`: Quantities is argument 5 (after MethodOfMeasurement).
    Quantities,
}

impl SetKind {
    /// The kind of the upper-case entity `ty`, if it is a set.
    pub(crate) fn of(ty: &str) -> Option<SetKind> {
        match ty {
            "IFCPROPERTYSET" => Some(SetKind::Properties),
            "IFCELEMENTQUANTITY" => Some(SetKind::Quantities),
            _ => None,
        }
    }
    /// Upper-case entity name.
    pub(crate) const fn entity(self) -> &'static str {
        match self {
            SetKind::Properties => "IFCPROPERTYSET",
            SetKind::Quantities => "IFCELEMENTQUANTITY",
        }
    }
    /// Argument index of the member list.
    pub(crate) const fn list_at(self) -> usize {
        match self {
            SetKind::Properties => 4,
            SetKind::Quantities => 5,
        }
    }
    /// Arguments of a set of this kind (as the writer lays them out).
    fn layout(self, guid: &str, owner_history: &str, name: &str, members: &str) -> String {
        match self {
            SetKind::Properties => layout::property_set(guid, owner_history, name, members),
            SetKind::Quantities => layout::element_quantity(guid, owner_history, name, members),
        }
    }
}

/// Whether an entity of the upper-case type `ty` can have property and
/// quantity sets: objects and the project (by relationship) and type objects
/// (in HasPropertySets).
pub(crate) fn can_have_sets(ty: &str, rooted: bool) -> bool {
    matches!(schema::family(ty, rooted, true), Family::Object | Family::Context | Family::Spatial | Family::Element | Family::TypeObject)
}

/// Whether IFC lets an `IfcRelAssociatesMaterial` name an entity of this type.
fn can_have_material(ty: &str) -> bool {
    let is = |sup: &str| schema::tables::all().iter().any(|t| t.is_a(ty, sup));
    let some = ["IFCELEMENT", "IFCELEMENTTYPE", "IFCDOORSTYLE", "IFCWINDOWSTYLE", "IFCSTRUCTURALMEMBER", "IFCPORT"].iter().any(|t| is(t));
    some && !is("IFCFEATUREELEMENTSUBTRACTION")
}

/// Whether an entity of this type is an `IfcMaterialSelect`.
fn is_material(ty: &str) -> bool {
    let is = |sup: &str| schema::tables::all().iter().any(|t| t.is_a(ty, sup));
    ["IFCMATERIAL", "IFCMATERIALDEFINITION", "IFCMATERIALLIST", "IFCMATERIALLAYER", "IFCMATERIALLAYERSET", "IFCMATERIALUSAGEDEFINITION", "IFCMATERIALLAYERSETUSAGE"].iter().any(|t| is(t))
}

/// What [`Editor::delete`] removed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Deleted {
    /// The elements asked for, plus their openings, fillings, parts, added
    /// features and ports.
    pub elements: Vec<u64>,
    /// Relationships left empty (or pointing at a deleted element).
    pub relationships: u64,
    /// Property / quantity sets (and their members) nobody used any more.
    pub property_sets: u64,
    /// Relationships that lost some of their objects, or name another parent now.
    pub updated: u64,
    /// Elements that stay but are in no storey, building or site any more:
    /// only the project was left above them, and it cannot contain any.
    pub without_place: Vec<u64>,
}

impl Editor {
    /// Whether the first argument of `#id` is a GlobalId, or should be one.
    pub(crate) fn rooted(&self, id: u64) -> bool {
        self.type_and_args(id).is_some_and(|(ty, r)| raw::guid_of(r).is_some() || schema::tables::all().iter().any(|t| t.is_a(ty, "IFCROOT")))
    }

    /// Whether `#id` has the layout of an `IfcProduct`: eight attributes or
    /// more, ObjectPlacement unset or a placement, Representation unset or a
    /// product representation.
    fn product_like(&self, id: u64) -> bool {
        let Ok(a) = self.args(id) else { return false };
        if a.len() < 8 {
            return false;
        }
        let ok = |v: &Value, want: fn(&str) -> bool| match v {
            Value::Null => true,
            Value::Ref(r) => self.type_of(*r).is_some_and(want),
            _ => false,
        };
        ok(&a[PRODUCT_PLACEMENT], |t| t.ends_with("PLACEMENT")) && ok(&a[PRODUCT_SHAPE], |t| t.starts_with("IFCPRODUCT"))
    }

    /// The schema family of `#id` (of type `ty`), see [`schema::family`].
    pub(crate) fn family(&self, id: u64, ty: &str) -> Family {
        let rooted = self.rooted(id);
        schema::family(ty, rooted, rooted && self.product_like(id))
    }

    /// Argument index of a named attribute of `#id` (of type `ty`), from the
    /// schema: a name the entity does not have is refused.
    fn attribute_index(&self, id: u64, ty: &str, name: &str) -> Result<(usize, Kind)> {
        let fam = self.family(id, ty);
        let schema = self.layouts();
        schema::attribute(ty, fam, name, schema).ok_or_else(|| {
            let known = schema::attribute_names(ty, fam, schema);
            let known = if known.is_empty() { "none".to_string() } else { known.join(", ") };
            Error::refused(format!("{ty} #{id} has no attribute {name:?} that can be set by name (by name: {known}); give the 0-based index of another attribute instead"))
        })
    }

    /// Set an attribute of `#id`, by name (`Name`, `Description`,
    /// `ObjectType`, `Tag`, `LongName`, `PredefinedType`, `Elevation`, ...)
    /// or by 0-based index. `value` is a string, number, boolean, `null` (`$`),
    /// `{"type":"IfcLabel","value":..}` for a typed value or `{"step":"#12"}`
    /// for raw STEP. Returns the index written.
    pub fn set_attribute(&mut self, id: u64, attribute: &Json, value: &Json) -> Result<usize> {
        self.atomic(Operation::Edit, |ed| ed.set_attribute_unguarded(id, attribute, value))
    }

    fn set_attribute_unguarded(&mut self, id: u64, attribute: &Json, value: &Json) -> Result<usize> {
        self.flush()?;
        let ty = self.type_of(id).ok_or_else(|| Error::not_found(format!("#{id} does not exist")))?.to_string();
        let (index, kind) = match attribute {
            Json::Number(n) => (n.as_u64().ok_or_else(|| Error::refused("attribute index must be a non-negative integer"))? as usize, Kind::Any),
            Json::String(s) => match s.parse::<usize>() {
                Ok(i) => (i, Kind::Any),
                Err(_) => self.attribute_index(id, &ty, s)?,
            },
            _ => bail!("attribute must be a name (e.g. \"Name\") or an index"),
        };
        let schema = self.layouts();
        // argument 0 of a rooted entity is its GlobalId, by index as by name
        let kind = if index == 0 && kind == Kind::Any && self.rooted(id) { Kind::Guid } else { kind };
        let text = step_value(value, kind, schema)?;
        if let Json::String(s) = value {
            let of_type = schema.tables().attributes(&ty).into_iter().find(|(at, _)| *at == index).and_then(|(_, a)| a.value_type());
            if of_type.is_some_and(|t| matches!(t, "IFCLABEL" | "IFCIDENTIFIER")) {
                check_length(s, "it")?;
            }
        }
        if kind == Kind::Guid && !is_quoted_guid(&text) {
            bail!("{value} is not a valid value here (expected {})", expected(kind));
        }
        if index == 0 {
            self.check_new_guid(id, &text)?;
        }
        let (_, args) = self.type_and_args(id).expect("exists");
        let args = raw::replace_arg(args, index, text.as_bytes()).map_err(|e| e.within(format!("{ty} #{id}")))?;
        self.put(id, &ty, args);
        Ok(index)
    }

    /// Setting the GlobalId (argument 0) of rooted `#id` to `text` (STEP):
    /// it must not be the GlobalId of another object.
    fn check_new_guid(&mut self, id: u64, text: &str) -> Result<()> {
        let rooted = self.rooted(id);
        let Some(g) = text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) else { return Ok(()) };
        if !rooted || g.len() != 22 {
            return Ok(());
        }
        match self.find_guid(g) {
            Some(other) if other != id => bail!("duplicate GlobalId {g:?}: #{other} already has it; GlobalIds must be unique"),
            _ => Ok(()),
        }
    }

    /// Find the set of `kind` named `name` attached to `obj`:
    /// (relationship, set). When several have that name, see [`Editor::pick`].
    fn find_set(&mut self, obj: u64, kind: SetKind, name: &str, member: Option<&str>) -> Option<(u64, u64)> {
        let mut found = vec![];
        for r in self.rels_defining(obj) {
            let Ok(a) = self.args(r) else { continue };
            for def in rel_defs(a.get(REL_DEFS)) {
                if self.type_of(def) == Some(kind.entity()) && self.str_arg(def, ROOT_NAME).as_deref() == Some(name) {
                    found.push((r, def));
                }
            }
        }
        self.pick(&found, |found| found.1, member)
    }

    /// Find the set of `kind` named `name` in the HasPropertySets of `obj`
    /// (`None` when `obj` is not a type object). When several have that name,
    /// see [`Editor::pick`].
    fn find_type_set(&self, obj: u64, kind: SetKind, name: &str, member: Option<&str>) -> Option<u64> {
        if !self.is_type_object(obj) {
            return None;
        }
        let (_, args) = self.type_and_args(obj)?;
        let found: Vec<u64> = type_psets(args).into_iter().filter(|&set| self.type_of(set) == Some(kind.entity()) && self.str_arg(set, ROOT_NAME).as_deref() == Some(name)).collect();
        self.pick(&found, |set| *set, member)
    }

    /// Of several sets with one name, the one whose `member` is read: the
    /// last that has it, else the last of all.
    fn pick<T: Copy>(&self, found: &[T], set: impl Fn(&T) -> u64, member: Option<&str>) -> Option<T> {
        let holds = |f: &&T| member.is_some_and(|member| self.member_of(set(f), member).is_some());
        match found {
            [] | [_] => found.first(),
            _ => found.iter().rev().find(holds).or(found.last()),
        }
        .copied()
    }

    fn is_type_object(&self, id: u64) -> bool {
        self.type_of(id).is_some_and(schema::is_type_name) && self.rooted(id)
    }

    /// Write `sets` as the HasPropertySets of a type object.
    fn set_type_sets(&mut self, type_object: u64, sets: &[u64]) -> Result<()> {
        let list = if sets.is_empty() { "$".to_string() } else { step::refs(sets) };
        let (_, args) = self.type_and_args(type_object).expect("exists");
        let args = raw::replace_arg(args, TYPE_PSETS, list.as_bytes())?;
        self.put_args(type_object, args)
    }

    /// [`Editor::set_owned_by`] for a type object, which lists its sets itself:
    /// IfcRelDefinesByProperties must not name a type.
    fn type_set_owned_by(&mut self, type_object: u64, kind: SetKind, name: &str, member: Option<&str>) -> Result<(u64, bool)> {
        let owner_history = self.owner_history();
        let (_, args) = self.type_and_args(type_object).expect("exists");
        let mut sets = type_psets(args);
        let Some(set) = self.find_type_set(type_object, kind, name, member) else {
            let set = self.add_empty_set(kind, name, &owner_history);
            sets.push(set);
            self.set_type_sets(type_object, &sets)?;
            return Ok((set, true));
        };
        if self.set_users(set) <= 1 {
            return Ok((set, false));
        }
        let copy = self.copy_set(set, kind, &owner_history)?;
        for s in sets.iter_mut().filter(|s| **s == set) {
            *s = copy;
        }
        self.set_type_sets(type_object, &sets)?;
        Ok((copy, false))
    }

    /// A new set without members: an empty set is invalid, it gets its first
    /// member right after.
    fn add_empty_set(&mut self, kind: SetKind, name: &str, owner_history: &str) -> u64 {
        self.add(kind.entity(), kind.layout(&ifcnext_write::guid::new(), owner_history, name, "()"))
    }

    /// A new set with the name and members of `set`.
    fn copy_set(&mut self, set: u64, kind: SetKind, owner_history: &str) -> Result<u64> {
        let (_, args) = self.type_and_args(set).expect("exists");
        let mut items = split_args(set, args, kind.list_at() + 1)?;
        items[ROOT_GUID] = format!("'{}'", ifcnext_write::guid::new()).into_bytes();
        items[ROOT_OWNER_HISTORY] = owner_history.as_bytes().to_vec();
        Ok(self.add(kind.entity(), raw::join_bytes(&items)))
    }

    /// The set `name` of `obj`, owned by `obj` alone: shared sets are copied
    /// first (with the same members), missing ones created empty. Of several
    /// with that name it is the one `member` is read from.
    /// Returns (set, created).
    fn set_owned_by(&mut self, obj: u64, kind: SetKind, name: &str, member: Option<&str>) -> Result<(u64, bool)> {
        let ty = self.type_of(obj).ok_or_else(|| Error::not_found(format!("#{obj} does not exist")))?;
        if !can_have_sets(ty, self.rooted(obj)) {
            bail!("#{obj} is an {ty}: only objects (elements, spaces, storeys, the project, ...) and type objects have property sets");
        }
        let found = self.find_set(obj, kind, name, member);
        // (a file may name a type object in a relationship all the same: that set is changed where it is)
        if self.is_type_object(obj) && (found.is_none() || self.find_type_set(obj, kind, name, member).is_some()) {
            return self.type_set_owned_by(obj, kind, name, member);
        }
        let owner_history = self.owner_history();
        let Some((rel, set)) = found else {
            let set = self.add_empty_set(kind, name, &owner_history);
            self.give_sets(obj, &format!("#{set}"), &owner_history);
            return Ok((set, true));
        };
        // given to `obj` alone (over all relationships and the
        // HasPropertySets of type objects): change it in place
        if self.set_users(set) <= 1 {
            return Ok((set, false));
        }
        let copy = self.copy_set(set, kind, &owner_history)?;
        self.give_copy(obj, rel, set, copy, &owner_history)?;
        Ok((copy, false))
    }

    /// Relate `obj` to `sets` (STEP: one set, or an IFC4 list).
    fn give_sets(&mut self, obj: u64, sets: &str, owner_history: &str) {
        let guid = ifcnext_write::guid::new();
        self.add("IFCRELDEFINESBYPROPERTIES", layout::relationship(&guid, owner_history, &format!("(#{obj})"), sets));
    }

    /// Give `obj` the `copy` of a shared `set` that relationship `rel` gives
    /// it. The other sets of `rel` (IFC4 lists) stay with `obj` too.
    fn give_copy(&mut self, obj: u64, rel: u64, set: u64, copy: u64, owner_history: &str) -> Result<()> {
        let objects = self.args(rel)?.get(REL_OBJECTS).map(Value::as_refs).unwrap_or_default();
        let (_, args) = self.type_and_args(rel).expect("exists");
        let mut items = split_args(rel, args, REL_DEFS + 1)?;
        let sets = replace_ref(&String::from_utf8_lossy(&items[REL_DEFS]), set, copy);
        if objects.len() <= 1 {
            // `obj` alone in this relationship (the set is shared through another): use the copy here
            items[REL_DEFS] = sets.into_bytes();
            return self.put_args(rel, raw::join_bytes(&items));
        }
        // take `obj` out of the relationship; it gets its own
        let mut others = raw::split(&items[REL_OBJECTS])?;
        others.retain(|object| raw::reference_of(object) != Some(obj));
        let others = raw::join_bytes(&others);
        items[REL_OBJECTS] = others;
        self.put_args(rel, raw::join_bytes(&items))?;
        self.give_sets(obj, &sets, owner_history);
        Ok(())
    }

    /// Where `name` is read in `set`: the member of that name, after the complex
    /// properties around it (`Mix: Depth` is `Depth` in the complex property `Mix`).
    /// Of several it is the last, whose value is the one read; one that is written
    /// otherwise only in upper and lower case will do. Empty when there is none.
    fn member_path(&self, set: u64, name: &str) -> Vec<u64> {
        let is_name: [fn(&str, &str) -> bool; 2] = [|a, b| a == b, |a, b| a.eq_ignore_ascii_case(b)];
        is_name.iter().find_map(|same| self.path_in(set, name, same, MAX_COMPLEX_DEPTH)).unwrap_or_default()
    }

    fn path_in(&self, holder: u64, name: &str, same: &fn(&str, &str) -> bool, depth: usize) -> Option<Vec<u64>> {
        let at = self.list_at(holder)?;
        let members = self.args(holder).ok()?.get(at)?.as_refs();
        members.into_iter().rev().find_map(|m| {
            let own = self.str_arg(m, NAME).unwrap_or_default();
            if same(&own, name) {
                return Some(vec![m]);
            }
            let inner = name.get(own.len()..)?.strip_prefix(": ")?;
            if depth == 0 || !same(&own, &name[..own.len()]) || self.list_at(m).is_none() {
                return None;
            }
            let mut path = self.path_in(m, inner, same, depth - 1)?;
            path.insert(0, m);
            Some(path)
        })
    }

    /// Where a set or a complex property lists its members.
    fn list_at(&self, holder: u64) -> Option<usize> {
        let ty = self.type_of(holder)?;
        MEMBER_LISTS.iter().find(|(t, _)| *t == ty).map(|&(_, at)| at)
    }

    /// The member `name` of `set`.
    fn member_of(&self, set: u64, name: &str) -> Option<u64> {
        self.member_path(set, name).pop()
    }

    /// What lists the member `name` of `set`, and that member (`None`: it is new, for
    /// `set` itself). Complex properties around it that others use too are copied first.
    fn own_member(&mut self, set: u64, name: &str) -> Result<(Vec<u64>, Option<u64>)> {
        let mut around = self.member_path(set, name);
        let member = around.pop();
        let mut holders = vec![set];
        for complex in around {
            let holder = *holders.last().expect("the set");
            if self.member_uses(complex) <= 1 {
                holders.push(complex);
                continue;
            }
            let (ty, args) = self.type_and_args(complex).expect("exists");
            let (ty, args) = (ty.to_string(), args.to_vec());
            let copy = self.add(&ty, args);
            self.swap_member(holder, Some(complex), Some(copy))?;
            holders.push(copy);
        }
        Ok((holders, member))
    }

    /// Take the member `name` out of `set`, and complex properties left empty by that.
    fn take_member(&mut self, set: u64, name: &str) -> Result<()> {
        let (mut holders, mut member) = self.own_member(set, name)?;
        while let (Some(gone), Some(holder)) = (member, holders.pop()) {
            self.swap_member(holder, Some(gone), None)?;
            member = (holder != set && self.members_in(holder).is_empty()).then_some(holder);
        }
        Ok(())
    }

    /// The members that a set or a complex property lists.
    fn members_in(&self, holder: u64) -> Vec<u64> {
        let list = |at: usize| Some(self.args(holder).ok()?.get(at)?.as_refs());
        self.list_at(holder).and_then(list).unwrap_or_default()
    }

    /// Delete the property or quantity `id` with the parts only it has, unless something lists it.
    fn drop_member(&mut self, id: u64) {
        if self.member_uses(id) > 0 || !self.contains(id) {
            return;
        }
        let parts = self.members_in(id);
        self.remove(id);
        for part in parts {
            self.drop_member(part);
        }
    }

    /// Replace member `old` of the set or complex property `holder` by `new` (or drop it when
    /// `new` is None, or append `new` when `old` is None). Members nothing uses any more are deleted.
    fn swap_member(&mut self, holder: u64, old: Option<u64>, new: Option<u64>) -> Result<()> {
        let list_at = self.list_at(holder).ok_or_else(|| Error::not_found(format!("#{holder} does not exist")))?;
        let (_, sargs) = self.type_and_args(holder).expect("exists");
        let mut items = split_args(holder, sargs, list_at + 1)?;
        let mut list: Vec<Vec<u8>> = raw::split(&items[list_at])?.iter().map(|x| x.to_vec()).collect();
        match old {
            Some(o) => {
                let pos = list.iter().position(|x| raw::reference_of(x) == Some(o)).ok_or_else(|| Error::refused(format!("#{o} is not in #{holder}")))?;
                match new {
                    Some(n) => list[pos] = format!("#{n}").into_bytes(),
                    None => {
                        list.remove(pos);
                    }
                }
            }
            None => list.extend(new.map(|n| format!("#{n}").into_bytes())),
        }
        items[list_at] = raw::join_bytes(&list);
        let sargs = raw::join_bytes(&items);
        self.put_args(holder, sargs)?;
        if let Some(o) = old {
            self.drop_member(o);
        }
        Ok(())
    }

    /// The property definitions of `obj`: its own, and those of its type.
    fn definitions(&mut self, obj: u64) -> (Vec<u64>, Vec<u64>) {
        let listed = |ed: &Editor, ty: u64| ed.type_and_args(ty).map(|(_, args)| type_psets(args)).unwrap_or_default();
        let mut own = if self.is_type_object(obj) { listed(self, obj) } else { vec![] };
        for r in self.rels_defining(obj) {
            own.extend(self.args(r).map(|a| rel_defs(a.get(REL_DEFS))).unwrap_or_default());
        }
        let inherited = self.type_object_of(obj).map(|ty| listed(self, ty)).unwrap_or_default();
        (own, inherited)
    }

    /// The name that the set `name` of `obj` (or of its type) has in the file: queries find
    /// `pset_wallcommon.width` too, so that name must not make a second set.
    fn name_in_file(&mut self, obj: u64, kind: SetKind, name: &str) -> String {
        let (own, inherited) = self.definitions(obj);
        let names: Vec<String> = own.iter().chain(&inherited).filter(|&&d| self.type_of(d) == Some(kind.entity())).filter_map(|&d| self.str_arg(d, ROOT_NAME)).collect();
        if names.iter().any(|n| n == name) {
            return name.to_string();
        }
        names.into_iter().find(|n| n.eq_ignore_ascii_case(name)).unwrap_or_else(|| name.to_string())
    }

    /// Refuse to add `member` to the set `set_name` of `obj` when that name is read from
    /// something else: a second value would hide the first, which stays in the file.
    fn check_not_elsewhere(&mut self, obj: u64, kind: SetKind, set_name: &str, member: &str) -> Result<()> {
        let (own, inherited) = self.definitions(obj);
        for def in own.into_iter().chain(inherited) {
            let ty = self.type_of(def).unwrap_or_default();
            let named = self.str_arg(def, ROOT_NAME).filter(|n| !n.is_empty());
            let is_set = named.is_some_and(|n| n == set_name);
            match SetKind::of(ty) {
                Some(other) if other != kind && is_set && self.member_of(def, member).is_some() => {
                    let (what, op) = if kind == SetKind::Properties { ("quantity", "set_quantity") } else { ("property", "set_property") };
                    bail!("{set_name}.{member} is a {what} (#{def}): change it with {op}");
                }
                None if (is_set || set_name.split(' ').next().is_some_and(|n| n.eq_ignore_ascii_case(ty))) && self.attribute_index(def, ty, member).is_ok() => {
                    bail!("{set_name}.{member} is an attribute of #{def} ({ty}): change it with set_attribute on #{def}");
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The property or quantity `name` that `obj` has from its type: (what lists it, member).
    fn inherited_member(&mut self, obj: u64, kind: SetKind, set_name: &str, name: &str) -> Option<u64> {
        let (_, inherited) = self.definitions(obj);
        let sets = inherited.into_iter().rev().filter(|&d| self.type_of(d) == Some(kind.entity()) && self.str_arg(d, ROOT_NAME).as_deref() == Some(set_name));
        sets.into_iter().find_map(|set| self.member_of(set, name))
    }

    /// Set properties of `obj` in the property set `pset` (created when
    /// missing): each value replaces the property of that name or is added.
    /// `null` removes the property. A new value keeps the measure type of the
    /// old one (e.g. `IfcLengthMeasure`) when it is of the same kind.
    /// Returns (property set id, whether it was created).
    pub fn set_properties(&mut self, obj: u64, pset: &str, props: &[(String, Json)]) -> Result<(u64, bool)> {
        self.atomic(Operation::Edit, |ed| ed.set_properties_unguarded(obj, pset, props))
    }

    fn set_properties_unguarded(&mut self, obj: u64, pset: &str, props: &[(String, Json)]) -> Result<(u64, bool)> {
        self.flush()?;
        check_name(pset, "the property set")?;
        for (name, value) in props {
            // one without a name that a file has can be removed
            if !value.is_null() {
                check_name(name, &format!("a property of {pset}"))?;
            }
        }
        // every value is checked before anything changes
        let values = props
            .iter()
            .map(|(name, v)| {
                let new = NewValue::from_json(v).and_then(|n| n.as_ref().map_or(Ok(()), NewValue::check).map(|()| n));
                Ok((name.as_str(), new.map_err(|e| e.within(format!("property {name:?}")))?))
            })
            .collect::<Result<Vec<_>>>()?;
        let schema = self.layouts();
        self.change_set(obj, SetKind::Properties, pset, values, |ed, name, value, old| {
            let old_args = old.map(|o| ed.args(o)).transpose()?;
            let old = old.and_then(|o| ed.type_of(o)).zip(old_args.as_deref());
            value.member(name, old, schema)
        })
    }

    /// Set quantities of `obj` in the quantity set `qto` (`IfcElementQuantity`,
    /// created when missing). `kind` (`length`, `area`, `volume`, `count`,
    /// `weight`, `time`) is taken from the existing quantity or guessed from
    /// the name when absent; `None` values remove the quantity.
    pub fn set_quantities(&mut self, obj: u64, qto: &str, quantities: &[(String, Option<f64>, Option<QuantityKind>)]) -> Result<(u64, bool)> {
        self.atomic(Operation::Edit, |ed| ed.set_quantities_unguarded(obj, qto, quantities))
    }

    fn set_quantities_unguarded(&mut self, obj: u64, qto: &str, quantities: &[(String, Option<f64>, Option<QuantityKind>)]) -> Result<(u64, bool)> {
        self.flush()?;
        check_name(qto, "the quantity set")?;
        for (name, value, _) in quantities {
            let Some(value) = value else { continue };
            check_name(name, &format!("a quantity of {qto}"))?;
            if *value < 0.0 {
                bail!("quantity {name:?} is {value}: IFC has no quantity below 0");
            }
        }
        let schema = self.layouts();
        let values = quantities.iter().map(|(name, value, kind)| (name.as_str(), value.map(|v| (v, *kind)))).collect();
        self.change_set(obj, SetKind::Quantities, qto, values, |ed, name, (value, kind), old| {
            if !value.is_finite() {
                bail!("quantity {name:?} is not finite");
            }
            let old_type = old.and_then(|o| ed.type_of(o)).filter(|ty| ty.starts_with("IFCQUANTITY"));
            let entity = match (kind, old_type) {
                (Some(kind), _) => kind.entity(),
                (None, Some(old_type)) => old_type,
                (None, None) => QuantityKind::guess(name).entity(),
            };
            let value = layout::quantity_value(entity, value, schema).map_err(|e| e.within(format!("quantity {name:?}")))?;
            Ok(Member { entity: entity.into(), args: layout::quantity(name, &value, schema), changes: vec![(QUANTITY_VALUE, value)], retyped: None })
        })
    }

    /// Set the members `values` (name, value) of the set `set_name` of `obj`,
    /// created when missing. `None` removes a member; for a value, `new_member`
    /// tells what to write, given its name and the member it replaces. Returns
    /// (set id, whether it was created); the id is 0 when nothing was to do.
    fn change_set<V>(
        &mut self,
        obj: u64,
        kind: SetKind,
        set_name: &str,
        values: Vec<(&str, Option<V>)>,
        new_member: impl Fn(&Editor, &str, V, Option<u64>) -> Result<Member>,
    ) -> Result<(u64, bool)> {
        if !self.contains(obj) {
            return Err(Error::not_found(format!("#{obj} does not exist")));
        }
        let set_name = &self.name_in_file(obj, kind, set_name);
        if values.iter().all(|(_, value)| value.is_none()) && self.set_of(obj, kind, set_name, None).is_none() {
            // only removals from a set that is not there: nothing to do
            for (name, _) in values {
                self.note_inherited(obj, kind, set_name, name, false);
            }
            return Ok((0, false));
        }
        // an object may have several sets of that name: each member is changed where it is
        let first = self.set_owned_by(obj, kind, set_name, values.first().map(|(name, _)| *name))?;
        let mut changed = vec![first.0];
        for (name, value) in values {
            let Some(value) = value else {
                let before = changed.len();
                // from all of them, else the value of another would show
                while let Some(set) = self.set_of(obj, kind, set_name, Some(name)) {
                    if self.member_of(set, name).is_none() {
                        break;
                    }
                    let (set, _) = self.set_owned_by(obj, kind, set_name, Some(name))?;
                    changed.push(set);
                    self.take_member(set, name)?;
                }
                self.note_inherited(obj, kind, set_name, name, changed.len() > before);
                continue;
            };
            let (set, _) = self.set_owned_by(obj, kind, set_name, Some(name))?;
            changed.push(set);
            let (holders, old) = self.own_member(set, name)?;
            let holder = *holders.last().expect("the set");
            if old.is_none() {
                self.check_not_elsewhere(obj, kind, set_name, name)?;
            }
            // a new one is like that of the type, whose value it takes the place of
            let like = match old {
                Some(old) => Some(old),
                None => self.inherited_member(obj, kind, set_name, name),
            };
            let named = old.and_then(|o| self.str_arg(o, NAME)).unwrap_or_else(|| name.to_string());
            let member = new_member(self, &named, value, like)?;
            self.put_member(holder, old, like, &named, member, &format!("{set_name}.{name}"))?;
        }
        changed.sort_unstable();
        changed.dedup();
        for set in changed {
            self.drop_if_empty(obj, set)?;
        }
        Ok(first)
    }

    /// Say so when a removed member can still be read, from the type of `obj`.
    /// Or, when nothing was `removed`, that there was nothing.
    fn note_inherited(&mut self, obj: u64, kind: SetKind, set_name: &str, name: &str, removed: bool) {
        if self.inherited_member(obj, kind, set_name, name).is_none() {
            if !removed {
                self.note(format!("#{obj} has no {set_name}.{name}: nothing was removed"));
            }
            return;
        }
        let ty = self.type_object_of(obj).unwrap_or_default();
        self.note(format!("{set_name}.{name} of #{obj} comes from its type #{ty} and is still there: remove it from #{ty}, for all elements of that type"));
    }

    pub(crate) fn note(&mut self, note: String) {
        if !self.warnings.contains(&note) {
            self.warnings.push(note);
        }
    }

    /// Write `member`, called `name`, into the set or complex property `holder`, in place
    /// of `old` if there is one. What it does not change is as in `like`. `shown`: what
    /// queries call it.
    fn put_member(&mut self, holder: u64, old: Option<u64>, like: Option<u64>, name: &str, member: Member, shown: &str) -> Result<()> {
        if let (Some(_), Some(retyped)) = (old, &member.retyped) {
            self.note(format!("{shown} {retyped}"));
        }
        if let Some(like) = like {
            // of the same type: only its value changes, its unit and description stay
            if self.type_of(like) == Some(member.entity.as_str()) {
                let mut args = self.type_and_args(like).expect("exists").1.to_vec();
                for (at, value) in &member.changes {
                    args = raw::replace_arg(&args, *at, value.as_bytes())?;
                }
                let args = self.in_own_unit(args, &member, shown)?;
                if old.is_some_and(|o| self.member_uses(o) <= 1) {
                    return self.put_args(like, args);
                }
                let args = raw::replace_arg(&args, NAME, step::string(name).as_bytes())?;
                let new = self.add(&member.entity, args);
                return self.swap_member(holder, old, Some(new));
            }
        }
        let new = self.add(&member.entity, member.args);
        self.swap_member(holder, old, Some(new))
    }

    /// The arguments `args` of a member, with the numbers just written into it (`member`)
    /// turned from the project's unit, in which queries and tables give them, into the
    /// unit of its own if it has one: what was read can be written back.
    fn in_own_unit(&mut self, args: Vec<u8>, member: &Member, shown: &str) -> Result<Vec<u8>> {
        let values = ifcnext::parse_args(&args).map_err(|e| Error::refused(format!("{shown}: {}", e.0)))?;
        let Some(own) = own_unit(&self.model, &member.entity, &values) else { return Ok(args) };
        // a length that becomes an area: the unit was that of the length
        let measured = member.changes.iter().filter_map(|(at, _)| values.get(*at)).find_map(value_unit_type);
        let own_type = self.model.get(own).and_then(|u| u.args().ok()?.get(1)?.as_enum().map(str::to_ascii_uppercase));
        if let (Some(at), Some(measured), Some(own_type)) = (unit_at(&member.entity), measured, own_type) {
            if own_type != "USERDEFINED" && own_type != measured {
                return raw::replace_arg(&args, at, b"$");
            }
        }
        let units = Units::of(&self.model);
        let mut converted = args.clone();
        for (at, given) in &member.changes {
            let Some(value) = values.get(*at).and_then(|v| converted_step(v, &|x| units.from_project_unit(&self.model, own, x))) else { continue };
            converted = raw::replace_arg(&converted, *at, value.as_bytes())?;
            let unit = unit_symbol(&self.model, own).unwrap_or_else(|| format!("#{own}"));
            let note = format!("{shown} has a unit of its own: {given}, in the project's unit, was written as {value} in {unit}");
            self.note(note);
        }
        drop(values);
        Ok(converted)
    }

    /// Whether `obj` has the set `name`, by relationship or (type objects) in HasPropertySets.
    fn set_of(&mut self, obj: u64, kind: SetKind, name: &str, member: Option<&str>) -> Option<u64> {
        self.find_type_set(obj, kind, name, member).or_else(|| self.find_set(obj, kind, name, member).map(|(_, set)| set))
    }

    /// A set left without members is removed with its relationship.
    fn drop_if_empty(&mut self, obj: u64, set: u64) -> Result<()> {
        if !self.members_in(set).is_empty() {
            return Ok(());
        }
        for r in self.rels_defining(obj) {
            let defs = rel_defs(self.args(r)?.get(REL_DEFS));
            if !defs.contains(&set) {
                continue;
            }
            if defs.len() == 1 {
                self.remove(r);
            } else {
                // an IFC4 list of sets: drop this one from it
                let (_, rargs) = self.type_and_args(r).expect("exists");
                let mut items = split_args(r, rargs, 6)?;
                items[REL_DEFS] = remove_ref(&items[REL_DEFS], set)?;
                let rargs = raw::join_bytes(&items);
                self.put_args(r, rargs)?;
            }
        }
        if self.is_type_object(obj) {
            let (_, args) = self.type_and_args(obj).expect("exists");
            let sets = type_psets(args);
            let kept: Vec<u64> = sets.iter().copied().filter(|&s| s != set).collect();
            if kept.len() < sets.len() {
                self.set_type_sets(obj, &kept)?;
            }
        }
        // still listed by a type object (it is not `obj`'s alone): keep it
        // rather than leave the type pointing at a deleted entity
        if self.set_users(set) == 0 {
            self.remove(set);
        }
        Ok(())
    }

    /// Delete elements with their openings, the elements filling those, their
    /// aggregated parts, the features added to them (projections, surface
    /// features) and their ports. What a spatial element such as a storey holds
    /// stays and moves up to its parent (elements only when that is a spatial
    /// element too: a project contains none, see [`Deleted::without_place`]). References in relationships (`IfcRel*`) are
    /// removed; a relationship whose list becomes empty, or whose single
    /// reference was deleted, is deleted too, and so are property sets no
    /// relationship uses any more, product shapes, their representations and
    /// object placements, and material layer and profile set usages. The items of the representations (solids, faces,
    /// points) stay in the file, unreferenced.
    pub fn delete(&mut self, ids: &[u64]) -> Result<Deleted> {
        self.atomic(Operation::Edit, |ed| ed.delete_unguarded(ids))
    }

    fn delete_unguarded(&mut self, ids: &[u64]) -> Result<Deleted> {
        self.flush()?;
        self.index_referrers();
        let mut gone = self.deletable(ids)?;
        self.add_dependents(&mut gone);
        self.check_unreferenced(&gone)?;
        let grid = self.grid_parts(&gone)?;
        let mut out = Deleted::default();
        self.move_contents_up(&gone, &mut out)?;
        let (mut orphan_sets, orphan_usages) = self.clean_relationships(&gone, &mut out)?;
        for id in gone.iter().filter(|&&id| self.is_type_object(id)) {
            orphan_sets.extend(self.args(*id).ok().and_then(|a| Some(a.get(TYPE_PSETS)?.as_refs())).unwrap_or_default());
        }
        for id in grid {
            self.remove(id);
        }
        out.elements = self.remove_with_geometry(&gone)?;
        self.remove_orphan_sets(orphan_sets, &mut out)?;
        self.remove_orphan_usages(orphan_usages);
        Ok(out)
    }

    /// `ids`, checked to be objects that may be deleted.
    fn deletable(&self, ids: &[u64]) -> Result<HashSet<u64>> {
        let mut gone: HashSet<u64> = HashSet::new();
        for &id in ids {
            let t = self.type_of(id).ok_or_else(|| Error::not_found(format!("#{id} does not exist")))?.to_string();
            match self.family(id, &t) {
                Family::Context if t == "IFCPROJECT" => bail!("#{id} is the project; it cannot be deleted"),
                Family::Context => bail!("#{id} is an {t}, not an element, spatial element, type or other object: only those can be deleted"),
                _ if t.starts_with("IFCREL") => bail!("#{id} is a relationship ({t}); delete the elements it relates"),
                Family::Element | Family::Spatial | Family::TypeObject | Family::Object => {
                    gone.insert(id);
                }
                _ => bail!("#{id} is an {t}, not an element, spatial element, type or other object: only those can be deleted (other entities are part of them; change them with set_attribute)"),
            }
        }
        Ok(gone)
    }

    /// Add the openings, fillings, parts, added features and ports of what goes,
    /// until nothing new turns up (the contents of spatial elements stay).
    fn add_dependents(&self, gone: &mut HashSet<u64>) {
        let mut frontier: Vec<u64> = gone.iter().copied().collect();
        while !frontier.is_empty() {
            let f: HashSet<u64> = frontier.drain(..).collect();
            for r in self.maybe_referring(&f) {
                let (cascade_spatial, whole_at, parts_at) = match self.type_of(r) {
                    Some("IFCRELVOIDSELEMENT" | "IFCRELFILLSELEMENT" | "IFCRELPROJECTSELEMENT" | "IFCRELADHERESTOELEMENT") => (true, REL_RELATING, REL_RELATED),
                    // the port first, then the element that has it
                    Some("IFCRELCONNECTSPORTTOELEMENT") => (true, REL_RELATED, REL_RELATING),
                    Some("IFCRELAGGREGATES" | "IFCRELNESTS") => (false, REL_RELATING, REL_RELATED),
                    _ => continue,
                };
                let Ok(a) = self.args(r) else { continue };
                let Some(whole) = a.get(whole_at).and_then(Value::as_ref) else { continue };
                if !f.contains(&whole) || (!cascade_spatial && self.type_of(whole).is_some_and(|t| schema::family(t, true, true) == Family::Spatial)) {
                    continue;
                }
                let parts = match a.get(parts_at) {
                    Some(l @ Value::List(_)) => l.as_refs(),
                    Some(v) => v.as_ref().into_iter().collect(),
                    None => vec![],
                };
                for p in parts {
                    if self.contains(p) && gone.insert(p) {
                        frontier.push(p);
                    }
                }
            }
        }
    }

    /// The axes of the grids of `gone`, with the placements on them that nothing uses: IFC
    /// wants each axis in one grid. An error when something that stays is placed on them.
    fn grid_parts(&self, gone: &HashSet<u64>) -> Result<HashSet<u64>> {
        let axes_of = |id: &u64| self.args(*id).map(|a| GRID_AXES.filter_map(|at| a.get(at)).flat_map(Value::as_refs).collect::<Vec<_>>()).unwrap_or_default();
        let (going, staying): (Vec<u64>, Vec<u64>) = self.ids_of("IFCGRID").into_iter().partition(|id| gone.contains(id));
        let mut axes: HashSet<u64> = going.iter().flat_map(axes_of).collect();
        if axes.is_empty() {
            return Ok(axes);
        }
        for axis in staying.iter().flat_map(axes_of) {
            axes.remove(&axis);
        }
        let on = |of: &HashSet<u64>, ty: &str| self.maybe_referring(of).into_iter().filter(|&id| self.type_of(id) == Some(ty)).collect::<HashSet<u64>>();
        let crossings = on(&axes, "IFCVIRTUALGRIDINTERSECTION");
        let places = on(&crossings, "IFCGRIDPLACEMENT");
        let ignore: HashSet<u64> = gone.iter().chain(&places).copied().collect();
        let mut placed: Vec<u64> = self.maybe_referring(&places).into_iter().filter(|id| !ignore.contains(id)).collect();
        placed.retain(|&id| !self.targets_named_by(&[id], &places).is_empty());
        if let Some(first) = placed.first() {
            let more = if placed.len() > 1 { format!(" and {} more", placed.len() - 1) } else { String::new() };
            bail!("cannot delete the grid: #{first} ({}){more} is placed on its axes", self.type_of(*first).unwrap_or_default());
        }
        axes.extend(crossings);
        axes.extend(places);
        Ok(axes)
    }

    /// Only relationships may point at what goes (they are cleaned after):
    /// anything else would be left with a dangling reference.
    fn check_unreferenced(&self, gone: &HashSet<u64>) -> Result<()> {
        let still = self.still_referenced(gone, gone, Placements::Skip);
        if !still.is_empty() {
            let mut still: Vec<u64> = still.into_iter().collect();
            still.sort_unstable();
            let list = still.iter().take(10).map(|i| format!("#{i}")).collect::<Vec<_>>().join(", ");
            bail!("cannot delete: {list} {} still referenced by entities other than relationships", if still.len() == 1 { "is" } else { "are" });
        }
        Ok(())
    }

    /// Give what the spatial elements of `gone` hold (storeys, spaces, elements)
    /// to their nearest parent that stays, so that it is still in the project's tree.
    fn move_contents_up(&mut self, gone: &HashSet<u64>, out: &mut Deleted) -> Result<()> {
        for r in self.maybe_referring(gone) {
            let (holder_at, held_at) = match self.type_of(r) {
                Some("IFCRELAGGREGATES") => (REL_RELATING, REL_RELATED),
                Some("IFCRELCONTAINEDINSPATIALSTRUCTURE") => (REL_DEFS, REL_OBJECTS),
                _ => continue,
            };
            let Ok(a) = self.args(r) else { continue };
            let Some(holder) = a.get(holder_at).and_then(Value::as_ref).filter(|h| gone.contains(h)) else { continue };
            let held = a.get(held_at).map(Value::as_refs).unwrap_or_default();
            if self.spatial_family(holder) != Some(Family::Spatial) || held.iter().all(|h| gone.contains(h)) {
                continue;
            }
            let parent = self.parent_that_stays(holder, gone);
            // elements are contained in spatial elements only, not in a project
            if holder_at == REL_DEFS && parent.and_then(|p| self.spatial_family(p)) != Some(Family::Spatial) {
                out.without_place.extend(held.into_iter().filter(|h| !gone.contains(h)));
                continue;
            }
            let Some(parent) = parent else { continue };
            let (_, args) = self.type_and_args(r).expect("exists");
            let args = raw::replace_arg(args, holder_at, format!("#{parent}").as_bytes())?;
            self.put_args(r, args)?;
            // (one that loses objects as well is counted when it does)
            out.updated += u64::from(!held.iter().any(|h| gone.contains(h)));
        }
        out.without_place.sort_unstable();
        Ok(())
    }

    fn spatial_family(&self, id: u64) -> Option<Family> {
        self.type_of(id).map(|t| schema::family(t, true, true))
    }

    /// The nearest ancestor of `id` by aggregation that is not in `gone`.
    fn parent_that_stays(&self, id: u64, gone: &HashSet<u64>) -> Option<u64> {
        let (mut at, mut seen) = (id, HashSet::from([id]));
        loop {
            let parent = self.maybe_referring(&HashSet::from([at])).into_iter().filter(|&r| self.type_of(r) == Some("IFCRELAGGREGATES")).find_map(|r| {
                let a = self.args(r).ok()?;
                a.get(REL_RELATED)?.as_refs().contains(&at).then(|| a.get(REL_RELATING)?.as_ref())?
            })?;
            if !gone.contains(&parent) {
                return Some(parent);
            }
            // a file may have a loop
            if !seen.insert(parent) {
                return None;
            }
            at = parent;
        }
    }

    /// Clean every relationship that names something that goes: drop the
    /// references, or the relationship when its list becomes empty or its
    /// single reference goes. Returns the property sets of the
    /// `IfcRelDefinesByProperties` and the materials of the
    /// `IfcRelAssociatesMaterial` removed (maybe orphans now).
    fn clean_relationships(&mut self, gone: &HashSet<u64>, out: &mut Deleted) -> Result<(Vec<u64>, HashSet<u64>)> {
        let mut orphan_sets: Vec<u64> = vec![];
        let mut orphan_usages: HashSet<u64> = HashSet::new();
        for r in self.maybe_referring(gone) {
            let Some((t, a)) = self.type_and_args(r).filter(|(t, _)| t.starts_with("IFCREL")) else { continue };
            let mut hit = false;
            raw::each_reference(a, |x| hit |= gone.contains(&x));
            if !hit {
                continue;
            }
            if let Some(args) = without_refs(a, gone)? {
                self.put_args(r, args)?;
                out.updated += 1;
                continue;
            }
            if t == "IFCRELDEFINESBYPROPERTIES" {
                orphan_sets.extend(self.args(r).map(|a| rel_defs(a.get(REL_DEFS))).unwrap_or_default());
            } else if t == "IFCRELASSOCIATESMATERIAL" {
                orphan_usages.extend(self.args(r).ok().and_then(|a| a.get(REL_DEFS)?.as_ref()));
            }
            self.remove(r);
            out.relationships += 1;
        }
        Ok((orphan_sets, orphan_usages))
    }

    /// Give `objects` this material (an `IfcMaterial`, layer set, layer set
    /// usage, ...) in place of what they had; `None` takes theirs off, so that
    /// an element has the one of its type again. Other objects of the
    /// relationships keep their material.
    pub fn set_material(&mut self, objects: &[u64], material: Option<u64>) -> Result<()> {
        self.atomic(Operation::Edit, |ed| ed.set_material_unguarded(objects, material))
    }

    fn set_material_unguarded(&mut self, objects: &[u64], material: Option<u64>) -> Result<()> {
        for &id in objects {
            let ty = self.type_of(id).ok_or_else(|| Error::not_found(format!("#{id} does not exist")))?;
            if !can_have_material(ty) {
                bail!("#{id} is an {ty}: only elements (but openings) and their types have a material");
            }
        }
        if let Some(m) = material {
            let ty = self.type_of(m).ok_or_else(|| Error::not_found(format!("#{m} does not exist")))?;
            if !is_material(ty) {
                bail!("#{m} is an {ty}, not a material, layer set, profile set or constituent set");
            }
        }
        let mut missing: HashSet<u64> = objects.iter().copied().collect();
        let mut usages: HashSet<u64> = HashSet::new();
        self.index_referrers();
        for rel in self.maybe_referring(&missing) {
            if self.type_of(rel) != Some("IFCRELASSOCIATESMATERIAL") {
                continue;
            }
            let args = self.args(rel)?;
            let current = args.get(REL_DEFS).and_then(Value::as_ref);
            let here: HashSet<u64> = args.get(REL_OBJECTS).map(Value::as_refs).unwrap_or_default().into_iter().filter(|id| objects.contains(id)).collect();
            if here.is_empty() {
                continue;
            }
            if material.is_some() && current == material && here.iter().all(|id| missing.contains(id)) {
                // these have it already
                missing.retain(|id| !here.contains(id));
                continue;
            }
            let (_, args) = self.type_and_args(rel).expect("exists");
            match without_refs(args, &here)? {
                Some(args) => self.put_args(rel, args)?,
                None => {
                    self.remove(rel);
                    usages.extend(current);
                }
            }
        }
        if let Some(m) = material {
            let mut missing: Vec<u64> = missing.into_iter().collect();
            missing.sort_unstable();
            let owner_history = self.owner_history();
            self.relate_material(m, &missing, &owner_history);
            usages.remove(&m);
        }
        self.remove_orphan_usages(usages);
        Ok(())
    }

    /// Remove the material usages of `candidates` that no relationship names any
    /// more: IFC allows none without. The layers and materials stay.
    fn remove_orphan_usages(&mut self, mut candidates: HashSet<u64>) {
        candidates.retain(|&m| self.type_of(m).is_some_and(|t| matches!(t, "IFCMATERIALLAYERSETUSAGE" | "IFCMATERIALPROFILESETUSAGE" | "IFCMATERIALPROFILESETUSAGETAPERING")));
        let users = self.maybe_referring(&candidates);
        for used in self.targets_named_by(&users, &candidates) {
            candidates.remove(&used);
        }
        for m in candidates {
            self.remove(m);
        }
    }

    /// Remove what goes, with the product shapes, their representations and the
    /// object placements only they use. Returns the ids removed (sorted), without
    /// shapes, representations and placements.
    fn remove_with_geometry(&mut self, gone: &HashSet<u64>) -> Result<Vec<u64>> {
        // product shapes: IFC needs every IfcProductDefinitionShape to have a product
        let shapes = self.attribute_refs(gone, PRODUCT_SHAPE, is_product_shape);
        let shapes_kept = self.still_referenced(&shapes, gone, Placements::Skip);
        // object placements (IFC2X3: each places exactly one product), unless
        // a surviving placement is relative to them
        let places = self.attribute_refs(gone, PRODUCT_PLACEMENT, |t| t == "IFCLOCALPLACEMENT");
        let mut skip: HashSet<u64> = gone.clone();
        skip.extend(places.iter().copied());
        let mut places_kept = self.still_referenced(&places, &skip, Placements::Scan);
        let mut todo: Vec<u64> = places_kept.iter().copied().collect();
        while let Some(p) = todo.pop() {
            if let Some(parent) = self.args(p).ok().and_then(|a| a.get(PLACEMENT_RELATIVE_TO).and_then(Value::as_ref)) {
                if places.contains(&parent) && places_kept.insert(parent) {
                    todo.push(parent);
                }
            }
        }
        let mut elements: Vec<u64> = gone.iter().copied().collect();
        elements.sort_unstable();
        for &e in &elements {
            self.remove(e);
        }
        let shapes: Vec<u64> = shapes.into_iter().filter(|s| !shapes_kept.contains(s)).collect();
        let representations = shapes.iter().filter_map(|&s| Some(self.args(s).ok()?.get(SHAPE_REPRESENTATIONS)?.as_refs())).flatten().collect();
        for s in shapes.into_iter().chain(places.into_iter().filter(|p| !places_kept.contains(p))) {
            self.remove(s);
        }
        self.remove_unused_representations(representations)?;
        Ok(elements)
    }

    /// Remove the shape representations of `candidates` that nothing uses any
    /// more: IFC needs each to be in a product shape, a representation map or a
    /// shape aspect (IfcShapeModel.WR11). Presentation layers lose them.
    fn remove_unused_representations(&mut self, mut candidates: HashSet<u64>) -> Result<()> {
        candidates.retain(|&r| matches!(self.type_of(r), Some("IFCSHAPEREPRESENTATION" | "IFCTOPOLOGYREPRESENTATION")));
        let (layers, users): (Vec<u64>, Vec<u64>) = self.maybe_referring(&candidates).into_iter().partition(|&id| self.type_of(id).is_some_and(|t| t.starts_with("IFCPRESENTATIONLAYER")));
        for used in self.targets_named_by(&users, &candidates) {
            candidates.remove(&used);
        }
        for layer in layers {
            let Some((_, args)) = self.type_and_args(layer) else { continue };
            match without_refs(args, &candidates)? {
                Some(args) => self.put_args(layer, args)?,
                None => self.remove(layer),
            }
        }
        for r in candidates {
            self.remove(r);
        }
        Ok(())
    }

    /// The entities of a `wanted` type that argument `at` of `ids` refers to.
    fn attribute_refs(&self, ids: &HashSet<u64>, at: usize, wanted: impl Fn(&str) -> bool) -> HashSet<u64> {
        let mut found: HashSet<u64> = HashSet::new();
        for &e in ids {
            if let Some(r) = self.args(e).ok().and_then(|a| a.get(at).and_then(Value::as_ref)) {
                if self.type_of(r).is_some_and(&wanted) {
                    found.insert(r);
                }
            }
        }
        found
    }

    /// Remove the property sets of `candidates` that no relationship or
    /// type uses any more, with their members nothing else uses.
    fn remove_orphan_sets(&mut self, candidates: Vec<u64>, out: &mut Deleted) -> Result<()> {
        if candidates.is_empty() {
            return Ok(());
        }
        let mut used: HashSet<u64> = HashSet::new();
        for r in self.maybe_referring(&candidates.iter().copied().collect()) {
            if self.type_of(r) == Some("IFCRELDEFINESBYPROPERTIES") {
                if let Ok(a) = self.args(r) {
                    used.extend(rel_defs(a.get(REL_DEFS)));
                }
            } else if self.is_type_object(r) {
                if let Some((_, a)) = self.type_and_args(r) {
                    raw::each_reference(a, |x| {
                        used.insert(x);
                    });
                }
            }
        }
        for s in candidates {
            if used.contains(&s) || !self.contains(s) {
                continue;
            }
            if !self.type_of(s).is_some_and(|t| SetKind::of(t).is_some() || TYPE_ONLY_SETS.contains(&t)) {
                continue;
            }
            let members = self.members_in(s);
            self.remove(s);
            for m in members {
                self.drop_member(m);
            }
            out.property_sets += 1;
        }
        Ok(())
    }
}

impl Editor {
    /// Which of `targets` some entity outside `ignore` refers to. Types that
    /// never point at objects or shapes (points, faces, placements,
    /// properties, relationships, ...) are skipped, which is most of a file.
    fn still_referenced(&self, targets: &HashSet<u64>, ignore: &HashSet<u64>, placements: Placements) -> HashSet<u64> {
        let counts = |ty: &str| may_refer_to_objects(ty) || (placements == Placements::Scan && is_object_placement(ty));
        let ids: Vec<u64> = self.maybe_referring(targets).into_iter().filter(|id| !ignore.contains(id) && self.type_of(*id).is_some_and(counts)).collect();
        self.targets_named_by(&ids, targets).into_iter().collect()
    }

    /// The `targets` the entities `ids` refer to (one maybe more than once).
    fn targets_named_by(&self, ids: &[u64], targets: &HashSet<u64>) -> Vec<u64> {
        use rayon::prelude::*;
        ids.par_iter()
            .flat_map_iter(|&id| {
                let mut named = vec![];
                if let Some((_, args)) = self.type_and_args(id) {
                    raw::each_reference(args, |r| {
                        if targets.contains(&r) {
                            named.push(r);
                        }
                    });
                }
                named
            })
            .collect()
    }
}

/// Whether [`Editor::still_referenced`] reads the object placements too
/// (they point at their parent placement).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Placements {
    Skip,
    Scan,
}

/// Sets that describe the doors, windows and the like of a type: without one they have no
/// meaning, and break a rule.
const TYPE_ONLY_SETS: &[&str] = &["IFCDOORLININGPROPERTIES", "IFCDOORPANELPROPERTIES", "IFCWINDOWLININGPROPERTIES", "IFCWINDOWPANELPROPERTIES", "IFCPERMEABLECOVERINGPROPERTIES"];

/// UAxes, VAxes and WAxes of an `IfcGrid`.
const GRID_AXES: std::ops::RangeInclusive<usize> = 7..=9;

/// Whether entities of type `ty` may point at an object or a shape (for the
/// object placements, see [`Placements`]).
pub(crate) fn may_refer_to_objects(ty: &str) -> bool {
    const NEVER: &[&str] = &[
        "IFCCARTESIAN", "IFCDIRECTION", "IFCPOLY", "IFCFACE", "IFCAXIS", "IFCLOCALPLACEMENT", "IFCPROPERTY", "IFCQUANTITY", "IFCSHAPEREPRESENTATION",
        "IFCSTYLEDITEM", "IFCTRIANGULATED", "IFCPOLYGONALFACESET", "IFCINDEXED", "IFCEXTRUDED", "IFCCOLOUR", "IFCSURFACESTYLE", "IFCPRESENTATIONSTYLE",
        "IFCREL", "IFCCLOSEDSHELL", "IFCOPENSHELL", "IFCFACETEDBREP", "IFCMAPPEDITEM", "IFCBOOLEAN", "IFCHALFSPACE", "IFCPOLYGONALBOUNDEDHALFSPACE",
        "IFCPLANE", "IFCCIRCLE", "IFCVECTOR", "IFCTRIMMEDCURVE", "IFCCOMPOSITECURVE", "IFCRECTANGLEPROFILEDEF", "IFCCIRCLEPROFILEDEF",
        "IFCARBITRARY", "IFCMATERIAL", "IFCSIUNIT", "IFCPRODUCTDEFINITIONSHAPE", "IFCPRODUCTREPRESENTATION", "IFCELEMENTQUANTITY", "IFCOWNERHISTORY",
    ];
    // not as a prefix: IFCLINEARELEMENT is a product
    ty != "IFCLINE" && !NEVER.iter().any(|prefix| ty.starts_with(prefix))
}

pub(crate) fn is_object_placement(ty: &str) -> bool {
    ty.ends_with("PLACEMENT") && !ty.starts_with("IFCAXIS")
}

/// The raw arguments `args` of `#id`, to edit: at least `min_len` of them
/// (an entity of the file with fewer is an error, not a panic).
fn split_args(id: u64, args: &[u8], min_len: usize) -> Result<Vec<Vec<u8>>> {
    raw::split_owned_n(args, min_len).map_err(|e| e.within(format!("#{id} is malformed")))
}

/// `text` (a reference or a list of references, maybe typed) with `#old` replaced by `#new`.
fn replace_ref(text: &str, old: u64, new: u64) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len() + 4);
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'#' {
            let j = (i + 1..b.len()).find(|&k| !b[k].is_ascii_digit()).unwrap_or(b.len());
            if text[i + 1..j].parse::<u64>().ok() == Some(old) {
                out.push_str(&format!("#{new}"));
            } else {
                out.push_str(&text[i..j]);
            }
            i = j;
        } else {
            let j = text[i..].find('#').map_or(b.len(), |p| i + p);
            out.push_str(&text[i..j]);
            i = j;
        }
    }
    out
}

/// A list of references (`(#1,#2)` or `TYPE((#1,#2))`) without `#old`.
fn remove_ref(list: &[u8], old: u64) -> Result<Vec<u8>> {
    if list.first() == Some(&b'(') {
        let mut kept = raw::split(list)?;
        kept.retain(|item| raw::reference_of(item) != Some(old));
        return Ok(raw::join_bytes(&kept));
    }
    let not_a_list = || Error::refused(format!("not a list of property sets: {}", String::from_utf8_lossy(list)));
    let open = list.iter().position(|&byte| byte == b'(').ok_or_else(not_a_list)?;
    let wrapped = raw::split(&list[open..])?;
    let inner = remove_ref(wrapped.first().ok_or_else(not_a_list)?, old)?;
    Ok([&list[..open], b"(", &inner, b")"].concat())
}

/// The arguments `args` of a relationship without the references to `gone`;
/// `None` when a list becomes empty or a single reference goes.
pub(crate) fn without_refs(args: &[u8], gone: &HashSet<u64>) -> Result<Option<Vec<u8>>> {
    let goes = |item: &[u8]| raw::reference_of(item).is_some_and(|id| gone.contains(&id));
    let mut complete = true;
    let mut items: Vec<Vec<u8>> = vec![];
    for item in raw::split(args)? {
        if item.first() != Some(&b'(') {
            complete &= !goes(item);
            items.push(item.to_vec());
            continue;
        }
        let list = raw::split(item)?;
        let kept: Vec<&[u8]> = list.iter().copied().filter(|x| !goes(x)).collect();
        complete &= !kept.is_empty() || list.is_empty();
        items.push(if kept.len() == list.len() { item.to_vec() } else { raw::join_bytes(&kept) });
    }
    Ok(complete.then(|| raw::join_bytes(&items)))
}

/// Whether `text` (STEP) is a string holding a valid GlobalId.
fn is_quoted_guid(text: &str) -> bool {
    text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')).is_some_and(ifcnext_write::guid::is_valid)
}

fn expected(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "a string",
        Kind::Real => "a number",
        Kind::Integer => "a whole number",
        Kind::Boolean => "true or false",
        Kind::Logical => "true, false or \"unknown\"",
        Kind::Raw => "raw STEP such as {\"step\": \"#12\"}",
        Kind::Enum(_) => "an enumeration value such as \"NOTDEFINED\"",
        Kind::Guid => "a GlobalId string",
        Kind::Any => "a value",
    }
}

/// The longest `IfcLabel` or `IfcIdentifier`.
const LABEL_MAX: usize = 255;

fn check_length(text: &str, what: &str) -> Result<()> {
    let n = text.chars().count();
    if n > LABEL_MAX {
        bail!("{what} has {n} characters: IFC allows {LABEL_MAX} here");
    }
    Ok(())
}

/// Refuse a name that is empty or too long, of `what` (a property set).
fn check_name(name: &str, what: &str) -> Result<()> {
    if name.trim().is_empty() {
        bail!("{what} needs a name");
    }
    check_length(name, &format!("the name of {what}"))
}

/// JSON → STEP parameter text for an attribute.
fn step_value(v: &Json, kind: Kind, schema: Schema) -> Result<String> {
    Ok(match v {
        Json::Null => "$".into(),
        Json::Bool(_) if !matches!(kind, Kind::Boolean | Kind::Logical | Kind::Any) => bail!("{v} is not a valid value here (expected {})", expected(kind)),
        Json::Bool(b) => if *b { ".T." } else { ".F." }.into(),
        Json::Number(_) if !matches!(kind, Kind::Text | Kind::Real | Kind::Integer | Kind::Any) => bail!("{v} is not a valid value here (expected {})", expected(kind)),
        // text: every number is written as the text it reads as
        Json::Number(n) if kind == Kind::Text => step::string(&n.to_string()),
        Json::Number(n) => match (kind, n.as_i64()) {
            (Kind::Integer, None) => bail!("{v} is not a whole number"),
            (Kind::Real, _) | (_, None) => step::real(n.as_f64().unwrap_or(0.0)),
            (_, Some(i)) => i.to_string(),
        },
        Json::String(s) => match kind {
            Kind::Enum(ty) => match schema::enum_value(ty, s, schema) {
                Ok(value) if step::is_identifier(&value) => format!(".{value}."),
                Ok(_) => bail!("{s:?} is not an enumeration value"),
                Err(values) => bail!("{s:?} is not a value of {ty} in {} (values: {})", schema.name(), values.join(", ")),
            },
            Kind::Integer => s.trim().parse::<i64>().map_err(|_| Error::refused(format!("{s:?} is not a whole number")))?.to_string(),
            Kind::Logical if s.eq_ignore_ascii_case("unknown") => ".U.".into(),
            Kind::Boolean | Kind::Logical | Kind::Raw => bail!("{v} is not a valid value here (expected {})", expected(kind)),
            Kind::Guid => {
                if !ifcnext_write::guid::is_valid(s) {
                    bail!("{s:?} is not a GlobalId (22 IFC base-64 characters)");
                }
                format!("'{s}'")
            }
            // "NaN" and "inf" parse, but STEP has no such reals (they would be written as 0.)
            Kind::Real => step::real(s.trim().parse::<f64>().ok().filter(|f| f.is_finite()).ok_or_else(|| Error::refused(format!("{s:?} is not a number")))?),
            _ => step::string(s),
        },
        Json::Object(o) => {
            if let Some(r) = o.get("step").and_then(Json::as_str) {
                // parsed with a value after it: text that closes the list or leaves a
                // comment open would swallow what follows it in the file
                let followed = format!("({r},$)");
                let parsed = ifcnext::parse_args(followed.as_bytes()).map_err(|e| Error::refused(format!("raw STEP value {r:?}: {}", e.0)))?;
                if parsed.len() != 2 {
                    bail!("raw STEP value {r:?} must be one value");
                }
                r.to_string()
            } else {
                match ifcnext_write::json::prop_value(v)? {
                    Some(p) => p.to_step_in(schema)?,
                    None => "$".into(),
                }
            }
        }
        Json::Array(_) => bail!("lists are not supported here; use {{\"step\": \"(...)\"}}"),
    })
}
