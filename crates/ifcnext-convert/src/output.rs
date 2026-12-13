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

/// An open output: a temporary file or a memory buffer.
pub(crate) enum Sink {
    File(BufWriter<File>),
    Mem(Cursor<Vec<u8>>),
}

impl Write for Sink {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self {
            Sink::File(f) => f.write(b),
            Sink::Mem(m) => m.write(b),
        }
    }
    fn write_all(&mut self, b: &[u8]) -> io::Result<()> {
        match self {
            Sink::File(f) => f.write_all(b),
            Sink::Mem(m) => m.write_all(b),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Sink::File(f) => f.flush(),
            Sink::Mem(m) => m.flush(),
        }
    }
}

impl Seek for Sink {
    fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
        match self {
            Sink::File(f) => f.seek(p),
            Sink::Mem(m) => m.seek(p),
        }
    }
}

/// A file being written: its target and the temporary file it is written to.
struct Pending {
    target: PathBuf,
    tmp: PathBuf,
    done: bool,
}

/// The outputs of one conversion.
pub(crate) struct Output {
    main: PathBuf,
    memory: bool,
    overwrite: bool,
    pending: Vec<Pending>,
    bytes: Option<Vec<u8>>,
    /// Scratch files (DuckDB's Parquet inputs), removed at the end.
    scratch: Vec<PathBuf>,
}

impl Output {
    /// Files, the main one at `main`.
    pub fn files(main: &Path, overwrite: bool) -> Output {
        Output { main: main.to_path_buf(), memory: false, overwrite, pending: Vec::new(), bytes: None, scratch: Vec::new() }
    }

    /// One buffer in memory.
    pub fn memory() -> Output {
        Output { main: PathBuf::from("output"), memory: true, overwrite: true, pending: Vec::new(), bytes: None, scratch: Vec::new() }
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
            return Ok(Sink::Mem(Cursor::new(Vec::new())));
        }
        if self.pending.iter().any(|p| p.target == target) {
            return Err(Error::new(ErrorKind::Io, format!("{} is written twice", target.display())));
        }
        if !self.overwrite && target.exists() {
            return Err(exists(target));
        }
        let tmp = atomic::temp_path(target);
        let f = File::create(&tmp).map_err(|e| io_err(target, e))?;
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
            Sink::Mem(c) => self.bytes = Some(c.into_inner()),
        }
        p.done = true;
        Ok(())
    }

    /// A temporary file next to the main output for a helper program to
    /// read; removed when the output is dropped.
    pub fn scratch(&mut self, suffix: &str) -> PathBuf {
        let p = atomic::temp_path(&self.main.with_extension(suffix));
        self.scratch.push(p.clone());
        p
    }

    /// A target written by another program (DuckDB): its temporary path, which
    /// must not exist yet; [`Output::commit`] renames it into place.
    pub fn external(&mut self, target: &Path) -> Result<PathBuf> {
        if !self.overwrite && target.exists() {
            return Err(exists(target));
        }
        let tmp = atomic::temp_path(target);
        self.pending.push(Pending { target: target.to_path_buf(), tmp: tmp.clone(), done: true });
        Ok(tmp)
    }

    /// Move every file into place; the files and their total size. Without
    /// `overwrite`, an existing target fails before any file is moved.
    pub fn commit(mut self) -> Result<(Vec<PathBuf>, u64)> {
        if let Some(p) = self.pending.iter().find(|p| !p.done) {
            return Err(Error::new(ErrorKind::Io, format!("{} was not finished", p.target.display())));
        }
        if !self.overwrite {
            if let Some(p) = self.pending.iter().find(|p| p.target.exists()) {
                return Err(exists(&p.target));
            }
        }
        let targets: Vec<&Path> = self.pending.iter().map(|p| p.target.as_path()).collect();
        let _locks = atomic::lock_all(&targets);
        let mut bytes = 0;
        let mut files = Vec::new();
        for p in std::mem::take(&mut self.pending) {
            bytes += std::fs::metadata(&p.tmp).map(|m| m.len()).unwrap_or(0);
            if let Err(e) = atomic::persist(&p.tmp, &p.target, self.overwrite) {
                // the files not moved yet are removed by drop
                return Err(io_err(&p.target, e));
            }
            files.push(p.target);
        }
        Ok((files, bytes))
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
        for p in &self.scratch {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn exists(target: &Path) -> Error {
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
