//! The files the API keeps: upload, versions, download and delete.

use super::paths::{client_path, is_model, model_path};
use super::Session;
use crate::access::{self, Access};
use crate::files::{self, Expect, FileRecord, Store};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

/// A file to send (see [`Session::file_content`]).
pub struct Content {
    /// Its path, for the file name.
    pub name: String,
    pub body: files::Sent,
    /// `body` is gzip (sent with `Content-Encoding: gzip`).
    pub gzip: bool,
    /// The bytes of `body`.
    pub len: u64,
    /// The entity tag, without quotes: this version, in this encoding.
    pub etag: String,
    /// When it was written (Unix seconds).
    pub modified: Option<u64>,
    /// It was named by id: one version, which never changes.
    pub immutable: bool,
}

impl Session {
    /// Store an uploaded IFC file as the next version of `path` (`only_new`:
    /// refused when `path` names a model already). `expected` is the declared
    /// length (`Content-Length`): a body that ends early stores nothing.
    /// Without one (chunked), the body must end like an IFC file
    /// (`END-ISO-10303-21;`). The reply is the new file (see [`crate::files`]).
    pub fn upload(&self, path: &str, body: &mut dyn Read, max_bytes: u64, expected: Option<u64>, only_new: bool) -> OpResult<Json> {
        // `If-None-Match: *` on a path that is taken: 412, as HTTP has it (RFC 9110)
        self.upload_inner(path, body, max_bytes, expected, only_new).map_err(|e| match e.code {
            ErrorCode::Exists if only_new => OpError::new(ErrorCode::PreconditionFailed, e.message),
            _ => e,
        })
    }

    fn upload_inner(&self, path: &str, body: &mut dyn Read, max_bytes: u64, expected: Option<u64>, only_new: bool) -> OpResult<Json> {
        let st = self.root.store_for("uploading models")?;
        let path = model_path(path)?;
        self.caller.require_access(&path, Access::Write)?;
        if only_new {
            self.refuse_existing(&path, "upload without If-None-Match")?;
        }
        // one PUT to object storage takes at most MAX_PUT: refuse a larger body before receiving it
        let max_bytes = if self.root.is_remote() && (max_bytes == 0 || max_bytes > crate::remote::MAX_PUT) { crate::remote::MAX_PUT } else { max_bytes };
        let r = self.files.receive(st, body, max_bytes, expected).map_err(|e| self.hide_server_paths(e))?;
        Ok(self.files.add(st, &path, r, if only_new { Expect::New } else { Expect::Any }).map_err(|e| self.hide_server_paths(e))?.to_json())
    }

    /// The file the API wrote that `target` (an id or a path) names, if any,
    /// when the caller may read it; a path it may not read is refused before
    /// the store is asked.
    pub(super) fn stored(&self, target: &str) -> OpResult<Option<(Store<'_>, FileRecord)>> {
        if !files::is_id(target) {
            self.caller.require_access(&client_path(target), Access::Read)?;
        }
        let Some(st) = self.root.store() else { return Ok(None) };
        let Some(m) = self.files.find(st, target).map_err(|e| self.hide_server_paths(e))? else { return Ok(None) };
        self.caller.require_access(&m.path, Access::Read)?;
        Ok(Some((st, m)))
    }

    /// The files the API wrote that `target` names: one version (an id), or
    /// every version of a path, oldest first. `not_found` when there is none.
    fn named_files(&self, target: &str, access: Access) -> OpResult<(Store<'_>, Vec<FileRecord>)> {
        let st = self.root.store_for("files")?;
        let found = if files::is_id(target) {
            self.files.find(st, target)?.into_iter().collect()
        } else {
            self.caller.require_access(&client_path(target), access)?;
            self.files.refresh(st, false)?;
            self.files.versions(target)
        };
        if found.is_empty() {
            return Err(OpError::new(ErrorCode::NotFound, format!("no file {target:?} (an id, or the path of a file uploaded or written through the API)")));
        }
        for m in &found {
            self.caller.require_access(&m.path, access)?;
        }
        Ok((st, found))
    }

    /// The id of version `version` of the file at `path` (`None`: the latest).
    pub fn version_id(&self, path: &str, version: Option<u64>) -> OpResult<String> {
        let (_, found) = self.named_files(path, Access::Read).map_err(|e| self.hide_server_paths(e))?;
        let m = match version {
            None => found.last(),
            Some(v) => found.iter().find(|m| m.version == v),
        };
        m.map(|m| m.id.clone()).ok_or_else(|| OpError::new(ErrorCode::NotFound, format!("{path} has no version {}", version.unwrap_or(0))))
    }

    /// What `target` is: one version (an id: its record), or a path (its versions).
    pub fn file_info(&self, target: &str) -> OpResult<Json> {
        let (_, found) = self.named_files(target, Access::Read).map_err(|e| self.hide_server_paths(e))?;
        if files::is_id(target) {
            return Ok(found[0].to_json());
        }
        Ok(json!({"path": found.last().map(|m| m.path.clone()), "versions": found.iter().map(FileRecord::to_json).collect::<Vec<_>>()}))
    }

    /// The versions of the file at `path`, as a list (see [`access::List`]):
    /// `version_from`, `version_to`, `sort_by` (`version`, `created_at`,
    /// `bytes`; newest first), `limit`, `offset`, `fields`.
    pub fn versions(&self, path: &str, q: &serde_json::Map<String, Json>) -> OpResult<Json> {
        let (_, found) = self.named_files(path, Access::Read).map_err(|e| self.hide_server_paths(e))?;
        let num = |k: &str| -> OpResult<Option<u64>> {
            match q.get(k) {
                None | Some(Json::Null) => Ok(None),
                Some(v) => v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).map(Some).ok_or_else(|| OpError::new(ErrorCode::BadRequest, format!("\"{k}\" must be a whole number"))),
            }
        };
        let (from, to) = (num("version_from")?, num("version_to")?);
        let mut q = q.clone();
        if q.get("order").is_none() {
            q.insert("order".into(), json!("desc"));
        }
        let mut list = access::List::new(&q, "version", &["version", "created_at", "bytes"])?.only_fields(MODEL_FIELDS)?;
        for (k, v) in [("version_from", from), ("version_to", to)] {
            if let Some(v) = v {
                list = list.applied(k, json!(v));
            }
        }
        let count = found.len();
        let latest = found.last().map(|m| m.version);
        let items: Vec<Json> = found.iter().filter(|m| from.is_none_or(|f| m.version >= f) && to.is_none_or(|t| m.version <= t)).map(version_json).collect();
        let mut out = list.run(items, |_, _| true)?;
        out["path"] = json!(found.last().map(|m| m.path.clone()));
        out["version_count"] = json!(count);
        out["latest_version"] = json!(latest);
        Ok(out)
    }

    /// Delete one version (an id) or every version of a path.
    pub fn delete(&self, target: &str) -> OpResult<Json> {
        let (st, found) = self.named_files(target, Access::Write).map_err(|e| self.hide_server_paths(e))?;
        let mut deleted = Vec::new();
        for m in &found {
            self.cache.remove(Path::new(&m.id));
            self.files.delete(st, m).map_err(|e| self.hide_server_paths(e))?;
            deleted.push(m.id.clone());
        }
        Ok(json!({"deleted": deleted}))
    }

    /// Delete every version of every file the API wrote in project `id`; how many paths.
    pub fn delete_project_files(&self, id: &str) -> OpResult<usize> {
        let Some(st) = self.root.store() else { return Ok(0) };
        let prefix = format!("{id}/");
        let paths: Vec<String> = self.files.latest(st).map_err(|e| self.hide_server_paths(e))?.into_iter().map(|m| m.path).filter(|p| p.to_lowercase().starts_with(&prefix)).collect();
        for p in &paths {
            self.delete(p)?;
        }
        Ok(paths.len())
    }

    /// The bytes of a file, to download: a version (an id), the latest version
    /// of a path, or a file in a local folder. Returns its name, its bytes,
    /// and whether they are gzip (only when `gzip`: the client accepts it).
    pub fn file_content(&self, target: &str, gzip: bool) -> OpResult<Content> {
        if let Some((st, m)) = self.stored(target)? {
            let (body, packed) = self.files.content(st, &m, gzip).map_err(|e| self.hide_server_paths(e))?;
            let len = match &body {
                files::Sent::Plain(f) => f.metadata().map(|md| md.len()).unwrap_or(m.bytes),
                files::Sent::Packed(_) => m.stored.unwrap_or(m.bytes),
            };
            let tag = m.sha256.get(..32).unwrap_or(&m.sha256);
            return Ok(Content {
                etag: if packed { format!("{tag}.gz") } else { tag.to_string() },
                modified: crate::remote::parse_utc(&m.created),
                immutable: files::is_id(target),
                name: m.path,
                body,
                gzip: packed,
                len,
            });
        }
        if self.root.is_remote() {
            return Err(OpError::new(ErrorCode::NotFound, format!("no file {target:?} written through the API in {}", self.root.display())));
        }
        // only models: other files in the folder are not the API's to hand out
        let path = self.root.resolve(target)?;
        if !is_model(&path) {
            return Err(OpError::new(ErrorCode::NotFound, format!("no model {target:?} (.ifc, .ifc.gz or .ifczip)")));
        }
        let f = fs::File::open(&path).map_err(|e| OpError::new(ErrorCode::NotFound, format!("{target}: {e}")))?;
        let md = f.metadata().map_err(|e| OpError::new(ErrorCode::Io, format!("{target}: {e}")))?;
        Ok(Content {
            name: client_path(target),
            etag: file_tag(&md),
            modified: written(&md).map(|d| d.as_secs()),
            immutable: false,
            len: md.len(),
            body: files::Sent::Plain(f),
            gzip: false,
        })
    }

    /// What a download link names for `target` (an id or a path): one stored
    /// version (its id, the latest for a path), or a model of the folder (its path).
    pub fn link_target(&self, target: &str) -> OpResult<String> {
        if let Some((_, m)) = self.stored(target)? {
            return Ok(m.id);
        }
        if self.root.is_remote() {
            return Err(OpError::new(ErrorCode::NotFound, format!("no file {target:?} written through the API in {}", self.root.display())));
        }
        if !is_model(&self.root.resolve(target)?) {
            return Err(OpError::new(ErrorCode::NotFound, format!("no model {target:?} (.ifc, .ifc.gz or .ifczip)")));
        }
        Ok(client_path(target))
    }

    /// What a model's bytes are now, for an entity tag of what is made from
    /// them: its version (stored) or its size and time (a file of the folder).
    pub fn model_tag(&self, target: &str) -> OpResult<String> {
        if let Some((_, m)) = self.stored(target)? {
            return Ok(m.sha256);
        }
        if self.root.is_remote() {
            return Err(OpError::new(ErrorCode::NotFound, format!("no file {target:?} written through the API")));
        }
        let md = fs::metadata(self.root.resolve(target)?).map_err(|e| OpError::new(ErrorCode::NotFound, format!("{target}: {e}")))?;
        Ok(file_tag(&md))
    }
}

/// When a file was last modified, from the Unix epoch.
fn written(md: &fs::Metadata) -> Option<Duration> {
    md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok())
}

/// An entity tag of a file of the folder: its size and time.
fn file_tag(md: &fs::Metadata) -> String {
    format!("{:x}-{:x}", md.len(), written(md).map_or(0, |d| d.as_nanos()))
}

/// The fields a model has in a list: those of [`version_json`], and `indexed`.
pub(super) const MODEL_FIELDS: &[&str] = &["id", "path", "name", "version", "bytes", "sha256", "created", "created_at", "encoding", "stored_bytes", "indexed"];

/// A stored file as lists show it: its record, with `name` (the file name)
/// and `created_at`.
pub(super) fn version_json(m: &FileRecord) -> Json {
    let mut v = m.to_json();
    v["name"] = json!(m.path.rsplit('/').next().unwrap_or(&m.path));
    v["created_at"] = json!(m.created);
    v["stored_bytes"] = json!(m.stored);
    v
}
