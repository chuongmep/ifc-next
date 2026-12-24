//! The module's allocator: the system one (dlmalloc) with two fixes for big
//! models.
//!
//! * **Growth.** dlmalloc asks the host for memory a few pages at a time and
//!   each `memory.grow` gets slower as memory gets bigger: meshing a 1 GB model
//!   was ~15x slower than native. Memory taken from the system is reserved
//!   geometrically instead (one block of live x 5/4, freed straight back into
//!   dlmalloc's pool, which wasm never shrinks).
//! * **Threads.** In the threaded build every malloc and free takes dlmalloc's
//!   lock; with 20 threads that was most of the time. Blocks up to
//!   [`MAX_SMALL`] bytes come from per-thread free lists by size class
//!   instead, refilled from (and spilled to) a shared pool [`BATCH`] blocks
//!   at a time, so a thread takes a lock once per [`BATCH`] allocations.
//!   Blocks are carved from [`SLAB`]-sized system blocks and stay in their
//!   class for the life of the module.
//! * **Memory that has just grown.** When one thread grows the shared memory,
//!   V8 (Chrome, Edge, Node.js) tells the others by interrupting them, at their
//!   next stack check. dlmalloc hands its lock on within a few instructions of
//!   growing, so the next thread could touch the new pages while it still
//!   checked its accesses against the old size: "memory access out of
//!   bounds", a dead thread, and a call that waited for it for ever (about one
//!   conversion in a hundred). [`SystemLock`] is taken around dlmalloc: whoever
//!   grew the memory keeps the lock for a millisecond more, so that nobody is
//!   given a block of the new pages before every running thread has passed a
//!   check; and whoever takes the lock first waits until it sees the memory as
//!   large as the last holder left it. Memory grows geometrically, a dozen
//!   times for a large model.

// natively only the tests use it
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Size classes (bytes), each a multiple of 16 so every block is 16-aligned.
const CLASSES: [usize; 14] = [16, 32, 48, 64, 96, 128, 192, 256, 384, 512, 768, 1024, 1536, 2048];
const N: usize = CLASSES.len();
/// Largest block served from the size classes; larger ones go to the system.
const MAX_SMALL: usize = 2048;
/// Alignment of every size-class block.
const ALIGN: usize = 16;
/// System block carved into size-class blocks.
const SLAB: usize = 256 << 10;
/// Blocks moved between a thread and the shared pool at once.
const BATCH: usize = 64;
/// A thread keeps at most this many free blocks per class before spilling a batch.
const LOCAL_MAX: usize = 2 * BATCH;
/// First system reserve; later ones are live memory x 5/4.
const MIN_RESERVE: usize = 64 << 20;
/// No reserve past this: near wasm32's 4 GB a spare block could be what makes a
/// later allocation fail.
const MAX_RESERVE: usize = 3 << 30;

fn class_of(size: usize) -> Option<usize> {
    if size > MAX_SMALL {
        return None;
    }
    CLASSES.iter().position(|&c| size <= c)
}

/// A free block's first word links to the next free block; a batch's first
/// block keeps the next batch in its second word.
unsafe fn next(p: *mut u8) -> *mut u8 {
    *(p as *mut *mut u8)
}
unsafe fn set_next(p: *mut u8, n: *mut u8) {
    *(p as *mut *mut u8) = n;
}
unsafe fn next_batch(p: *mut u8) -> *mut u8 {
    *(p as *mut *mut u8).add(1)
}
unsafe fn set_next_batch(p: *mut u8, n: *mut u8) {
    *(p as *mut *mut u8).add(1) = n;
}

/// Free blocks of one thread: a list per class and its length.
struct Local {
    head: [Cell<*mut u8>; N],
    len: [Cell<usize>; N],
}

thread_local! {
    // const and without Drop: no lazy set-up, so it is usable inside the allocator
    static LOCAL: Local = const { Local { head: [const { Cell::new(null_mut()) }; N], len: [const { Cell::new(0) }; N] } };
}

/// Batches of free blocks shared by the threads, per class, behind a spin lock.
struct Pool {
    lock: AtomicBool,
    batches: AtomicUsize, // *mut u8: first block of the first batch
}

impl Pool {
    const fn new() -> Pool {
        Pool { lock: AtomicBool::new(false), batches: AtomicUsize::new(0) }
    }
    fn with<R>(&self, f: impl FnOnce(&AtomicUsize) -> R) -> R {
        while self.lock.compare_exchange_weak(false, true, Acquire, Relaxed).is_err() {
            std::hint::spin_loop();
        }
        let r = f(&self.batches);
        self.lock.store(false, Release);
        r
    }
    fn push(&self, batch: *mut u8) {
        self.with(|b| unsafe {
            set_next_batch(batch, b.load(Relaxed) as *mut u8);
            b.store(batch as usize, Relaxed);
        });
    }
    fn pop(&self) -> *mut u8 {
        self.with(|b| unsafe {
            let top = b.load(Relaxed) as *mut u8;
            if !top.is_null() {
                b.store(next_batch(top) as usize, Relaxed);
            }
            top
        })
    }
}

/// The turn to use the system's allocator (see "Memory that has just grown"
/// in the module docs).
struct SystemLock {
    turn: Mutex<()>,
    /// Pages the memory had when the last turn ended.
    pages: AtomicUsize,
}

impl SystemLock {
    const fn new() -> SystemLock {
        SystemLock { turn: Mutex::new(()), pages: AtomicUsize::new(0) }
    }

    fn with<R>(&self, f: impl FnOnce() -> R) -> R {
        let _turn = self.turn.lock().unwrap_or_else(|e| e.into_inner());
        while memory_pages() < self.pages.load(Relaxed) {
            // a call out of the module: the engine handles what it has to tell this thread
            std::thread::yield_now();
        }
        let before = memory_pages();
        let r = f();
        let grown = memory_pages() - before;
        if grown > 0 {
            self.pages.store(before + grown, Relaxed);
            if cfg!(all(target_arch = "wasm32", target_feature = "atomics")) {
                // (page by page only where nothing could be reserved, near 4 GB: a shorter rest)
                let rest = Duration::from_micros(if grown >= 16 { 1000 } else { 100 });
                // not a sleep: on Windows the shortest one takes ten times as long
                let from = Instant::now();
                while from.elapsed() < rest {
                    std::hint::spin_loop();
                }
            }
        }
        r
    }
}

/// The size of the memory as this thread sees it, in pages.
fn memory_pages() -> usize {
    #[cfg(target_arch = "wasm32")]
    return core::arch::wasm32::memory_size::<0>();
    #[cfg(not(target_arch = "wasm32"))]
    0
}

/// See the module docs.
pub struct Alloc {
    system: SystemLock,
    pools: [Pool; N],
    /// Bytes taken from the system and not given back.
    live: AtomicUsize,
    reserve: AtomicUsize,
}

impl Alloc {
    pub const fn new() -> Alloc {
        Alloc { system: SystemLock::new(), pools: [const { Pool::new() }; N], live: AtomicUsize::new(0), reserve: AtomicUsize::new(0) }
    }

    /// Reserve for half as much again as is held now. Before work on every thread: memory
    /// that grows during it makes all of them wait.
    fn reserve_ahead(&self) {
        self.about_to_hold(self.live.load(Relaxed) / 5 * 6);
    }

    /// Before the system holds `live` bytes: reserve ahead geometrically.
    fn about_to_hold(&self, live: usize) {
        if live <= self.reserve.load(Relaxed) {
            return;
        }
        let want = (live + live / 4).clamp(MIN_RESERVE, MAX_RESERVE);
        if want <= live {
            return;
        }
        self.reserve.store(want, Relaxed);
        // best effort: if the block does not fit, allocations grow page by page
        if let Ok(l) = Layout::from_size_align(want - live, 16) {
            self.system.with(|| unsafe {
                let p = System.alloc(l);
                if !p.is_null() {
                    System.dealloc(p, l);
                }
            });
        }
    }

    unsafe fn system_alloc(&self, l: Layout, zeroed: bool) -> *mut u8 {
        self.about_to_hold(self.live.fetch_add(l.size(), Relaxed) + l.size());
        let p = self.system.with(|| if zeroed { System.alloc_zeroed(l) } else { System.alloc(l) });
        if p.is_null() {
            self.live.fetch_sub(l.size(), Relaxed);
        }
        p
    }

    /// A block of class `c`, refilling this thread's list when it is empty.
    unsafe fn small(&self, c: usize) -> *mut u8 {
        LOCAL.with(|l| {
            let mut h = l.head[c].get();
            if h.is_null() {
                let (list, n) = self.refill(c);
                h = list;
                l.len[c].set(n);
                if h.is_null() {
                    return null_mut();
                }
            }
            l.head[c].set(next(h));
            l.len[c].set(l.len[c].get() - 1);
            h
        })
    }

    /// A list of free blocks of class `c` and its length: a batch from the
    /// shared pool, or a new slab cut into blocks.
    unsafe fn refill(&self, c: usize) -> (*mut u8, usize) {
        let batch = self.pools[c].pop();
        if !batch.is_null() {
            return (batch, BATCH);
        }
        let size = CLASSES[c];
        let slab = self.system_alloc(Layout::from_size_align_unchecked(SLAB, ALIGN), false);
        if slab.is_null() {
            return (null_mut(), 0);
        }
        let n = SLAB / size;
        for i in 0..n {
            let p = slab.add(i * size);
            set_next(p, if i + 1 < n { slab.add((i + 1) * size) } else { null_mut() });
        }
        (slab, n)
    }

    /// Give a block of class `c` back to this thread's list, spilling a batch
    /// to the shared pool when the list is long.
    unsafe fn free_small(&self, p: *mut u8, c: usize) {
        LOCAL.with(|l| {
            set_next(p, l.head[c].get());
            l.head[c].set(p);
            let len = l.len[c].get() + 1;
            if len <= LOCAL_MAX {
                l.len[c].set(len);
                return;
            }
            // detach the first BATCH blocks as one batch
            let batch = l.head[c].get();
            let mut last = batch;
            for _ in 1..BATCH {
                last = next(last);
            }
            l.head[c].set(next(last));
            set_next(last, null_mut());
            l.len[c].set(len - BATCH);
            self.pools[c].push(batch);
        })
    }
}

impl Default for Alloc {
    fn default() -> Self {
        Alloc::new()
    }
}

unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        match class_of(l.size()) {
            Some(c) if l.align() <= ALIGN => self.small(c),
            _ => self.system_alloc(l, false),
        }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        match class_of(l.size()) {
            Some(c) if l.align() <= ALIGN => {
                let p = self.small(c);
                if !p.is_null() {
                    p.write_bytes(0, l.size());
                }
                p
            }
            _ => self.system_alloc(l, true),
        }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        match class_of(l.size()) {
            Some(c) if l.align() <= ALIGN => self.free_small(p, c),
            _ => {
                self.live.fetch_sub(l.size(), Relaxed);
                self.system.with(|| System.dealloc(p, l))
            }
        }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let small = |size: usize| class_of(size).filter(|_| l.align() <= ALIGN);
        match (small(l.size()), small(new)) {
            // still fits its block
            (Some(a), Some(b)) if a == b => p,
            // both from the system: let it resize in place if it can
            (None, None) => {
                if new > l.size() {
                    self.about_to_hold(self.live.fetch_add(new - l.size(), Relaxed) + new - l.size());
                } else {
                    self.live.fetch_sub(l.size() - new, Relaxed);
                }
                let q = self.system.with(|| System.realloc(p, l, new));
                if q.is_null() {
                    // the old block is kept, at its old size
                    if new > l.size() {
                        self.live.fetch_sub(new - l.size(), Relaxed);
                    } else {
                        self.live.fetch_add(l.size() - new, Relaxed);
                    }
                }
                q
            }
            _ => {
                let q = self.alloc(Layout::from_size_align_unchecked(new, l.align()));
                if !q.is_null() {
                    std::ptr::copy_nonoverlapping(p, q, l.size().min(new));
                    self.dealloc(p, l);
                }
                q
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static GLOBAL: Alloc = Alloc::new();

/// See [`Alloc::reserve_ahead`]; nothing where another allocator is used.
pub fn reserve_ahead() {
    #[cfg(target_arch = "wasm32")]
    GLOBAL.reserve_ahead();
}

#[cfg(test)]
mod tests {
    use super::*;

    static A: Alloc = Alloc::new();

    #[test]
    fn classes_cover_every_small_size() {
        for size in 1..=MAX_SMALL {
            let c = class_of(size).unwrap();
            assert!(CLASSES[c] >= size && (c == 0 || CLASSES[c - 1] < size));
        }
        assert_eq!(class_of(MAX_SMALL + 1), None);
    }

    /// Threads allocating, writing, freeing and handing blocks to each other:
    /// no block is ever given out twice while in use.
    #[test]
    fn threads_share_blocks_safely() {
        let handles: Vec<_> = (0..8)
            .map(|t| {
                std::thread::spawn(move || unsafe {
                    let mut held: Vec<(usize, Layout)> = Vec::new();
                    for i in 0..20_000usize {
                        let size = 1 + (i * 37 + t * 101) % (MAX_SMALL + 600);
                        let l = Layout::from_size_align(size, 8).unwrap();
                        let p = if i % 3 == 0 { A.alloc_zeroed(l) } else { A.alloc(l) };
                        assert!(!p.is_null() && (p as usize).is_multiple_of(8));
                        if i % 3 == 0 {
                            assert!((0..size).all(|k| *p.add(k) == 0));
                        }
                        p.write_bytes((t as u8) ^ (i as u8), size);
                        held.push((p as usize, l));
                        if held.len() > 300 {
                            for (q, l) in held.drain(..150) {
                                let q = q as *mut u8;
                                let first = *q;
                                assert!((0..l.size()).all(|k| *q.add(k) == first), "block overwritten while in use");
                                A.dealloc(q, l);
                            }
                        }
                    }
                    held
                })
            })
            .collect();
        // free every thread's leftovers on this thread (cross-thread frees)
        for h in handles {
            for (p, l) in h.join().unwrap() {
                unsafe { A.dealloc(p as *mut u8, l) };
            }
        }
    }

    #[test]
    fn realloc_keeps_contents() {
        unsafe {
            let l = Layout::from_size_align(10, 1).unwrap();
            let p = A.alloc(l);
            for k in 0..10 {
                *p.add(k) = k as u8;
            }
            let q = A.realloc(p, l, 5000);
            assert!((0..10).all(|k| *q.add(k) == k as u8));
            let r = A.realloc(q, Layout::from_size_align(5000, 1).unwrap(), 12);
            assert!((0..10).all(|k| *r.add(k) == k as u8));
            A.dealloc(r, Layout::from_size_align(12, 1).unwrap());
        }
    }

    #[test]
    fn a_failed_realloc_leaves_live_as_it_was() {
        let a = Alloc::new();
        unsafe {
            let l = Layout::from_size_align(1 << 20, 16).unwrap();
            let p = a.alloc(l);
            assert!(!p.is_null());
            let before = a.live.load(Relaxed);
            // more than any system can give (and not a valid layout size)
            let q = a.realloc(p, l, isize::MAX as usize - 15);
            assert!(q.is_null());
            assert_eq!(a.live.load(Relaxed), before);
            a.dealloc(p, l);
            assert_eq!(a.live.load(Relaxed), 0);
        }
    }
}
