//! Clash detection for IFC models.
//!
//! A [`Test`] checks one set of elements (`a`) against another (`b`), in one
//! model or across several, the way Navisworks' Clash Detective does:
//!
//! * [`Kind::Hard`]: the elements' solids overlap by more than `tolerance`.
//! * [`Kind::Clearance`]: they come closer than `tolerance` (overlaps included).
//! * [`Kind::Duplicate`]: they have the same shape in the same place, within `tolerance`.
//!
//! Each side selects elements by model, type (with `*` wildcards) and the same
//! filters as `ifcnext elements -w` (`Pset_WallCommon.IsExternal=true`,
//! `storey=Level 1`, `name~duct`). [`Ignore`] rules drop the pairs a checker
//! does not want to see: same value of a field (same system, same storey,
//! same type), elements related in the model (a door and the wall it fills,
//! parts of one assembly), or elements from the same model.
//!
//! A tree of the boxes finds the elements near each other ([`bvh::BoxTree`]),
//! then comes an exact check on the triangles of each candidate pair through a [`bvh::Bvh`] per element, in parallel.
//! Coordinates are metres. Models that say where they are on the map
//! ([`MapPosition`](ifcnext::georef::MapPosition)) are compared there, see [`Coordinates`].

pub mod bvh;
mod cache;
pub mod geo;
mod narrow;
mod place;
mod relations;
mod report;
mod rules;
mod run;

pub use cache::{prepare, Cache, CACHE_TRIANGLES};
pub use place::Coordinates;
pub use report::{clash_key, Clash, Item, Report, TestResult};
pub use rules::{tests_from_json, Ignore, Kind, Selection, Test, DEFAULT_LIMIT, MAX_TESTS};
pub use run::{run, run_cached, run_cached_in, run_in};
