//! Indexes built on first use from the relationship and set entities only
//! (property sets of an object, users of a set or property, GlobalIds), and
//! kept current as the overlay changes.

use crate::attr::{REL_DEFS, REL_OBJECTS, TYPE_PSETS};
use crate::edits::SetKind;
use crate::statements::{guid_key, Guid};
use crate::{raw, Editor};
use ifcnext::FxMap;
use ifcnext_write::schema;
use std::sync::Arc;

/// Property-set-like entities and the argument that lists their members.
pub(crate) const MEMBER_LISTS: &[(&str, usize)] = &[
    (SetKind::Properties.entity(), SetKind::Properties.list_at()),
    (SetKind::Quantities.entity(), SetKind::Quantities.list_at()),
    ("IFCCOMPLEXPROPERTY", 3),
    ("IFCPHYSICALCOMPLEXQUANTITY", 2),
];

/// How an entity's part of the indexes changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Add,
    Remove,
}

impl Change {
    /// Count `uses` more (or fewer) of each of `ids`, in an index already built.
    fn count(self, index: Option<&mut FxMap<u64, u32>>, ids: &[u64], uses: u32) {
        let Some(index) = index else { return };
        for &id in ids {
            let count = index.entry(id).or_insert(0);
            *count = match self {
                Change::Add => *count + uses,
                Change::Remove => count.saturating_sub(uses),
            };
        }
    }
}

impl Editor {
    /// Add what the current version of `#id` contributes to the indexes built
    /// so far, or take it out.
    pub(crate) fn update_indexes(&mut self, id: u64, change: Change) {
        if self.typed_by.is_some() && self.type_of(id) == Some("IFCRELDEFINESBYTYPE") {
            self.typed_by = None;
        }
        if self.defined_by.is_none() && self.members.is_none() && self.set_users.is_none() {
            return;
        }
        let Some((ty, args)) = self.type_and_args(id) else { return };
        if schema::is_type_name(ty) {
            // a type object counts as a user of the sets it lists in HasPropertySets
            if self.set_users.is_some() && self.rooted(id) {
                let sets = type_psets(args);
                change.count(self.set_users.as_mut(), &sets, 1);
            }
        } else if ty == "IFCRELDEFINESBYPROPERTIES" {
            let (objects, sets) = rel_objects_and_defs(args);
            change.count(self.set_users.as_mut(), &sets, objects.len() as u32);
            self.update_defined_by(id, &objects, change);
        } else if let Some(&(_, at)) = MEMBER_LISTS.iter().find(|(t, _)| *t == ty) {
            if self.members.is_some() {
                let members = refs_of_arg(args, at);
                change.count(self.members.as_mut(), &members, 1);
            }
        }
    }

    /// The relationship `rel` names `objects`, or no longer does.
    fn update_defined_by(&mut self, rel: u64, objects: &[u64], change: Change) {
        let Some(defined_by) = self.defined_by.as_mut() else { return };
        for &object in objects {
            let rels = defined_by.entry(object).or_default();
            match change {
                Change::Add if rels.contains(&rel) => {}
                Change::Add => rels.push(rel),
                Change::Remove => rels.retain(|&r| r != rel),
            }
        }
    }

    /// `IfcRelDefinesByProperties` ids naming `obj`.
    pub(crate) fn rels_defining(&mut self, obj: u64) -> Vec<u64> {
        if self.defined_by.is_none() {
            let mut map: FxMap<u64, Vec<u64>> = FxMap::default();
            for r in self.ids_of("IFCRELDEFINESBYPROPERTIES") {
                let Some((_, args)) = self.type_and_args(r) else { continue };
                for object in refs_of_arg(args, REL_OBJECTS) {
                    map.entry(object).or_default().push(r);
                }
            }
            self.defined_by = Some(map);
        }
        let mut rels = self.defined_by.as_ref().and_then(|m| m.get(&obj).cloned()).unwrap_or_default();
        // whatever was edited since, the first relationship of the file comes first
        rels.sort_unstable();
        rels
    }

    /// The type object of `obj`, by `IfcRelDefinesByType`.
    pub(crate) fn type_object_of(&mut self, obj: u64) -> Option<u64> {
        if self.typed_by.is_none() {
            let mut map: FxMap<u64, u64> = FxMap::default();
            for r in self.ids_of("IFCRELDEFINESBYTYPE") {
                let Some((_, args)) = self.type_and_args(r) else { continue };
                let (objects, types) = rel_objects_and_defs(args);
                let Some(&ty) = types.first() else { continue };
                map.extend(objects.into_iter().map(|object| (object, ty)));
            }
            self.typed_by = Some(map);
        }
        self.typed_by.as_ref()?.get(&obj).copied()
    }

    /// Type objects (rooted entities of a type class) after the edits.
    pub(crate) fn type_objects(&self) -> Vec<u64> {
        let mut v = vec![];
        for t in self.type_names().into_iter().filter(|t| schema::is_type_name(t)) {
            v.extend(self.ids_of(&t).into_iter().filter(|&id| self.rooted(id)));
        }
        v
    }

    /// Number of users of the set `#id`: the objects `IfcRelDefinesByProperties`
    /// give it to (over all relationships naming it), plus the type objects
    /// listing it in HasPropertySets.
    pub(crate) fn set_users(&mut self, id: u64) -> u32 {
        if self.set_users.is_none() {
            let mut map: FxMap<u64, u32> = FxMap::default();
            for r in self.ids_of("IFCRELDEFINESBYPROPERTIES") {
                let Some((_, raw)) = self.type_and_args(r) else { continue };
                let (objs, defs) = rel_objects_and_defs(raw);
                for d in defs {
                    *map.entry(d).or_insert(0) += objs.len() as u32;
                }
            }
            for t in self.type_objects() {
                let Some((_, raw)) = self.type_and_args(t) else { continue };
                for d in type_psets(raw) {
                    *map.entry(d).or_insert(0) += 1;
                }
            }
            self.set_users = Some(map);
        }
        self.set_users.as_ref().and_then(|m| m.get(&id).copied()).unwrap_or(0)
    }

    /// Number of sets listing the property / quantity `#id`.
    pub(crate) fn member_uses(&mut self, id: u64) -> u32 {
        if self.members.is_none() {
            let mut map: FxMap<u64, u32> = FxMap::default();
            for &(ty, at) in MEMBER_LISTS {
                for s in self.ids_of(ty) {
                    let Some((_, args)) = self.type_and_args(s) else { continue };
                    for member in refs_of_arg(args, at) {
                        *map.entry(member).or_insert(0) += 1;
                    }
                }
            }
            self.members = Some(map);
        }
        self.members.as_ref().and_then(|m| m.get(&id).copied()).unwrap_or(0)
    }

    /// Resolve an object reference: an id, or a GlobalId.
    pub fn find_guid(&mut self, guid: &str) -> Option<u64> {
        let guid: Guid = guid.as_bytes().try_into().ok()?;
        // new or edited entities first: the index only knows the original file
        if let Some(id) = self.overlay.with_guid(&guid) {
            return Some(id);
        }
        let id = *self.guid_index().get(&guid)?;
        self.type_and_args(id).is_some_and(|(_, args)| guid_key(args) == Some(guid)).then_some(id)
    }

    /// GlobalId → id of the original file (built on first use).
    pub(crate) fn guid_index(&mut self) -> Arc<FxMap<Guid, u64>> {
        if self.guids.is_none() {
            use rayon::prelude::*;
            let pairs: Vec<(Guid, u64)> = self.model.par_iter().filter_map(|e| guid_key(e.raw_args()).map(|g| (g, e.id()))).collect();
            self.guids = Some(Arc::new(pairs.into_iter().collect()));
        }
        self.guids.clone().expect("built")
    }
}

/// The ids raw argument `at` refers to (none when there is no such argument).
fn refs_of_arg(args: &[u8], at: usize) -> Vec<u64> {
    let mut ids = vec![];
    if let Some(arg) = raw::split(args).ok().and_then(|items| items.get(at).copied()) {
        raw::each_reference(arg, |id| ids.push(id));
    }
    ids
}

/// The sets a raw type object lists in HasPropertySets.
pub(crate) fn type_psets(args: &[u8]) -> Vec<u64> {
    refs_of_arg(args, TYPE_PSETS)
}

/// Objects and property definitions (one, or an
/// IFC4 list, maybe typed) of a raw `IfcRelDefinesByProperties`.
fn rel_objects_and_defs(raw: &[u8]) -> (Vec<u64>, Vec<u64>) {
    let (mut objs, mut defs) = (vec![], vec![]);
    if let Ok(a) = raw::split(raw) {
        if let Some(l) = a.get(REL_OBJECTS) {
            raw::each_reference(l, |r| objs.push(r));
        }
        if let Some(d) = a.get(REL_DEFS) {
            raw::each_reference(d, |r| defs.push(r));
        }
    }
    (objs, defs)
}
