//! Atomic file replacement shared by every writer of IFC files (the `create`
//! operation, writer objects, the editor's `save`, uploads):
//!
//! 1. write to a [`temp_path`] next to the target, unique per process,
//!    call and time, so concurrent writers never share a temporary file;
//! 2. [`commit`] it: sync the data to disk, then rename it over the target
//!    while holding the target's [`lock`], so two saves of the same path in
//!    one process (the HTTP server, the MCP server) are serialised.
//!
//! A reader therefore sees the old file or the complete new one, never a mix.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A temporary file name next to `target`: `.<name>.<pid>.<n>.<nanos>.tmp`.
pub fn temp_path(target: &Path) -> PathBuf {
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "out.ifc".into());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    target.with_file_name(format!(".{name}.{}.{n}.{nanos}.tmp", std::process::id()))
}

/// The key a path is locked under: the canonical parent folder plus the file name
/// (the file itself may not exist yet).
fn key(target: &Path) -> PathBuf {
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    let name = target.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    parent.join(name)
}

/// Exclusive access to a path within this process, until dropped.
pub struct PathLock {
    key: PathBuf,
}

fn busy() -> &'static (Mutex<HashSet<PathBuf>>, Condvar) {
    static BUSY: OnceLock<(Mutex<HashSet<PathBuf>>, Condvar)> = OnceLock::new();
    BUSY.get_or_init(Default::default)
}

/// Lock `target` (see [`PathLock`]); waits while another thread holds it.
pub fn lock(target: &Path) -> PathLock {
    let key = key(target);
    let (set, cv) = busy();
    let mut g = set.lock().unwrap_or_else(|e| e.into_inner());
    while g.contains(&key) {
        g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
    }
    g.insert(key.clone());
    PathLock { key }
}

impl Drop for PathLock {
    fn drop(&mut self) {
        let (set, cv) = busy();
        set.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
        cv.notify_all();
    }
}

/// Sync `tmp` to disk and rename it over `target`, under `target`'s [`lock`].
/// `tmp` is removed when this fails.
pub fn commit(tmp: &Path, target: &Path) -> std::io::Result<()> {
    let res = (|| {
        std::fs::OpenOptions::new().write(true).open(tmp)?.sync_all()?;
        let _l = lock(target);
        std::fs::rename(tmp, target)?;
        sync_dir(target);
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    res
}

/// Make the rename durable (POSIX: sync the folder; Windows has no equivalent).
fn sync_dir(target: &Path) {
    #[cfg(unix)]
    if let Some(p) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        if let Ok(d) = std::fs::File::open(p) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = target;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_names_are_unique() {
        let t = Path::new("dir/a.ifc");
        let names: std::collections::HashSet<PathBuf> = (0..1000).map(|_| temp_path(t)).collect();
        assert_eq!(names.len(), 1000);
        assert!(temp_path(t).starts_with("dir"));
    }

    #[test]
    fn concurrent_commits_to_one_path() {
        let dir = std::env::temp_dir().join(format!("ifcnext_atomic_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("same.ifc");
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let target = target.clone();
                std::thread::spawn(move || {
                    for j in 0..20 {
                        let tmp = temp_path(&target);
                        let body = format!("{i}-{j}-").repeat(10_000);
                        std::fs::write(&tmp, &body).unwrap();
                        commit(&tmp, &target).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        // the survivor is one whole file, and no temporary file is left
        let s = std::fs::read_to_string(&target).unwrap();
        let first = &s[..s.find('-').unwrap() + 1];
        let rest = &s[first.len()..];
        let unit = &rest[..rest.find('-').unwrap() + 1];
        assert_eq!(s, format!("{first}{unit}").repeat(10_000));
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
        assert!(left.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
