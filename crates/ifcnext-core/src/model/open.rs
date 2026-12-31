//! Opening a model: from a file, bytes in memory or a reader.

use super::saved::{index_path_for, IndexMiss, Trust};
use super::stamp::Stamp;
use super::table::Buf;
use super::{Model, Origin};
use crate::cache::{self, Cache};
use crate::{step, Result};
use memmap2::Mmap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Options for [`Model::open_with`].
#[derive(Clone, Debug, Default)]
pub struct OpenOptions {
    /// Use a saved index when it matches: that at `index_path`, or the one in
    /// the user's [cache](crate::cache) or next to the file (`<file>.ifcx`).
    pub use_index: bool,
    /// Save the index after building it.
    pub write_index: bool,
    /// Where the index lives (default: in the cache).
    pub index_path: Option<PathBuf>,
}

/// Where the saved index of a file may be.
struct Places {
    /// The place asked for.
    given: Option<PathBuf>,
    /// The cache, and its entry for the file.
    cache: Option<(Cache, PathBuf)>,
    beside: PathBuf,
}

impl Places {
    fn of(file: &Path, o: &OpenOptions) -> Places {
        let cache = if o.index_path.is_none() && (o.use_index || o.write_index) { Cache::for_indexes() } else { None };
        let cache = cache.map(|c| {
            let entry = c.entry_path(file);
            (c, entry)
        });
        Places { given: o.index_path.clone(), cache, beside: index_path_for(file) }
    }

    /// Where to look, in order.
    fn to_read(&self) -> Vec<(&Path, Trust)> {
        if let Some(given) = &self.given {
            return vec![(given, Trust::None)];
        }
        let cached = self.cache.as_ref().map(|(c, entry)| (entry.as_path(), if c.is_private() { Trust::Own } else { Trust::None }));
        cached.into_iter().chain([(self.beside.as_path(), Trust::None)]).collect()
    }

    /// What the model of `file` keeps things under: nothing when it is small, or
    /// when others write to the cache too.
    fn origin(&self, file: &Path, stamp: Stamp, worth: u64, trust: Trust) -> Option<Origin> {
        let (cache, _) = self.cache.as_ref().filter(|(c, _)| c.is_private() && trust == Trust::Own && worth > 0 && stamp.len >= worth)?;
        Some(Origin { path: PathBuf::from(cache::full_path(file)), stamp, cache: cache.clone() })
    }

    fn note_use(&self, path: &Path, used: SystemTime) {
        if let Some((cache, entry)) = self.cache.as_ref().filter(|(_, entry)| entry == path) {
            cache.note_use(entry, used);
        }
    }

    /// Save the index of `m`: whether there was a place for it. Not when the
    /// file changed while it was read: the index may be of neither version.
    fn save(&self, m: &Model, stamp: Stamp, file: &Path) -> std::io::Result<bool> {
        if Stamp::of(&std::fs::File::open(file)?)? != stamp {
            return Ok(false);
        }
        if let Some(given) = &self.given {
            return m.save_index(given, stamp, file).map(|()| true);
        }
        let Some((cache, entry)) = &self.cache else { return Ok(false) };
        cache.create()?;
        if !cache.make_room(m.saved_index_bytes(), entry) {
            return Ok(false);
        }
        m.save_index(entry, stamp, file).map(|()| true)
    }
}

impl Model {
    /// Map and index a file from disk. The index of a large file (8 MB or
    /// more) is saved in the user's [cache](crate::cache), and used the next
    /// time the file is opened unchanged.
    pub fn open(path: impl AsRef<Path>) -> Result<Model> {
        Model::open_logged(path.as_ref(), &OpenOptions { use_index: true, write_index: true, index_path: None }, cache::MIN_FILE)
    }

    /// Map and index a file from disk with explicit [`OpenOptions`].
    pub fn open_with(path: impl AsRef<Path>, o: &OpenOptions) -> Result<Model> {
        Model::open_logged(path.as_ref(), o, 0)
    }

    /// [`Model::open_with`]; the index of a file of less than `worth` bytes is not saved.
    fn open_logged(p: &Path, o: &OpenOptions, worth: u64) -> Result<Model> {
        let t = crate::trace::Timer::start();
        let r = Model::open_mapped(p, o, worth, &t);
        if let Err(e) = &r {
            // I/O errors name the file already
            let shown = p.display().to_string();
            let sep = if e.0.starts_with(&shown) { "" } else { ": " };
            log::warn!(target: "ifcnext::model", "cannot open {}{sep}{}", if sep.is_empty() { "" } else { shown.as_str() }, crate::trace::redact(&e.0));
        }
        r
    }

    fn open_mapped(p: &Path, o: &OpenOptions, worth: u64, t: &crate::trace::Timer) -> Result<Model> {
        let io = |e: std::io::Error| crate::Error(format!("{}: {e}", p.display()));
        if p.is_dir() {
            return Err(crate::Error(format!("{} is a folder, not a file", p.display())));
        }
        let f = std::fs::File::open(p).map_err(io)?;
        // before anything is read: a change from here on shows (see `Places::save`)
        let stamp = Stamp::of(&f).map_err(io)?;
        // SAFETY: the file must not be truncated while mapped (standard mmap caveat).
        let buf = if stamp.len == 0 { Buf::Owned(Vec::new()) } else { Buf::Mapped(unsafe { Mmap::map(&f) }.map_err(io)?) };
        #[cfg(unix)]
        if let Buf::Mapped(m) = &buf {
            let _ = m.advise(memmap2::Advice::Sequential);
        }
        let places = Places::of(p, o);
        let mut why = "not used";
        if o.use_index {
            why = "none";
            for (path, trust) in places.to_read() {
                match Model::load_index(&buf, path, stamp, trust) {
                    Ok((m, used)) => {
                        let (header, _) = step::parse_header(&buf)?;
                        let m = Model { buf, header, origin: places.origin(p, stamp, worth, trust), ..m };
                        log::info!(target: "ifcnext::model", "opened {}: {} bytes, {} entities, saved index {} used, {t}", p.display(), m.file_size(), m.len(), path.display());
                        places.note_use(path, used);
                        return Ok(m);
                    }
                    Err(IndexMiss::Missing) => {}
                    Err(IndexMiss::Stale(reason)) => {
                        log::debug!(target: "ifcnext::model", "saved index {} is stale ({reason}): scanning the file", path.display());
                        why = "stale";
                    }
                    Err(IndexMiss::Damaged) => {
                        log::warn!(target: "ifcnext::model", "saved index {} is damaged: ignored, scanning the file", path.display());
                        why = "damaged";
                    }
                }
            }
        }
        let mut m = Model::build(buf)?;
        if o.use_index {
            m.origin = places.origin(p, stamp, worth, Trust::Own);
        }
        let mut saved = "";
        if o.write_index && stamp.len >= worth {
            // Best effort: the model is valid whether or not the index can be
            // cached (read-only directory, full disk, concurrent writer, ...).
            match places.save(&m, stamp, p) {
                Ok(true) => saved = ", index saved",
                Ok(false) => log::debug!(target: "ifcnext::model", "the index of {} is not saved: there is no room in the cache, no cache, or the file is being changed", p.display()),
                Err(e) => log::warn!(target: "ifcnext::model", "cannot save the index of {}: {e} (the model is fine; the next open scans the file again)", p.display()),
            }
        }
        log::info!(target: "ifcnext::model", "opened {}: {} bytes, {} entities, scanned (saved index: {why}){saved}, {t}", p.display(), m.file_size(), m.len());
        Ok(m)
    }

    /// The model of `file` for work nobody waits for, with the index in `cache`
    /// if there is one. The file is read, not mapped: on Windows nobody could
    /// overwrite it as long as it is.
    pub(crate) fn open_apart(file: &Path, cache: &Cache) -> Result<Model> {
        let io = |e: std::io::Error| crate::Error(format!("{}: {e}", file.display()));
        // the file is closed at the end of this block, before the slow part
        let (stamp, buf) = {
            let mut f = std::fs::File::open(file).map_err(io)?;
            let stamp = Stamp::of(&f).map_err(io)?;
            let mut bytes = Vec::with_capacity(stamp.len as usize);
            std::io::Read::read_to_end(&mut f, &mut bytes).map_err(io)?;
            (stamp, Buf::Owned(bytes))
        };
        let origin = Some(Origin { path: file.to_path_buf(), stamp, cache: cache.clone() });
        match Model::load_index(&buf, &cache.entry_path(file), stamp, Trust::Own) {
            Ok((m, _)) => {
                let (header, _) = step::parse_header(&buf)?;
                Ok(Model { buf, header, origin, ..m })
            }
            Err(_) => Ok(Model { origin, ..Model::build(buf)? }),
        }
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
