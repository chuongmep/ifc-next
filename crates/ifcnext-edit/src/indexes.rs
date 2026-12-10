//! Indexes built on first use from the relationship and set entities only
//! (property sets of an object, users of a set or property, GlobalIds), and
//! kept current as the overlay changes.

use crate::attr::{REL_DEFS, REL_OBJECTS};
use crate::edits::SetKind;
use crate::{raw, Editor};
use ifcnext::FxMap;
use std::sync::Arc;

/// Property-set-like entities and the argument that lists their members.
const MEMBER_LISTS: &[(&str, usize)] = &[
    (SetKind::Properties.entity(), SetKind::Properties.list_at()),
    (SetKind::Quantities.entity(), SetKind::Quantities.list_at()),
    ("IFCCOMPLEXPROPERTY", 3),
    ("IFCPHYSICALCOMPLEXQUANTITY", 2),
];

impl Editor {
    /// Index contributions of the current version of `#id` (`sign` +1 / -1).
    pub(crate) fn index(&mut self, id: u64, sign: i32) {
        if self.defined_by.is_none() && self.members.is_none() && self.set_users.is_none() {
            return;
        }
        let Some((ty, raw)) = self.raw(id) else { return };
        if ty == "IFCRELDEFINESBYPROPERTIES" {
            let (objs, defs) = rel_objects_and_defs(raw);
            if let Some(map) = self.set_users.as_mut() {
                for &d in &defs {
                    let c = map.entry(d).or_insert(0);
                    *c = if sign > 0 { *c + objs.len() as u32 } else { c.saturating_sub(objs.len() as u32) };
                }
            }
            let Some(map) = self.defined_by.as_mut() else { return };
            for o in objs {
                let e = map.entry(o).or_default();
                if sign > 0 {
                    if !e.contains(&id) {
                        e.push(id);
                    }
                } else {
                    e.retain(|&r| r != id);
                }
            }
        } else if let Some(&(_, at)) = MEMBER_LISTS.iter().find(|(t, _)| *t == ty) {
            if self.members.is_none() {
                return;
            }
            let mut v = vec![];
            if let Some(l) = raw::split(raw).ok().and_then(|a| a.get(at).copied()) {
                raw::refs(l, |r| v.push(r));
            }
            let map = self.members.as_mut().expect("checked");
            for r in v {
                let c = map.entry(r).or_insert(0);
                *c = if sign > 0 { *c + 1 } else { c.saturating_sub(1) };
            }
        }
    }

    /// `IfcRelDefinesByProperties` ids naming `obj`.
    pub(crate) fn rels_defining(&mut self, obj: u64) -> Vec<u64> {
        if self.defined_by.is_none() {
            let mut map: FxMap<u64, Vec<u64>> = FxMap::default();
            for r in self.ids_of("IFCRELDEFINESBYPROPERTIES") {
                let Some((_, raw)) = self.raw(r) else { continue };
                if let Some(l) = raw::split(raw).ok().and_then(|a| a.get(REL_OBJECTS).copied()) {
                    raw::refs(l, |o| map.entry(o).or_default().push(r));
                }
            }
            self.defined_by = Some(map);
        }
        self.defined_by.as_ref().and_then(|m| m.get(&obj).cloned()).unwrap_or_default()
    }

    /// Number of objects that `IfcRelDefinesByProperties` give the set `#id`
    /// to (over all relationships naming it).
    pub(crate) fn set_users(&mut self, id: u64) -> u32 {
        if self.set_users.is_none() {
            let mut map: FxMap<u64, u32> = FxMap::default();
            for r in self.ids_of("IFCRELDEFINESBYPROPERTIES") {
                let Some((_, raw)) = self.raw(r) else { continue };
                let (objs, defs) = rel_objects_and_defs(raw);
                for d in defs {
                    *map.entry(d).or_insert(0) += objs.len() as u32;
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
                    let Some((_, raw)) = self.raw(s) else { continue };
                    if let Some(l) = raw::split(raw).ok().and_then(|a| a.get(at).copied()) {
                        raw::refs(l, |m| *map.entry(m).or_insert(0) += 1);
                    }
                }
            }
            self.members = Some(map);
        }
        self.members.as_ref().and_then(|m| m.get(&id).copied()).unwrap_or(0)
    }

    /// Resolve an object reference: an id, or a GlobalId.
    pub fn find_guid(&mut self, guid: &str) -> Option<u64> {
        let quoted = format!("'{guid}'");
        let current = |me: &Editor, id: u64| me.raw(id).and_then(|(_, r)| raw::split(r).ok()?.first().map(|g| *g == quoted.as_bytes())).unwrap_or(false);
        // new or edited entities first: the index only knows the original file
        if let Some(id) = self.over.keys().copied().filter(|&id| current(self, id)).min() {
            return Some(id);
        }
        let id = *self.guid_index().get(guid)?;
        current(self, id).then_some(id)
    }

    /// GlobalId → id of the original file (built on first use).
    pub(crate) fn guid_index(&mut self) -> Arc<FxMap<String, u64>> {
        if self.guids.is_none() {
            use rayon::prelude::*;
            let pairs: Vec<(String, u64)> = self
                .model
                .par_iter()
                .filter_map(|e| raw::guid_of(e.raw_args()).map(|g| (String::from_utf8_lossy(g).into_owned(), e.id())))
                .collect();
            self.guids = Some(Arc::new(pairs.into_iter().collect()));
        }
        self.guids.clone().expect("built")
    }
}

/// Objects and property definitions (one, or an
/// IFC4 list, maybe typed) of a raw `IfcRelDefinesByProperties`.
fn rel_objects_and_defs(raw: &[u8]) -> (Vec<u64>, Vec<u64>) {
    let (mut objs, mut defs) = (vec![], vec![]);
    if let Ok(a) = raw::split(raw) {
        if let Some(l) = a.get(REL_OBJECTS) {
            raw::refs(l, |r| objs.push(r));
        }
        if let Some(d) = a.get(REL_DEFS) {
            raw::refs(d, |r| defs.push(r));
        }
    }
    (objs, defs)
}
