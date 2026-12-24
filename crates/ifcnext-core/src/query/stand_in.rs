//! IFC4 classes in IFC2X3 models. IFC2X3 has no `IfcDuctSegment`, `IfcPipeSegment`,
//! `IfcAirTerminal`, ...: such an element is a generic occurrence (`IfcFlowSegment`,
//! `IfcFlowTerminal`, ...) whose type object tells what it is (`IfcDuctSegmentType`).
//! A query that names the IFC4 class selects those occurrences too
//! ([`crate::types::IFC2X3_STAND_INS`]), as an IDS does.

use super::filter::wildcard;
use super::index::rel_pairs;
use crate::types::IFC2X3_STAND_INS;
use crate::{attr, FxMap, Model};

/// The occurrences of an IFC2X3 model that stand for IFC4 classes a query names.
#[derive(Clone, Debug, Default)]
pub struct StandIns {
    /// Occurrence id → the row of [`IFC2X3_STAND_INS`] it was selected for.
    of: FxMap<u64, usize>,
}

impl StandIns {
    /// The stand-ins in `m` for the IFC4 classes that `patterns` (type globs,
    /// any case) match. Empty unless `m` is an IFC2X3 model.
    pub fn find(m: &Model, patterns: &[String]) -> StandIns {
        let mut out = StandIns::default();
        if patterns.is_empty() || !m.schema().to_ascii_uppercase().starts_with("IFC2X3") {
            return out;
        }
        let pats: Vec<String> = patterns.iter().map(|p| p.trim().to_ascii_uppercase()).collect();
        // the rows asked for whose occurrence class the model has
        let rows: Vec<usize> = (0..IFC2X3_STAND_INS.len()).filter(|&i| pats.iter().any(|p| wildcard(IFC2X3_STAND_INS[i].0, p)) && m.count_of(IFC2X3_STAND_INS[i].1) > 0).collect();
        if rows.is_empty() {
            return out;
        }
        for (object, ty) in rel_pairs(m, attr::DEFINES_BY_TYPE) {
            let (Some(o), Some(t)) = (m.type_of(object), m.type_of(ty)) else { continue };
            if let Some(&row) = rows.iter().find(|&&i| IFC2X3_STAND_INS[i].1 == o && IFC2X3_STAND_INS[i].2 == t) {
                out.of.insert(object, row);
            }
        }
        out
    }

    /// The IFC4 class (upper case) that `id` was selected for.
    pub fn class_of(&self, id: u64) -> Option<&'static str> {
        self.of.get(&id).map(|&i| IFC2X3_STAND_INS[i].0)
    }

    /// The ids of the stand-ins, in no particular order.
    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.of.keys().copied()
    }

    /// Number of stand-ins.
    pub fn len(&self) -> usize {
        self.of.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.of.is_empty()
    }

    /// Keep only the stand-ins that `keep` accepts.
    pub fn retain(&mut self, mut keep: impl FnMut(u64) -> bool) {
        self.of.retain(|&id, _| keep(id));
    }

    /// `(IFC4 class, IFC2X3 occurrence, IFC2X3 type, count)` per class found,
    /// in the order of [`IFC2X3_STAND_INS`].
    pub fn summary(&self) -> Vec<(&'static str, &'static str, &'static str, usize)> {
        let mut n = vec![0usize; IFC2X3_STAND_INS.len()];
        for &i in self.of.values() {
            n[i] += 1;
        }
        n.iter().enumerate().filter(|x| *x.1 > 0).map(|(i, &c)| (IFC2X3_STAND_INS[i].0, IFC2X3_STAND_INS[i].1, IFC2X3_STAND_INS[i].2, c)).collect()
    }

    /// One sentence per class found, for the warnings of a reply: the
    /// records of the stand-ins carry the IFC2X3 class in `type`.
    pub fn notes(&self) -> Vec<String> {
        self.summary()
            .into_iter()
            .map(|(class, occ, ty, n)| {
                let what = if n == 1 { "1 element".to_string() } else { format!("{n} elements") };
                format!("IFC2X3 has no {class}: {what} of class {occ} typed by {ty} stand for it (their type field says {occ}, as in the file)")
            })
            .collect()
    }
}
