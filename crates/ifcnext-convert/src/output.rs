//! Where a conversion writes: files (each written to a temporary file next to
//! its target and renamed into place by [`Output::commit`]) or one buffer in
//! memory.

use crate::{Error, ErrorKind, Result};
use ifcnext_write::atomic;
use std::fs::File;
use std::io::{self, BufWriter, Cursor, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Write buffer of an output file.
const FILE_BUFFER: usize = 1 << 20;

/// The most a conversion writes to memory (2 GiB): past it, the output is a
/// `Limit` error, not an allocation failure (a browser has 4 GiB in all).
pub(crate) const MEMORY_LIMIT: u64 = 2 << 30;

fn write_to_memory(m: &mut Cursor<Vec<u8>>, b: &[u8], limit: u64) -> io::Result<()> {
    if m.position() + b.len() as u64 > limit {
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, format!("the output is over {} MiB, too large for memory: write it to a file", limit >> 20)));
    }
    m.write_all(b)
}

/// An open output: a temporary file or a memory buffer.
pub(crate) enum Sink {
    File(BufWriter<File>),
    /// The buffer and the most it may hold.
    Mem(Cursor<Vec<u8>>, u64),
}

impl Write for Sink {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self {
            Sink::File(f) => f.write(b),
            Sink::Mem(m, limit) => write_to_memory(m, b, *limit).map(|()| b.len()),
        }
    }
    fn write_all(&mut self, b: &[u8]) -> io::Result<()> {
        match self {
            Sink::File(f) => f.write_all(b),
            Sink::Mem(m, limit) => write_to_memory(m, b, *limit),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Sink::File(f) => f.flush(),
            Sink::Mem(m, _) => m.flush(),
        }
    }
}

impl Seek for Sink {
    fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
        match self {
            Sink::File(f) => f.seek(p),
            Sink::Mem(m, _) => m.seek(p),
        }
    }
}

/// A file being written: its target and the temporary file it is written to.
struct Pending {
    target: PathBuf,
    tmp: PathBuf,
    done: bool,
}

/// A file moved into place, and the old file that was moved aside for it.
struct MovedFile {
    target: PathBuf,
    backup: Option<PathBuf>,
}

impl MovedFile {
    /// Remove the new file and restore the old one.
    fn take_back(self) {
        let _ = std::fs::remove_file(&self.target);
        if let Some(backup) = self.backup {
            let _ = std::fs::rename(&backup, &self.target);
        }
    }
}

/// Move `tmp` to `target` (no symbolic link: see [`atomic::real_path`]). With
/// `overwrite` an old file is first moved aside: its new path is returned, and
/// it is moved back when the move fails. The new file gets its permissions.
fn move_into_place(tmp: &Path, target: &Path, overwrite: bool) -> io::Result<Option<PathBuf>> {
    let mut backup = None;
    if overwrite && target.exists() {
        atomic::refuse_read_only(target)?;
        atomic::keep_permissions(target, tmp)?;
        let aside = atomic::temp_path(target);
        std::fs::rename(target, &aside)?;
        backup = Some(aside);
    }
    if let Err(e) = atomic::persist(tmp, target, overwrite) {
        if let Some(aside) = &backup {
            let _ = std::fs::rename(aside, target);
        }
        return Err(e);
    }
    Ok(backup)
}

/// The outputs of one conversion.
pub(crate) struct Output {
    main: PathBuf,
    memory: bool,
    overwrite: bool,
    pending: Vec<Pending>,
    bytes: Option<Vec<u8>>,
    /// Scratch files (DuckDB's Parquet inputs), removed at the end.
    scratch_files: Vec<PathBuf>,
    /// Files of an earlier output to this name, removed after a commit with `overwrite`.
    old_files: Vec<PathBuf>,
    /// The most a memory output may hold.
    memory_limit: u64,
}

impl Output {
    /// Files, the main one at `main`.
    pub fn files(main: &Path, overwrite: bool) -> Output {
        Output { main: main.to_path_buf(), memory: false, overwrite, pending: Vec::new(), bytes: None, scratch_files: Vec::new(), old_files: Vec::new(), memory_limit: 0 }
    }

    /// One buffer in memory.
    pub fn memory() -> Output {
        Output { main: PathBuf::from("output"), memory: true, overwrite: true, pending: Vec::new(), bytes: None, scratch_files: Vec::new(), old_files: Vec::new(), memory_limit: MEMORY_LIMIT }
    }

    /// One buffer in memory of at most `limit` bytes (tests).
    #[cfg(test)]
    pub fn memory_with_limit(limit: u64) -> Output {
        let mut o = Output::memory();
        o.memory_limit = limit;
        o
    }

    /// The main output path (a placeholder in memory).
    pub fn main(&self) -> &Path {
        &self.main
    }

    /// Whether the output goes to memory.
    pub fn is_memory(&self) -> bool {
        self.memory
    }

    /// Start writing `target` (the main path, or a file next to it). In
    /// memory only one output can be written.
    pub fn create(&mut self, target: &Path) -> Result<Sink> {
        if self.memory {
            if self.bytes.is_some() || !self.pending.is_empty() {
                return Err(Error::option("this conversion writes several files: write it to a file, not to memory"));
            }
            self.pending.push(Pending { target: target.to_path_buf(), tmp: PathBuf::new(), done: false });
            return Ok(Sink::Mem(Cursor::new(Vec::new()), self.memory_limit));
        }
        if self.pending.iter().any(|p| p.target == target) {
            return Err(Error::new(ErrorKind::Io, format!("{} is written twice", target.display())));
        }
        if !self.overwrite && target.exists() {
            return Err(already_exists(target));
        }
        let tmp = atomic::temp_path(target);
        let f = atomic::create(&tmp, target).map_err(|e| io_err(target, e))?;
        self.pending.push(Pending { target: target.to_path_buf(), tmp, done: false });
        Ok(Sink::File(BufWriter::with_capacity(FILE_BUFFER, f)))
    }

    /// The first output not finished yet is complete (outputs are finished in
    /// the order they were created).
    pub fn finish(&mut self, sink: Sink) -> Result<()> {
        let p = self.pending.iter_mut().find(|p| !p.done).ok_or_else(|| Error::new(ErrorKind::Io, "no output was started"))?;
        match sink {
            Sink::File(mut f) => {
                f.flush().map_err(|e| io_err(&p.target, e))?;
                drop(f);
            }
            Sink::Mem(c, _) => self.bytes = Some(c.into_inner()),
        }
        p.done = true;
        Ok(())
    }

    /// A file an earlier conversion to this name wrote and this one does not
    /// (a GLB part past the last): removed once the new files are in place,
    /// and only with `overwrite`.
    pub fn remove_after_commit(&mut self, p: PathBuf) {
        if self.overwrite && !self.pending.iter().any(|x| x.target == p) {
            self.old_files.push(p);
        }
    }

    /// A temporary file next to the main output for a helper program to
    /// read; removed when the output is dropped.
    pub fn scratch_path(&mut self, suffix: &str) -> PathBuf {
        let p = atomic::temp_path(&self.main.with_extension(suffix));
        self.scratch_files.push(p.clone());
        p
    }

    /// A target written by another program (DuckDB): its temporary path, which
    /// must not exist yet; [`Output::commit`] renames it into place.
    pub fn create_external(&mut self, target: &Path) -> Result<PathBuf> {
        if !self.overwrite && target.exists() {
            return Err(already_exists(target));
        }
        let tmp = atomic::temp_path(target);
        self.pending.push(Pending { target: target.to_path_buf(), tmp: tmp.clone(), done: true });
        Ok(tmp)
    }

    /// Move every file into place; the files (main first) and their total size.
    /// Without `overwrite`, an existing target fails before any file is moved.
    /// All or nothing: the main file is moved last, an existing target is first
    /// moved aside, and if any move fails the files moved so far are taken back
    /// and the old ones restored.
    pub fn commit(mut self) -> Result<(Vec<PathBuf>, u64)> {
        if let Some(p) = self.pending.iter().find(|p| !p.done) {
            return Err(Error::new(ErrorKind::Io, format!("{} was not finished", p.target.display())));
        }
        if !self.overwrite {
            if let Some(p) = self.pending.iter().find(|p| p.target.exists()) {
                return Err(already_exists(&p.target));
            }
        }
        if let Some(p) = self.pending.iter().find(|p| p.target.is_dir()) {
            return Err(Error::new(ErrorKind::Io, format!("{} is a folder", p.target.display())));
        }
        let targets: Vec<PathBuf> = self.pending.iter().map(|p| p.target.clone()).collect();
        let refs: Vec<&Path> = targets.iter().map(|t| t.as_path()).collect();
        let _locks = atomic::lock_all(&refs);
        let mut bytes = 0;
        // sidecars first, the main file last
        let mut order: Vec<usize> = (0..self.pending.len()).collect();
        order.sort_by_key(|&i| self.pending[i].target == self.main);
        let mut moved: Vec<MovedFile> = Vec::new();
        for i in order {
            let (tmp, target) = (std::mem::take(&mut self.pending[i].tmp), self.pending[i].target.clone());
            let target = if self.overwrite { atomic::real_path(&target) } else { target };
            bytes += std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
            match move_into_place(&tmp, &target, self.overwrite) {
                Ok(backup) => moved.push(MovedFile { target, backup }),
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    moved.into_iter().rev().for_each(MovedFile::take_back);
                    return Err(io_err(&target, e));
                }
            }
        }
        for backup in moved.iter().filter_map(|f| f.backup.as_ref()) {
            let _ = std::fs::remove_file(backup);
        }
        for p in &self.old_files {
            if p.is_file() {
                let _ = std::fs::remove_file(p);
            }
        }
        self.pending.clear();
        Ok((targets, bytes))
    }

    /// The bytes written in memory.
    pub fn into_bytes(mut self) -> Result<Vec<u8>> {
        self.bytes.take().ok_or_else(|| Error::new(ErrorKind::Io, "nothing was written"))
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        for p in &self.pending {
            if !p.tmp.as_os_str().is_empty() {
                let _ = std::fs::remove_file(&p.tmp);
            }
        }
        for p in &self.scratch_files {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn already_exists(target: &Path) -> Error {
    Error::new(ErrorKind::Exists, format!("{} exists (set overwrite to replace it)", target.display()))
}

/// An I/O error naming the file.
pub(crate) fn io_err(target: &Path, e: io::Error) -> Error {
    let kind = if e.kind() == io::ErrorKind::AlreadyExists { ErrorKind::Exists } else { ErrorKind::Io };
    Error::new(kind, format!("{}: {e}", target.display()))
}

/// A file next to `main` with another extension or suffix: `name` replaces
/// the whole file name's extension (`house.obj` + `mtl` = `house.mtl`).
pub(crate) fn sibling(main: &Path, ext: &str) -> PathBuf {
    main.with_extension(ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ifcnext-output-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(out: &mut Output, target: &Path, text: &str) {
        let mut s = out.create(target).unwrap();
        s.write_all(text.as_bytes()).unwrap();
        out.finish(s).unwrap();
    }

    #[test]
    fn commit_is_all_or_nothing() {
        let d = dir("rollback");
        let (main, side) = (d.join("m.obj"), d.join("m.mtl"));
        std::fs::write(&main, "old obj").unwrap();
        std::fs::write(&side, "old mtl").unwrap();
        let mut out = Output::files(&main, true);
        write(&mut out, &main, "new obj");
        write(&mut out, &side, "new mtl");
        // the main file is moved last: make it fail, after the sidecar has moved
        let tmp = out.pending.iter().find(|p| p.target == main).unwrap().tmp.clone();
        std::fs::remove_file(&tmp).unwrap();
        assert!(out.commit().is_err());
        assert_eq!(std::fs::read_to_string(&main).unwrap(), "old obj");
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "old mtl", "the sidecar is restored");
        let mut left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["m.mtl", "m.obj"], "no temporary or backup file left");
        // and a good commit replaces both, main first in the list
        let mut out = Output::files(&main, true);
        write(&mut out, &main, "new obj");
        write(&mut out, &side, "new mtl");
        let (files, bytes) = out.commit().unwrap();
        assert_eq!((files, bytes), (vec![main.clone(), side.clone()], 14));
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "new mtl");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn memory_has_a_limit() {
        let mut out = Output::memory_with_limit(10);
        let mut s = out.create(Path::new("x")).unwrap();
        s.write_all(b"0123456789").unwrap();
        let e: Error = s.write_all(b"!").unwrap_err().into();
        assert_eq!(e.kind, ErrorKind::Limit);
        assert!(e.message.contains("write it to a file"), "{}", e.message);
    }

    #[test]
    fn a_folder_in_the_way_writes_nothing() {
        let d = dir("folder");
        let (main, side) = (d.join("e.obj"), d.join("e.mtl"));
        std::fs::create_dir(&side).unwrap();
        let mut out = Output::files(&main, true);
        write(&mut out, &main, "obj");
        write(&mut out, &side, "mtl");
        assert!(out.commit().unwrap_err().message.contains("is a folder"));
        assert!(!main.exists());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
