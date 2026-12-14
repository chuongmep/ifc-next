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

use crate::access::{self, Need};
use crate::files::{self, Files, Meta, Store};
use crate::registry::Registry;
use crate::remote::{Location, Remote};
use ifcnext_ops::{ops, ErrorCode, Object, OpError, OpResult, Records};
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// The folder of the files the API writes, skipped when the root is listed.
const OWN_DIR: &str = ".ifcnext";

/// Operations that return a stream of records (NDJSON over HTTP).
pub const STREAM_OPS: &[&str] = &["elements", "entities"];
/// Operations that take a model (`"model": "<path>"`).
pub const MODEL_OPS: &[&str] = &["info", "get", "count", "group", "tree", "props", "fields", "units", "elements", "entities", "evaluate"];
/// A remote model in the cache is checked for a new version (one `HEAD`
/// request) at most this often.
const REMOTE_RECHECK: Duration = Duration::from_secs(30);
/// Memory an open model takes per entity, for its index (measured: 3.4
/// million entities, 50 MB); a model read into memory adds its bytes.
const INDEX_BYTES_PER_ENTITY: u64 = 16;
/// Held while a model is converted (see [`Workspace::convert`]).
static CONVERTING: Mutex<()> = Mutex::new(());

struct Cached {
    /// What changes when the file does: modified time and size, or ETag.
    stamp: String,
    /// The memory it takes, about (see [`weight`]).
    weight: u64,
    used: Instant,
    /// When the stamp was last compared with the file's.
    checked: Instant,
    obj: Arc<dyn Object>,
}

pub struct Workspace {
    /// The served folder (empty for a remote root).
    root: PathBuf,
    /// A bucket or container prefix, or a web folder, instead of a folder.
    remote: Option<(Location, Remote)>,
    max_models: usize,
    cache: Mutex<HashMap<PathBuf, Cached>>,
    /// A lock per model being opened: requests for a model that is not open
    /// yet wait for the first one to open it, instead of each reading it into
    /// memory (8 requests for one gzip model held 8 copies).
    opening: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    /// The memory the open models may take together, in bytes (`None`: no
    /// limit); the least recently used close to make room.
    memory: Option<u64>,
    /// Held while a model is read into memory (a `.ifc.gz`, a remote model):
    /// one at a time, so two large ones never add up past the limit.
    reading: Mutex<()>,
    /// Whether `create`, `edit` and `convert` to a file may write.
    writable: bool,
    /// The files the API wrote (uploads, `create`, `edit`).
    files: Files,
    /// Whether a saved index (`<file>.ifcx`) may be used to open models.
    use_index: bool,
    /// The largest model unpacked or read from a remote root (into memory,
    /// or onto disk with `spool`), in bytes; `None`: no limit.
    max_model_bytes: Option<u64>,
    /// Where such models are written to be mapped, instead of held in
    /// memory (the cache folder's `open`); `None`: in memory.
    spool: Option<PathBuf>,
    /// The projects and the API keys of the store (see [`crate::access`]).
    pub(crate) projects: Registry,
    pub(crate) keys: Registry,
}

/// A model written to `spool` and mapped from there: the file goes with it.
struct Spooled {
    // fields drop in order: the model (unmapped), then its file
    model: Arc<ops::model::ModelObj>,
    _file: SpoolFile,
}

/// Deletes the file when dropped.
struct SpoolFile(PathBuf);

impl Drop for SpoolFile {
    fn drop(&mut self) {
        // a file still mapped (a stream still being read; on Windows) stays:
        // it is deleted when the server starts again
        let _ = fs::remove_file(&self.0);
    }
}

impl Object for Spooled {
    fn describe(&self) -> Json {
        self.model.describe()
    }
    fn call(&self, op: &str, req: &Json, input: &[u8]) -> OpResult<ifcnext_ops::Out> {
        self.model.call(op, req, input)
    }
    fn stream(self: Arc<Self>, op: &str, req: &Json, input: &[u8]) -> OpResult<ifcnext_ops::Records> {
        self.model.clone().stream(op, req, input)
    }
    fn ifc_model(&self) -> Option<&ifcnext::Model> {
        self.model.ifc_model()
    }
}

impl Workspace {
    /// A workspace over `root`; a remote root uses the credentials in the environment.
    pub fn new(root: &Path, max_models: usize) -> io::Result<Workspace> {
        Workspace::with_credentials(root, max_models, None)
    }

    /// A workspace over `root`; a remote root uses the credentials `creds`
    /// gives (by the variable names of [`crate::remote`]), or those in the
    /// environment when it is `None`.
    pub fn with_credentials(root: &Path, max_models: usize, creds: Option<&HashMap<String, String>>) -> io::Result<Workspace> {
        let files = Files::new(None, 0);
        if let Some(loc) = root.to_str().and_then(Location::parse) {
            let client = match creds {
                Some(c) => Remote::from_vars(|k| c.get(k).cloned()),
                None => Remote::from_env(),
            };
            let client = client.map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.message))?;
            return Ok(Workspace { root: PathBuf::new(), remote: Some((loc, client)), max_models: max_models.max(1), cache: Mutex::default(), opening: Mutex::default(), memory: None, reading: Mutex::default(), writable: false, files, use_index: false, max_model_bytes: None, spool: None, projects: Registry::new(access::PROJECTS), keys: Registry::new(access::KEYS) });
        }
        let root = fs::canonicalize(root)?;
        if !root.is_dir() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{} is not a folder", root.display())));
        }
        Ok(Workspace { root, remote: None, max_models: max_models.max(1), cache: Mutex::default(), opening: Mutex::default(), memory: None, reading: Mutex::default(), writable: false, files, use_index: true, max_model_bytes: None, spool: None, projects: Registry::new(access::PROJECTS), keys: Registry::new(access::KEYS) })
    }

    /// Where files of a remote root are copied before they are opened, and
    /// the most bytes kept there (0: no limit).
    pub fn with_cache(mut self, dir: PathBuf, max_bytes: u64) -> Workspace {
        let spool = dir.join("open");
        // left by an earlier run (a file another server has mapped cannot
        // be deleted on Windows, and stays mapped elsewhere)
        for e in fs::read_dir(&spool).into_iter().flatten().flatten() {
            let _ = fs::remove_file(e.path());
        }
        self.spool = Some(spool);
        self.files = Files::new(Some(dir), max_bytes);
        self
    }

    /// The store the API's files are kept in; `None` for a web folder (read-only).
    pub(crate) fn store(&self) -> Option<Store<'_>> {
        match &self.remote {
            None => Some(Store::Local(&self.root)),
            Some((Location::Http(_), _)) => None,
            Some((base, client)) => Some(Store::Remote(base, client)),
        }
    }

    fn store_for(&self, doing: &str) -> OpResult<Store<'_>> {
        self.store().ok_or_else(|| OpError::new(ErrorCode::Forbidden, format!("{doing} needs a folder or a bucket: {} is a web server, read-only", self.root_display())))
    }

    /// Check that the root can be read (a bucket that exists, credentials
    /// that work) and delete the temporary files of uploads that did not
    /// finish. Run at start-up: a wrong root fails there, not at the first request.
    pub fn check(&self) -> OpResult<usize> {
        let Some(st) = self.store() else { return Ok(0) };
        self.files.clean(st);
        self.files.refresh(st, true).map_err(|e| self.hide_root(e))?;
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
        self.max_model_bytes = Some(max).filter(|&m| m > 0);
        self
    }

    /// The memory the open models may take together, in bytes (0: no limit).
    /// Without a cache folder, a model read into memory may take half of
    /// it: while it is read, the models open already still take theirs.
    pub fn with_memory(mut self, bytes: u64) -> Workspace {
        self.memory = Some(bytes).filter(|&b| b > 0);
        self
    }

    /// The largest model unpacked or read from a remote root, in bytes
    /// (`None`: no limit): held in memory, at most half of `memory`.
    pub fn max_model_bytes(&self) -> Option<u64> {
        match self.memory.map(|m| m / 2).filter(|_| self.spool.is_none()) {
            Some(half) => Some(self.max_model_bytes.map_or(half, |m| m.min(half))),
            None => self.max_model_bytes,
        }
    }

    /// The memory the open models may take, in bytes (`None`: no limit).
    pub fn memory(&self) -> Option<u64> {
        self.memory
    }

    /// The memory the open models take now, about, in bytes.
    pub fn memory_used(&self) -> u64 {
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).values().map(|c| c.weight).sum()
    }

    /// Allow (or forbid) `create`, `edit` and `convert` to a file.
    pub fn with_writes(mut self, on: bool) -> Workspace {
        self.writable = on;
        self
    }

    /// Whether models come from object storage or a web server.
    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    pub fn is_writable(&self) -> bool {
        self.writable
    }

    /// `forbidden` unless writes are on; `doing` names the refused action.
    fn require_writable(&self, doing: &str) -> OpResult<()> {
        if self.writable {
            return Ok(());
        }
        Err(OpError::new(ErrorCode::Forbidden, format!("{doing} files is disabled on this server (ifcnext serve --allow-write or IFCNEXT_ALLOW_WRITE=true; ifcnext mcp --allow-write)")))
    }

    /// Write a new IFC model named `path` from writer options plus `ops`
    /// (see `ifcnext_write::json::build`), as a new file. A path that names a
    /// model already is refused unless `"overwrite": true` (a new version).
    pub fn create(&self, args: &Json) -> OpResult<Json> {
        self.require_writable("creating")?;
        let st = self.store_for("creating models")?;
        let rel = args.get("path").and_then(Json::as_str).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing string argument \"path\" (e.g. \"new/house.ifc\")"))?;
        let path = model_path(rel)?;
        access::check(&path, Need::Write)?;
        let overwrite = args.get("overwrite").and_then(Json::as_bool).unwrap_or(false);
        if !overwrite {
            self.refuse_existing(&path, "pass \"overwrite\": true")?;
        }
        let mut spec = args.clone();
        if let Some(m) = spec.as_object_mut() {
            for k in ["op", "path", "overwrite", "model"] {
                m.remove(k);
            }
        }
        let tmp = self.files.temp(st).map_err(|e| self.hide_root(e))?;
        let out = ops::write::create_at(&tmp, &spec, true).map_err(|e| self.hide_root(e));
        self.add_written(st, &path, tmp, out, !overwrite)
    }

    /// Add the model just written to `tmp` as the next version of `path`; the
    /// reply is `out` (the writer's report), naming the new file.
    fn add_written(&self, st: Store, path: &str, tmp: PathBuf, out: OpResult<Json>, only_new: bool) -> OpResult<Json> {
        let mut out = match out {
            Ok(o) => o,
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        };
        let received = self.files.received(st, tmp.clone()).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        });
        let meta = self.files.add(st, path, received?, only_new).map_err(|e| self.hide_root(e))?;
        out["path"] = json!(meta.path);
        out["model"] = json!(meta.path);
        out["id"] = json!(meta.id);
        out["version"] = json!(meta.version);
        Ok(out)
    }

    /// `exists` when `path` names a model already (a file the API wrote, or
    /// one in the folder).
    fn refuse_existing(&self, path: &str, how: &str) -> OpResult<()> {
        let st = self.store_for("writing models")?;
        let plain = self.remote.is_none() && self.resolve(path).is_ok();
        if plain || self.files.find(st, path)?.is_some() {
            return Err(OpError::new(ErrorCode::Exists, format!("{path} exists; {how} to add a new version")));
        }
        Ok(())
    }

    /// Create the parent folders of `dest` (inside the root) and return the
    /// real parent. Nothing is created unless the deepest existing ancestor is
    /// inside the root: a link (junction, symlink) out of it is refused first.
    fn make_parent(&self, rel: &str, dest: &Path) -> OpResult<PathBuf> {
        let outside = || OpError::new(ErrorCode::Forbidden, format!("{rel:?} is outside the served folder"));
        let parent = dest.parent().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "bad path"))?;
        let mut existing = parent;
        while fs::symlink_metadata(existing).is_err() {
            existing = existing.parent().ok_or_else(outside)?;
        }
        let real = fs::canonicalize(existing).map_err(|_| outside())?;
        if !real.starts_with(&self.root) {
            return Err(outside());
        }
        fs::create_dir_all(parent).map_err(|e| OpError::io(e.to_string(), &e))?;
        let real_parent = fs::canonicalize(parent).map_err(|e| OpError::io(e.to_string(), &e))?;
        if !real_parent.starts_with(&self.root) {
            return Err(outside());
        }
        Ok(real_parent)
    }


    /// Edit the model `model` (a path or a file id) with `ops` (see
    /// `ifcnext_edit::json`). A failing operation writes nothing; a model
    /// named by `output` is kept unless `"overwrite": true`.
    ///
    /// The result is a new file: the next version of the model's path, or of
    /// `output`. The model edited is not changed.
    pub fn edit(&self, args: &Json) -> OpResult<Json> {
        self.require_writable("editing")?;
        let st = self.store_for("editing models")?;
        let rel = model_arg(args)?;
        if !files::is_id(rel) {
            access::check(rel, Need::Read)?;
        }
        let (input, path) = match self.files.find(st, rel)? {
            Some(m) => {
                access::check(&m.path, Need::Read)?;
                (self.files.local(st, &m).map_err(|e| self.hide_root(e))?, m.path)
            }
            None if self.remote.is_some() => return Err(OpError::new(ErrorCode::BadRequest, format!("{rel}: only models added through the API (an upload, create or edit) can be edited in {}", self.root_display()))),
            None => (self.resolve(rel)?, client_path(rel)),
        };
        // only plain .ifc models are edited: the editor reads the file as it is
        if !is_ifc(&input) {
            let why = if is_model(&input) { "a .ifc.gz is served read-only: unpack it to a .ifc to edit it" } else { "only .ifc models can be edited" };
            return Err(OpError::new(ErrorCode::BadRequest, format!("{}: {why}", client_path(rel))));
        }
        let path = model_path(&path)?;
        let (path, only_new) = match args.get("output").and_then(Json::as_str) {
            Some(o) => {
                let o = model_path(o)?;
                let only_new = !args.get("overwrite").and_then(Json::as_bool).unwrap_or(false);
                if only_new {
                    self.refuse_existing(&o, "pass \"overwrite\": true")?;
                }
                (o, only_new)
            }
            None => (path, false),
        };
        access::check(&path, Need::Write)?;
        let tmp = self.files.temp(st).map_err(|e| self.hide_root(e))?;
        let out = ops::edit::edit_at(&input, Some(&tmp), args, true).map_err(|e| self.hide_root(e));
        self.add_written(st, &path, tmp, out, only_new)
    }

    /// `convert`: the model `model` (relative to the root) to another format
    /// (see `ifcnext_ops::ops::convert`). With `output` (relative, needs
    /// writes) the result is written there, atomically, and the reply is the
    /// report with paths relative to the root; without it `format` is needed
    /// and the bytes come back in [`ifcnext_ops::Out::bin`] (reading only, so
    /// any server may do it). The `duckdb` program is the server's own
    /// (`IFCNEXT_DUCKDB` or the `PATH`): a client cannot name one.
    pub fn convert(&self, args: &Json) -> OpResult<ifcnext_ops::Out> {
        let mut req = convert_args(args)?;
        // the formats need no model (`formats=true` in a query string is text)
        if matches!(req.get("formats"), Some(Json::Bool(true))) || req.get("formats").and_then(Json::as_str).is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "")) {
            return Ok(ifcnext_ops::Out::json(json!({"formats": ifcnext_convert::json::formats_json()})));
        }
        let out_rel = match req.get("output") {
            None | Some(Json::Null) => None,
            Some(Json::String(o)) => Some(o.clone()),
            Some(_) => return Err(OpError::new(ErrorCode::BadRequest, "\"output\" must be a path relative to the served folder")),
        };
        // option errors before the model is opened
        ops::convert::options(&req)?;
        // a conversion builds its tables or meshes, and a download its whole
        // file, in memory: one at a time in the server, whatever the environment
        let _one = CONVERTING.lock().unwrap_or_else(|e| e.into_inner());
        let Some(out_rel) = out_rel else {
            let obj = self.model(model_arg(&req)?)?;
            return obj.call("convert", &req, &[]).map_err(|e| self.hide_root(e));
        };
        self.require_writable("converting to")?;
        if self.remote.is_some() {
            return Err(OpError::new(ErrorCode::Forbidden, format!("converting to files needs a local --root: this server reads its models from {} (download the result instead: convert without \"output\")", self.root_display())));
        }
        let relp = check_rel(&out_rel)?;
        access::check(&client_path(&out_rel), Need::Write)?;
        // the output names a format, so it never replaces a model (.ifc) or an index (.ifcx)
        ifcnext_convert::Format::from_path(&relp).map_err(|e| OpError::new(ErrorCode::BadRequest, format!("{}: {}", client_path(&out_rel), e.message)))?;
        let model = model_arg(&req)?.to_string();
        // a missing model creates no folder
        let obj = self.model(&model)?;
        let dest = self.make_parent(&out_rel, &self.root.join(&relp))?.join(relp.file_name().unwrap_or_default());
        req["output"] = json!(dest.to_string_lossy());
        // messages name the output as the client does: relative, with `/`
        let os_parent = dest.parent().and_then(|p| p.strip_prefix(&self.root).ok()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let client_names = |mut e: OpError| {
            e = self.hide_root(in_use(e));
            if !os_parent.is_empty() {
                e.message = e.message.replace(&format!("{os_parent}{}", std::path::MAIN_SEPARATOR), &format!("{}/", client_path(&os_parent)));
            }
            e
        };
        let mut out = obj.call("convert", &req, &[]).map_err(client_names)?;
        let mut report: Json = serde_json::from_slice(&out.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
        if let Some(files) = report.get_mut("files").and_then(Json::as_array_mut) {
            for f in files.iter_mut() {
                let p = PathBuf::from(f.as_str().unwrap_or_default());
                let rel = p.strip_prefix(&self.root).map(|r| client_path(&r.to_string_lossy())).unwrap_or_else(|_| client_path(&out_rel));
                *f = json!(rel);
            }
        }
        report["model"] = json!(client_path(&model));
        out.json = report.to_string().into_bytes();
        Ok(out)
    }

    /// Error messages name files relative to the served folder: clients never
    /// see the server's absolute paths.
    fn hide_root(&self, mut e: OpError) -> OpError {
        if let Some((base, _)) = &self.remote {
            // a URL's redacted query (`?...`) follows the whole path, not the root's
            let base = base.to_string();
            let base = base.strip_suffix("?...").unwrap_or(&base);
            e.message = e.message.replace(&format!("{}/", base.trim_end_matches('/')), "");
            return e;
        }
        let root = self.root.to_string_lossy().into_owned();
        let plain = self.root_display();
        for r in [root.as_str(), plain.as_str()] {
            for sep in ["\\", "/"] {
                e.message = e.message.replace(&format!("{r}{sep}"), "");
            }
            e.message = e.message.replace(r, ".");
        }
        e
    }

    /// The served folder, for messages (without the Windows `\\?\` prefix).
    pub fn root_display(&self) -> String {
        if let Some((base, _)) = &self.remote {
            return base.to_string();
        }
        let s = self.root.to_string_lossy();
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
    }

    /// A client path (relative to the root) to an existing file inside the root.
    pub fn resolve(&self, rel: &str) -> OpResult<PathBuf> {
        let p = self.root.join(check_rel(rel)?);
        let real = fs::canonicalize(&p).map_err(|_| OpError::new(ErrorCode::NotFound, format!("no model {rel:?} in the served folder")))?;
        if !real.starts_with(&self.root) {
            return Err(OpError::new(ErrorCode::Forbidden, format!("{rel:?} is outside the served folder")));
        }
        if !real.is_file() {
            return Err(OpError::new(ErrorCode::NotFound, format!("{rel:?} is not a file")));
        }
        Ok(real)
    }

    /// The open model for a file id or a client path (a file the API wrote
    /// first, then one in the folder), from the cache when the file is unchanged.
    pub fn model(&self, rel: &str) -> OpResult<Arc<dyn Object>> {
        // a bad path, or one the caller may not read, is refused before any store is asked
        if !files::is_id(rel) {
            check_rel(rel)?;
            access::check(&client_path(rel), Need::Read)?;
        }
        if let Some(st) = self.store() {
            if let Some(m) = self.files.find(st, rel).map_err(|e| self.hide_root(e))? {
                access::check(&m.path, Need::Read)?;
                return self.file_model(st, &m);
            }
        }
        if let Some((base, client)) = &self.remote {
            return self.remote_model(base, client, rel).map_err(|e| self.hide_root(e));
        }
        let path = self.resolve(rel)?;
        let md = fs::metadata(&path).map_err(|e| OpError::io(e.to_string(), &e))?;
        let stamp = format!("{:?}:{}", md.modified().unwrap_or(SystemTime::UNIX_EPOCH), md.len());
        // opening a large file without an index takes a while: other models are served meanwhile
        self.open_once(&path, &stamp, || self.load(Source::File { path: &path, use_index: self.use_index }))
    }

    /// A file the API wrote, opened: it never changes, so its id is its stamp.
    fn file_model(&self, st: Store, m: &Meta) -> OpResult<Arc<dyn Object>> {
        self.open_once(Path::new(&m.id), &m.id, || {
            let path = self.files.local(st, m).map_err(|e| self.hide_root(e))?;
            let shown = path.to_string_lossy().into_owned();
            self.load(Source::File { path: &path, use_index: self.remote.is_none() && self.use_index }).map_err(|e| OpError { message: e.message.replace(&shown, &m.path), ..e })
        })
    }

    /// The model cached as `key` when its stamp is `stamp`; else `open` it,
    /// once: requests that ask for it meanwhile wait, then get the same model.
    fn open_once(&self, key: &Path, stamp: &str, open: impl FnOnce() -> OpResult<(Arc<dyn Object>, u64)>) -> OpResult<Arc<dyn Object>> {
        let cached = || {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            let c = cache.get_mut(key).filter(|c| c.stamp == stamp)?;
            c.used = Instant::now();
            c.checked = c.used;
            Some(c.obj.clone())
        };
        if let Some(obj) = cached() {
            return Ok(obj);
        }
        let gate = self.opening.lock().unwrap_or_else(|e| e.into_inner()).entry(key.to_path_buf()).or_default().clone();
        let res = {
            let _one = gate.lock().unwrap_or_else(|e| e.into_inner());
            match cached() {
                Some(obj) => Ok(obj),
                None => open().map(|(obj, weight)| {
                    self.keep(key.to_path_buf(), stamp.to_string(), obj.clone(), weight);
                    obj
                }),
            }
        };
        // the last request out removes the lock
        let mut opening = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        if Arc::strong_count(&gate) == 2 {
            opening.remove(key);
        }
        res
    }

    /// Open a model: a gzip file or a remote model is written to `spool` and
    /// mapped, or, without one, read into memory, one at a time. Returns it
    /// with the memory it takes.
    fn load(&self, src: Source) -> OpResult<(Arc<dyn Object>, u64)> {
        let unpacked = match &src {
            Source::File { path, .. } => ops::model::is_gzip_file(path),
            Source::Stream { .. } => true,
        };
        if let (true, Some(dir)) = (unpacked, &self.spool) {
            let obj = self.load_spooled(src, dir)?;
            let weight = weight(obj.as_ref(), false);
            return Ok((obj, weight));
        }
        let _one = unpacked.then(|| self.reading.lock().unwrap_or_else(|e| e.into_inner()));
        let obj = load_model(src, self.max_model_bytes())?;
        let weight = weight(obj.as_ref(), unpacked);
        Ok((obj, weight))
    }

    /// Write a model (unpacked when gzip) to a file in `dir`, and map it.
    fn load_spooled(&self, src: Source, dir: &Path) -> OpResult<Arc<dyn Object>> {
        let (shown, raw): (String, Box<dyn Read>) = match src {
            Source::File { path, .. } => (path.to_string_lossy().into_owned(), Box::new(fs::File::open(path).map_err(|e| OpError::io(format!("{}: {e}", path.display()), &e))?)),
            Source::Stream { rel, body } => (rel, body),
        };
        let fail = |e: std::io::Error| OpError::new(ErrorCode::Io, format!("{shown}: {e}"));
        let mut buf = std::io::BufReader::with_capacity(1 << 20, raw);
        let packed = std::io::BufRead::fill_buf(&mut buf).map_err(fail)?.starts_with(&[0x1f, 0x8b]);
        let mut body: Box<dyn Read> = if packed { Box::new(flate2::read::MultiGzDecoder::new(buf)) } else { Box::new(buf) };
        fs::create_dir_all(dir).map_err(|e| OpError::io(format!("{}: {e}", dir.display()), &e))?;
        let file = dir.join(format!("{}.ifc", crate::files::new_id()));
        let spooled = (|| -> OpResult<()> {
            let mut out = std::io::BufWriter::with_capacity(1 << 20, fs::File::create(&file).map_err(fail)?);
            let max = self.max_model_bytes();
            let n = std::io::copy(&mut (&mut body).take(max.map_or(u64::MAX, |m| m + 1)), &mut out).map_err(fail)?;
            if let Some(m) = max.filter(|&m| n > m) {
                return Err(OpError::new(ErrorCode::TooLarge, format!("{shown}: the model is larger than {m} bytes{} (--max-model-mb)", if packed { " once unpacked" } else { "" })));
            }
            std::io::Write::flush(&mut out).map_err(fail)
        })();
        let opened = spooled.and_then(|()| {
            let model = ifcnext::Model::open_with(&file, &ifcnext::OpenOptions { use_index: false, ..Default::default() }).map_err(OpError::from)?;
            Ok(Arc::new(Spooled { model: Arc::new(ops::model::ModelObj { path: shown.clone(), model }), _file: SpoolFile(file.clone()) }) as Arc<dyn Object>)
        });
        opened.map_err(|e| {
            let _ = fs::remove_file(&file);
            OpError { message: e.message.replace(&file.to_string_lossy().into_owned(), &shown), ..e }
        })
    }

    /// Cache an open model, closing the least recently used ones beyond
    /// `max_models`, or to keep the memory they take under the limit.
    fn keep(&self, key: PathBuf, stamp: String, obj: Arc<dyn Object>, weight: u64) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        // a model opened again (its file changed) takes its own place
        cache.remove(&key);
        let over = |cache: &HashMap<PathBuf, Cached>| cache.len() >= self.max_models || self.memory.is_some_and(|m| cache.values().map(|c| c.weight).sum::<u64>() + weight > m);
        while !cache.is_empty() && over(&cache) {
            let oldest = cache.iter().min_by_key(|(_, c)| c.used).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => cache.remove(&k),
                None => break,
            };
        }
        let now = Instant::now();
        cache.insert(key, Cached { stamp, weight, used: now, checked: now, obj });
    }

    /// A model of a remote root: from the cache while its version (ETag) is
    /// unchanged, else read again into memory.
    fn remote_model(&self, base: &Location, client: &Remote, rel: &str) -> OpResult<Arc<dyn Object>> {
        let rel = client_path(&check_rel(rel)?.to_string_lossy());
        let loc = base.join(&rel)?;
        let key = PathBuf::from(&rel);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = cache.get_mut(&key) {
            if c.checked.elapsed() < REMOTE_RECHECK {
                c.used = Instant::now();
                return Ok(c.obj.clone());
            }
        }
        drop(cache); // the HEAD request and a download take a while: don't block other requests
        let not_found = |e: OpError| if e.code == "not_found" { OpError::new(ErrorCode::NotFound, format!("no model {rel:?} in the served folder")) } else { e };
        let meta = client.head(&loc).map_err(not_found)?;
        let stamp = format!("{}:{:?}", meta.version, meta.bytes);
        self.open_once(&key, &stamp, || {
            let body = client.open(&loc).map_err(not_found)?;
            self.load(Source::Stream { rel: rel.clone(), body })
        })
    }

    /// The models (see [`Workspace::list_query`]), every one up to 1000.
    #[cfg(test)]
    pub fn list(&self) -> OpResult<Json> {
        self.list_query(&json!({}), true)
    }

    /// The models the caller may read, as a list (see [`access::List`]).
    /// `req` (strings of a query string, or JSON):
    ///
    /// - `project_id`: the models of a project; `under`: those in a folder (of
    ///   the project, or of the root); `search`: whose file name holds it (without case)
    /// - `created_after`, `created_before`: a date or UTC time (files written
    ///   through the API; plain files have no such time and are left out)
    /// - `sort_by`: `path` (default), `name`, `created_at`, `bytes`; `order`: `asc`, `desc`
    /// - `limit` (1 to 1000, default 100), `offset`, `fields`
    ///
    /// `legacy` (`GET /api/v1/models`, MCP `ifc_list_models`): the models are in
    /// `"models"`, not `"data"`, and `limit` defaults to 1000.
    pub fn list_query(&self, req: &Json, legacy: bool) -> OpResult<Json> {
        let mut q = req.as_object().cloned().unwrap_or_default();
        if legacy && q.get("limit").is_none_or(Json::is_null) {
            q.insert("limit".into(), json!(1000));
        }
        let s = |k: &str| q.get(k).and_then(Json::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        let project = s("project_id");
        if let Some(p) = &project {
            access::project(self, p)?;
        }
        let under = s("under").map(|u| u.replace('\\', "/").trim_matches('/').to_lowercase()).filter(|u| !u.is_empty());
        let prefix = match (&project, &under) {
            (Some(p), Some(u)) => Some(format!("{p}/{u}/")),
            (Some(p), None) => Some(format!("{p}/")),
            (None, Some(u)) => Some(format!("{u}/")),
            (None, None) => None,
        };
        let after = s("created_after").map(|t| access::timestamp(&t)).transpose()?;
        let before = s("created_before").map(|t| access::timestamp(&t)).transpose()?;
        let mut list = access::List::new(&q, "path", &["path", "name", "created_at", "bytes", "version"])?.text("search");
        for (k, v) in [("project_id", &project), ("under", &under), ("created_after", &after), ("created_before", &before)] {
            if let Some(v) = v {
                list = list.applied(k, json!(v));
            }
        }
        let mut all = self.all_models()?;
        all.retain(|m| {
            let path = m["path"].as_str().unwrap_or_default();
            let created = m["created_at"].as_str();
            access::can(path, Need::Read)
                && prefix.as_ref().is_none_or(|p| path.to_lowercase().starts_with(p.as_str()))
                && after.as_ref().is_none_or(|a| created.is_some_and(|c| c >= a.as_str()))
                && before.as_ref().is_none_or(|b| created.is_some_and(|c| c < b.as_str()))
        });
        let mut out = list.run(all, |m, t| m["name"].as_str().unwrap_or("").to_lowercase().contains(t))?;
        if legacy {
            if let Some(o) = out.as_object_mut() {
                let data = o.remove("data").unwrap_or(json!([]));
                o.insert("models".into(), data);
            }
        }
        if let Some((Location::Http(_), _)) = &self.remote {
            out["note"] = json!("models on a web server cannot be listed: open them by their path");
        }
        Ok(out)
    }

    /// How many models of project `id` the caller may read.
    pub fn models_in(&self, id: &str) -> OpResult<usize> {
        Ok(Self::count_in(&self.readable_paths()?, id))
    }

    /// The paths (lower case) of the models the caller may read.
    pub fn readable_paths(&self) -> OpResult<Vec<String>> {
        Ok(self.all_models()?.iter().filter_map(|m| m["path"].as_str()).filter(|p| access::can(p, Need::Read)).map(str::to_lowercase).collect())
    }

    /// How many of `paths` ([`Workspace::readable_paths`]) are in project `id`.
    pub fn count_in(paths: &[String], id: &str) -> usize {
        let prefix = format!("{id}/");
        paths.iter().filter(|p| p.starts_with(&prefix)).count()
    }

    /// Delete every version of every file the API wrote in project `id`; how many paths.
    pub fn delete_project_files(&self, id: &str) -> OpResult<usize> {
        let Some(st) = self.store() else { return Ok(0) };
        let prefix = format!("{id}/");
        let paths: Vec<String> = self.files.latest(st).map_err(|e| self.hide_root(e))?.into_iter().map(|m| m.path).filter(|p| p.to_lowercase().starts_with(&prefix)).collect();
        for p in &paths {
            self.delete(p)?;
        }
        Ok(paths.len())
    }

    /// The versions of the file at `path`, as a list (see [`access::List`]):
    /// `version_from`, `version_to`, `sort_by` (`version`, `created_at`,
    /// `bytes`; newest first), `limit`, `offset`, `fields`.
    pub fn versions(&self, path: &str, q: &serde_json::Map<String, Json>) -> OpResult<Json> {
        let (_, found) = self.named_files(path, Need::Read).map_err(|e| self.hide_root(e))?;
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
        let mut list = access::List::new(&q, "version", &["version", "created_at", "bytes"])?;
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

    /// Every model: the latest version of each file the API wrote (with its
    /// `id`, `version` and `created`), then the IFC files (`.ifc`, `.ifc.gz`)
    /// under the root (recursively) that no such file hides; sorted by path.
    fn all_models(&self) -> OpResult<Vec<Json>> {
        if let Some((Location::Http(_), _)) = &self.remote {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let mut named = std::collections::HashSet::new();
        if let Some(st) = self.store() {
            for m in self.files.latest(st).map_err(|e| self.hide_root(e))? {
                named.insert(m.path.to_lowercase());
                let mut v = version_json(&m);
                v["indexed"] = json!(false);
                out.push(v);
            }
        }
        let mut plain = Vec::new();
        if let Some((base, client)) = &self.remote {
            for o in client.list(base).map_err(|e| self.hide_root(e))? {
                if is_model(Path::new(&o.rel)) && !o.rel.starts_with(&format!("{OWN_DIR}/")) {
                    plain.push((o.rel, o.bytes, false));
                }
            }
        }
        let mut dirs = if self.remote.is_none() { vec![self.root.clone()] } else { Vec::new() };
        while let Some(d) = dirs.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() {
                    if !(d == self.root && e.file_name() == OWN_DIR) {
                        dirs.push(p);
                    }
                } else if ft.is_file() && is_model(&p) {
                    let rel = client_path(&p.strip_prefix(&self.root).unwrap_or(&p).to_string_lossy());
                    let mut ix = p.clone().into_os_string();
                    ix.push(".ifcx");
                    let bytes = e.metadata().map(|m| m.len()).unwrap_or(0);
                    plain.push((rel, bytes, Path::new(&ix).is_file()));
                }
            }
        }
        for (path, bytes, indexed) in plain {
            if !named.contains(&path.to_lowercase()) {
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                out.push(json!({"path": path, "name": name, "bytes": bytes, "indexed": indexed}));
            }
        }
        out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        Ok(out)
    }

    /// Run a one-reply operation. `req` is the request object, `op` included.
    /// Logged (see `ifcnext_ops::log::traced`).
    pub fn call(&self, op: &str, req: &Json) -> OpResult<Json> {
        ifcnext_ops::log::traced(op, || self.call_untraced(op, req))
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
            _ if MODEL_OPS.contains(&op) => self.model(model_arg(req)?)?.call(op, req, &[])?,
            _ => return Err(ops::unknown(op)),
        };
        serde_json::from_slice(&out.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))
    }

    /// `validate`: a rule set on the model `model`; `rules_file` is a path
    /// under the root, read here and sent on as `rules`.
    fn validate(&self, req: &Json) -> OpResult<ifcnext_ops::Out> {
        let mut req = req.clone();
        if let Some(rel) = req.get("rules_file").and_then(Json::as_str).map(str::to_string) {
            if req.get("rules").is_some_and(|r| !r.is_null()) {
                return Err(OpError::new(ErrorCode::BadRequest, "give \"rules\" or \"rules_file\", not both"));
            }
            if self.remote.is_some() {
                return Err(OpError::new(ErrorCode::BadRequest, "send the rules inline (\"rules\") to a remote server"));
            }
            // a rules file is read like a model: only where the caller may read,
            // never the server's own records (.ifcnext: the secret, keys, projects)
            check_rel(&rel)?;
            let at = client_path(&rel);
            if at.split('/').any(|s| s.starts_with('.')) {
                return Err(OpError::new(ErrorCode::Forbidden, format!("{rel:?}: a rules file cannot be in a hidden folder")));
            }
            access::check(&at, Need::Read)?;
            let path = self.resolve(&rel)?;
            let text = fs::read_to_string(&path).map_err(|e| OpError::io(format!("{rel}: {e}"), &e))?;
            let o = req.as_object_mut().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "the request is a JSON object"))?;
            o.remove("rules_file");
            o.insert("rules".into(), Json::String(text));
        }
        ops::validate::rule_set(&req)?; // refuse bad rules before opening the model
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
            if !STREAM_OPS.contains(&op) {
                return Err(ops::unknown(op));
            }
            self.model(model_arg(req)?)?.stream(op, req, &[])
        })?;
        Ok(ifcnext_ops::log::traced_records(op, recs))
    }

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
        let st = self.store_for("uploading models")?;
        let path = model_path(path)?;
        access::check(&path, Need::Write)?;
        if only_new {
            self.refuse_existing(&path, "upload without If-None-Match")?;
        }
        // one PUT to object storage takes at most MAX_PUT: refuse a larger body before receiving it
        let max_bytes = if self.remote.is_some() && (max_bytes == 0 || max_bytes > crate::remote::MAX_PUT) { crate::remote::MAX_PUT } else { max_bytes };
        let r = self.files.receive(st, body, max_bytes, expected).map_err(|e| self.hide_root(e))?;
        Ok(self.files.add(st, &path, r, only_new).map_err(|e| self.hide_root(e))?.to_json())
    }

    /// The files the API wrote that `target` names: one version (an id), or
    /// every version of a path, oldest first. `not_found` when there is none.
    fn named_files(&self, target: &str, need: Need) -> OpResult<(Store<'_>, Vec<Meta>)> {
        let st = self.store_for("files")?;
        let found = if files::is_id(target) {
            self.files.find(st, target)?.into_iter().collect()
        } else {
            access::check(&client_path(target), need)?;
            self.files.refresh(st, false)?;
            self.files.versions(target)
        };
        if found.is_empty() {
            return Err(OpError::new(ErrorCode::NotFound, format!("no file {target:?} (an id, or the path of a file uploaded or written through the API)")));
        }
        for m in &found {
            access::check(&m.path, need)?;
        }
        Ok((st, found))
    }

    /// The id of version `version` of the file at `path` (`None`: the latest).
    pub fn version_id(&self, path: &str, version: Option<u64>) -> OpResult<String> {
        let (_, found) = self.named_files(path, Need::Read).map_err(|e| self.hide_root(e))?;
        let m = match version {
            None => found.last(),
            Some(v) => found.iter().find(|m| m.version == v),
        };
        m.map(|m| m.id.clone()).ok_or_else(|| OpError::new(ErrorCode::NotFound, format!("{path} has no version {}", version.unwrap_or(0))))
    }

    /// What `target` is: one version (an id: its record), or a path (its versions).
    pub fn file_info(&self, target: &str) -> OpResult<Json> {
        let (_, found) = self.named_files(target, Need::Read).map_err(|e| self.hide_root(e))?;
        if files::is_id(target) {
            return Ok(found[0].to_json());
        }
        Ok(json!({"path": found.last().map(|m| m.path.clone()), "versions": found.iter().map(Meta::to_json).collect::<Vec<_>>()}))
    }

    /// Delete one version (an id) or every version of a path.
    pub fn delete(&self, target: &str) -> OpResult<Json> {
        let (st, found) = self.named_files(target, Need::Write).map_err(|e| self.hide_root(e))?;
        let mut deleted = Vec::new();
        for m in &found {
            self.cache.lock().unwrap_or_else(|e| e.into_inner()).remove(&PathBuf::from(&m.id));
            self.files.delete(st, m).map_err(|e| self.hide_root(e))?;
            deleted.push(m.id.clone());
        }
        Ok(json!({"deleted": deleted}))
    }

    /// The bytes of a file, to download: a version (an id), the latest version
    /// of a path, or a file in a local folder. Returns its name, its bytes,
    /// and whether they are gzip (only when `gzip`: the client accepts it).
    pub fn file_content(&self, target: &str, gzip: bool) -> OpResult<Content> {
        if !files::is_id(target) {
            access::check(&client_path(target), Need::Read)?;
        }
        if let Some(st) = self.store() {
            if let Some(m) = self.files.find(st, target).map_err(|e| self.hide_root(e))? {
                access::check(&m.path, Need::Read)?;
                let (body, packed) = self.files.content(st, &m, gzip).map_err(|e| self.hide_root(e))?;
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
        }
        if self.remote.is_some() {
            return Err(OpError::new(ErrorCode::NotFound, format!("no file {target:?} written through the API in {}", self.root_display())));
        }
        // only models: other files in the folder are not the API's to hand out
        let path = self.resolve(target)?;
        if !is_model(&path) {
            return Err(OpError::new(ErrorCode::NotFound, format!("no model {target:?} (.ifc or .ifc.gz)")));
        }
        let f = fs::File::open(&path).map_err(|e| OpError::new(ErrorCode::NotFound, format!("{target}: {e}")))?;
        let md = f.metadata().map_err(|e| OpError::new(ErrorCode::Io, format!("{target}: {e}")))?;
        let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        Ok(Content {
            name: client_path(target),
            etag: format!("{:x}-{:x}", md.len(), mtime.map_or(0, |d| d.as_nanos())),
            modified: mtime.map(|d| d.as_secs()),
            immutable: false,
            len: md.len(),
            body: files::Sent::Plain(f),
            gzip: false,
        })
    }

    /// What a download link names for `target` (an id or a path): one stored
    /// version (its id, the latest for a path), or a model of the folder (its path).
    pub fn link_target(&self, target: &str) -> OpResult<String> {
        if !files::is_id(target) {
            access::check(&client_path(target), Need::Read)?;
        }
        if let Some(st) = self.store() {
            if let Some(m) = self.files.find(st, target).map_err(|e| self.hide_root(e))? {
                access::check(&m.path, Need::Read)?;
                return Ok(m.id);
            }
        }
        if self.remote.is_some() {
            return Err(OpError::new(ErrorCode::NotFound, format!("no file {target:?} written through the API in {}", self.root_display())));
        }
        if !is_model(&self.resolve(target)?) {
            return Err(OpError::new(ErrorCode::NotFound, format!("no model {target:?} (.ifc or .ifc.gz)")));
        }
        Ok(client_path(target))
    }

    /// What a model's bytes are now, for an entity tag of what is made from
    /// them: its version (stored) or its size and time (a file of the folder).
    pub fn model_tag(&self, target: &str) -> OpResult<String> {
        if !files::is_id(target) {
            access::check(&client_path(target), Need::Read)?;
        }
        if let Some(st) = self.store() {
            if let Some(m) = self.files.find(st, target).map_err(|e| self.hide_root(e))? {
                access::check(&m.path, Need::Read)?;
                return Ok(m.sha256);
            }
        }
        if self.remote.is_some() {
            return Err(OpError::new(ErrorCode::NotFound, format!("no file {target:?} written through the API")));
        }
        let md = fs::metadata(self.resolve(target)?).map_err(|e| OpError::new(ErrorCode::NotFound, format!("{target}: {e}")))?;
        let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        Ok(format!("{:x}-{:x}", md.len(), mtime.map_or(0, |d| d.as_nanos())))
    }
}

/// A file to send (see [`Workspace::file_content`]).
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

/// The memory an open model takes, about: its index, and its bytes when
/// they were read into memory (a mapped file's pages are the system's to drop).
fn weight(obj: &dyn Object, in_memory: bool) -> u64 {
    let (entities, bytes) = match obj.ifc_model() {
        Some(m) => (m.len() as u64, m.file_size() as u64),
        None => (obj.describe()["entities"].as_u64().unwrap_or(0), 0),
    };
    entities * INDEX_BYTES_PER_ENTITY + if in_memory { bytes } else { 0 }
}

/// Where a model's bytes come from (see [`load_model`]).
enum Source<'a> {
    /// A file under a local root: mapped, or unpacked into memory (`.ifc.gz`).
    File { path: &'a Path, use_index: bool },
    /// The body of a remote object; `rel` is its client path.
    Stream { rel: String, body: Box<dyn Read + Send> },
}

/// Load a model for the cache. Every model the workspace serves (local or
/// remote root, HTTP or MCP) is opened here and nowhere else.
///
/// Models held in memory are capped at `max_bytes` (`--max-model-mb`): a
/// `.ifc.gz` of a few MB can unpack to many GB (a gzip bomb), so a gzip file
/// or a remote model fails with `too_large` once it grows past the cap.
/// Plain local files are mapped, not read, and are not capped.
fn load_model(src: Source, max_bytes: Option<u64>) -> OpResult<Arc<dyn Object>> {
    match src {
        Source::File { path, use_index } if ops::model::is_gzip_file(path) => {
            let shown = path.to_string_lossy();
            let _ = use_index; // a gzip file has no saved index
            let model = ops::model::open_model(&shown, max_bytes)?;
            Ok(Arc::new(ops::model::ModelObj { path: shown.into_owned(), model }))
        }
        Source::File { path, use_index: true } => ops::new_object("open", &json!({"path": path.to_string_lossy()})),
        Source::File { path, use_index: false } => {
            let model = ifcnext::Model::open_with(path, &ifcnext::OpenOptions { use_index: false, ..Default::default() })?;
            Ok(Arc::new(ops::model::ModelObj { path: path.to_string_lossy().into_owned(), model }))
        }
        Source::Stream { rel, body } => {
            let model = ops::model::read_model_max(body, max_bytes).map_err(|e| OpError { message: format!("{rel}: {}", e.message), ..e })?;
            Ok(Arc::new(ops::model::ModelObj { path: rel, model }))
        }
    }
}

/// A client path made safe, the same on every platform: `\` is read as `/`
/// (a Windows client's separator; on Unix it would otherwise be part of a
/// name, and become a separator again in a remote root's URL); the path is
/// relative, with no empty, `.` or `..` part and no root or drive, and has
/// no names Windows treats specially: `:` (alternate data streams), device
/// names (`CON`, `NUL`, `COM1`, ... with any extension) and names ending in
/// `.` or a space. The result is `/`-separated.
fn check_rel(rel: &str) -> OpResult<PathBuf> {
    let norm = client_path(rel);
    let p = Path::new(&norm);
    if norm.split('/').any(|s| matches!(s, "" | "." | "..")) || !p.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(OpError::new(ErrorCode::Forbidden, format!("model paths are relative to the served folder, without '..', '.' or empty parts: {rel:?}")));
    }
    if let Some(c) = rel.chars().find(|c| matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*') || c.is_control()) {
        return Err(OpError::new(ErrorCode::BadRequest, format!("{rel:?}: file names cannot contain {c:?}")));
    }
    for c in p.components() {
        let Component::Normal(name) = c else { continue };
        let name = name.to_string_lossy();
        if name.ends_with(['.', ' ']) {
            return Err(OpError::new(ErrorCode::BadRequest, format!("{rel:?}: file and folder names cannot end in '.' or a space")));
        }
        let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
        let numbered = |d: &str| stem.strip_prefix(d).is_some_and(|n| n.chars().count() == 1 &&matches!(n.chars().next(), Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}')));
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT") {
            return Err(OpError::new(ErrorCode::BadRequest, format!("{rel:?}: {name:?} is a reserved device name on Windows")));
        }
    }
    Ok(PathBuf::from(norm))
}

/// OS errors of a write refused because another request still has the file
/// open (Windows does not replace it): `ERROR_ACCESS_DENIED`,
/// `ERROR_SHARING_VIOLATION`, `ERROR_LOCK_VIOLATION`.
const IN_USE_OS_ERRORS: [i32; 3] = [5, 32, 33];
/// `EACCES` on Unix: the folder belongs to another user.
const NO_PERMISSION_OS_ERROR: i32 = 13;

/// A write that failed because Windows does not replace a file that another
/// request still has open (a model being streamed): a retryable conflict.
pub fn in_use(e: OpError) -> OpError {
    let os = e.os_errors();
    if os.iter().any(|n| IN_USE_OS_ERRORS.contains(n)) {
        OpError::new(ErrorCode::Conflict, format!("the file is in use by another request (e.g. a model being streamed); retry when it is done ({})", e.message))
    } else if os.contains(&NO_PERMISSION_OS_ERROR) {
        // EACCES on Unix: the folder belongs to another user (typical with a Docker bind mount)
        OpError::new(
            ErrorCode::Forbidden,
            format!("the server has no permission to write in the served folder: make it writable by the server's user (Docker: set IFCNEXT_USER to the folder owner's uid:gid) ({})", e.message),
        )
    } else {
        e
    }
}

/// Whether `p` names an .ifc file (any case).
fn is_ifc(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ifc"))
}

/// Whether `p` names a model to list: `.ifc`, or `.ifc.gz` (opened unpacked).
fn is_model(p: &Path) -> bool {
    is_ifc(p) || (p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gz")) && is_ifc(Path::new(p.file_stem().unwrap_or_default())))
}

/// The name of a model to write: a safe client path (see [`check_rel`])
/// ending in `.ifc`, `/`-separated, outside the server's own folder.
fn model_path(rel: &str) -> OpResult<String> {
    let p = check_rel(rel)?;
    if !is_ifc(&p) {
        return Err(OpError::new(ErrorCode::BadRequest, format!("{}: models are .ifc files", client_path(rel))));
    }
    if p.starts_with(OWN_DIR) {
        return Err(OpError::new(ErrorCode::Forbidden, format!("{OWN_DIR}/ is the server's own folder")));
    }
    Ok(client_path(&p.to_string_lossy()))
}

/// A stored file as lists show it: its record, with `name` (the file name)
/// and `created_at`.
fn version_json(m: &Meta) -> Json {
    let mut v = m.to_json();
    v["name"] = json!(m.path.rsplit('/').next().unwrap_or(&m.path));
    v["created_at"] = json!(m.created);
    v["stored_bytes"] = json!(m.stored);
    v
}

/// The arguments of a client's `convert`, with the strings of a query string
/// (`wide=true`, `segments=12`) turned into booleans and numbers. A client
/// cannot choose the program that makes a DuckDB file.
fn convert_args(args: &Json) -> OpResult<Json> {
    let mut req = args.clone();
    let Some(m) = req.as_object_mut() else { return Err(OpError::new(ErrorCode::BadRequest, "the arguments must be an object")) };
    if m.get("duckdb").is_some_and(|v| !v.is_null()) {
        return Err(OpError::new(ErrorCode::Forbidden, "the duckdb program is the server's (IFCNEXT_DUCKDB or the PATH): \"duckdb\" cannot be set by a client"));
    }
    for k in ["overwrite", "wide", "properties", "openings", "y_up", "center", "embed"] {
        if let Some(Json::String(v)) = m.get(k) {
            let b = match v.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "" => true,
                "false" | "0" | "no" => false,
                _ => return Err(OpError::new(ErrorCode::BadRequest, format!("{k:?} must be true or false"))),
            };
            m.insert(k.into(), json!(b));
        }
    }
    for k in ["segments", "split_mb"] {
        if let Some(Json::String(v)) = m.get(k) {
            let n: u64 = v.parse().map_err(|_| OpError::new(ErrorCode::BadRequest, format!("{k:?} must be an integer")))?;
            m.insert(k.into(), json!(n));
        }
    }
    Ok(req)
}

/// A path as clients see it: relative to the root, with `/` separators.
fn client_path(rel: &str) -> String {
    rel.replace('\\', "/")
}

fn model_arg(req: &Json) -> OpResult<&str> {
    req.get("model").and_then(Json::as_str).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing string argument \"model\" (a path from /api/v1/models)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_root() {
        let dir = std::env::temp_dir().join(format!("ifcnext_ws_{}", std::process::id()));
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub/a.ifc"), "x").unwrap();
        let ws = Workspace::new(&dir, 2).unwrap();
        assert!(ws.resolve("sub/a.ifc").is_ok());
        assert_eq!(ws.resolve("../a.ifc").unwrap_err().code, "forbidden");
        assert_eq!(ws.resolve("sub/../../x.ifc").unwrap_err().code, "forbidden");
        assert_eq!(ws.resolve("/etc/passwd").unwrap_err().code, "forbidden");
        #[cfg(windows)]
        assert_eq!(ws.resolve("C:/Windows/win.ini").unwrap_err().code, "forbidden");
        assert_eq!(ws.resolve("sub/missing.ifc").unwrap_err().code, "not_found");
        // `\` is a separator on every platform (on Unix it used to pass as part of a name)
        assert_eq!(ws.resolve("sub\\a.ifc").unwrap(), ws.resolve("sub/a.ifc").unwrap());
        assert_eq!(check_rel("sub\\a.ifc").unwrap(), Path::new("sub/a.ifc"));
        for bad in ["..\\a.ifc", "..\\..\\x.ifc", "sub\\..\\..\\x.ifc", "./sub/a.ifc", "sub/./a.ifc", "sub//a.ifc", "sub\\\\a.ifc", "sub/", "\\a.ifc", "."] {
            assert_eq!(ws.resolve(bad).unwrap_err().code, "forbidden", "{bad}");
        }
        let writable = Workspace::new(&dir, 2).unwrap().with_writes(true);
        assert_eq!(writable.upload("..\\..\\x.ifc", &mut &b"ISO-10303-21;END-ISO-10303-21;"[..], 0, None, false).unwrap_err().code, "forbidden");
        assert_eq!(writable.create(&json!({"path": "sub\\..\\..\\x.ifc"})).unwrap_err().code, "forbidden");
        fs::write(dir.join("sub/b.IFC.gz"), "x").unwrap();
        fs::write(dir.join("sub/c.gz"), "x").unwrap();
        let listed = ws.list().unwrap();
        assert_eq!(listed["models"].as_array().unwrap().iter().map(|m| m["path"].as_str().unwrap()).collect::<Vec<_>>(), ["sub/a.ifc", "sub/b.IFC.gz"]);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A small `.ifc.gz` that unpacks past `--max-model-mb` is refused with
    /// `too_large` instead of filling memory; plain files are not limited.
    #[test]
    fn gzip_models_are_capped_once_unpacked() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("ifcnext_ws_cap_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut body = b"ISO-10303-21;
HEADER;ENDSEC;
DATA;
".to_vec();
        body.extend(std::iter::repeat_n(b' ', 1 << 20)); // 1 MB of padding, a few KB packed
        body.extend_from_slice(b"
ENDSEC;
END-ISO-10303-21;
");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(&body).unwrap();
        let packed = gz.finish().unwrap();
        assert!(packed.len() < 64 << 10);
        fs::write(dir.join("bomb.ifc.gz"), &packed).unwrap();
        fs::write(dir.join("plain.ifc"), &body).unwrap();
        let capped = Workspace::new(&dir, 2).unwrap().with_max_model_bytes(256 << 10);
        assert_eq!(capped.model("bomb.ifc.gz").err().map(|e| e.code), Some(ErrorCode::TooLarge));
        assert_ne!(capped.model("plain.ifc").err().map(|e| e.code), Some(ErrorCode::TooLarge));
        let open = Workspace::new(&dir, 2).unwrap().with_max_model_bytes(0);
        assert_ne!(open.model("bomb.ifc.gz").err().map(|e| e.code), Some(ErrorCode::TooLarge));
        let _ = fs::remove_dir_all(&dir);
    }

    /// The open models stay under `memory`: the least recently used close to
    /// make room, and a model read into memory may take half of it.
    #[test]
    fn open_models_stay_under_the_memory_limit() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("ifcnext_ws_mem_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut body = b"ISO-10303-21;\nHEADER;ENDSEC;\nDATA;\n".to_vec();
        for i in 1..20_000 {
            body.extend_from_slice(format!("#{i}=IFCCARTESIANPOINT(({i}.,0.,0.));\n").as_bytes());
        }
        body.extend_from_slice(b"ENDSEC;\nEND-ISO-10303-21;\n");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&body).unwrap();
        let packed = gz.finish().unwrap();
        for n in ["a", "b", "c"] {
            fs::write(dir.join(format!("{n}.ifc.gz")), &packed).unwrap();
        }
        let one = {
            let ws = Workspace::new(&dir, 8).unwrap();
            ws.model("a.ifc.gz").unwrap();
            ws.memory_used()
        };
        assert!(one > body.len() as u64, "bytes and index: {one}");
        // room for two
        let ws = Workspace::new(&dir, 8).unwrap().with_memory(one * 5 / 2);
        for n in ["a", "b", "c"] {
            ws.model(&format!("{n}.ifc.gz")).unwrap();
            assert!(ws.memory_used() <= ws.memory().unwrap(), "{} > {:?}", ws.memory_used(), ws.memory());
        }
        assert_eq!(ws.cache.lock().unwrap().len(), 2);
        assert!(!ws.cache.lock().unwrap().contains_key(&dir.canonicalize().unwrap().join("a.ifc.gz")), "the least recently used closed");
        // a model larger than half the memory is refused, not read
        let small = Workspace::new(&dir, 8).unwrap().with_memory(body.len() as u64);
        assert_eq!(small.max_model_bytes(), Some(body.len() as u64 / 2));
        assert_eq!(small.model("a.ifc.gz").err().map(|e| e.code), Some(ErrorCode::TooLarge));
        let _ = fs::remove_dir_all(&dir);
    }

    /// With a cache folder, a gzip model is unpacked to a file there and
    /// mapped: it takes the memory of its index only, and its file goes when
    /// it is closed.
    #[test]
    fn gzip_models_are_unpacked_to_disk_not_memory() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("ifcnext_ws_spool_{}", std::process::id()));
        let cache = dir.with_extension("cache");
        let _ = fs::remove_dir_all(&cache);
        fs::create_dir_all(&dir).unwrap();
        let mut body = b"ISO-10303-21;\nHEADER;ENDSEC;\nDATA;\n".to_vec();
        for i in 1..20_000 {
            body.extend_from_slice(format!("#{i}=IFCCARTESIANPOINT(({i}.,0.,0.));\n").as_bytes());
        }
        body.extend_from_slice(b"ENDSEC;\nEND-ISO-10303-21;\n");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&body).unwrap();
        fs::write(dir.join("a.ifc.gz"), gz.finish().unwrap()).unwrap();
        fs::write(dir.join("b.ifc"), &body).unwrap();
        // a file an earlier run left goes
        fs::create_dir_all(cache.join("open")).unwrap();
        fs::write(cache.join("open").join("left.ifc"), b"x").unwrap();
        let ws = Workspace::new(&dir, 1).unwrap().with_cache(cache.clone(), 0).with_memory(1 << 20);
        assert_eq!(fs::read_dir(cache.join("open")).unwrap().count(), 0);
        assert_eq!(ws.max_model_bytes(), None, "not held in memory: no memory cap");
        let m = ws.model("a.ifc.gz").unwrap();
        assert_eq!(m.describe()["entities"], 19_999);
        assert!(ws.memory_used() < body.len() as u64 / 2, "index only: {}", ws.memory_used());
        assert_eq!(fs::read_dir(cache.join("open")).unwrap().count(), 1);
        drop(m);
        // closed to make room for another: its file goes
        ws.model("b.ifc").unwrap();
        assert_eq!(fs::read_dir(cache.join("open")).unwrap().count(), 0);
        let capped = Workspace::new(&dir, 1).unwrap().with_cache(cache.clone(), 0).with_max_model_bytes(1000);
        assert_eq!(capped.model("a.ifc.gz").err().map(|e| e.code), Some(ErrorCode::TooLarge));
        assert_eq!(fs::read_dir(cache.join("open")).unwrap().count(), 0, "nothing left");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&cache);
    }

    /// Requests that ask at once for a model not open yet share one copy:
    /// each used to read its own into memory (8 of a gzip model: 8 copies).
    #[test]
    fn a_model_is_opened_once_for_requests_at_once() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("ifcnext_ws_once_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut body = b"ISO-10303-21;\nHEADER;ENDSEC;\nDATA;\n".to_vec();
        for i in 1..20_000 {
            body.extend_from_slice(format!("#{i}=IFCCARTESIANPOINT(({i}.,0.,0.));\n").as_bytes());
        }
        body.extend_from_slice(b"ENDSEC;\nEND-ISO-10303-21;\n");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&body).unwrap();
        fs::write(dir.join("m.ifc.gz"), gz.finish().unwrap()).unwrap();
        let ws = Workspace::new(&dir, 4).unwrap();
        let models: Vec<_> = std::thread::scope(|s| (0..8).map(|_| s.spawn(|| ws.model("m.ifc.gz").unwrap())).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
        assert!(models.iter().all(|m| Arc::ptr_eq(m, &models[0])), "one copy for all");
        assert!(ws.opening.lock().unwrap().is_empty(), "no lock left behind");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A remote root joins the client path into a URL or key: `..` (also
    /// spelled with `\`), `.` and empty parts are refused before any request,
    /// so nothing outside the root can be fetched (another path on the host,
    /// another bucket or container).
    #[test]
    fn remote_paths_stay_inside_the_root() {
        let model = fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc")).unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let url = req.url().to_string();
                log.lock().unwrap().push(format!("{} {url}", req.method()));
                let r = match url.split('?').next().unwrap() {
                    "/m/sub/a.ifc" => tiny_http::Response::from_data(model.clone()).with_header(tiny_http::Header::from_bytes("ETag", "\"1\"").unwrap()),
                    _ => tiny_http::Response::from_data(b"secret".to_vec()),
                };
                let _ = req.respond(r);
            }
        });
        let ws = Workspace::new(Path::new(&format!("http://{addr}/m/?sig=SECRETSIGNATURE")), 2).unwrap();
        assert!(ws.model("sub\\a.ifc").is_ok());
        for bad in ["..\\..\\x.ifc", "sub\\..\\..\\x.ifc", "../x.ifc", "./sub/a.ifc", "sub//a.ifc", "..%2Fx.ifc/..", "/x.ifc"] {
            let e = ws.model(bad).err().unwrap();
            assert_eq!(e.code, "forbidden", "{bad}");
            assert!(!e.message.contains("SECRET"), "{}", e.message);
        }
        let seen = seen.lock().unwrap();
        assert!(!seen.is_empty() && seen.iter().all(|s| s.ends_with(" /m/sub/a.ifc?sig=SECRETSIGNATURE")), "{seen:?}");
        // object storage roots: refused before any request is made
        for root in ["s3://bkt/p", "az://acc/models/p"] {
            let ws = Workspace::new(Path::new(root), 2).unwrap();
            for bad in ["..\\other\\x.ifc", "..\\..\\x.ifc", "sub/../../x.ifc"] {
                assert_eq!(ws.model(bad).err().unwrap().code, "forbidden", "{root} {bad}");
            }
        }
    }

    #[test]
    fn windows_special_names_are_refused() {
        for ok in ["a.ifc", "a+b.ifc", "sub/x.ifc", "console.ifc", "com10.ifc", "COM.ifc", "nul_x.ifc", ".hidden.ifc", "a b.ifc"] {
            assert!(check_rel(ok).is_ok(), "{ok}");
        }
        for bad in ["a.ifc:evil.ifc", "CON", "con.ifc", "NUL.tar.ifc", "sub/aux/x.ifc", "Com1.ifc", "lpt9.ifc", "COM\u{b9}.ifc", "conin$.ifc", "nul .ifc", "x.ifc.", "x.ifc ", "dir./x.ifc", "dir /x.ifc", "a?.ifc", "a*.ifc", "a|b.ifc", "a\u{1}.ifc"] {
            assert_eq!(check_rel(bad).unwrap_err().code, "bad_request", "{bad}");
        }
        assert_eq!(in_use(OpError::new(ErrorCode::Io, "Access is denied. (os error 5)")).code, "conflict");
        assert_eq!(in_use(OpError::new(ErrorCode::Io, "disk full (os error 112)")).code, "io");
        let denied = in_use(OpError::new(ErrorCode::Io, "Permission denied (os error 13)"));
        assert_eq!(denied.code, "forbidden");
        assert!(denied.message.contains("IFCNEXT_USER"), "{}", denied.message);
        assert_eq!(in_use(OpError::new(ErrorCode::BadRequest, "(os error 5)")).code, "bad_request");
    }
}
