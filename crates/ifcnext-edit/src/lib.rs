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

mod edits;
pub mod json;
pub mod raw;

use ifcnext::{FxMap, Model, Value};
use ifcnext_write::json::Session;
use ifcnext_write::{atomic, Base, BaseStorey, LengthUnit, Options, Role, Schema};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// Editor error.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl From<ifcnext::Error> for Error {
    fn from(e: ifcnext::Error) -> Self {
        Error(e.0)
    }
}
impl From<ifcnext_write::Error> for Error {
    fn from(e: ifcnext_write::Error) -> Self {
        Error(e.0)
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(format!("io: {e}"))
    }
}

/// Result with the editor's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

macro_rules! bail {
    ($($t:tt)*) => { return Err($crate::Error(format!($($t)*))) };
}
pub(crate) use bail;

/// An entity of the overlay: upper-case type and parenthesised arguments.
#[derive(Clone, Debug)]
struct Stmt {
    ty: String,
    args: String,
}

/// Property-set-like entities and the argument that lists their members.
const MEMBER_LISTS: &[(&str, usize)] = &[("IFCPROPERTYSET", 4), ("IFCELEMENTQUANTITY", 5), ("IFCCOMPLEXPROPERTY", 3), ("IFCPHYSICALCOMPLEXQUANTITY", 2)];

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

/// An IFC file opened for editing. See the crate documentation.
pub struct Editor {
    path: PathBuf,
    model: Model,
    /// Ids from here on are new.
    first_new: u64,
    next: u64,
    over: FxMap<u64, Stmt>,
    deleted: HashSet<u64>,
    /// object → `IfcRelDefinesByProperties` naming it (built on first use).
    defined_by: Option<FxMap<u64, Vec<u64>>>,
    /// property / quantity → number of sets listing it (built on first use).
    members: Option<FxMap<u64, u32>>,
    /// property / quantity set → number of objects relationships give it to (built on first use).
    set_users: Option<FxMap<u64, u32>>,
    /// GlobalId → id of the original file (built on first use).
    guids: Option<Arc<FxMap<String, u64>>>,
    /// Writer appending new elements (between two other edits).
    session: Option<Session<Vec<u8>>>,
    /// Notes for the caller (e.g. relationships merged), from the writer.
    warnings: Vec<String>,
    /// The operation running (see [`Editor::atomic`]): how to undo it.
    txn: Option<Txn>,
    /// Paths locked while the editor lives (see [`Editor::open_locked`]).
    locks: Vec<atomic::PathLock>,
    /// Modification time and size of the opened file, to detect a file that
    /// changed under the editor before saving in place.
    stamp: Option<(SystemTime, u64)>,
    /// Set when the file was saved in place but could not be opened again:
    /// the editor refuses further work.
    broken: Option<String>,
}

/// How to undo the operation running: (id, its previous overlay statement,
/// whether it was deleted), in order, plus the counters before it.
struct Txn {
    undo: Vec<(u64, Option<Stmt>, bool)>,
    next: u64,
    warnings: usize,
}

fn file_stamp(p: &Path) -> Option<(SystemTime, u64)> {
    let md = std::fs::metadata(p).ok()?;
    Some((md.modified().ok()?, md.len()))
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
        let model = Model::open(&path)?;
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
        Ok(Editor::with_model(path.as_ref().to_path_buf(), Model::from_bytes(bytes)?))
    }

    fn with_model(path: PathBuf, model: Model) -> Editor {
        let first_new = model.max_id() + 1;
        Editor {
            path,
            model,
            first_new,
            next: first_new,
            over: FxMap::default(),
            deleted: HashSet::new(),
            defined_by: None,
            members: None,
            set_users: None,
            guids: None,
            session: None,
            warnings: vec![],
            txn: None,
            locks: vec![],
            stamp: None,
            broken: None,
        }
    }

    /// An error once the editor cannot go on (see [`Editor::save`]).
    fn usable(&self) -> Result<()> {
        match &self.broken {
            Some(b) => bail!("{b}; open the file again"),
            None => Ok(()),
        }
    }

    /// Run `f` as one operation: when it fails, every change it made is
    /// undone (all or nothing). `writer`: `f` runs writer operations, whose
    /// session ends after a failure. Nested calls join the outer operation.
    pub(crate) fn atomic<T>(&mut self, writer: bool, f: impl FnOnce(&mut Editor) -> Result<T>) -> Result<T> {
        self.usable()?;
        if self.txn.is_some() {
            return f(self);
        }
        if !writer {
            // relationships of earlier writer operations are merged for good first
            self.flush()?;
        }
        let start = self.next;
        self.txn = Some(Txn { undo: vec![], next: start, warnings: self.warnings.len() });
        let res = f(self);
        let t = self.txn.take().expect("begun");
        if res.is_err() {
            self.rollback(t);
            if writer {
                // what the session recorded for this operation is gone; earlier
                // operations keep their relationships
                if let Err(e) = self.end_session(Some(start)) {
                    self.warnings.push(format!("ending the writer session after an error: {}", e.0));
                }
            }
        }
        res
    }

    fn rollback(&mut self, t: Txn) {
        for (id, prev, was_deleted) in t.undo.into_iter().rev() {
            match prev {
                Some(s) => {
                    self.over.insert(id, s);
                }
                None => {
                    self.over.remove(&id);
                }
            }
            if was_deleted {
                self.deleted.insert(id);
            } else {
                self.deleted.remove(&id);
            }
        }
        self.next = t.next;
        self.warnings.truncate(t.warnings);
        // rebuilt on next use
        self.defined_by = None;
        self.members = None;
        self.set_users = None;
    }

    /// Remember the state of `#id` before the running operation changes it.
    fn record(&mut self, id: u64) {
        if let Some(t) = self.txn.as_mut() {
            t.undo.push((id, self.over.get(&id).cloned(), self.deleted.contains(&id)));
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
    fn ifc2x3(&self) -> bool {
        self.schema().starts_with("IFC2X")
    }
    /// Number of entities after the edits.
    pub fn len(&self) -> u64 {
        let added = self.over.keys().filter(|&&k| k >= self.first_new).count() as u64;
        self.model.len() as u64 - self.deleted.len() as u64 + added
    }
    /// Whether no entities remain after the edits.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// (changed, added, deleted) entity counts.
    pub fn counts(&self) -> (u64, u64, u64) {
        let added = self.over.keys().filter(|&&k| k >= self.first_new).count() as u64;
        (self.over.len() as u64 - added, added, self.deleted.len() as u64)
    }
    /// Next id a new entity gets.
    pub fn next_id(&self) -> u64 {
        self.next
    }
    /// Warnings gathered so far (unknown classes written as proxies, ...).
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    // ------------------------------------------------------------ reading

    /// Whether `#id` exists after the edits.
    pub fn contains(&self, id: u64) -> bool {
        self.over.contains_key(&id) || (!self.deleted.contains(&id) && self.model.contains(id))
    }

    /// Upper-case type of `#id` after the edits.
    pub fn type_of(&self, id: u64) -> Option<&str> {
        match self.over.get(&id) {
            Some(s) => Some(&s.ty),
            None if self.deleted.contains(&id) => None,
            None => self.model.type_of(id),
        }
    }

    /// Type and raw arguments (with parentheses) of `#id`.
    pub fn raw(&self, id: u64) -> Option<(&str, &[u8])> {
        match self.over.get(&id) {
            Some(s) => Some((&s.ty, s.args.as_bytes())),
            None if self.deleted.contains(&id) => None,
            None => self.model.get(id).map(|e| (e.type_name(), e.raw_args())),
        }
    }

    /// Decoded arguments of `#id` after the edits.
    pub fn args(&self, id: u64) -> Result<Vec<Value<'_>>> {
        let Some((_, raw)) = self.raw(id) else { bail!("#{id} does not exist") };
        ifcnext::parse_args(raw).map_err(|e| Error(format!("#{id}: {}", e.0)))
    }

    /// Ids of exactly this type (upper or mixed case, no subtypes) after the edits.
    pub fn ids_of(&self, ty: &str) -> Vec<u64> {
        let u = ty.to_ascii_uppercase();
        let mut v: Vec<u64> = self.model.by_type(&u).map(|e| e.id()).filter(|id| !self.deleted.contains(id)).collect();
        let mut added: Vec<u64> = self.over.iter().filter(|(k, s)| **k >= self.first_new && s.ty == u).map(|(k, _)| *k).collect();
        added.sort_unstable();
        v.extend(added);
        v
    }

    /// Type names present after the edits.
    fn type_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.model.type_names().to_vec();
        for s in self.over.values() {
            if !names.contains(&s.ty) {
                names.push(s.ty.clone());
            }
        }
        names
    }

    /// `{"id","type","args"}` of `#id` (as the model `get` operation); for
    /// arguments that do not parse, `{"id","type","args":null,"error":{"code":"ifc","message"}}`.
    pub fn entity_json(&self, id: u64) -> Option<String> {
        let (ty, _) = self.raw(id)?;
        Some(match self.args(id) {
            Ok(a) => ifcnext::common::entity_json(id, ty, &a),
            Err(e) => serde_json::json!({"id": id, "type": ty, "args": null, "error": {"code": "ifc", "message": e.0}}).to_string(),
        })
    }

    /// Decoded string argument.
    fn str_arg(&self, id: u64, i: usize) -> Option<String> {
        self.args(id).ok()?.get(i).and_then(|v| v.as_str()).map(|s| s.into_owned())
    }

    // ------------------------------------------------------------ overlay

    /// Index contributions of the current version of `#id` (`sign` +1 / -1).
    fn index(&mut self, id: u64, sign: i32) {
        if self.defined_by.is_none() && self.members.is_none() && self.set_users.is_none() {
            return;
        }
        let Some((ty, raw)) = self.raw(id) else { return };
        if ty == "IFCRELDEFINESBYPROPERTIES" {
            let (objs, defs) = rel_objects_and_defs(raw);
            if let Some(map) = self.set_users.as_mut() {
                for &d in &defs {
                    let c = map.entry(d).or_insert(0);
                    *c = if sign > 0 { *c + objs.len() as u32 } else { c.saturating_sub(objs.len() as u32) };
                }
            }
            let Some(map) = self.defined_by.as_mut() else { return };
            for o in objs {
                let e = map.entry(o).or_default();
                if sign > 0 {
                    if !e.contains(&id) {
                        e.push(id);
                    }
                } else {
                    e.retain(|&r| r != id);
                }
            }
        } else if let Some(&(_, at)) = MEMBER_LISTS.iter().find(|(t, _)| *t == ty) {
            if self.members.is_none() {
                return;
            }
            let mut v = vec![];
            if let Some(l) = raw::split(raw).ok().and_then(|a| a.get(at).copied()) {
                raw::refs(l, |r| v.push(r));
            }
            let map = self.members.as_mut().expect("checked");
            for r in v {
                let c = map.entry(r).or_insert(0);
                *c = if sign > 0 { *c + 1 } else { c.saturating_sub(1) };
            }
        }
    }

    /// Replace (or add) `#id`.
    fn put(&mut self, id: u64, ty: &str, args: String) {
        self.record(id);
        self.index(id, -1);
        self.over.insert(id, Stmt { ty: ty.to_ascii_uppercase(), args });
        self.deleted.remove(&id);
        self.index(id, 1);
    }

    /// Replace the arguments of `#id`, keeping its type.
    fn put_args(&mut self, id: u64, args: String) -> Result<()> {
        let ty = self.type_of(id).ok_or_else(|| Error(format!("#{id} does not exist")))?.to_string();
        self.put(id, &ty, args);
        Ok(())
    }

    /// A new entity; returns its id.
    fn add(&mut self, ty: &str, args: String) -> u64 {
        let id = self.next;
        self.next += 1;
        self.put(id, ty, args);
        id
    }

    /// Delete `#id` (no clean-up).
    fn remove(&mut self, id: u64) {
        self.record(id);
        self.index(id, -1);
        self.over.remove(&id);
        if id < self.first_new && self.model.contains(id) {
            self.deleted.insert(id);
        }
    }

    // ------------------------------------------------------------ indexes

    /// `IfcRelDefinesByProperties` ids naming `obj`.
    fn rels_defining(&mut self, obj: u64) -> Vec<u64> {
        if self.defined_by.is_none() {
            let mut map: FxMap<u64, Vec<u64>> = FxMap::default();
            for r in self.ids_of("IFCRELDEFINESBYPROPERTIES") {
                let Some((_, raw)) = self.raw(r) else { continue };
                if let Some(l) = raw::split(raw).ok().and_then(|a| a.get(4).copied()) {
                    raw::refs(l, |o| map.entry(o).or_default().push(r));
                }
            }
            self.defined_by = Some(map);
        }
        self.defined_by.as_ref().and_then(|m| m.get(&obj).cloned()).unwrap_or_default()
    }

    /// Number of objects that `IfcRelDefinesByProperties` give the set `#id`
    /// to (over all relationships naming it).
    fn set_users(&mut self, id: u64) -> u32 {
        if self.set_users.is_none() {
            let mut map: FxMap<u64, u32> = FxMap::default();
            for r in self.ids_of("IFCRELDEFINESBYPROPERTIES") {
                let Some((_, raw)) = self.raw(r) else { continue };
                let (objs, defs) = rel_objects_and_defs(raw);
                for d in defs {
                    *map.entry(d).or_insert(0) += objs.len() as u32;
                }
            }
            self.set_users = Some(map);
        }
        self.set_users.as_ref().and_then(|m| m.get(&id).copied()).unwrap_or(0)
    }

    /// Number of sets listing the property / quantity `#id`.
    fn member_uses(&mut self, id: u64) -> u32 {
        if self.members.is_none() {
            let mut map: FxMap<u64, u32> = FxMap::default();
            for &(ty, at) in MEMBER_LISTS {
                for s in self.ids_of(ty) {
                    let Some((_, raw)) = self.raw(s) else { continue };
                    if let Some(l) = raw::split(raw).ok().and_then(|a| a.get(at).copied()) {
                        raw::refs(l, |m| *map.entry(m).or_insert(0) += 1);
                    }
                }
            }
            self.members = Some(map);
        }
        self.members.as_ref().and_then(|m| m.get(&id).copied()).unwrap_or(0)
    }

    /// Resolve an object reference: an id, or a GlobalId.
    pub fn find_guid(&mut self, guid: &str) -> Option<u64> {
        let quoted = format!("'{guid}'");
        let current = |me: &Editor, id: u64| me.raw(id).and_then(|(_, r)| raw::split(r).ok()?.first().map(|g| *g == quoted.as_bytes())).unwrap_or(false);
        // new or edited entities first: the index only knows the original file
        if let Some(id) = self.over.keys().copied().filter(|&id| current(self, id)).min() {
            return Some(id);
        }
        let id = *self.guid_index().get(guid)?;
        current(self, id).then_some(id)
    }

    /// GlobalId → id of the original file (built on first use).
    fn guid_index(&mut self) -> Arc<FxMap<String, u64>> {
        if self.guids.is_none() {
            use rayon::prelude::*;
            let pairs: Vec<(String, u64)> = self
                .model
                .par_iter()
                .filter_map(|e| {
                    let a = e.raw_args();
                    // IfcRoot: the first argument is a 22-character string
                    (a.len() > 25 && a[1] == b'\'' && a[24] == b'\'').then(|| (String::from_utf8_lossy(&a[2..24]).into_owned(), e.id()))
                })
                .collect();
            self.guids = Some(Arc::new(pairs.into_iter().collect()));
        }
        self.guids.clone().expect("built")
    }

    /// Tells the writer which GlobalIds the file uses now, so that new
    /// objects cannot repeat one (edits between writer operations end the
    /// writer session, so this snapshot stays current while it lives).
    fn guid_check(&mut self) -> ifcnext_write::GuidCheck {
        let index = self.guid_index();
        // original entities that were replaced or deleted: their GlobalIds are checked below
        let dead: HashSet<u64> = self.deleted.iter().chain(self.over.keys()).copied().collect();
        let live: HashSet<String> = self
            .over
            .values()
            .filter_map(|s| {
                let a = s.args.as_bytes();
                (a.len() > 25 && a[1] == b'\'' && a[24] == b'\'').then(|| String::from_utf8_lossy(&a[2..24]).into_owned())
            })
            .collect();
        Box::new(move |g: &str| live.contains(g) || index.get(g).is_some_and(|id| !dead.contains(id)))
    }

    /// Tells the writer what the objects of the file are, so that a type,
    /// material or property set target given by id must exist and be of the
    /// right kind (a snapshot, like [`Editor::guid_check`]).
    fn external_check(&mut self) -> ifcnext_write::ExternalCheck {
        const MATERIALS: &[&str] = &[
            "IFCMATERIAL", "IFCMATERIALLIST", "IFCMATERIALLAYER", "IFCMATERIALLAYERSET", "IFCMATERIALLAYERSETUSAGE", "IFCMATERIALPROFILE",
            "IFCMATERIALPROFILESET", "IFCMATERIALPROFILESETUSAGE", "IFCMATERIALPROFILESETUSAGETAPERING", "IFCMATERIALCONSTITUENT", "IFCMATERIALCONSTITUENTSET",
        ];
        let target_ty = |t: &str| !matches!(ifcnext_write::schema::family(t, true, true), ifcnext_write::schema::Family::Root | ifcnext_write::schema::Family::Other);
        let mut types: HashSet<u64> = HashSet::new();
        let mut materials: HashSet<u64> = HashSet::new();
        for t in self.type_names() {
            if MATERIALS.contains(&t.as_str()) {
                materials.extend(self.ids_of(&t));
            } else if ifcnext_write::schema::family(&t, true, false) == ifcnext_write::schema::Family::TypeObject {
                types.extend(self.ids_of(&t).into_iter().filter(|&id| self.rooted(id)));
            }
        }
        let index = self.guid_index();
        let mut targets: HashSet<u64> = index.values().copied().filter(|&id| !self.over.contains_key(&id) && !self.deleted.contains(&id) && self.type_of(id).is_some_and(target_ty)).collect();
        for (&id, s) in &self.over {
            let a = s.args.as_bytes();
            if a.len() > 25 && a[1] == b'\'' && a[24] == b'\'' && target_ty(&s.ty) {
                targets.insert(id);
            }
        }
        Box::new(move |id, role| {
            let (ok, what) = match role {
                Role::Type => (types.contains(&id), "a type object (IfcTypeObject) of the file"),
                Role::Material => (materials.contains(&id), "a material of the file"),
                Role::Target => (targets.contains(&id), "an object of the file (element, space, storey, type, ...)"),
            };
            if ok {
                Ok(())
            } else {
                Err(format!("#{id} is not {what}"))
            }
        })
    }

    // ------------------------------------------------------------ new elements

    /// What the writer needs to append to this file.
    fn base(&self) -> Result<(Options, Base)> {
        let schema = self.schema();
        let schema = if schema.starts_with("IFC4") {
            Schema::Ifc4
        } else if schema.starts_with("IFC2X3") {
            Schema::Ifc2x3
        } else {
            bail!("adding elements to {schema} files is not supported (IFC2X3, IFC4, IFC4X3)")
        };
        let project = *self.ids_of("IFCPROJECT").first().ok_or_else(|| Error("the file has no IfcProject".into()))?;
        let length_unit = self.length_unit(project)?;
        // body context: a 'Body' sub-context, else the 3D 'Model' context
        let mut body = None;
        for c in self.ids_of("IFCGEOMETRICREPRESENTATIONSUBCONTEXT") {
            if self.str_arg(c, 0).is_some_and(|s| s.eq_ignore_ascii_case("Body")) {
                body = Some(c);
                break;
            }
        }
        if body.is_none() {
            let ctx = self.ids_of("IFCGEOMETRICREPRESENTATIONCONTEXT");
            body = ctx.iter().copied().find(|&c| self.str_arg(c, 1).is_some_and(|s| s.eq_ignore_ascii_case("Model"))).or_else(|| ctx.first().copied());
        }
        let body_context = body.ok_or_else(|| Error("the file has no geometric representation context".into()))?;
        let building = self.ids_of("IFCBUILDING").first().copied();
        let placement_of = |id: u64| self.args(id).ok().and_then(|a| a.get(5).and_then(Value::as_ref));
        let storeys = self.ids_of("IFCBUILDINGSTOREY").into_iter().filter_map(|id| Some(BaseStorey { id, placement: placement_of(id)? })).collect();
        let opts = Options { schema, length_unit, application: "ifcnext-edit".into(), ..Options::default() };
        let base = Base {
            next_id: self.next,
            owner_history: self.ids_of("IFCOWNERHISTORY").first().copied(),
            body_context,
            project,
            site: self.ids_of("IFCSITE").first().copied(),
            building,
            building_placement: building.and_then(placement_of),
            storeys,
        };
        Ok((opts, base))
    }

    /// The project's length unit, as the writer knows it.
    fn length_unit(&self, project: u64) -> Result<LengthUnit> {
        let Some(ua) = self.args(project)?.get(8).and_then(Value::as_ref) else { return Ok(LengthUnit::Metre) };
        for u in self.args(ua).map(|a| a.first().map(Value::as_refs).unwrap_or_default()).unwrap_or_default() {
            let Ok(a) = self.args(u) else { continue };
            if a.get(1).and_then(Value::as_enum) != Some("LENGTHUNIT") {
                continue;
            }
            return match self.type_of(u) {
                Some("IFCSIUNIT") => match a.get(2).and_then(Value::as_enum) {
                    None => Ok(LengthUnit::Metre),
                    Some("MILLI") => Ok(LengthUnit::Millimetre),
                    Some("CENTI") => Ok(LengthUnit::Centimetre),
                    Some(p) => bail!("unsupported length unit {p}METRE for new elements"),
                },
                _ => {
                    let n = a.get(2).and_then(|v| v.as_str()).map(|s| s.to_ascii_uppercase()).unwrap_or_default();
                    if n.contains("FOOT") || n.contains("FEET") {
                        Ok(LengthUnit::Foot)
                    } else if n.contains("INCH") {
                        Ok(LengthUnit::Inch)
                    } else {
                        bail!("unsupported length unit {n:?} for new elements")
                    }
                }
            };
        }
        Ok(LengthUnit::Metre)
    }

    /// The writer session (started on first use).
    fn session(&mut self) -> Result<&mut Session<Vec<u8>>> {
        if self.session.is_none() {
            let (opts, base) = self.base()?;
            let mut s = Session::append(Vec::new(), opts, &base)?;
            let check = self.guid_check();
            s.writer()?.set_guid_check(check);
            let check = self.external_check();
            s.writer()?.set_external_check(check);
            for st in &base.storeys {
                if let Some(n) = self.str_arg(st.id, 2) {
                    s.name("storey", &n, st.id);
                }
            }
            for m in self.ids_of("IFCMATERIAL") {
                if let Some(n) = self.str_arg(m, 0) {
                    s.name("material", &n, m);
                }
            }
            for t in self.type_names() {
                if !(t.ends_with("TYPE") || t.ends_with("STYLE")) || t.starts_with("IFCREL") {
                    continue;
                }
                for id in self.ids_of(&t) {
                    // type objects are rooted: GlobalId first, Name third
                    let Some((_, raw)) = self.raw(id) else { continue };
                    if raw.len() > 25 && raw[1] == b'\'' && raw[24] == b'\'' {
                        if let Some(n) = self.str_arg(id, 2) {
                            s.name("type", &n, id);
                        }
                    }
                }
            }
            self.session = Some(s);
        }
        Ok(self.session.as_mut().expect("started"))
    }

    /// Run one writer operation (`wall`, `slab`, `element`, `storey`, ...)
    /// on the file. Its entities join the overlay at once; its relationships
    /// are merged into the file's when another kind of edit follows. A
    /// failing operation changes nothing (its entities are dropped).
    pub fn writer_call(&mut self, op: &str, req: &serde_json::Value, bin: &[u8]) -> Result<serde_json::Value> {
        if matches!(op, "finish" | "status") {
            bail!("{op:?} is a writer operation; editors use \"save\" and \"status\"");
        }
        self.atomic(true, |ed| {
            let res = ed.session()?.call(op, req, bin);
            // what was written joins the overlay (undone by `atomic` on an error)
            let s = ed.session.as_mut().expect("started");
            let w = s.writer()?;
            ed.next = w.next_id();
            let bytes = w.drain()?;
            for (id, ty, args) in raw::statements(&bytes)? {
                ed.put(id, &ty, args);
            }
            Ok(res?)
        })
    }

    /// End the writer session: merge its relationships into the file's.
    fn flush(&mut self) -> Result<()> {
        self.end_session(None)
    }

    /// End the writer session, merging its relationships into the file's.
    /// With `keep_below`, what the session wrote from that id on was undone
    /// (a failed operation): those entities and relationships are dropped.
    fn end_session(&mut self, keep_below: Option<u64>) -> Result<()> {
        let Some(mut s) = self.session.take() else { return Ok(()) };
        let Some(mut w) = s.take_writer() else { return Ok(()) };
        let rels = w.take_relations();
        let oh = w.owner_history_id();
        self.warnings.extend(w.summary().warnings);
        let keep = |id: u64| keep_below.is_none_or(|k| id < k);
        let bytes = w.drain()?;
        match keep_below {
            Some(k) => self.next = k,
            None => {
                self.next = w.next_id();
                for (id, ty, args) in raw::statements(&bytes)? {
                    self.put(id, &ty, args);
                }
            }
        }
        if !keep(oh) {
            return Ok(());
        }
        let oh = format!("#{oh}");
        let kept = |list: Vec<(u64, Vec<u64>)>| -> Vec<(u64, Vec<u64>)> {
            list.into_iter().filter(|(r, _)| keep(*r)).map(|(r, items)| (r, items.into_iter().filter(|&i| keep(i)).collect())).collect()
        };
        for (relating, items) in kept(rels.contained) {
            self.relate("IFCRELCONTAINEDINSPATIALSTRUCTURE", 5, 4, relating, &items, &oh);
        }
        for (relating, items) in kept(rels.aggregates) {
            self.relate("IFCRELAGGREGATES", 4, 5, relating, &items, &oh);
        }
        for (relating, items) in kept(rels.types) {
            self.relate("IFCRELDEFINESBYTYPE", 5, 4, relating, &items, &oh);
        }
        for (relating, items) in kept(rels.materials) {
            self.relate("IFCRELASSOCIATESMATERIAL", 5, 4, relating, &items, &oh);
        }
        Ok(())
    }

    /// Add `items` to the relationship of type `ty` whose argument `one`
    /// is `relating` (its list is argument `many`), or create one.
    fn relate(&mut self, ty: &str, one: usize, many: usize, relating: u64, items: &[u64], oh: &str) {
        if relating == 0 || items.is_empty() {
            return;
        }
        let target = format!("#{relating}");
        for r in self.ids_of(ty) {
            let Some((_, raw)) = self.raw(r) else { continue };
            let Ok(a) = raw::split(raw) else { continue };
            if a.get(one).map(|x| *x == target.as_bytes()) != Some(true) {
                continue;
            }
            let Some(Ok(list)) = a.get(many).map(|l| raw::split(l)) else { continue };
            let mut v: Vec<Vec<u8>> = list.iter().map(|x| x.to_vec()).collect();
            v.extend(items.iter().map(|i| format!("#{i}").into_bytes()));
            let mut a: Vec<Vec<u8>> = a.iter().map(|x| x.to_vec()).collect();
            a[many] = raw::join(&v).into_bytes();
            let args = raw::join(&a);
            self.put(r, ty, args);
            return;
        }
        let list = raw::join(&items.iter().map(|i| format!("#{i}")).collect::<Vec<_>>());
        let (a, b) = if one < many { (target, list) } else { (list, target) };
        let g = ifcnext_write::guid::new();
        self.add(ty, format!("('{g}',{oh},$,$,{a},{b})"));
    }

    /// `#oh` for new rooted entities (`$` in IFC4 files that have none).
    fn owner_history(&mut self) -> String {
        if let Some(oh) = self.ids_of("IFCOWNERHISTORY").first() {
            return format!("#{oh}");
        }
        if !self.ifc2x3() {
            return "$".into();
        }
        let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let person = self.add("IFCPERSON", "($,'Unknown',$,$,$,$,$,$)".into());
        let org = self.add("IFCORGANIZATION", "($,'Unknown',$,$,$)".into());
        let pao = self.add("IFCPERSONANDORGANIZATION", format!("(#{person},#{org},$)"));
        let v = env!("CARGO_PKG_VERSION");
        let app = self.add("IFCAPPLICATION", format!("(#{org},'{v}','ifcnext-edit','ifcnext-edit')"));
        let oh = self.add("IFCOWNERHISTORY", format!("(#{pao},#{app},$,.MODIFIED.,{ts},#{pao},#{app},{ts})"));
        format!("#{oh}")
    }

    // ------------------------------------------------------------ saving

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
        let bytes = self.write_to(tmp.path())?;
        let (changed, added, deleted) = self.counts();
        let entities = self.len();
        // an editor opened with `open_locked` holds the lock already
        let _lock = if self.locks.iter().any(|l| l.covers(&target)) { None } else { Some(atomic::lock(&target)) };
        let saved = Saved { path: target.clone(), bytes, entities, changed, added, deleted };
        if !in_place {
            atomic::persist(tmp.path(), &target, overwrite).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    Error(format!("{} exists (pass \"overwrite\": true to replace it)", target.display()))
                } else {
                    Error(format!("cannot write {}: {e}", target.display()))
                }
            })?;
            return Ok(saved);
        }
        if self.stamp.is_some() && file_stamp(&target) != self.stamp {
            bail!("conflict: {} changed since it was opened (saved by someone else?); open it again and redo the edits", target.display());
        }
        // release the mapping first: a mapped file cannot be replaced on Windows
        self.model = Model::from_bytes(EMPTY_IFC.to_vec())?;
        if let Err(e) = atomic::persist(tmp.path(), &target, true) {
            // the file is unchanged: map it again
            match Model::open(&self.path) {
                Ok(m) => self.model = m,
                Err(e2) => self.broken = Some(format!("{} could not be opened again after a failed save: {}", self.path.display(), e2.0)),
            }
            bail!("cannot write {}: {e}", target.display());
        }
        let warnings = std::mem::take(&mut self.warnings);
        let locks = std::mem::take(&mut self.locks);
        match Editor::open(&target) {
            Ok(ed) => *self = ed,
            Err(e) => {
                // the file is written and complete; the edits are in it, but this editor cannot go on
                self.over.clear();
                self.deleted.clear();
                self.defined_by = None;
                self.members = None;
                self.set_users = None;
                self.guids = None;
                self.broken = Some(format!("{} was saved but could not be opened again: {}", target.display(), e.0));
            }
        }
        self.warnings = warnings;
        self.locks = locks;
        Ok(saved)
    }

    /// The edited file as bytes (small files, tests).
    pub fn to_bytes(&mut self) -> Result<Vec<u8>> {
        self.flush()?;
        let mut out = Vec::new();
        self.write(&mut out)?;
        Ok(out)
    }

    fn write_to(&self, path: &Path) -> Result<u64> {
        let f = std::fs::File::create(path).map_err(|e| Error(format!("cannot create {}: {e}", path.display())))?;
        let mut w = std::io::BufWriter::with_capacity(4 << 20, f);
        let n = self.write(&mut w)?;
        let f = w.into_inner().map_err(|e| Error(format!("io: {e}")))?;
        f.sync_all()?;
        Ok(n)
    }

    /// Stream the edited file: original bytes between edited statements.
    fn write(&self, out: &mut impl Write) -> Result<u64> {
        let buf = self.model.bytes();
        let end = data_end(buf)?;
        // edited statements of the original file, in file order
        let mut spans: Vec<(usize, usize, u64)> = self
            .over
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
            match self.over.get(&id) {
                Some(st) => put(out, format!("#{id}={}{};", st.ty, st.args).as_bytes())?,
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
        let mut added: Vec<u64> = self.over.keys().copied().filter(|&id| id >= self.first_new).collect();
        added.sort_unstable();
        if !added.is_empty() && end > 0 && !matches!(buf[end - 1], b'\n' | b'\r') {
            put(out, b"\n")?;
        }
        for id in added {
            let st = &self.over[&id];
            put(out, format!("#{id}={}{};\n", st.ty, st.args).as_bytes())?;
        }
        put(out, &buf[end..])?;
        out.flush()?;
        Ok(n)
    }
}

/// Objects (argument 4) and property definitions (argument 5: one, or an
/// IFC4 list, maybe typed) of a raw `IfcRelDefinesByProperties`.
fn rel_objects_and_defs(raw: &[u8]) -> (Vec<u64>, Vec<u64>) {
    let (mut objs, mut defs) = (vec![], vec![]);
    if let Ok(a) = raw::split(raw) {
        if let Some(l) = a.get(4) {
            raw::refs(l, |r| objs.push(r));
        }
        if let Some(d) = a.get(5) {
            raw::refs(d, |r| defs.push(r));
        }
    }
    (objs, defs)
}

const EMPTY_IFC: &[u8] = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";

/// Offset of the `ENDSEC` closing the (last) DATA section.
fn data_end(buf: &[u8]) -> Result<usize> {
    let tail = buf.len().saturating_sub(1 << 20);
    let end = memchr::memmem::rfind(&buf[tail..], b"END-ISO-10303-21").map(|p| p + tail).unwrap_or(buf.len());
    match memchr::memmem::rfind(&buf[..end], b"ENDSEC") {
        Some(p) => Ok(p),
        None => bail!("no ENDSEC closing the DATA section"),
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}
