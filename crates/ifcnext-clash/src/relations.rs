//! Elements the model relates: their clashes are meant.

use ifcnext::Model;
use std::collections::{HashMap, HashSet};

/// Pairs of `(model, STEP id)` that belong together.
pub(crate) type Related = HashSet<((usize, u64), (usize, u64))>;

/// Spatial structure types (IFC2X3 to IFC4X3): what is aggregated under them,
/// such as the rooms of a storey, is no assembly.
const SPATIAL_STRUCTURE: &[&str] = &[
    "IFCPROJECT",
    "IFCSITE",
    "IFCBUILDING",
    "IFCBUILDINGSTOREY",
    "IFCSPACE",
    "IFCSPATIALZONE",
    "IFCEXTERNALSPATIALELEMENT",
    "IFCFACILITY",
    "IFCFACILITYPART",
    "IFCFACILITYPARTCOMMON",
    "IFCBRIDGE",
    "IFCBRIDGEPART",
    "IFCROAD",
    "IFCROADPART",
    "IFCRAILWAY",
    "IFCRAILWAYPART",
    "IFCTUNNEL",
    "IFCTUNNELPART",
    "IFCMARINEFACILITY",
    "IFCMARINEPART",
];

/// Element pairs the model relates: fillings and their hosts, assemblies and their parts.
pub(crate) fn read_relations(model: &Model, mi: usize, related: &mut Related, parent: &mut HashMap<(usize, u64), u64>) {
    let refs = |e: &ifcnext::Entity, i: usize| -> Vec<u64> { e.args().ok().and_then(|a| a.get(i).map(|v| v.as_refs())).unwrap_or_default() };
    let one = |e: &ifcnext::Entity, i: usize| -> Option<u64> { e.args().ok()?.get(i)?.as_ref() };
    // opening -> host
    let mut host: HashMap<u64, u64> = HashMap::new();
    for e in model.by_type("IFCRELVOIDSELEMENT") {
        if let (Some(h), Some(o)) = (one(&e, 4), one(&e, 5)) {
            host.insert(o, h);
        }
    }
    for e in model.by_type("IFCRELFILLSELEMENT") {
        if let (Some(o), Some(f)) = (one(&e, 4), one(&e, 5)) {
            if let Some(&h) = host.get(&o) {
                related.insert(ordered_pair((mi, h), (mi, f)));
            }
        }
    }
    for ty in ["IFCRELAGGREGATES", "IFCRELNESTS"] {
        for e in model.by_type(ty) {
            if let Some(p) = one(&e, 4) {
                let assembly = !model.type_of(p).is_some_and(|t| SPATIAL_STRUCTURE.contains(&t));
                for c in refs(&e, 5) {
                    if assembly {
                        parent.insert((mi, c), p);
                    }
                    related.insert(ordered_pair((mi, p), (mi, c)));
                }
            }
        }
    }
}

pub(crate) fn ordered_pair<T: Ord>(a: T, b: T) -> (T, T) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}
