//! `ifcnext-edit` — edit existing IFC files without loading them.
//!
//! An [`Editor`] keeps the original file memory-mapped (an [`ifcnext::Model`])
//! and records edits in an overlay: replaced entities, added entities and
//! deleted ids. Nothing else is decoded or held in memory, so files larger
//! than RAM can be edited, and [`Editor::save`] streams the result: every
//! untouched statement is copied byte for byte from the mapping, edited ones
//! are written in their original place, new ones (ids after the largest id of
//! the file) before the end of the DATA section.
//!
//! Edits:
//! * [`Editor::set_attribute`]: Name, Description, ObjectType, Tag, LongName,
//!   PredefinedType, ... by name or by index.
//! * [`Editor::set_properties`] / [`Editor::set_quantities`]: change a value, add
//!   it to an existing set, or create the set. A set shared with other
//!   objects is copied first, so only the given object changes.
//! * [`Editor::delete`]: the element, its openings, the doors and windows
//!   filling them and its aggregated parts; references in `IfcRel*` entities
//!   are removed, relationships left empty are deleted, and property sets
//!   nobody uses any more go with them.
//! * New elements: the `ifcnext-write` operations (`wall`, `slab`, `element`,
//!   ...) run on the opened file through [`Editor::call`] (see [`json`]) and
//!   join the file's storeys, materials and types.
//!
//! Lookups that need relationships (property sets of an object, users of a
//! property) build small indexes on first use, from the relationship
//! entities only.

#![warn(missing_docs)]

mod attr;
mod edits;
mod indexes;
pub mod json;
mod map;
mod merge;
mod overlay;
mod property;
pub mod raw;
mod referrers;
mod save;
mod session;
mod statements;
mod unused;

pub use map::Place;
pub use merge::{merge, MergeOptions, Merged, MergedModel};
pub use save::{Change, Saved};
pub use unused::Unused;

use ifcnext::{FxMap, Model, OpenOptions};
use ifcnext_write::json::Session;
use ifcnext_write::{atomic, Schema};
pub use ifcnext_write::{Error, ErrorKind, Result};
use referrers::Referrers;
use save::file_stamp;
use session::Known;
use statements::{Guid, Statements, Stmt};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// The error of a file that is no readable model.
pub(crate) fn unreadable(e: ifcnext::Error) -> Error {
    Error::refused(e.0)
}

macro_rules! bail {
    ($($t:tt)*) => { return Err($crate::Error::refused(format!($($t)*))) };
}
pub(crate) use bail;

/// An IFC file opened for editing. See the crate documentation.
pub struct Editor {
    path: PathBuf,
    model: Model,
    /// Ids from here on are new.
    first_new: u64,
    next: u64,
    /// Entities added or changed, by id.
    overlay: Statements,
    deleted: HashSet<u64>,
    /// object → `IfcRelDefinesByProperties` naming it (built on first use).
    defined_by: Option<FxMap<u64, Vec<u64>>>,
    /// Object -> its type object, built on first use.
    typed_by: Option<FxMap<u64, u64>>,
    /// property / quantity → number of sets listing it (built on first use).
    members: Option<FxMap<u64, u32>>,
    /// property / quantity set → number of objects relationships give it to (built on first use).
    set_users: Option<FxMap<u64, u32>>,
    /// GlobalId → id of the original file (built on first use).
    guids: Option<Arc<FxMap<Guid, u64>>>,
    /// Object, shape, placement or set → what refers to it (built by the first delete).
    referrers: Option<Referrers>,
    /// What a writer session needs to know of the original file (built on first use).
    known: Option<Arc<Known>>,
    /// Writer appending new elements (between two other edits).
    session: Option<Session<Vec<u8>>>,
    /// Notes for the caller (e.g. relationships merged), from the writer.
    warnings: Vec<String>,
    /// The operation running (see [`Editor::atomic`]): how to undo it.
    transaction: Option<Transaction>,
    /// Paths locked while the editor lives (see [`Editor::open_locked`]).
    locks: Vec<atomic::PathLock>,
    /// Modification time and size of the opened file, to detect a file that
    /// changed under the editor before saving in place.
    stamp: Option<(SystemTime, u64)>,
    /// Set when the file was saved in place but could not be opened again:
    /// the editor refuses further work.
    broken: Option<String>,
}

/// How to undo the operation running: the state of what it changed, in order,
/// and the counters before it.
struct Transaction {
    undo: Vec<UndoStep>,
    next: u64,
    warnings: usize,
}

/// An entity before a change.
struct UndoStep {
    id: u64,
    /// Its statement in the overlay, if it had one.
    statement: Option<Stmt>,
    deleted: bool,
}

impl Editor {
    /// Open (map and index) a file for editing.
    ///
    /// Saving in place later fails (`conflict`) when the file was changed
    /// meanwhile (e.g. saved by another editor), instead of silently
    /// discarding that change. Use [`Editor::open_locked`] to keep other
    /// saves of the file out for the editor's whole life.
    pub fn open(path: impl AsRef<Path>) -> Result<Editor> {
        let path = path.as_ref().to_path_buf();
        let stamp = file_stamp(&path);
        // (no index is saved for a file about to change)
        let model = Model::open_with(&path, &OpenOptions { use_index: true, ..OpenOptions::default() }).map_err(unreadable)?;
        let mut ed = Editor::with_model(path, model);
        ed.stamp = stamp;
        Ok(ed)
    }

    /// Open `path` holding the process-wide lock of `path` (and of `output`,
    /// where the result will be saved) until the editor is dropped: saves of
    /// those paths by others in this process (editors, writers, `create`)
    /// wait, so open → edits → save is never interleaved with another update
    /// of the file (no lost updates). Locks are taken in a fixed order, so
    /// two such editors cannot deadlock. Do not open a second locked editor
    /// of the same path on one thread while the first lives.
    pub fn open_locked(path: impl AsRef<Path>, output: Option<&Path>) -> Result<Editor> {
        let p = path.as_ref();
        let mut paths = vec![p];
        paths.extend(output);
        let locks = atomic::lock_all(&paths);
        let mut ed = Editor::open(p)?;
        ed.locks = locks;
        Ok(ed)
    }

    /// Edit an in-memory file (`path` is where [`Editor::save`] writes by default).
    pub fn from_bytes(path: impl AsRef<Path>, bytes: Vec<u8>) -> Result<Editor> {
        Ok(Editor::with_model(path.as_ref().to_path_buf(), Model::from_bytes(bytes).map_err(unreadable)?))
    }

    pub(crate) fn with_model(path: PathBuf, model: Model) -> Editor {
        let first_new = model.max_id() + 1;
        Editor {
            path,
            model,
            first_new,
            next: first_new,
            overlay: Statements::default(),
            deleted: HashSet::new(),
            defined_by: None,
            typed_by: None,
            members: None,
            set_users: None,
            guids: None,
            referrers: None,
            known: None,
            session: None,
            warnings: vec![],
            transaction: None,
            locks: vec![],
            stamp: None,
            broken: None,
        }
    }

    /// An error once the editor cannot go on (see [`Editor::save`]).
    pub(crate) fn usable(&self) -> Result<()> {
        match &self.broken {
            Some(b) => bail!("{b}; open the file again"),
            None => Ok(()),
        }
    }

    /// The original file (as opened or last saved in place).
    pub fn model(&self) -> &Model {
        &self.model
    }
    /// Where [`Editor::save`] writes by default.
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Main schema (`IFC4`, `IFC2X3`, `IFC4X3_ADD2`, ...).
    pub fn schema(&self) -> String {
        self.model.schema()
    }
    /// The entity layouts of the file, as the writer knows them.
    pub(crate) fn layouts(&self) -> Schema {
        Schema::of_file(&self.schema())
    }
    pub(crate) fn ifc2x3(&self) -> bool {
        self.layouts() == Schema::Ifc2x3
    }
    /// Number of entities after the edits.
    pub fn len(&self) -> u64 {
        let added = self.overlay.keys().filter(|&&k| k >= self.first_new).count() as u64;
        self.model.len() as u64 - self.deleted.len() as u64 + added
    }
    /// Whether no entities remain after the edits.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// (changed, added, deleted) entity counts.
    pub fn counts(&self) -> (u64, u64, u64) {
        let added = self.overlay.keys().filter(|&&k| k >= self.first_new).count() as u64;
        (self.overlay.len() as u64 - added, added, self.deleted.len() as u64)
    }
    /// Next id a new entity gets.
    pub fn next_id(&self) -> u64 {
        self.next
    }
    /// Warnings gathered so far (unknown classes written as proxies, ...).
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
}
