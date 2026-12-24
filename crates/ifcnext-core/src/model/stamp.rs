//! [`Stamp`]: whether a file is still the one it was.

use std::fs::File;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// What tells one version of a file from another without reading it.
///
/// Size and modification time are what programs show and may set (a copy or
/// an archive keeps the time). The other two are the file system's own: when
/// it last changed anything about the file, which every write moves and no
/// ordinary program can set back, and which file it is, which a file moved or
/// saved over another does not share. They are 0 on file systems without them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Stamp {
    pub(crate) len: u64,
    /// Nanoseconds since 1970.
    pub(crate) mtime: u64,
    /// Nanoseconds, from an epoch of the system's.
    pub(crate) changed: u64,
    pub(crate) file: u64,
}

impl Stamp {
    /// Of an open file (what is at a path may be replaced at any time).
    pub(crate) fn of(f: &File) -> std::io::Result<Stamp> {
        let m = f.metadata()?;
        let mtime = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
        let (changed, file) = system(f, &m);
        Ok(Stamp { len: m.len(), mtime, changed, file })
    }

    /// Whether `other` has the same size and time, which is all that is left
    /// of a file that was copied together with its index.
    pub(crate) fn looks_like(&self, other: &Stamp) -> bool {
        self.len == other.len && self.mtime == other.mtime
    }

    /// Whether the file changed so shortly before `now` that it could change
    /// again and keep its times: they move in steps, of 2 s on FAT, of a few
    /// milliseconds elsewhere.
    pub(crate) fn is_fresh(&self, now: SystemTime) -> bool {
        let step = if self.mtime.is_multiple_of(1_000_000_000) { Duration::from_secs(2) } else { Duration::from_millis(20) };
        let now = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        self.mtime.saturating_add(step.as_nanos() as u64) > now
    }
}

/// A text that is another one whenever the file at `path` was changed or
/// replaced (see [`Stamp`]).
pub(crate) fn version_of(path: &std::path::Path) -> std::io::Result<String> {
    let s = Stamp::of(&File::open(path)?)?;
    Ok(format!("{:x}-{:x}-{:x}-{:x}", s.len, s.mtime, s.changed, s.file))
}

#[cfg(unix)]
fn system(_: &File, m: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    ((m.ctime() as u64).wrapping_mul(1_000_000_000).wrapping_add(m.ctime_nsec() as u64), m.ino() ^ m.dev().rotate_left(48))
}

#[cfg(windows)]
fn system(f: &File, _: &std::fs::Metadata) -> (u64, u64) {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    /// `FILE_BASIC_INFO`: times in 100 ns since 1601.
    #[repr(C)]
    #[derive(Default)]
    struct Basic {
        created: i64,
        read: i64,
        written: i64,
        changed: i64,
        attributes: u32,
    }
    /// `BY_HANDLE_FILE_INFORMATION`.
    #[repr(C)]
    #[derive(Default)]
    struct ByHandle {
        attributes: u32,
        times: [u32; 6],
        volume: u32,
        size: [u32; 2],
        links: u32,
        index: [u32; 2],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandleEx(file: *mut c_void, class: i32, info: *mut c_void, size: u32) -> i32;
        fn GetFileInformationByHandle(file: *mut c_void, info: *mut c_void) -> i32;
    }
    const FILE_BASIC_INFO: i32 = 0;
    let (mut basic, mut by) = (Basic::default(), ByHandle::default());
    // SAFETY: the handle is open while `f` is borrowed, and each structure has
    // the layout and the size the call is told.
    let (a, b) = unsafe {
        (
            GetFileInformationByHandleEx(f.as_raw_handle().cast(), FILE_BASIC_INFO, (&raw mut basic).cast(), std::mem::size_of::<Basic>() as u32),
            GetFileInformationByHandle(f.as_raw_handle().cast(), (&raw mut by).cast()),
        )
    };
    let changed = if a != 0 { (basic.changed as u64).wrapping_mul(100) } else { 0 };
    let file = if b != 0 { (((by.index[0] as u64) << 32) | by.index[1] as u64) ^ (by.volume as u64).rotate_left(40) } else { 0 };
    (changed, file)
}

#[cfg(not(any(unix, windows)))]
fn system(_: &File, _: &std::fs::Metadata) -> (u64, u64) {
    (0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn every_change_shows_and_reading_does_not() {
        let dir = std::env::temp_dir().join(format!("ifcnext_stamp_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (p, q) = (dir.join("a.ifc"), dir.join("b.ifc"));
        let stamp = |p: &std::path::Path| Stamp::of(&File::open(p).unwrap()).unwrap();
        let rest = || std::thread::sleep(Duration::from_millis(30));
        std::fs::write(&p, b"one").unwrap();
        let time = std::fs::metadata(&p).unwrap().modified().unwrap();
        let first = stamp(&p);
        assert!(first.changed != 0 && first.file != 0, "{first:?}");
        rest();
        File::open(&p).unwrap().read_to_end(&mut Vec::new()).unwrap();
        assert_eq!(stamp(&p), first);
        // the same size, and the time set back: written in place…
        std::fs::File::options().write(true).open(&p).unwrap().write_all(b"two").unwrap();
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(time).unwrap();
        let second = stamp(&p);
        assert!(second.looks_like(&first) && second != first, "{first:?} {second:?}");
        // …or another file, made before, moved over it
        std::fs::write(&q, b"six").unwrap();
        std::fs::File::options().write(true).open(&q).unwrap().set_modified(time).unwrap();
        rest();
        std::fs::rename(&q, &p).unwrap();
        let third = stamp(&p);
        assert!(third.looks_like(&second) && third.file != second.file, "{second:?} {third:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_just_written_may_change_again() {
        let at = |ns: u64| Stamp { mtime: ns, ..Stamp::default() };
        let now = UNIX_EPOCH + Duration::from_secs(1000);
        assert!(at(1_000_000_000_000 - 5_000_001).is_fresh(now) && !at(1_000_000_000_000 - 50_000_001).is_fresh(now));
        assert!(at(999_000_000_000).is_fresh(now) && !at(997_000_000_000).is_fresh(now), "whole seconds: FAT");
    }
}
