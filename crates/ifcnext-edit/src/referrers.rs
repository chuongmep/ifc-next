//! What refers to an object, a shape, its representations, a placement or a
//! property set: an index
//! that makes a delete cost what it touches, not a pass over the file.

use crate::edits::{is_object_placement, may_refer_to_objects};
use crate::statements::Stmt;
use crate::{raw, Editor};
use ifcnext::common::is_product_shape;
use ifcnext::FxMap;
use ifcnext_write::schema;
use rayon::prelude::*;
use std::collections::HashSet;

/// Target → the entities that refer to it, or did: edits only ever add to
/// the index, so whoever reads it looks at the entity as it is now.
pub(crate) struct Referrers {
    /// (target, referrer) of the file when the index was built, sorted.
    built: Vec<(u64, u64)>,
    added: FxMap<u64, Vec<u64>>,
}

/// Whether the index follows the references of entities of type `ty`.
/// Geometry, properties and materials, most of a file, never point at an object.
fn followed(ty: &str) -> bool {
    ty.starts_with("IFCREL") || names_representations(ty) || schema::is_type_name(ty) || is_object_placement(ty) || may_refer_to_objects(ty)
}

/// Whether entities of type `ty` hold shape representations. Those that are not
/// here (maps, aspects, layers) [`may_refer_to_objects`] has.
fn names_representations(ty: &str) -> bool {
    is_product_shape(ty) || ty == "IFCMATERIALDEFINITIONREPRESENTATION"
}

fn references(args: &[u8]) -> Vec<u64> {
    let mut refs = vec![];
    raw::each_reference(args, |r| refs.push(r));
    refs.sort_unstable();
    refs.dedup();
    refs
}

impl Editor {
    /// Build the index, unless it is there.
    pub(crate) fn index_referrers(&mut self) {
        if self.referrers.is_some() {
            return;
        }
        // nearly everything points at an owner history, which nobody asks about
        let owners: HashSet<u64> = self.ids_of("IFCOWNERHISTORY").into_iter().collect();
        let ids: Vec<u64> = self.type_names().into_iter().filter(|t| followed(t)).flat_map(|t| self.ids_of(&t)).collect();
        let mut built: Vec<(u64, u64)> = ids
            .par_iter()
            .flat_map_iter(|&id| self.type_and_args(id).map(|(_, args)| references(args)).unwrap_or_default().into_iter().map(move |target| (target, id)))
            .filter(|(target, _)| !owners.contains(target))
            .collect();
        built.par_sort_unstable();
        self.referrers = Some(Referrers { built, added: FxMap::default() });
    }

    /// `#id` is about to become `new`: add the references it gains.
    pub(crate) fn note_references(&mut self, id: u64, new: &Stmt) {
        if self.referrers.is_none() || !followed(&new.ty) {
            return;
        }
        let before = self.type_and_args(id).filter(|(ty, _)| followed(ty)).map(|(_, args)| references(args)).unwrap_or_default();
        let gained: Vec<u64> = references(&new.args).into_iter().filter(|r| before.binary_search(r).is_err() && self.type_of(*r) != Some("IFCOWNERHISTORY")).collect();
        let Some(index) = self.referrers.as_mut() else { return };
        for target in gained {
            index.added.entry(target).or_default().push(id);
        }
    }

    /// The entities that may refer to one of `targets` (some no longer do),
    /// in id order. Needs [`Editor::index_referrers`].
    pub(crate) fn maybe_referring(&self, targets: &HashSet<u64>) -> Vec<u64> {
        let index = self.referrers.as_ref().expect("index_referrers comes first");
        let mut ids: Vec<u64> = vec![];
        for &target in targets {
            let start = index.built.partition_point(|&(t, _)| t < target);
            ids.extend(index.built[start..].iter().take_while(|&&(t, _)| t == target).map(|&(_, id)| id));
            ids.extend(index.added.get(&target).into_iter().flatten());
        }
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|&id| self.contains(id));
        ids
    }
}
