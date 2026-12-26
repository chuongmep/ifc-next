//! `ifcnext` — a fast, schema-agnostic IFC toolkit in pure Rust.
//!
//! * [`Model`] indexes an ISO 10303-21 (STEP) file in parallel and decodes
//!   entity arguments lazily (zero-copy [`Value`]s borrowing the file buffer).
//! * [`geom`] turns IFC products into triangle meshes (extrusions, sweeps,
//!   breps, tessellations, CSG / booleans, openings, mapped items, styles).
//! * [`export`] writes OBJ, STL, GLB and JSON; [`meta`] extracts the spatial
//!   tree and property sets.
//!
//! The library works for IFC2X3, IFC4 and IFC4X3 alike: attribute positions
//! that matter are identical across these schemas, so no generated schema
//! code is required.

#![warn(missing_docs)]

mod attr;
pub mod cache;
pub mod common;
pub mod export;
pub mod geom;
pub mod georef;
pub mod math;
pub mod mesh;
pub mod query;
pub mod meta;
mod model;
mod pset;
mod step;
pub mod tess;
mod trace;
pub mod types;
pub mod units;

pub use model::{index_path_for, Entity, Indexer, Model, OpenOptions};
pub use step::{decode_string, parse_args, string_end, Header, Value, MAX_NESTING};

/// Library error: a message with enough context to locate the problem.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(e.to_string())
    }
}

/// Result with the crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// `return Err(Error(format!(...)))` — crate-internal.
macro_rules! bail {
    ($($t:tt)*) => { return Err($crate::Error(format!($($t)*))) };
}
pub(crate) use bail;

/// Minimal FxHash: much faster than SipHash for the small integer / short
/// byte-string keys used throughout the crate.
#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);

impl std::hash::Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut b = bytes;
        while b.len() >= 8 {
            self.add(u64::from_le_bytes(b[..8].try_into().unwrap()));
            b = &b[8..];
        }
        if !b.is_empty() {
            let mut w = [0u8; 8];
            w[..b.len()].copy_from_slice(b);
            self.add(u64::from_le_bytes(w));
        }
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i)
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(i as u64)
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64)
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}
impl FxHasher {
    #[inline]
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

/// `HashMap` using [`FxHasher`].
pub type FxMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<FxHasher>>;
/// `HashSet` using [`FxHasher`].
pub type FxSet<K> = std::collections::HashSet<K, std::hash::BuildHasherDefault<FxHasher>>;
