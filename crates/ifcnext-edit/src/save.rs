//! Saving: the edited file is streamed (untouched statements copied byte
//! for byte) to a temporary file that replaces the target atomically.

use crate::{bail, unreadable, Editor, Error, ErrorKind, Result};
use ifcnext::Model;
use ifcnext_write::atomic;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What [`Editor::save`] reports.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    /// File written.
    pub path: PathBuf,
    /// Size of the written file in bytes.
    pub bytes: u64,
    /// Number of entities in the written file.
    pub entities: u64,
    /// Entities of the original file that were changed.
    pub changed: u64,
    /// Entities added.
    pub added: u64,
    /// Entities of the original file that were deleted.
    pub deleted: u64,
}

/// A statement the edits add, change or delete (see [`Editor::preview`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// `#id` of the entity.
    pub id: u64,
    /// The statement in the file; `None` for a new entity.
    pub before: Option<String>,
    /// The statement after the edits; `None` for a deleted entity.
    pub after: Option<String>,
}

pub(crate) fn file_stamp(p: &Path) -> Option<(SystemTime, u64)> {
    let md = std::fs::metadata(p).ok()?;
    Some((md.modified().ok()?, md.len()))
}

impl Editor {
    /// Write the edited file to `path` (default: the opened file, replaced
    /// atomically). The output is written to a temporary file next to the
    /// target (unique per process, call and time), synced, and renamed into
    /// place while the target is locked, so concurrent saves in one process
    /// never mix; after an in-place save the editor continues on the new file.
    ///
    /// An existing other file at `path` is replaced (see [`Editor::save_with`]).
    /// Saving in place fails with a `conflict` error when the file changed
    /// since it was opened. When the file was written in place but cannot be
    /// opened again, the save still succeeds (the file is complete) but the
    /// editor refuses further work.
    pub fn save(&mut self, path: Option<&Path>) -> Result<Saved> {
        self.save_with(path, true)
    }

    /// As [`Editor::save`]; without `overwrite`, an existing file at `path`
    /// (other than the opened file) is an error (`... exists (pass
    /// "overwrite": true to replace it)`) checked atomically: the file is
    /// created without replacing anything, even if another request created it
    /// meanwhile.
    pub fn save_with(&mut self, path: Option<&Path>, overwrite: bool) -> Result<Saved> {
        self.usable()?;
        self.flush()?;
        let target = path.map(Path::to_path_buf).unwrap_or_else(|| self.path.clone());
        let in_place = same_file(&target, &self.path);
        // removed on every error (and when unwinding); gone once committed
        let tmp = atomic::TempFile::new(&target);
        let bytes = self.write_to(tmp.path(), &target)?;
        let (changed, added, deleted) = self.counts();
        let entities = self.len();
        // an editor opened with `open_locked` holds the lock already
        let _lock = if self.locks.iter().any(|l| l.covers(&target)) { None } else { Some(atomic::lock(&target)) };
        let saved = Saved { path: target.clone(), bytes, entities, changed, added, deleted };
        if !in_place {
            atomic::persist(tmp.path(), &target, overwrite).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    Error::new(ErrorKind::Exists, format!("{} exists (pass \"overwrite\": true to replace it)", target.display()))
                } else {
                    Error::new(ErrorKind::Io, format!("cannot write {}: {e}", target.display()))
                }
            })?;
            return Ok(saved);
        }
        if self.stamp.is_some() && file_stamp(&target) != self.stamp {
            return Err(Error::new(ErrorKind::Conflict, format!("conflict: {} changed since it was opened (saved by someone else?); open it again and redo the edits", target.display())));
        }
        // release the mapping first: a mapped file cannot be replaced on Windows
        self.model = Model::from_bytes(EMPTY_IFC.to_vec()).map_err(unreadable)?;
        if let Err(e) = atomic::persist(tmp.path(), &target, true) {
            // the file is unchanged: map it again
            match Model::open(&self.path) {
                Ok(m) => self.model = m,
                Err(e2) => self.broken = Some(format!("{} could not be opened again after a failed save: {}", self.path.display(), e2.0)),
            }
            return Err(Error::new(ErrorKind::Io, format!("cannot write {}: {e}", target.display())));
        }
        let warnings = std::mem::take(&mut self.warnings);
        let locks = std::mem::take(&mut self.locks);
        match Editor::open(&target) {
            Ok(ed) => *self = ed,
            Err(e) => {
                // the file is written and complete; the edits are in it, but this editor cannot go on
                self.overlay.clear();
                self.deleted.clear();
                self.defined_by = None;
                self.typed_by = None;
                self.members = None;
                self.set_users = None;
                self.guids = None;
                self.referrers = None;
                self.known = None;
                self.broken = Some(format!("{} was saved but could not be opened again: {}", target.display(), e.message));
            }
        }
        self.warnings = warnings;
        self.locks = locks;
        Ok(saved)
    }

    /// What [`Editor::save`] would report and the first `limit` statements it
    /// would change, in id order. The whole file is put together to find out
    /// whether it can be; nothing is written.
    pub fn preview(&mut self, limit: usize) -> Result<(Saved, Vec<Change>)> {
        self.usable()?;
        self.flush()?;
        let bytes = self.write(&mut std::io::sink())?;
        let (changed, added, deleted) = self.counts();
        let mut ids: Vec<u64> = self.overlay.keys().chain(&self.deleted).copied().collect();
        ids.sort_unstable();
        ids.dedup();
        let change = |id: u64| Change {
            id,
            before: self.model.get(id).filter(|_| id < self.first_new).map(|e| e.to_step()),
            after: self.overlay.get(&id).map(|s| format!("#{id}={}{};", s.ty, String::from_utf8_lossy(&s.args))),
        };
        let changes = ids.into_iter().take(limit).map(change).collect();
        Ok((Saved { path: self.path.clone(), bytes, entities: self.len(), changed, added, deleted }, changes))
    }

    /// The edited file as bytes (small files, tests).
    pub fn to_bytes(&mut self) -> Result<Vec<u8>> {
        self.flush()?;
        let mut out = Vec::new();
        self.write(&mut out)?;
        Ok(out)
    }

    fn write_to(&self, path: &Path, target: &Path) -> Result<u64> {
        let f = atomic::create(path, target).map_err(|e| Error::new(ErrorKind::Io, format!("cannot create {}: {e}", path.display())))?;
        let mut w = std::io::BufWriter::with_capacity(4 << 20, f);
        let n = self.write(&mut w)?;
        let f = w.into_inner().map_err(|e| Error::new(ErrorKind::Io, format!("io: {e}")))?;
        f.sync_all()?;
        Ok(n)
    }

    /// Stream the edited file: original bytes between edited statements.
    fn write(&self, out: &mut impl Write) -> Result<u64> {
        self.write_with(out, &mut |_| Ok(0))
    }

    /// As [`Editor::write`], with what `more` writes (and counts) after the last statement.
    pub(crate) fn write_with(&self, out: &mut impl Write, more: &mut dyn FnMut(&mut dyn Write) -> Result<u64>) -> Result<u64> {
        let buf = self.model.bytes();
        let end = data_end(buf)?;
        // edited statements of the original file, in file order
        let mut spans: Vec<(usize, usize, u64)> = self
            .overlay
            .keys()
            .filter(|&&id| id < self.first_new)
            .chain(self.deleted.iter())
            .filter_map(|&id| self.model.get(id).map(|e| (e.span(), id)))
            .map(|(s, id)| (s.start, s.end, id))
            .collect();
        spans.sort_unstable();
        let mut n = 0u64;
        let mut put = |out: &mut dyn Write, b: &[u8]| -> std::io::Result<()> {
            n += b.len() as u64;
            out.write_all(b)
        };
        let mut cur = 0usize;
        for (s, mut e, id) in spans {
            if s < cur {
                continue;
            }
            put(out, &buf[cur..s])?;
            match self.overlay.get(&id) {
                Some(st) => {
                    put(out, format!("#{id}={}", st.ty).as_bytes())?;
                    put(out, &st.args)?;
                    put(out, b";")?;
                }
                None => {
                    // a deleted statement takes its line break along
                    if buf.get(e) == Some(&b'\r') && buf.get(e + 1) == Some(&b'\n') {
                        e += 2;
                    } else if buf.get(e) == Some(&b'\n') {
                        e += 1;
                    }
                }
            }
            cur = e;
        }
        put(out, &buf[cur.min(end)..end])?;
        if cur > end {
            bail!("edited statements extend past the DATA section");
        }
        let mut added: Vec<u64> = self.overlay.keys().copied().filter(|&id| id >= self.first_new).collect();
        added.sort_unstable();
        if !added.is_empty() && end > 0 && !matches!(buf[end - 1], b'\n' | b'\r') {
            put(out, b"\n")?;
        }
        for id in added {
            let st = &self.overlay[&id];
            put(out, format!("#{id}={}", st.ty).as_bytes())?;
            put(out, &st.args)?;
            put(out, b";\n")?;
        }
        let n_more = more(out)?;
        put(out, &buf[end..])?;
        out.flush()?;
        Ok(n + n_more)
    }
}

const EMPTY_IFC: &[u8] = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";

/// Offset of the `ENDSEC` closing the (last) DATA section.
fn data_end(buf: &[u8]) -> Result<usize> {
    let tail = buf.len().saturating_sub(1 << 20);
    let end = rfind_word(&buf[tail..], b"END-ISO-10303-21").map(|p| p + tail).unwrap_or(buf.len());
    match rfind_word(&buf[..end], b"ENDSEC") {
        Some(p) => Ok(p),
        None => bail!("no ENDSEC closing the DATA section"),
    }
}

/// Where the keyword `word`, which begins with an `E`, is last in `buf`: in
/// capitals or not, as it is read.
fn rfind_word(buf: &[u8], word: &[u8]) -> Option<usize> {
    memchr::memrchr2_iter(b'E', b'e', buf).find(|&at| buf[at..].get(..word.len()).is_some_and(|w| w.eq_ignore_ascii_case(word)))
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}
