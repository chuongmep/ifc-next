//! The cache: a folder of the user's own, kept small by itself.
//!
//! [`Model::open`](crate::Model::open) saves the index of a large file here
//! (`index/`) the first time and maps it the next time. `ifcnext serve` keeps
//! the models it unpacked or fetched here (`ID.ifc`). All of it can be made
//! again, so it gives way to the user's files: how much it may hold follows
//! the free space of its disk (see [`budget`]), and what is over that goes,
//! the entries nobody can use first, then the longest unused.
//!
//! | Variable | |
//! |---|---|
//! | `IFCNEXT_CACHE_DIR` | another folder (a team may share one) |
//! | `IFCNEXT_CACHE_MAX_MB` | the most it may hold (`0`: what the disk allows) |
//! | `IFCNEXT_INDEX` | `off`: no index is saved in the cache or read from it |

use crate::model::{read_source, SourceState};
use crate::query::{facts, facts_later};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const GB: u64 = 1 << 30;
/// Files smaller than this are scanned as fast as a cache is found.
pub(crate) const MIN_FILE: u64 = 8 << 20;
/// Making the table of a file takes about twice its size in memory: not of larger ones.
pub(crate) const MAX_TABLE_FILE: u64 = 2 << 30;
/// The most the cache holds when nobody says otherwise, however large the disk.
const MOST: u64 = 10 * GB;
/// …and when the free space cannot be told.
const MOST_UNKNOWN: u64 = GB;
/// An entry nobody used for this long goes.
const UNUSED: Duration = Duration::from_secs(90 * 24 * 3600);
/// A use is noted, and the disk looked at, at most this often per entry.
const NOTED: Duration = Duration::from_secs(3600);
/// What a writer left behind when it was stopped, after this long.
const LEFTOVER: Duration = Duration::from_secs(3600);
/// Saved indexes: `index/0123456789abcdef.idx`.
const INDEXES: &str = "index";
const ENDING: &str = "idx";
/// Tables of the objects of a file, next to its index.
const TABLE: &str = "tab";
/// Which objects of a file have a line that cannot be read: a part of its
/// index, which it comes and goes with.
const LINES: &str = "lines";
/// Folders for files that are being written or used, and have no other name.
const PASSING: [&str; 2] = ["tmp", "open"];

/// Free and total bytes of a disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disk {
    /// Bytes this user may still write.
    pub free: u64,
    /// Size of the disk.
    pub total: u64,
}

/// A text that names this version of the file at `path`: another one as soon
/// as the file is changed or replaced, also by one of the same size and date
/// (on file systems that record changes themselves: NTFS, ext4, APFS, ...).
/// Nothing of the file is read.
pub fn file_version(path: &Path) -> std::io::Result<String> {
    crate::model::version_of(path)
}

/// The saved index `file` would be opened with, if there is one (it may be
/// out of date): in the cache, or next to the file.
pub fn saved_index(file: &Path) -> Option<PathBuf> {
    let cached = Cache::for_indexes().map(|c| c.entry_path(file));
    cached.into_iter().chain([crate::index_path_for(file)]).find(|p| p.is_file())
}

/// Make the table that `elements`, `count` and `group` answer from for `file`
/// now, unless it is there: whether it is. Without this the first query of a
/// model has it made while the program goes on. Files of less than 8 MB or more
/// than 2 GB have none. With `in_background` half of the cores are used, and nothing is done
/// when another process is at it.
pub fn make_table(file: &Path, in_background: bool) -> bool {
    facts_later::make_for(file, in_background)
}

/// For a program that keeps `model` open for many queries, such as a server:
/// have its table made now, while the program goes on, and not only when the
/// first query comes.
pub fn prepare_table(model: &crate::Model) {
    facts::prepare(model);
}

/// The memory making a table may take, in bytes: files that need more get none.
pub fn set_table_memory(bytes: u64) {
    facts_later::set_memory(bytes);
}

/// For a program that ends after its first query: from now on no table is made
/// in this process. [`left_tables`] names the files that want one, for
/// [`make_table`] in another.
pub fn leave_tables() {
    facts_later::leave();
}

/// The files whose tables were left since [`leave_tables`] (or the last call).
pub fn left_tables() -> Vec<PathBuf> {
    facts_later::take_left()
}

/// How much the cache may hold: at most a tenth of what the disk has left
/// (the cache itself counted as free) and 10 GB, or `most` when given; and
/// never so much that less than 2 % of the disk (5 GB on a large one) stays
/// free. As the disk fills up it goes down to nothing.
pub fn budget(disk: Option<Disk>, used: u64, most: Option<u64>) -> u64 {
    let Some(disk) = disk else { return most.unwrap_or(MOST_UNKNOWN) };
    let available = disk.free.saturating_add(used);
    let reserve = (disk.total / 50).min(5 * GB);
    most.unwrap_or(MOST.min(available / 10)).min(available.saturating_sub(reserve))
}

/// Whether a file of the cache can still be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Its file is there and unchanged.
    Good,
    /// Its file was deleted or moved.
    SourceGone,
    /// Its file changed since.
    SourceChanged,
    /// Written by another version of ifcnext.
    OldVersion,
    /// Its contents are not what was written.
    Damaged,
    /// The unfinished file of a writer that was stopped.
    Leftover,
}

impl State {
    /// A word for reports.
    pub const fn as_str(self) -> &'static str {
        match self {
            State::Good => "good",
            State::SourceGone => "file gone",
            State::SourceChanged => "file changed",
            State::OldVersion => "old version",
            State::Damaged => "damaged",
            State::Leftover => "leftover",
        }
    }
}

/// What a file of the cache is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The saved index of a file.
    Index,
    /// The objects of a file and their properties as a table, for queries.
    Table,
    /// A model a server unpacked or fetched.
    Model,
    /// The unfinished file of a writer that was stopped.
    Leftover,
}

/// One file of the cache.
#[derive(Clone, Debug)]
pub struct Entry {
    /// What it is.
    pub kind: Kind,
    /// Where it is.
    pub path: PathBuf,
    /// Bytes.
    pub size: u64,
    /// When it was last used (to the hour).
    pub used: SystemTime,
    /// The IFC file it is for, when it says so.
    pub source: Option<PathBuf>,
    /// Whether it can still be used.
    pub state: State,
}

/// What [`Cache::clean`] removes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clean {
    /// What nobody can use any more or did not use for 90 days, then the
    /// longest unused until the cache is within its budget.
    Smart,
    /// Everything.
    All,
}

/// What a clean-up did (or would do).
#[derive(Clone, Debug, Default)]
pub struct Cleaned {
    /// The entries removed.
    pub removed: Vec<Entry>,
    /// Entries that could not be removed (another program has them open).
    pub busy: Vec<Entry>,
}

impl Cleaned {
    /// Bytes freed.
    pub fn freed(&self) -> u64 {
        self.removed.iter().map(|e| e.size).sum()
    }
}

/// `path` from the root, the same however a program came by it (Windows also
/// writes `C:\a` as `\\?\C:\a`, which is how a server names its files).
pub(crate) fn full_path(path: &Path) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let full = full.to_string_lossy();
    if cfg!(windows) {
        if let Some(share) = full.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{share}");
        }
        if let Some(plain) = full.strip_prefix(r"\\?\") {
            return plain.to_string();
        }
    }
    full.into_owned()
}

/// A limit given in MB, 0 for none, in bytes.
pub fn limit_of_mb(mb: u64) -> u64 {
    if mb == 0 {
        u64::MAX
    } else {
        mb.saturating_mul(1 << 20)
    }
}

/// A cache folder.
#[derive(Clone, Debug)]
pub struct Cache {
    dir: PathBuf,
    most: Option<u64>,
    /// Only this user (or whom they chose) writes here.
    private: bool,
}

/// The folder for caches of this user, and whether only they write to it.
fn user_folder() -> (PathBuf, bool) {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(chosen) = var("IFCNEXT_CACHE_DIR") {
        return (chosen, true);
    }
    let own = if cfg!(windows) { var("LOCALAPPDATA").map(|d| d.join("ifcnext").join("cache")) } else { var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache"))).map(|d| d.join("ifcnext")) };
    // the temporary folder is the user's own on Windows; elsewhere it is
    // everybody's: what is in it is checked like any other file
    own.map_or_else(|| (std::env::temp_dir().join("ifcnext-cache"), cfg!(windows)), |d| (d, true))
}

impl Cache {
    /// The cache of this user, as the environment sets it; `None` where there
    /// is no place for one (the browser).
    pub fn user() -> Option<Cache> {
        if !cfg!(any(windows, unix)) {
            return None;
        }
        let most = std::env::var("IFCNEXT_CACHE_MAX_MB").ok().filter(|v| !v.trim().is_empty()).and_then(|v| match v.trim().parse::<u64>() {
            Ok(mb) => Some(limit_of_mb(mb)),
            Err(_) => {
                log::warn!(target: "ifcnext::cache", "IFCNEXT_CACHE_MAX_MB={v:?} is not a number of MB: ignored");
                None
            }
        });
        let (dir, private) = user_folder();
        Some(Cache { dir: std::path::absolute(dir).ok()?, most, private })
    }

    /// [`Cache::user`] for saved indexes: `None` when they are turned off.
    pub fn for_indexes() -> Option<Cache> {
        let off = std::env::var("IFCNEXT_INDEX").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"));
        if off {
            None
        } else {
            Cache::user()
        }
    }

    /// The cache in `dir`, holding `most` bytes at most (`None`: a part of
    /// what is free, see [`budget`]).
    pub fn at(dir: impl Into<PathBuf>, most: Option<u64>) -> Cache {
        Cache { dir: dir.into(), most, private: true }
    }

    /// Where it is (the folder may not exist yet).
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn is_private(&self) -> bool {
        self.private
    }

    /// Where the index of `source` is, or would be: one for each path, so a
    /// file that changes replaces its own.
    pub fn entry_path(&self, source: &Path) -> PathBuf {
        self.path_for(source, ENDING)
    }

    /// Where the table of the objects of `source` is, or would be.
    pub fn table_path(&self, source: &Path) -> PathBuf {
        self.path_for(source, TABLE)
    }

    /// Where it is kept which objects of `source` cannot be read.
    pub(crate) fn lines_path(&self, source: &Path) -> PathBuf {
        self.path_for(source, LINES)
    }

    fn path_for(&self, source: &Path, ending: &str) -> PathBuf {
        use std::hash::Hasher;
        let full = full_path(source);
        let name = if cfg!(windows) { full.to_lowercase() } else { full };
        let mut h = crate::FxHasher::default();
        h.write(name.as_bytes());
        // (the length too: Fx pads the last bytes with zeros)
        h.write_usize(name.len());
        self.dir.join(INDEXES).join(format!("{:016x}.{ending}", h.finish()))
    }

    /// Free and total bytes of its disk.
    pub fn disk(&self) -> Option<Disk> {
        // the folder, or the first one above it that exists
        self.dir.ancestors().find(|d| d.is_dir()).and_then(disk_of)
    }

    /// Every file of the cache: size and last use only, or with what it is
    /// for and (`thorough`: reading all of it) whether it is whole.
    fn files(&self, look: Look) -> Vec<Entry> {
        let now = SystemTime::now();
        let mut found = vec![];
        let folders = [(None, self.dir.clone()), (Some(INDEXES), self.dir.join(INDEXES)), (Some(PASSING[0]), self.dir.join(PASSING[0])), (Some(PASSING[1]), self.dir.join(PASSING[1]))];
        for (folder, dir) in folders {
            for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                // nothing else in the folder is ours to list or remove
                let Some(kind) = f.file_name().to_str().and_then(|name| kind_of(folder, name)) else { continue };
                let Some(meta) = f.metadata().ok().filter(|m| m.is_file()) else { continue };
                let used = meta.modified().unwrap_or(now);
                if kind == Kind::Leftover && now.duration_since(used).unwrap_or_default() < LEFTOVER {
                    continue; // being written
                }
                let path = f.path();
                let mut size = meta.len();
                if kind == Kind::Index {
                    size += std::fs::metadata(path.with_extension(LINES)).map_or(0, |m| m.len());
                } else if path.extension().is_some_and(|e| e == LINES) && path.with_extension(ENDING).is_file() {
                    continue; // counted with its index
                }
                let (source, state) = match (kind, look) {
                    (Kind::Leftover, _) => (None, State::Leftover),
                    (Kind::Model, _) | (_, Look::Quick) => (None, State::Good),
                    (Kind::Index | Kind::Table, Look::Source | Look::Thorough) => {
                        let read = if kind == Kind::Table { facts::read_source } else { read_source };
                        let (source, state) = read(&path, look == Look::Thorough);
                        let state = match state {
                            SourceState::Good => State::Good,
                            SourceState::Gone => State::SourceGone,
                            SourceState::Changed => State::SourceChanged,
                            SourceState::OldVersion => State::OldVersion,
                            SourceState::Damaged => State::Damaged,
                        };
                        (source, state)
                    }
                };
                found.push(Entry { kind, path, size, used, source, state });
            }
        }
        found.sort_by_key(|e| e.used);
        found
    }

    /// Every file of the cache, the longest unused first.
    pub fn entries(&self) -> Vec<Entry> {
        self.files(Look::Source)
    }

    /// How much the cache may hold now, when it holds `used` bytes.
    pub fn budget(&self, used: u64) -> u64 {
        budget(self.disk(), used, self.most)
    }

    /// Clean up (with `dry_run`: only say what would go).
    pub fn clean(&self, how: Clean, dry_run: bool) -> Cleaned {
        match how {
            Clean::All => remove(self.files(Look::Source), dry_run),
            Clean::Smart => {
                let files = self.files(Look::Thorough);
                let used = files.iter().map(|e| e.size).sum();
                remove(surplus(files, self.budget(used), 0), dry_run)
            }
        }
    }

    /// Make room for `size` more bytes for the entry `own` (whatever it holds
    /// now does not count): whether there is any. `own` itself stays.
    pub fn make_room(&self, size: u64, own: &Path) -> bool {
        self.make_room_in(size, own, self.disk())
    }

    fn make_room_in(&self, size: u64, own: &Path, disk: Option<Disk>) -> bool {
        let files = self.files(Look::Quick);
        let used: u64 = files.iter().map(|e| e.size).sum();
        let budget = budget(disk, used, self.most);
        let others: u64 = files.iter().filter(|e| e.path != own).map(|e| e.size).sum();
        if others + size <= budget {
            return true;
        }
        let files: Vec<Entry> = self.files(Look::Source).into_iter().filter(|e| e.path != own).collect();
        let fits = size <= budget;
        // some more than needed, so that the next one does not clean up again
        let coming = if fits || own.exists() { size } else { 0 };
        let gone = remove(surplus(files, budget / 10 * 9, coming), false);
        if !gone.removed.is_empty() {
            log::info!(target: "ifcnext::cache", "removed {} files ({} bytes): the cache may hold {budget} bytes now", gone.removed.len(), gone.freed());
        }
        fits && others - gone.freed().min(others) + size <= budget
    }

    /// The entry `path` is being used: note it now and then, and give space
    /// back when the disk has filled up since.
    pub(crate) fn note_use(&self, path: &Path, used: SystemTime) {
        if SystemTime::now().duration_since(used).unwrap_or_default() < NOTED {
            return;
        }
        // (a cache that is read-only is used all the same)
        let _ = std::fs::OpenOptions::new().write(true).open(path).and_then(|f| f.set_modified(SystemTime::now()));
        self.make_room(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0), path);
    }

    /// Make the folder, for this user alone.
    pub(crate) fn create(&self) -> std::io::Result<()> {
        let mut b = std::fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(self.dir.join(INDEXES))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Quick,
    Source,
    Thorough,
}

/// What the file `name` in `folder` of the cache is; `None`: not ours.
fn kind_of(folder: Option<&str>, name: &str) -> Option<Kind> {
    let hex = |s: &str| s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    // the ids of stored models: 01a27012-4cc8-71c9-8924-189e932ff74b.ifc
    let model = || name.strip_suffix(".ifc").is_some_and(|id| id.split('-').map(|p| if hex(p) { p.len() } else { 0 }).eq([8, 4, 4, 4, 12]));
    if folder == Some(INDEXES) {
        let (id, rest) = name.split_at_checked(16)?;
        let rest = rest.strip_prefix('.').filter(|_| hex(id))?;
        let (kind, rest) = [(Kind::Index, ENDING), (Kind::Table, TABLE), (Kind::Leftover, LINES)].into_iter().find_map(|(k, e)| Some((k, rest.strip_prefix(e)?)))?;
        return match rest {
            "" => Some(kind),
            r if r.starts_with('.') && r.ends_with(".tmp") => Some(Kind::Leftover),
            _ => None,
        };
    }
    model().then_some(if folder.is_some() { Kind::Leftover } else { Kind::Model })
}

/// Of `files` (the longest unused first), what has to go for the rest and
/// `more` bytes to fit in `budget`.
fn surplus(files: Vec<Entry>, budget: u64, more: u64) -> Vec<Entry> {
    let now = SystemTime::now();
    let (mut gone, kept): (Vec<Entry>, Vec<Entry>) = files.into_iter().partition(|e| e.state != State::Good || now.duration_since(e.used).unwrap_or_default() > UNUSED);
    let mut total = kept.iter().map(|e| e.size).sum::<u64>() + more;
    for e in kept {
        if total <= budget {
            break;
        }
        total -= e.size;
        gone.push(e);
    }
    gone
}

fn remove(files: Vec<Entry>, dry_run: bool) -> Cleaned {
    let mut done = Cleaned::default();
    for e in files {
        match if dry_run { Ok(()) } else { std::fs::remove_file(&e.path) } {
            Ok(()) => {
                if e.kind == Kind::Index && !dry_run {
                    let _ = std::fs::remove_file(e.path.with_extension(LINES));
                }
                done.removed.push(e);
            }
            // another process was faster
            Err(x) if x.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => done.busy.push(e),
        }
    }
    done
}

#[cfg(windows)]
fn disk_of(dir: &Path) -> Option<Disk> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, free_to_caller: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: `wide` ends with a zero, the numbers outlive the call, and the last one may be null.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (ok != 0).then_some(Disk { free, total })
}

#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // the fields are narrower on some systems
fn disk_of(dir: &Path) -> Option<Disk> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `path` is a C string and `s` is large enough; it is read only when the call filled it.
    let s = unsafe {
        if libc::statvfs(path.as_ptr(), s.as_mut_ptr()) != 0 {
            return None;
        }
        s.assume_init()
    };
    Some(Disk { free: s.f_bavail as u64 * s.f_frsize as u64, total: s.f_blocks as u64 * s.f_frsize as u64 })
}

#[cfg(not(any(windows, unix)))]
fn disk_of(_: &Path) -> Option<Disk> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache(tag: &str, most: Option<u64>) -> Cache {
        let dir = std::env::temp_dir().join(format!("ifcnext_cache_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let c = Cache::at(dir, most);
        c.create().unwrap();
        c
    }

    fn put(c: &Cache, name: &str, size: usize, age: Duration) -> PathBuf {
        let p = c.dir().join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, vec![0; size]).unwrap();
        std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_modified(SystemTime::now() - age).unwrap();
        p
    }

    #[test]
    fn the_budget_follows_the_disk() {
        let disk = |free, total| Some(Disk { free: free * GB, total: total * GB });
        assert_eq!(budget(disk(400, 1000), 0, None), 10 * GB);
        assert_eq!(budget(disk(50, 1000), 0, None), 5 * GB);
        // what the cache holds counts as free: it does not shrink itself
        assert_eq!(budget(disk(45, 1000), 5 * GB, None), 5 * GB);
        // near the end of the disk it gives way, and is nothing before the disk is full
        assert_eq!(budget(disk(5, 1000), GB / 2, None), GB / 2);
        assert_eq!(budget(disk(4, 1000), GB / 2, None), 0);
        assert_eq!(budget(disk(0, 1000), 3 * GB, None), 0);
        // the user's own limit, but never the last of the disk
        assert_eq!(budget(disk(400, 1000), 0, Some(50 * GB)), 50 * GB);
        assert_eq!(budget(disk(6, 1000), 0, Some(50 * GB)), GB);
        assert_eq!(budget(disk(400, 1000), 0, Some(limit_of_mb(0))), 395 * GB);
        assert_eq!(budget(None, 0, None), GB);
    }

    #[test]
    fn a_file_has_one_entry_however_it_is_named() {
        let c = Cache::at("c", None);
        let here = std::env::current_dir().unwrap();
        assert_eq!(c.entry_path(Path::new("a.ifc")), c.entry_path(&here.join("a.ifc")));
        assert_ne!(c.entry_path(Path::new("a.ifc")), c.entry_path(Path::new("b.ifc")));
        if cfg!(windows) {
            assert_eq!(c.entry_path(Path::new(r"C:\M\a.ifc")), c.entry_path(Path::new(r"\\?\c:\m\A.ifc")));
            assert_eq!(full_path(Path::new(r"\\?\UNC\nas\m\a.ifc")), r"\\nas\m\a.ifc");
        }
    }

    #[test]
    fn only_its_own_files_are_touched() {
        let c = cache("own", None);
        let foreign = ["house.ifc", "0123456789abcdef.idx", "index/notes.idx", "index/house.ifc", "index/0123456789abcdef.txt", "index/ABCDEF0123456789.idx", "index/0123456789abcdef.idx.bak", "tmp/house.ifc", "01a27012-4cc8-71c9-8924.ifc", "deeper/01a27012-4cc8-71c9-8924-189e932ff74b.ifc"];
        let ours = ["01a27012-4cc8-71c9-8924-189e932ff74b.ifc", "index/0123456789abcdef.idx", "index/0123456789abcdef.idx.77.0.1.tmp", "tmp/01a27012-4cc8-71c9-8924-189e932ff74b.ifc", "open/01a27012-4cc8-71c9-8924-189e932ff74b.ifc"];
        for name in foreign.iter().chain(&ours) {
            put(&c, name, 10, UNUSED * 2);
        }
        std::fs::create_dir(c.dir().join("index/00000000000000aa.idx")).unwrap();
        // someone is writing these
        put(&c, "index/0123456789abcdee.idx.78.0.1.tmp", 10, Duration::ZERO);
        put(&c, "tmp/01a27012-4cc8-71c9-8924-189e932ff74c.ifc", 10, Duration::ZERO);
        let left = || ours.iter().filter(|n| c.dir().join(n).exists()).count();
        assert_eq!((c.clean(Clean::All, true).removed.len(), left()), (5, 5), "a dry run removes nothing");
        assert_eq!((c.clean(Clean::All, false).freed(), left()), (50, 0));
        assert!(foreign.iter().all(|n| c.dir().join(n).exists()));
        assert!(c.dir().join("index/0123456789abcdee.idx.78.0.1.tmp").exists() && c.dir().join("tmp/01a27012-4cc8-71c9-8924-189e932ff74c.ifc").exists());
        let _ = std::fs::remove_dir_all(c.dir());
    }

    #[test]
    fn the_longest_unused_goes_first() {
        let entry = |n: u64, days: u64, state| Entry { kind: Kind::Index, path: format!("{n}").into(), size: 10, used: SystemTime::now() - Duration::from_secs(days * 86400), source: None, state };
        let files = vec![entry(1, 100, State::Good), entry(2, 50, State::Good), entry(3, 40, State::Good), entry(4, 1, State::SourceGone), entry(5, 0, State::Good)];
        let names = |budget, more| surplus(files.clone(), budget, more).iter().map(|e| e.path.display().to_string()).collect::<Vec<_>>();
        // out of date or too old: always; then by last use, as far as needed
        assert_eq!(names(1000, 0), ["1", "4"]);
        assert_eq!(names(25, 0), ["1", "4", "2"]);
        assert_eq!(names(30, 15), ["1", "4", "2", "3"]);
        assert_eq!(names(0, 0).len(), 5);
    }

    #[test]
    fn a_full_disk_empties_the_cache() {
        let c = cache("full", None);
        let own = put(&c, "index/00000000000000ff.idx", 1000, Duration::ZERO);
        for k in 0..5 {
            put(&c, &format!("01a27012-4cc8-71c9-8924-00000000000{k}.ifc"), 1000, Duration::from_secs(60 * (10 - k)));
        }
        let roomy = Some(Disk { free: 500 * GB, total: 1000 * GB });
        assert!(c.make_room_in(1000, &own, roomy));
        assert_eq!(c.files(Look::Quick).len(), 6);
        assert!(!c.make_room_in(1000, &own, Some(Disk { free: GB, total: 1000 * GB })), "no more is written");
        assert_eq!(c.files(Look::Quick).iter().map(|e| e.path.clone()).collect::<Vec<_>>(), [own]);
        let _ = std::fs::remove_dir_all(c.dir());
    }

    #[test]
    fn over_its_limit_the_oldest_go_until_there_is_room() {
        let c = cache("limit", Some(5000));
        for k in 0..5u64 {
            put(&c, &format!("01a27012-4cc8-71c9-8924-00000000000{k}.ifc"), 1000, Duration::from_secs(60 * (10 - k)));
        }
        let own = c.entry_path(Path::new("new.ifc"));
        assert!(c.make_room(1000, &own));
        // down to nine tenths, the new one counted
        assert_eq!(c.files(Look::Quick).len(), 3);
        assert!(!c.make_room(6000, &own), "larger than the whole cache");
        let _ = std::fs::remove_dir_all(c.dir());
    }
}
