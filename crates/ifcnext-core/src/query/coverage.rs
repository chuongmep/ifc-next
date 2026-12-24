//! How complete the spatial data behind a storey or container filter is.

use super::index::{is_non_product, is_type_object, RecordBuilder, NeededFields};
use super::facts::Found;
use super::record::FieldValue;
use super::Query;
use crate::types::{is_opening, is_spatial};
use crate::{attr, FxMap, Model, Result};
use rayon::prelude::*;

impl Query {
    /// How complete the spatial data behind this query is, when a filter
    /// reads `storey` or `container` (`None` otherwise): the spaces and
    /// elements that pass the types and every other filter, and how many of those have no
    /// value for a spatial field the filters read (they can never match a
    /// storey or container filter, so a count leaves them out silently).
    pub fn spatial_coverage(&self, m: &Model) -> Result<Option<SpatialCoverage>> {
        let mut fields: Vec<String> = Vec::new();
        for f in &self.filters {
            let l = f.field.to_ascii_lowercase();
            if is_spatial_field(&l) && !fields.contains(&l) {
                fields.push(l);
            }
        }
        if fields.is_empty() {
            return Ok(None);
        }
        let mut q = self.clone();
        q.filters.retain(|f| !is_spatial_field(&f.field.to_ascii_lowercase()));
        q.coverage(m, fields).map(Some)
    }

    /// The spaces and elements this query matches (all its filters apply),
    /// and how many of them have no value for one of `fields` (`storey`,
    /// `container`; lower case). The limit is ignored.
    pub fn coverage(&self, m: &Model, fields: Vec<String>) -> Result<SpatialCoverage> {
        let mut q = self.clone();
        q.select = Some(fields.clone());
        q.limit = None;
        let storey = fields.iter().any(|f| f == "storey");
        let duplicate_storeys = if storey { duplicate_storey_names(m) } else { Vec::new() };
        if let Some(found) = Found::of(m, &q) {
            let (ids, unassigned) = found.located(&fields, is_located);
            let storey_mismatches = if storey { found.storey_mismatches(&ids) } else { Vec::new() };
            return Ok(SpatialCoverage { fields, candidates: ids.len(), unassigned, duplicate_storeys, storey_mismatches });
        }
        let found = q.digest(m, |(ids, unassigned): &mut (Vec<u64>, usize), r| {
            if !r.get("type").is_some_and(|t| is_located(&t.to_text())) {
                return;
            }
            ids.push(r.id);
            if fields.iter().any(|f| matches!(r.get(f), None | Some(FieldValue::Null))) {
                *unassigned += 1;
            }
        });
        let unassigned = found.iter().map(|(_, n)| n).sum();
        let ids: Vec<u64> = found.into_iter().flat_map(|(ids, _)| ids).collect();
        let candidates = ids.len();
        let storey_mismatches = if storey { storey_mismatches(m, &ids) } else { Vec::new() };
        Ok(SpatialCoverage { fields, candidates, unassigned, duplicate_storeys, storey_mismatches })
    }
}

/// The spatial fields of a record (lower case).
fn is_spatial_field(lower: &str) -> bool {
    matches!(lower, "storey" | "container")
}

/// Objects the spatial structure is expected to hold (upper-case type):
/// spaces and elements. Not the project, sites, buildings, storeys and the
/// like (they *are* the structure), type objects, processes, groups and other
/// non-products, nor openings, which IFC attaches to their element with
/// `IfcRelVoidsElement` instead of containing them.
fn is_located(upper: &str) -> bool {
    upper == "IFCSPACE"
        || !(is_spatial(upper) || is_type_object(upper) || is_non_product(upper) || is_opening(upper))
}

/// See [`Query::spatial_coverage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpatialCoverage {
    /// The spatial fields the filters read (`storey`, `container`).
    pub fields: Vec<String>,
    /// Objects passing the types and the non-spatial filters that the
    /// spatial structure is expected to hold: spaces and elements (not the
    /// structure itself, type objects, groups, processes or openings).
    pub candidates: usize,
    /// Those of `candidates` with no value for one of `fields`: no
    /// containment / decomposition path to a (named) storey or container.
    pub unassigned: usize,
    /// Storey names shared by several `IfcBuildingStorey`s (compared as the
    /// filters compare them, ignoring case), with how many share each; a
    /// `storey=` filter matches all of them together. `""` counts the unnamed
    /// storeys (see [`duplicate_storey_names`]).
    pub duplicate_storeys: Vec<(String, usize)>,
    /// Candidates that fill an opening (doors, windows, ...) and are not on
    /// the storey of the element the opening is in: on another storey, or
    /// on none while their host is on one (see [`storey_mismatches`]). Only
    /// when the filters read `storey`.
    pub storey_mismatches: Vec<StoreyMismatch>,
}

/// An element that fills an opening (`IfcRelFillsElement`) in a host
/// (`IfcRelVoidsElement`) on another storey than its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreyMismatch {
    /// The filling element (door, window, ...).
    pub id: u64,
    /// Its name.
    pub name: Option<String>,
    /// Its storey's name (`None`: on no storey; `""`: an unnamed one).
    pub storey: Option<String>,
    /// The element the opening is in (wall, slab, ...).
    pub host: u64,
    /// The host's name.
    pub host_name: Option<String>,
    /// The host's storey's name (`""`: unnamed).
    pub host_storey: String,
}

/// `child -> parent` of a relationship whose two sides are single
/// references at attributes 4 (parent) and 5 (child).
fn one_to_one(m: &Model, ty: &str) -> FxMap<u64, u64> {
    m.by_type(ty)
        .filter_map(|e| {
            let a = e.args().ok()?;
            Some((a.get(5)?.as_ref()?, a.get(4)?.as_ref()?))
        })
        .collect()
}

/// Of `ids`, the elements that fill an opening in a host that is on a
/// storey, while they are on another storey or on none. Storeys are
/// compared as objects, so two storeys sharing a name still differ. In id
/// order.
pub fn storey_mismatches(m: &Model, ids: &[u64]) -> Vec<StoreyMismatch> {
    // IfcRelFillsElement: RelatingOpeningElement (4), RelatedBuildingElement (5);
    // IfcRelVoidsElement: RelatingBuildingElement (4), RelatedOpeningElement (5)
    let fills = one_to_one(m, "IFCRELFILLSELEMENT");
    if fills.is_empty() {
        return Vec::new();
    }
    let voids = one_to_one(m, "IFCRELVOIDSELEMENT");
    let ix = RecordBuilder::new(m, NeededFields { spatial: true, ..NeededFields::default() });
    let mut out: Vec<StoreyMismatch> = ids
        .par_iter()
        .filter_map(|&id| {
            let host = *voids.get(fills.get(&id)?)?;
            let host_storey = ix.spatial(host).1?;
            let storey = ix.spatial(id).1;
            (storey != Some(host_storey)).then(|| StoreyMismatch {
                id,
                name: ix.name_of(id),
                storey: storey.map(|s| ix.name_of(s).unwrap_or_default()),
                host,
                host_name: ix.name_of(host),
                host_storey: ix.name_of(host_storey).unwrap_or_default(),
            })
        })
        .collect();
    out.sort_by_key(|h| h.id);
    out
}

/// Names (ignoring case) that more than one `IfcBuildingStorey` carries,
/// with how many, and `""` with the number of unnamed storeys (even one:
/// elements on it have no storey value). Sorted by name.
pub fn duplicate_storey_names(m: &Model) -> Vec<(String, usize)> {
    let mut by: FxMap<String, (String, usize)> = FxMap::default();
    for e in m.by_type("IFCBUILDINGSTOREY") {
        let name = e.args().ok().and_then(|a| attr::text(&a, attr::NAME)).unwrap_or_default();
        by.entry(name.to_lowercase()).or_insert_with(|| (name, 0)).1 += 1;
    }
    let mut out: Vec<(String, usize)> = by.into_values().filter(|x| x.1 > 1 || x.0.is_empty()).collect();
    out.sort();
    out
}
