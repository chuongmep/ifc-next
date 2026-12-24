//! Makes the [table](super::facts) of a file when nobody waits for it: a
//! query that finds none answers from the model, and the table is for the next.

use super::facts::Facts;
use crate::cache::{self, Cache};
use crate::model::Origin;
use crate::Model;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering::SeqCst};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// How far the table of a model is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Step {
    NotAsked,
    Making,
    Made,
    Failed,
}

/// [`Step`], shared with the thread at work.
#[derive(Clone, Default)]
pub(super) struct Progress(Arc<AtomicU8>);

impl Progress {
    pub(super) fn is(&self, step: Step) -> bool {
        self.0.load(SeqCst) == step as u8
    }
    pub(super) fn set(&self, step: Step) {
        self.0.store(step as u8, SeqCst);
    }
    /// Whether it had not been asked for: it is now.
    fn ask(&self) -> bool {
        self.0.compare_exchange(Step::NotAsked as u8, Step::Making as u8, SeqCst, SeqCst).is_ok()
    }
}

/// The files whose tables this process leaves to another one, if it does.
static LEFT: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);
/// Another process that began this long ago may have been stopped.
const AT_WORK: Duration = Duration::from_secs(60);

/// See [`cache::set_table_memory`].
static MEMORY: AtomicU64 = AtomicU64::new(u64::MAX);

pub(crate) fn set_memory(bytes: u64) {
    MEMORY.store(bytes, SeqCst);
}

/// Whether the table of a file of `len` bytes may be made: it takes a little
/// over twice as much memory (measured: 582 MB, 1,260 MB).
fn is_small_enough(len: u64) -> bool {
    len <= cache::MAX_TABLE_FILE && len.saturating_mul(5) / 2 <= MEMORY.load(SeqCst)
}

fn left<T>(f: impl FnOnce(&mut Option<Vec<PathBuf>>) -> T) -> T {
    f(&mut LEFT.lock().unwrap_or_else(PoisonError::into_inner))
}

/// See [`cache::leave_tables`].
pub(crate) fn leave() {
    left(|l| {
        l.get_or_insert_default();
    });
}

/// See [`cache::left_tables`].
pub(crate) fn take_left() -> Vec<PathBuf> {
    left(|l| l.as_mut().map(std::mem::take)).unwrap_or_default()
}

/// Have the table for `origin` made, once: on a thread of its own, or by
/// whoever takes what is left.
pub(super) fn ask(origin: &Origin, progress: &Progress) {
    if !is_small_enough(origin.stamp.len) || !progress.ask() {
        return;
    }
    let is_left = left(|l| {
        let Some(l) = l else { return false };
        if !l.contains(&origin.path) {
            l.push(origin.path.clone());
        }
        true
    });
    if is_left {
        return;
    }
    let (origin, state) = (origin.clone(), progress.clone());
    let started = std::thread::Builder::new().name("ifcnext-table".into()).spawn(move || {
        // one at a time: each needs as much memory as its file
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let made = std::panic::catch_unwind(|| on_half_the_cores(|| make(&origin))).unwrap_or(false);
        state.set(if made { Step::Made } else { Step::Failed });
    });
    if started.is_err() {
        progress.set(Step::Failed);
    }
}

/// Queries that come meanwhile keep the other half.
fn on_half_the_cores<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    match rayon::ThreadPoolBuilder::new().num_threads((rayon::current_num_threads() / 2).max(1)).build() {
        Ok(pool) => pool.install(f),
        Err(_) => f(),
    }
}

/// Whether the table for `origin` is there, made now if need be.
fn make(origin: &Origin) -> bool {
    let table = origin.cache.table_path(&origin.path);
    if Facts::open(&table, &origin.stamp).is_some() {
        return true;
    }
    match Model::open_apart(&origin.path, &origin.cache) {
        Ok(m) => m.origin().is_some_and(|now| now.stamp == origin.stamp && super::facts_make::make(&m, now, &table)),
        Err(_) => false,
    }
}

/// See [`cache::make_table`].
pub(crate) fn make_for(file: &Path, in_background: bool) -> bool {
    let Some(cache) = Cache::for_indexes().filter(Cache::is_private) else { return false };
    let Ok(stamp) = std::fs::File::open(file).and_then(|f| crate::model::Stamp::of(&f)) else { return false };
    if stamp.len < cache::MIN_FILE || !is_small_enough(stamp.len) || (in_background && is_at_work(&cache.table_path(file))) {
        return false;
    }
    let origin = Origin { path: PathBuf::from(cache::full_path(file)), stamp, cache };
    if in_background {
        on_half_the_cores(|| make(&origin))
    } else {
        make(&origin)
    }
}

/// Whether another process is writing `table`: its unfinished file is there.
fn is_at_work(table: &Path) -> bool {
    let (Some(folder), Some(name)) = (table.parent(), table.file_name().and_then(|n| n.to_str())) else { return false };
    let unfinished = |e: &std::fs::DirEntry| e.file_name().to_str().and_then(|n| n.strip_prefix(name)).is_some_and(|rest| rest.starts_with('.') && rest.ends_with(".tmp"));
    let recent = |e: &std::fs::DirEntry| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() < AT_WORK);
    std::fs::read_dir(folder).is_ok_and(|files| files.flatten().any(|e| unfinished(&e) && recent(&e)))
}
