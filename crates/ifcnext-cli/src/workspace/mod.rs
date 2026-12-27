//! The folder of IFC files that `ifcnext serve` and `ifcnext mcp` expose.
//!
//! Clients name models by their path relative to the root, or by the id of a
//! file the API wrote (see [`crate::files`]); nothing outside the root can be
//! opened. Open models are cached (and reopened when the file changes), so
//! repeated queries cost milliseconds. The root may also be a bucket or
//! container prefix (`s3://`, `gs://`, `az://`) or a web folder (`https://`,
//! read-only). Every query is one of the shared operations in `ifcnext-ops`,
//! exactly as through the C ABI.
//!
//! The API writes models (uploads, `create`, `edit`) as new files under an
//! id, never over a file: the files people put in the folder themselves stay
//! as they are, and every version stays until it is deleted.

mod cache;
mod convert;
mod list;
mod load;
mod paths;
mod root;
mod store;
mod write;

#[cfg(test)]
pub(crate) use convert::CONVERTING;
pub use convert::asks_for_formats;
pub use store::Content;

use crate::access::{self, Access, Caller};
use crate::files::{self, FileRecord, Files, Store};
use crate::registry::Registry;
use crate::remote::{Location, Remote};
use cache::ModelCache;
use ifcnext_ops::ops::{self, model::model_op};
use ifcnext_ops::{ErrorCode, Object, OpError, OpResult, Records};
use load::{Loader, Source};
use paths::{check_rel, client_path, is_own};
use root::Root;
use serde_json::Value as Json;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// A remote model in the cache is checked for a new version (one `HEAD`
/// request) at most this often.
const REMOTE_RECHECK: Duration = Duration::from_secs(30);

pub struct Workspace {
    root: Root,
    cache: ModelCache,
    loader: Loader,
    /// Whether `create`, `edit` and `convert` to a file may write.
    writable: bool,
    /// See [`Workspace::with_dry_runs`].
    dry_runs: bool,
    /// The files the API wrote (uploads, `create`, `edit`).
    files: Files,
    /// Whether a saved index (`<file>.ifcx`) may be used to open models.
    use_index: bool,
    /// The projects and the API keys of the store (see [`crate::access`]).
    pub(crate) projects: Registry,
    pub(crate) keys: Registry,
}

/// A [`Workspace`] as `caller` sees it. What reads or writes models is here
/// and not on the workspace, so it cannot be reached without saying who asks.
#[derive(Clone)]
pub struct Session {
    ws: Arc<Workspace>,
    caller: Caller,
}

impl std::ops::Deref for Session {
    type Target = Workspace;
    fn deref(&self) -> &Workspace {
        &self.ws
    }
}

impl Workspace {
    /// The workspace for the person at this computer.
    pub fn local(self) -> Session {
        Session::new(Arc::new(self), Caller::Local)
    }

    /// A workspace over `root`; a remote root uses the credentials in the environment.
    pub fn new(root: &Path, max_models: usize) -> io::Result<Workspace> {
        Workspace::with_credentials(root, max_models, None)
    }

    /// A workspace over `root`; a remote root uses the credentials `creds`
    /// gives (by the variable names of [`crate::remote`]), or those in the
    /// environment when it is `None`.
    pub fn with_credentials(root: &Path, max_models: usize, creds: Option<&HashMap<String, String>>) -> io::Result<Workspace> {
        let root = Root::open(root, creds)?;
        let use_index = !root.is_remote();
        Ok(Workspace { root, cache: ModelCache::new(max_models), loader: Loader::default(), writable: false, dry_runs: false, files: Files::new(None, 0), use_index, projects: Registry::new(access::PROJECTS), keys: Registry::new(access::KEYS) })
    }

    /// Where files of a remote root are copied before they are opened, and
    /// the most bytes kept there (0: no limit).
    pub fn with_cache(mut self, dir: PathBuf, max_bytes: u64) -> Workspace {
        self.loader.set_spool(dir.join("open"));
        self.files = Files::new(Some(dir), max_bytes);
        self
    }

    /// The store the API's files are kept in; `None` for a web folder (read-only).
    pub(crate) fn store(&self) -> Option<Store<'_>> {
        self.root.store()
    }

    /// Check that the root can be read (a bucket that exists, credentials
    /// that work) and delete the temporary files of uploads that did not
    /// finish. Run at start-up: a wrong root fails there, not at the first request.
    pub fn check(&self) -> OpResult<usize> {
        let Some(st) = self.root.store() else { return Ok(0) };
        self.files.clean(st);
        self.files.refresh(st, true).map_err(|e| self.hide_server_paths(e))?;
        Ok(self.files.latest(st)?.len())
    }

    /// Use (or ignore, `--no-index`) saved indexes when opening models.
    pub fn with_index(mut self, on: bool) -> Workspace {
        self.use_index = on;
        self
    }

    /// The largest model to unpack or read from a remote root, in bytes (0:
    /// no limit): a gzip file is refused with `too_large` once it unpacks
    /// past this, so a small `.ifc.gz` cannot fill the disk or the memory.
    /// Plain local files are mapped as they are, and are not limited.
    pub fn with_max_model_bytes(mut self, max: u64) -> Workspace {
        self.loader.set_max_bytes(max);
        self
    }

    /// The memory the open models may take together, in bytes (0: no limit).
    /// Without a cache folder, a model read into memory may take half of
    /// it: while it is read, the models open already still take theirs.
    pub fn with_memory(mut self, bytes: u64) -> Workspace {
        self.cache.set_memory(bytes);
        self
    }

    /// The largest model unpacked or read from a remote root, in bytes
    /// (`None`: no limit): held in memory, at most half of `memory`.
    pub fn max_model_bytes(&self) -> Option<u64> {
        self.loader.max_bytes(self.cache.memory())
    }

    /// The memory the open models may take, in bytes (`None`: no limit).
    pub fn memory(&self) -> Option<u64> {
        self.cache.memory()
    }

    /// The memory the open models take now, about, in bytes.
    pub fn memory_used(&self) -> u64 {
        self.cache.memory_used()
    }

    /// Allow (or forbid) `create`, `edit` and `convert` to a file.
    pub fn with_writes(mut self, on: bool) -> Workspace {
        self.writable = on;
        self
    }

    /// Whether models come from object storage or a web server.
    pub fn is_remote(&self) -> bool {
        self.root.is_remote()
    }

    pub fn is_writable(&self) -> bool {
        self.writable
    }

    /// Without writes: still take `create`, `edit` and `convert` to a file as
    /// dry runs, which say what would change and write nothing.
    pub fn with_dry_runs(mut self, on: bool) -> Workspace {
        self.dry_runs = on;
        self
    }

    /// Whether [`Workspace::with_dry_runs`] is all there is: no writes.
    pub fn is_dry_run_only(&self) -> bool {
        self.dry_runs && !self.writable
    }

    /// The served root, for messages.
    pub fn root_display(&self) -> String {
        self.root.display()
    }

    /// An error as clients see it: without the server's folders (the root, the cache).
    fn hide_server_paths(&self, e: OpError) -> OpError {
        self.root.hide_server_path(self.files.hide_cache(e))
    }

    /// A file the API wrote, opened: it never changes, so its id is its stamp.
    fn file_model(&self, st: Store, m: &FileRecord) -> OpResult<Arc<dyn Object>> {
        self.cache.open_once(Path::new(&m.id), &m.id, || {
            let path = self.files.unpacked_file(st, m).map_err(|e| self.hide_server_paths(e))?;
            let shown = path.to_string_lossy().into_owned();
            self.load(Source::File { path: &path, use_index: !self.root.is_remote() && self.use_index }).map_err(|e| OpError { message: e.message.replace(&shown, &m.path), ..e })
        })
    }

    fn load(&self, src: Source) -> OpResult<(Arc<dyn Object>, u64)> {
        self.loader.load(src, self.max_model_bytes())
    }

    /// A model of a remote root: from the cache while its version (ETag) is
    /// unchanged, else read again into memory.
    fn remote_model(&self, base: &Location, client: &Remote, rel: &str) -> OpResult<Arc<dyn Object>> {
        let rel = client_path(&check_rel(rel)?.to_string_lossy());
        if is_own(Path::new(&rel)) {
            return Err(OpError::new(ErrorCode::NotFound, format!("no model {rel:?} in the served folder")));
        }
        let loc = base.join(&rel)?;
        let key = PathBuf::from(&rel);
        if let Some(obj) = self.cache.checked_within(&key, REMOTE_RECHECK) {
            return Ok(obj);
        }
        // the HEAD request and a download take a while: the cache is not locked, other requests go on
        let not_found = |e: OpError| if e.code == "not_found" { OpError::new(ErrorCode::NotFound, format!("no model {rel:?} in the served folder")) } else { e };
        let meta = client.head(&loc).map_err(not_found)?;
        let stamp = format!("{}:{:?}", meta.version, meta.bytes);
        self.cache.open_once(&key, &stamp, || {
            let body = client.open(&loc).map_err(not_found)?;
            self.load(Source::Stream { rel: rel.clone(), body })
        })
    }
}

impl Session {
    pub fn new(ws: Arc<Workspace>, caller: Caller) -> Session {
        Session { ws, caller }
    }

    pub fn caller(&self) -> &Caller {
        &self.caller
    }

    /// The open model for a file id or a client path (a file the API wrote
    /// first, then one in the folder), from the cache when the file is unchanged.
    pub fn model(&self, rel: &str) -> OpResult<Arc<dyn Object>> {
        // a bad path is refused before any store is asked
        if !files::is_id(rel) {
            check_rel(rel)?;
        }
        if let Some((st, m)) = self.stored(rel)? {
            return self.file_model(st, &m);
        }
        if let Some((base, client)) = self.root.remote() {
            return self.remote_model(base, client, rel).map_err(|e| self.hide_server_paths(e));
        }
        let path = self.root.resolve(rel)?;
        let stamp = ifcnext::cache::file_version(&path).map_err(|e| OpError::io(e.to_string(), &e))?;
        // opening a large file without an index takes a while: other models are served meanwhile
        self.cache.open_once(&path, &stamp, || self.load(Source::File { path: &path, use_index: self.use_index })).map_err(|e| self.hide_server_paths(e))
    }

    /// Run a one-reply operation. `req` is the request object, `op` included.
    /// Logged (see `ifcnext_ops::log::traced`).
    pub fn call(&self, op: &str, req: &Json) -> OpResult<Json> {
        ifcnext_ops::log::traced(op, || self.call_untraced(op, req)).map_err(|e| self.hide_server_paths(e))
    }

    fn call_untraced(&self, op: &str, req: &Json) -> OpResult<Json> {
        let out = match op {
            "models" => return self.list_query(req, true),
            "version" => ops::call_static(op, req, &[])?,
            "create" => return self.create(req),
            "edit" => return self.edit(req),
            "clash" => return self.clash(req),
            "validate" => self.validate(req)?,
            "validate_check" => ops::call_static(op, req, &[])?,
            "convert" => self.convert(req)?,
            _ if model_op(op).is_some_and(|o| !o.server_handles) => self.model(model_arg(req)?)?.call(op, req, &[])?,
            _ => return Err(ops::unknown(op)),
        };
        serde_json::from_slice(&out.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))
    }

    /// `validate`: a rule set on the model `model`; `rules_file` is a path
    /// under the root, sent on as the file's own.
    fn validate(&self, req: &Json) -> OpResult<ifcnext_ops::Out> {
        let mut req = req.clone();
        if let Some(rel) = req.get("rules_file").and_then(Json::as_str).map(str::to_string) {
            if req.get("rules").is_some_and(|r| !r.is_null()) {
                return Err(OpError::new(ErrorCode::BadRequest, "give \"rules\" or \"rules_file\", not both"));
            }
            if self.root.is_remote() {
                return Err(OpError::new(ErrorCode::BadRequest, "send the rules inline (\"rules\") to a remote server"));
            }
            // a rules file is read like a model: only where the caller may read,
            // never the server's own records (.ifcnext: the secret, keys, projects)
            check_rel(&rel)?;
            let at = client_path(&rel);
            if at.split('/').any(|s| s.starts_with('.')) {
                return Err(OpError::new(ErrorCode::Forbidden, format!("{rel:?}: a rules file cannot be in a hidden folder")));
            }
            self.caller.require_access(&at, Access::Read)?;
            let path = self.root.resolve(&rel)?;
            req["rules_file"] = Json::String(path.to_string_lossy().into_owned());
        }
        if !ops::validate::is_built_in(&req) {
            ops::validate::rule_set(&req)?; // refuse bad rules before opening the model
        }
        self.model(model_arg(&req)?)?.call("validate", &req, &[])
    }

    /// `clash`: one model (`"model"`, as the model operation, `"name"?` for the
    /// report) or several checked together (`"models"`: paths or `{"path",
    /// "name"?}`, as the static operation). Every model is a path under the
    /// root, opened (or taken from the cache) like any other.
    fn clash(&self, req: &Json) -> OpResult<Json> {
        if req.get("models").is_none() {
            let out = self.model(model_arg(req)?)?.call("clash", req, &[])?;
            return serde_json::from_slice(&out.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()));
        }
        if req.get("model").is_some() {
            return Err(OpError::new(ErrorCode::BadRequest, "give \"model\" (one model) or \"models\" (several), not both"));
        }
        let list = ops::clash::model_list(req)?;
        ops::clash::coordinates(req, Default::default())?;
        ops::clash::tests(req)?; // refuse bad tests before opening anything
        let mut open = Vec::with_capacity(list.len());
        for (rel, name) in list {
            open.push((name, self.model(&rel)?));
        }
        let mut models = Vec::with_capacity(open.len());
        for (name, obj) in &open {
            let m = obj.ifc_model().ok_or_else(|| OpError::new(ErrorCode::Internal, format!("model {name:?} is not loaded")))?;
            models.push((name.as_str(), m));
        }
        ops::clash::run(&models, req)
    }

    /// Start a streaming operation (`elements`, `entities`). Logged, as are its records.
    pub fn stream(&self, op: &str, req: &Json) -> OpResult<Records> {
        let recs = ifcnext_ops::log::traced(op, || {
            if !model_op(op).is_some_and(|o| o.is_stream()) {
                return Err(ops::unknown(op));
            }
            self.model(model_arg(req)?)?.stream(op, req, &[])
        })?;
        Ok(ifcnext_ops::log::traced_records(op, recs))
    }
}

/// OS errors of a write refused because another request still has the file
/// open (Windows does not replace it): `ERROR_ACCESS_DENIED`,
/// `ERROR_SHARING_VIOLATION`, `ERROR_LOCK_VIOLATION`. Elsewhere the numbers
/// mean other things (5 is `EIO`, a disk error).
const IN_USE_OS_ERRORS: [i32; 3] = [5, 32, 33];
/// `EACCES` on Unix: the folder belongs to another user.
const NO_PERMISSION_OS_ERROR: i32 = 13;

/// A write that failed because Windows does not replace a file that another
/// request still has open (a model being streamed): a retryable conflict.
pub fn explain_write_error(e: OpError) -> OpError {
    let os = e.os_errors();
    if cfg!(windows) && os.iter().any(|n| IN_USE_OS_ERRORS.contains(n)) {
        OpError::new(ErrorCode::Conflict, format!("the file is in use by another request (e.g. a model being streamed); retry when it is done ({})", e.message))
    } else if !cfg!(windows) && os.contains(&NO_PERMISSION_OS_ERROR) {
        // EACCES on Unix: the folder belongs to another user (typical with a Docker bind mount)
        OpError::new(
            ErrorCode::Forbidden,
            format!("the server has no permission to write in the served folder: make it writable by the server's user (Docker: set IFCNEXT_USER to the folder owner's uid:gid) ({})", e.message),
        )
    } else {
        e
    }
}

fn model_arg(req: &Json) -> OpResult<&str> {
    req.get("model").and_then(Json::as_str).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing string argument \"model\" (a path from /api/v1/models)"))
}
