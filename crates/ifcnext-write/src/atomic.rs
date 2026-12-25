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
//!
//! What is replaced is the file itself: a symbolic link stays one, and the file
//! it names is replaced. The new file has the permissions of the old one (also
//! while it is written, see [`create`]); a read-only file is refused.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// The file `target` names: where its symbolic links lead (also to a file that
/// does not exist yet), else `target` as it is.
pub fn real_path(target: &Path) -> PathBuf {
    let mut path = target.to_path_buf();
    // as many links as Linux follows; more are a loop
    for _ in 0..40 {
        let Ok(to) = std::fs::read_link(&path) else { return path };
        path = path.parent().unwrap_or(Path::new("")).join(to);
    }
    target.to_path_buf()
}

/// Create `tmp`, the temporary file of `target`: with the permissions of
/// `target` when that exists, so nobody reads the new file who may not read the old one.
pub fn create(tmp: &Path, target: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if let Ok(old) = std::fs::metadata(target) {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        // (writable by its owner in any case: it is about to be written)
        options.mode(old.permissions().mode() & 0o777 | 0o200);
    }
    #[cfg(not(unix))]
    let _ = target;
    options.open(tmp)
}

/// Give `new` the permissions of the file `old` it replaces, and its owner and
/// group where the system allows it.
pub fn keep_permissions(old: &Path, new: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    if let Ok(old) = std::fs::metadata(old) {
        use std::os::unix::fs::{chown, MetadataExt};
        let is = std::fs::metadata(new)?;
        if is.uid() != old.uid() {
            let _ = chown(new, Some(old.uid()), None);
        }
        if is.gid() != old.gid() {
            let _ = chown(new, None, Some(old.gid()));
        }
        std::fs::set_permissions(new, old.permissions())?;
    }
    #[cfg(not(unix))]
    let _ = (old, new);
    Ok(())
}

/// An error when `target` is a read-only file.
pub fn refuse_read_only(target: &Path) -> std::io::Result<()> {
    match std::fs::metadata(target) {
        Ok(m) if m.is_file() && m.permissions().readonly() => Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "the file is read-only")),
        _ => Ok(()),
    }
}

/// A temporary file name next to the file `target` names: `.<name>.<pid>.<n>.<nanos>.tmp`.
pub fn temp_path(target: &Path) -> PathBuf {
    let target = real_path(target);
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "out.ifc".into());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    target.with_file_name(format!(".{name}.{}.{n}.{nanos}.tmp", std::process::id()))
}

/// The key a path is locked under: the canonical parent folder plus the file name
/// (the file itself may not exist yet).
fn key(target: &Path) -> PathBuf {
    let target = real_path(target);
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

impl PathLock {
    /// Whether this lock is the lock of `target`.
    pub fn covers(&self, target: &Path) -> bool {
        self.key == key(target)
    }
}

/// Lock several paths at once (in a fixed order, so that two callers locking
/// the same paths cannot deadlock). A path given twice is locked once.
pub fn lock_all(targets: &[&Path]) -> Vec<PathLock> {
    let mut keys: Vec<(PathBuf, &Path)> = targets.iter().map(|t| (key(t), *t)).collect();
    keys.sort_by(|a, b| a.0.cmp(&b.0));
    keys.dedup_by(|a, b| a.0 == b.0);
    keys.into_iter().map(|(_, t)| lock(t)).collect()
}

/// A temporary file (see [`temp_path`]) that is removed when dropped, also
/// on errors and unwinding. Once committed it no longer exists, and dropping
/// the guard does nothing.
pub struct TempFile {
    path: PathBuf,
}

impl TempFile {
    /// A temporary name next to `target` (nothing is created yet).
    pub fn new(target: &Path) -> TempFile {
        TempFile { path: temp_path(target) }
    }
    /// Its path.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Sync `tmp` to disk and rename it over `target`, under `target`'s [`lock`].
/// `tmp` is removed when this fails.
pub fn commit(tmp: &Path, target: &Path) -> std::io::Result<()> {
    let _l = lock(target);
    persist(tmp, target, true)
}

/// As [`commit`], but an existing `target` is an error (`AlreadyExists`)
/// and is left alone: the file is created without replacing anything.
pub fn commit_new(tmp: &Path, target: &Path) -> std::io::Result<()> {
    let _l = lock(target);
    persist(tmp, target, false)
}

/// Sync `tmp` and move it to `target`; the caller holds `target`'s [`lock`].
/// With `overwrite`, an existing target is replaced atomically: the file a link
/// names, keeping its permissions; a read-only one is an error. Without it,
/// an existing target is an error (`AlreadyExists`): the file is hard-linked
/// into place, which fails when the target exists, even if another process
/// created it meanwhile (file systems without hard links fall back to a check
/// under the lock). `tmp` is gone afterwards, also when this fails.
pub fn persist(tmp: &Path, target: &Path, overwrite: bool) -> std::io::Result<()> {
    let res = (|| {
        std::fs::OpenOptions::new().write(true).open(tmp)?.sync_all()?;
        if overwrite {
            let target = real_path(target);
            refuse_read_only(&target)?;
            if target.exists() {
                keep_permissions(&target, tmp)?;
            }
            std::fs::rename(tmp, &target)?;
        } else {
            let exists = || std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} exists", target.display()));
            match std::fs::hard_link(tmp, target) {
                Ok(()) => {
                    let _ = std::fs::remove_file(tmp);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(exists()),
                Err(_) if std::fs::symlink_metadata(target).is_ok() => return Err(exists()),
                Err(_) => std::fs::rename(tmp, target)?,
            }
        }
        sync_dir(&real_path(target));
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

    /// A link stays a link, permissions stay, a read-only file is refused.
    #[cfg(unix)]
    #[test]
    fn replacing_keeps_links_and_permissions() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = std::env::temp_dir().join(format!("ifcnext_atomic_links_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("real")).unwrap();
        let (real, link, second) = (dir.join("real/m.ifc"), dir.join("link.ifc"), dir.join("second.ifc"));
        std::fs::write(&real, "old").unwrap();
        symlink("real/m.ifc", &link).unwrap();
        symlink("link.ifc", &second).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let replace = |target: &Path, text: &str| {
            let tmp = TempFile::new(target);
            std::io::Write::write_all(&mut create(tmp.path(), target).unwrap(), text.as_bytes()).unwrap();
            assert_eq!(mode(tmp.path()) & 0o077, mode(target) & 0o077, "while it is written");
            commit(tmp.path(), target)
        };
        std::fs::set_permissions(&real, PermissionsExt::from_mode(0o600)).unwrap();
        replace(&second, "new").unwrap();
        assert_eq!((std::fs::read_to_string(&real).unwrap().as_str(), mode(&real)), ("new", 0o600));
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink() && std::fs::symlink_metadata(&second).unwrap().is_symlink());
        assert!(lock(&second).covers(&real), "one file, one lock");
        std::fs::set_permissions(&real, PermissionsExt::from_mode(0o444)).unwrap();
        assert_eq!(replace(&link, "no").unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!((std::fs::read_to_string(&real).unwrap().as_str(), mode(&real)), ("new", 0o444));
        // a link to nothing yet is written through, but is not free for a new file
        let (ahead, to) = (dir.join("ahead.ifc"), dir.join("real/later.ifc"));
        symlink(&to, &ahead).unwrap();
        let tmp = TempFile::new(&ahead);
        create(tmp.path(), &ahead).unwrap();
        assert_eq!(commit_new(tmp.path(), &ahead).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        create(tmp.path(), &ahead).unwrap();
        commit(tmp.path(), &ahead).unwrap();
        assert!(to.is_file());
        assert_eq!(std::fs::read_dir(dir.join("real")).unwrap().count(), 2, "no temporary file is left");
        let _ = std::fs::remove_dir_all(&dir);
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
