//! Opening a model: from a file, bytes in memory or a reader.

use super::saved::{index_path_for, IndexMiss, Stamp};
use super::table::Buf;
use super::Model;
use crate::{step, Result};
use memmap2::Mmap;
use std::path::{Path, PathBuf};

/// Options for [`Model::open_with`].
#[derive(Clone, Debug, Default)]
pub struct OpenOptions {
    /// Use a saved index (`<file>.ifcx`, or `index_path`) when it matches.
    pub use_index: bool,
    /// Save the index after building it.
    pub write_index: bool,
    /// Where the index lives (default: next to the file).
    pub index_path: Option<PathBuf>,
}

impl Model {
    /// Map and index a file from disk; a matching saved index is used.
    pub fn open(path: impl AsRef<Path>) -> Result<Model> {
        Model::open_with(path, &OpenOptions { use_index: true, ..OpenOptions::default() })
    }

    /// Map and index a file from disk with explicit [`OpenOptions`].
    pub fn open_with(path: impl AsRef<Path>, o: &OpenOptions) -> Result<Model> {
        let p = path.as_ref();
        let t = crate::trace::Timer::start();
        let r = Model::open_mapped(p, o, &t);
        if let Err(e) = &r {
            // I/O errors name the file already
            let shown = p.display().to_string();
            let sep = if e.0.starts_with(&shown) { "" } else { ": " };
            log::warn!(target: "ifcnext::model", "cannot open {}{sep}{}", if sep.is_empty() { "" } else { shown.as_str() }, crate::trace::redact(&e.0));
        }
        r
    }

    fn open_mapped(p: &Path, o: &OpenOptions, t: &crate::trace::Timer) -> Result<Model> {
        let io = |e: std::io::Error| crate::Error(format!("{}: {e}", p.display()));
        let f = std::fs::File::open(p).map_err(io)?;
        let meta = f.metadata().map_err(io)?;
        // SAFETY: the file must not be truncated while mapped (standard mmap caveat).
        let buf = if meta.len() == 0 { Buf::Owned(Vec::new()) } else { Buf::Mapped(unsafe { Mmap::map(&f) }.map_err(io)?) };
        #[cfg(unix)]
        if let Buf::Mapped(m) = &buf {
            let _ = m.advise(memmap2::Advice::Sequential);
        }
        let idx_path = o.index_path.clone().unwrap_or_else(|| index_path_for(p));
        let stamp = Stamp::of(&meta);
        let index = if o.use_index {
            match Model::load_index(&buf, &idx_path, stamp) {
                Ok(m) => {
                    let (header, _) = step::parse_header(&buf)?;
                    let m = Model { buf, header, ..m };
                    log::info!(target: "ifcnext::model", "opened {}: {} bytes, {} entities, saved index {} used, {t}", p.display(), m.file_size(), m.len(), idx_path.display());
                    return Ok(m);
                }
                Err(IndexMiss::Missing) => "none",
                Err(IndexMiss::Stale(why)) => {
                    log::debug!(target: "ifcnext::model", "saved index {} is stale ({why}): scanning the file", idx_path.display());
                    "stale"
                }
                Err(IndexMiss::Damaged) => {
                    log::warn!(target: "ifcnext::model", "saved index {} is damaged: ignored, scanning the file", idx_path.display());
                    "damaged"
                }
            }
        } else {
            "not used"
        };
        let m = Model::build(buf)?;
        let mut saved = "";
        if o.write_index {
            // Best effort: the model is valid whether or not the index can be
            // cached (read-only directory, full disk, concurrent writer, ...).
            match m.save_index(&idx_path, stamp) {
                Ok(()) => saved = ", index saved",
                Err(e) => log::warn!(target: "ifcnext::model", "cannot save the index {}: {e} (the model is fine; the next open scans the file again)", idx_path.display()),
            }
        }
        log::info!(target: "ifcnext::model", "opened {}: {} bytes, {} entities, scanned (saved index: {index}){saved}, {t}", p.display(), m.file_size(), m.len());
        Ok(m)
    }

    /// Index an in-memory STEP buffer (from object storage, a download, ...).
    pub fn from_bytes(buf: Vec<u8>) -> Result<Model> {
        let t = crate::trace::Timer::start();
        let n = buf.len();
        Model::opened_from_memory(Model::build(Buf::Owned(buf)), n, "scanned", &t)
    }

    /// Log the outcome of indexing `n` bytes held in memory.
    pub(super) fn opened_from_memory(r: Result<Model>, n: usize, how: &str, t: &crate::trace::Timer) -> Result<Model> {
        match &r {
            Ok(m) => log::info!(target: "ifcnext::model", "opened a model from memory: {n} bytes, {} entities, {how}, {t}", m.len()),
            Err(e) => log::warn!(target: "ifcnext::model", "cannot open a model from memory ({n} bytes): {}", crate::trace::redact(&e.0)),
        }
        r
    }

    /// Read a whole STEP file from `r` (an HTTP body, an S3 or Azure Blob
    /// stream, a pipe, ...) and index it. For gzip data wrap the reader in a
    /// gzip decoder (e.g. `flate2::read::MultiGzDecoder`).
    pub fn from_reader(mut r: impl std::io::Read) -> Result<Model> {
        let mut buf = Vec::new();
        r.read_to_end(&mut buf).map_err(|e| crate::Error(format!("read failed: {e}")))?;
        Model::from_bytes(buf)
    }
}
