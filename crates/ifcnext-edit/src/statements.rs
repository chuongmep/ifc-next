//! The statements of the overlay, with what makes looking them up cheap
//! however many edits there are: ids by GlobalId and by type.

use crate::raw;
use ifcnext::FxMap;
use std::collections::BTreeSet;
use std::ops::Deref;

/// A GlobalId as the file has it.
pub(crate) type Guid = [u8; 22];

/// An entity of the overlay: upper-case type and parenthesised arguments.
#[derive(Clone, Debug)]
pub(crate) struct Stmt {
    pub(crate) ty: String,
    /// Bytes, not text: the file may hold strings that are not UTF-8.
    pub(crate) args: Vec<u8>,
}

impl Stmt {
    pub(crate) fn guid(&self) -> Option<Guid> {
        guid_key(&self.args)
    }
}

/// The GlobalId of raw arguments, as a key.
pub(crate) fn guid_key(args: &[u8]) -> Option<Guid> {
    raw::guid_of(args)?.try_into().ok()
}

/// Entities added or changed, by id (reads as the map it holds).
#[derive(Default)]
pub(crate) struct Statements {
    by_id: FxMap<u64, Stmt>,
    /// GlobalId → the ids that have it (more than one: a duplicate).
    guids: FxMap<Guid, Vec<u64>>,
    /// Type → ids.
    types: FxMap<String, BTreeSet<u64>>,
}

impl Deref for Statements {
    type Target = FxMap<u64, Stmt>;
    fn deref(&self) -> &Self::Target {
        &self.by_id
    }
}

impl Statements {
    pub(crate) fn insert(&mut self, id: u64, statement: Stmt) {
        self.remove(id);
        if let Some(guid) = statement.guid() {
            self.guids.entry(guid).or_default().push(id);
        }
        match self.types.get_mut(&statement.ty) {
            Some(ids) => {
                ids.insert(id);
            }
            None => {
                self.types.insert(statement.ty.clone(), BTreeSet::from([id]));
            }
        }
        self.by_id.insert(id, statement);
    }

    pub(crate) fn remove(&mut self, id: u64) {
        let Some(old) = self.by_id.remove(&id) else { return };
        if let Some(guid) = old.guid() {
            if let Some(ids) = self.guids.get_mut(&guid) {
                ids.retain(|&i| i != id);
                if ids.is_empty() {
                    self.guids.remove(&guid);
                }
            }
        }
        if let Some(ids) = self.types.get_mut(&old.ty) {
            ids.remove(&id);
            if ids.is_empty() {
                self.types.remove(&old.ty);
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        *self = Statements::default();
    }

    /// The first of the ids with this GlobalId.
    pub(crate) fn with_guid(&self, guid: &Guid) -> Option<u64> {
        self.guids.get(guid)?.iter().copied().min()
    }

    /// The ids of the upper-case type `ty` from `first` on, in order.
    pub(crate) fn of_type(&self, ty: &str, first: u64) -> impl Iterator<Item = u64> + '_ {
        self.types.get(ty).into_iter().flat_map(move |ids| ids.range(first..).copied())
    }

    /// Every GlobalId there is.
    pub(crate) fn guids(&self) -> impl Iterator<Item = Guid> + '_ {
        self.guids.keys().copied()
    }

    /// The types there are, sorted.
    pub(crate) fn types(&self) -> Vec<&String> {
        let mut types: Vec<&String> = self.types.keys().collect();
        types.sort_unstable();
        types
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statement(ty: &str, args: &str) -> Stmt {
        Stmt { ty: ty.into(), args: args.into() }
    }

    #[test]
    fn lookups_follow_every_change() {
        let (a, b) = ("2XiFkWFuXTUBRCLPUq1M3r", "2XiFkWFuXTUBRCLPUq1M3s");
        let key = |g: &str| -> Guid { g.as_bytes().try_into().unwrap() };
        let mut s = Statements::default();
        s.insert(9, statement("IFCWALL", &format!("('{a}',$)")));
        s.insert(4, statement("IFCWALL", &format!("('{a}',$)")));
        assert_eq!(s.with_guid(&key(a)), Some(4));
        s.insert(4, statement("IFCSLAB", &format!("('{b}',$)")));
        assert_eq!((s.with_guid(&key(a)), s.with_guid(&key(b))), (Some(9), Some(4)));
        assert_eq!(s.of_type("IFCWALL", 0).collect::<Vec<_>>(), [9]);
        assert_eq!(s.of_type("IFCWALL", 10).count(), 0);
        s.remove(9);
        assert_eq!((s.with_guid(&key(a)), s.len()), (None, 1));
        assert_eq!(s.types(), ["IFCSLAB"]);
    }
}
