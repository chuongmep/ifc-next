//! Storage of the index: packed (offset, type) slots addressed by `#id`, and
//! the entities of each type, owned or inside a mapped index file.

use memmap2::Mmap;
use std::sync::Arc;

const TY_BITS: u32 = 24;
pub(super) const TY_MASK: u64 = (1 << TY_BITS) - 1;
pub(super) const MAX_OFFSET: u64 = 1 << (64 - TY_BITS);
pub(super) const EMPTY: u64 = u64::MAX;
/// Dense id tables may waste at most this many empty slots beyond 4x the
/// entity count before the index switches to a sorted sparse table.
pub(super) const DENSE_SLACK: u64 = 16 << 20;

#[inline]
pub(super) fn pack(offset: usize, ty: u32) -> u64 {
    ((offset as u64) << TY_BITS) | ty as u64
}
#[inline]
pub(super) fn unpack(p: u64) -> (usize, u32) {
    ((p >> TY_BITS) as usize, (p & TY_MASK) as u32)
}

/// Bytes of the IFC file: owned or memory-mapped.
pub(super) enum Buf {
    Owned(Vec<u8>),
    Mapped(Mmap),
}

impl std::ops::Deref for Buf {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Buf::Owned(v) => v,
            Buf::Mapped(m) => m,
        }
    }
}

/// A slice of plain integers, owned or living inside a mapped index file.
pub(crate) enum Store<T> {
    Vec(Vec<T>),
    Map { map: Arc<Mmap>, at: usize, len: usize },
}

impl<T: Copy> std::ops::Deref for Store<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match self {
            Store::Vec(v) => v,
            // SAFETY: `at` is 8-byte aligned inside a page-aligned mapping,
            // bounds were checked when the index was opened, and T is u8/u32/u64.
            Store::Map { map, at, len } => unsafe { std::slice::from_raw_parts(map.as_ptr().add(*at) as *const T, *len) },
        }
    }
}

/// `#id` → packed (offset, type).
pub(super) enum Table {
    /// `slots[id - base]`, `EMPTY` for missing ids.
    Dense { base: u64, slots: Store<u64> },
    /// Sorted ids with parallel slots.
    Sparse { ids: Store<u64>, slots: Store<u64> },
}

impl Table {
    pub(super) fn len(&self) -> usize {
        match self {
            Table::Dense { slots, .. } | Table::Sparse { slots, .. } => slots.len(),
        }
    }
    #[inline]
    pub(super) fn at(&self, pos: usize) -> Option<(u64, u64)> {
        match self {
            Table::Dense { base, slots } => {
                let p = *slots.get(pos)?;
                (p != EMPTY).then_some((base + pos as u64, p))
            }
            Table::Sparse { ids, slots } => Some((*ids.get(pos)?, *slots.get(pos)?)),
        }
    }
    #[inline]
    pub(super) fn find(&self, id: u64) -> Option<u64> {
        match self {
            Table::Dense { base, slots } => {
                let p = *slots.get(usize::try_from(id.checked_sub(*base)?).ok()?)?;
                (p != EMPTY).then_some(p)
            }
            Table::Sparse { ids, slots } => ids.binary_search(&id).ok().map(|i| slots[i]),
        }
    }
}

/// Positions in the table grouped by type (CSR layout).
pub(super) enum Positions {
    U32(Store<u32>),
    U64(Store<u64>),
}

impl Positions {
    #[inline]
    pub(super) fn get(&self, i: usize) -> usize {
        match self {
            Positions::U32(s) => s.get(i).map_or(usize::MAX, |&p| p as usize),
            Positions::U64(s) => s.get(i).map_or(usize::MAX, |&p| p as usize),
        }
    }
}
