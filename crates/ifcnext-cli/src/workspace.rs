//! The folder of IFC files that `ifcnext serve` and `ifcnext mcp` expose.
//!
//! Clients name models by their path relative to the root; nothing outside the
//! root can be opened. Open models are cached (and reopened when the file
//! changes), so repeated queries cost milliseconds. The root may also be a
//! bucket or container prefix (`s3://`, `az://`) or a web folder
//! (`https://`): models are then read from there into memory, read-only. Every query is one of the
//! shared operations in `ifcnext-ops`, exactly as through the C ABI.

use crate::remote::{Location, Remote};
use ifcnext_ops::{ops, ErrorCode, Object, OpError, OpResult, Records};
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Operations that return a stream of records (NDJSON over HTTP).
pub const STREAM_OPS: &[&str] = &["elements", "entities"];
/// Operations that take a model (`"model": "<path>"`).
pub const MODEL_OPS: &[&str] = &["info", "get", "count", "group", "units", "elements", "entities", "evaluate"];
/// Bytes read from an upload at a time.
const UPLOAD_BUFFER: usize = 1 << 20;
/// Bytes kept from the end of a chunked upload to check that it ends like an IFC file.
const UPLOAD_TAIL: usize = 256;
/// A remote model in the cache is checked for a new version (one `HEAD`
/// request) at most this often.
const REMOTE_RECHECK: Duration = Duration::from_secs(30);

struct Cached {
    /// What changes when the file does: modified time and size, or ETag.
    stamp: String,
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
    /// Whether `create` may write new IFC files into the root.
    writable: bool,
    /// Whether a saved index (`<file>.ifcx`) may be used to open models.
    use_index: bool,
    /// The largest model held in memory (a gzip file unpacked, or a model
    /// read from a remote root), in bytes; `None`: no limit.
    max_model_bytes: Option<u64>,
}

impl Workspace {
    pub fn new(root: &Path, max_models: usize) -> io::Result<Workspace> {
        if let Some(loc) = root.to_str().and_then(Location::parse) {
            let client = Remote::from_env().map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.message))?;
            return Ok(Workspace { root: PathBuf::new(), remote: Some((loc, client)), max_models: max_models.max(1), cache: Mutex::new(HashMap::new()), writable: false, use_index: false, max_model_bytes: None });
        }
        let root = fs::canonicalize(root)?;
        if !root.is_dir() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{} is not a folder", root.display())));
        }
        Ok(Workspace { root, remote: None, max_models: max_models.max(1), cache: Mutex::new(HashMap::new()), writable: false, use_index: true, max_model_bytes: None })
    }

    /// Use (or ignore, `--no-index`) saved indexes when opening models.
    pub fn with_index(mut self, on: bool) -> Workspace {
        self.use_index = on;
        self
    }

    /// The largest model to hold in memory, in bytes (0: no limit): a gzip
    /// file is refused with `too_large` once it unpacks past this, so a small
    /// `.ifc.gz` cannot fill the server's memory. Plain local files are
    /// mapped, not read into memory, and are not limited.
    pub fn with_max_model_bytes(mut self, max: u64) -> Workspace {
        self.max_model_bytes = Some(max).filter(|&m| m > 0);
        self
    }

    /// Allow (or forbid) `create` to write IFC files into the root (never
    /// into a remote one).
    pub fn with_writes(mut self, on: bool) -> Workspace {
        self.writable = on && self.remote.is_none();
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
        if self.remote.is_some() {
            return Err(OpError::new(ErrorCode::Forbidden, format!("{doing} files needs a local --root: this server reads its models from {}", self.root_display())));
        }
        Err(OpError::new(ErrorCode::Forbidden, format!("{doing} files is disabled on this server (ifcnext serve --allow-write or IFCNEXT_ALLOW_WRITE=true; ifcnext mcp --allow-write)")))
    }

    /// Write a new IFC file at `path` (relative to the root) from writer
    /// options plus `ops` (see `ifcnext_write::json::build`). Existing files
    /// are kept unless `"overwrite": true`. The file appears atomically.
    pub fn create(&self, args: &Json) -> OpResult<Json> {
        self.require_writable("creating")?;
        let rel = args.get("path").and_then(Json::as_str).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing string argument \"path\" (e.g. \"new/house.ifc\")"))?;
        let dest = self.new_file(rel)?;
        self.forget(&dest);
        let overwrite = args.get("overwrite").and_then(Json::as_bool).unwrap_or(false);
        let mut spec = args.clone();
        if let Some(m) = spec.as_object_mut() {
            for k in ["op", "path", "overwrite", "model"] {
                m.remove(k);
            }
        }
        let mut out = ops::write::create_at(&dest, &spec, overwrite).map_err(|e| self.hide_root(e))?;
        let rel = client_path(rel);
        out["path"] = json!(rel);
        out["model"] = json!(rel);
        Ok(out)
    }

    /// A client path for a file to write: `.ifc`, inside the root (parent
    /// folders are created).
    fn new_file(&self, rel: &str) -> OpResult<PathBuf> {
        let relp = check_rel(rel)?;
        require_ifc_ext(&relp, "the path must end in .ifc")?;
        let dest = self.root.join(&relp);
        let real_parent = self.make_parent(rel, &dest)?;
        Ok(real_parent.join(dest.file_name().unwrap_or_default()))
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

    /// Drop a cached model, so that its file (mapped) can be replaced.
    fn forget(&self, path: &Path) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.remove(path);
        if let Ok(real) = fs::canonicalize(path) {
            cache.remove(&real);
        }
    }

    /// Edit the model `model` (relative to the root) with `ops` (see
    /// `ifcnext_edit::json`) and save it to `output` (relative; existing files
    /// are kept unless `"overwrite": true`) or, without `output`, in place.
    /// The result appears atomically; a failing operation writes nothing.
    pub fn edit(&self, args: &Json) -> OpResult<Json> {
        self.require_writable("editing")?;
        let rel = model_arg(args)?;
        let input = self.resolve(rel)?;
        let out_rel = args.get("output").and_then(Json::as_str);
        // only plain .ifc models are edited: the editor reads the file as it
        // is, and saving in place would put plain text under a .gz name
        if !is_ifc(&input) {
            let why = if is_model(&input) { "a .ifc.gz is served read-only: unpack it to a .ifc to edit it" } else { "only .ifc models can be edited" };
            return Err(OpError::new(ErrorCode::BadRequest, format!("{}: {why}", client_path(rel))));
        }
        let output = out_rel.map(|o| self.new_file(o)).transpose()?;
        let overwrite = args.get("overwrite").and_then(Json::as_bool).unwrap_or(false);
        // the editor maps the file itself; cached copies must let go of it
        self.forget(&input);
        if let Some(o) = &output {
            self.forget(o);
        }
        let mut out = ops::edit::edit_at(&input, output.as_deref(), args, overwrite).map_err(|e| self.hide_root(e))?;
        let model = client_path(out_rel.unwrap_or(rel));
        out["path"] = json!(model);
        out["model"] = json!(model);
        Ok(out)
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
        let Some(out_rel) = out_rel else {
            let obj = self.model(model_arg(&req)?)?;
            return obj.call("convert", &req, &[]).map_err(|e| self.hide_root(e));
        };
        self.require_writable("converting to")?;
        let relp = check_rel(&out_rel)?;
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

    /// The open model for a client path, from the cache when the file is unchanged.
    pub fn model(&self, rel: &str) -> OpResult<Arc<dyn Object>> {
        if let Some((base, client)) = &self.remote {
            return self.remote_model(base, client, rel).map_err(|e| self.hide_root(e));
        }
        let path = self.resolve(rel)?;
        let md = fs::metadata(&path).map_err(|e| OpError::io(e.to_string(), &e))?;
        let stamp = format!("{:?}:{}", md.modified().unwrap_or(SystemTime::UNIX_EPOCH), md.len());
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = cache.get_mut(&path) {
            if c.stamp == stamp {
                c.used = Instant::now();
                return Ok(c.obj.clone());
            }
        }
        drop(cache); // opening a large file without an index takes a while: don't block other requests
        let obj = load_model(Source::File { path: &path, use_index: self.use_index }, self.max_model_bytes)?;
        self.keep(path, stamp, obj.clone());
        Ok(obj)
    }

    /// Cache an open model, dropping the least recently used ones beyond `max_models`.
    fn keep(&self, key: PathBuf, stamp: String, obj: Arc<dyn Object>) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        while cache.len() >= self.max_models {
            let oldest = cache.iter().min_by_key(|(_, c)| c.used).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => cache.remove(&k),
                None => break,
            };
        }
        let now = Instant::now();
        cache.insert(key, Cached { stamp, used: now, checked: now, obj });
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
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = cache.get_mut(&key) {
            if c.stamp == stamp {
                c.used = Instant::now();
                c.checked = c.used;
                return Ok(c.obj.clone());
            }
        }
        drop(cache);
        let body = client.open(&loc).map_err(not_found)?;
        let obj = load_model(Source::Stream { rel, body }, self.max_model_bytes)?;
        self.keep(key, stamp, obj.clone());
        Ok(obj)
    }

    /// IFC files (`.ifc`, `.ifc.gz`) under the root (recursively), sorted by path.
    pub fn list(&self) -> OpResult<Json> {
        let mut out = Vec::new();
        if let Some((base, client)) = &self.remote {
            if matches!(base, Location::Http(_)) {
                return Ok(json!({"models": [], "note": "models on a web server cannot be listed: open them by their path"}));
            }
            for o in client.list(base).map_err(|e| self.hide_root(e))? {
                if is_model(Path::new(&o.rel)) {
                    out.push(json!({"path": o.rel, "bytes": o.bytes, "indexed": false}));
                }
            }
            out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
            return Ok(json!({"models": out}));
        }
        let mut dirs = vec![self.root.clone()];
        while let Some(d) = dirs.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() {
                    dirs.push(p);
                } else if ft.is_file() && is_model(&p) {
                    let rel = client_path(&p.strip_prefix(&self.root).unwrap_or(&p).to_string_lossy());
                    let mut ix = p.clone().into_os_string();
                    ix.push(".ifcx");
                    let bytes = e.metadata().map(|m| m.len()).unwrap_or(0);
                    out.push(json!({"path": rel, "bytes": bytes, "indexed": Path::new(&ix).is_file()}));
                }
            }
        }
        out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        Ok(json!({"models": out}))
    }

    /// Run a one-reply operation. `req` is the request object, `op` included.
    /// Logged (see `ifcnext_ops::log::traced`).
    pub fn call(&self, op: &str, req: &Json) -> OpResult<Json> {
        ifcnext_ops::log::traced(op, || self.call_untraced(op, req))
    }

    fn call_untraced(&self, op: &str, req: &Json) -> OpResult<Json> {
        let out = match op {
            "models" => return self.list(),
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

    /// Store an uploaded IFC file at `rel` (atomically: temp file, then rename).
    /// `expected` is the declared length (`Content-Length`): a body that ends
    /// early is refused and the existing file kept. Without one (chunked), the
    /// body must end like an IFC file (`END-ISO-10303-21;`).
    pub fn upload(&self, rel: &str, body: &mut dyn Read, max_bytes: u64, expected: Option<u64>) -> OpResult<Json> {
        if self.remote.is_some() {
            return Err(OpError::new(ErrorCode::Forbidden, format!("uploads need a local --root: this server reads its models from {}", self.root_display())));
        }
        let relp = check_rel(rel)?;
        require_ifc_ext(&relp, "uploads must be .ifc files")?;
        if let Some(len) = expected.filter(|&l| max_bytes > 0 && l > max_bytes) {
            return Err(OpError::new(ErrorCode::TooLarge, format!("upload of {len} bytes is larger than {max_bytes} bytes")));
        }
        let dest = self.root.join(&relp);
        let dest = self.make_parent(rel, &dest)?.join(dest.file_name().unwrap_or_default());
        let tmp = ifcnext_write::atomic::temp_path(&dest);
        let res = (|| -> OpResult<u64> {
            let mut f = fs::File::create(&tmp).map_err(|e| OpError::io(e.to_string(), &e))?;
            let mut buf = vec![0u8; UPLOAD_BUFFER];
            let mut n: u64 = 0;
            let mut tail: Vec<u8> = Vec::new();
            loop {
                let k = body.read(&mut buf).map_err(|e| OpError::new(ErrorCode::BadRequest, format!("upload interrupted ({e}); the file was not changed")))?;
                if k == 0 {
                    break;
                }
                n += k as u64;
                if max_bytes > 0 && n > max_bytes {
                    return Err(OpError::new(ErrorCode::TooLarge, format!("upload larger than {max_bytes} bytes")));
                }
                f.write_all(&buf[..k]).map_err(|e| OpError::io(e.to_string(), &e))?;
                tail.extend_from_slice(&buf[..k]);
                if tail.len() > UPLOAD_TAIL {
                    tail.drain(..tail.len() - UPLOAD_TAIL);
                }
            }
            match expected {
                Some(len) if n != len => Err(OpError::new(ErrorCode::BadRequest, format!("upload incomplete: received {n} of {len} bytes; the file was not changed"))),
                None if !tail.trim_ascii_end().ends_with(b"END-ISO-10303-21;") => {
                    Err(OpError::new(ErrorCode::BadRequest, "upload incomplete: without a Content-Length (chunked) the body must end with END-ISO-10303-21; the file was not changed"))
                }
                _ => Ok(n),
            }
        })();
        let n = match res {
            Ok(n) => n,
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        };
        // a cached (memory-mapped) copy must let go of the file it replaces
        self.forget(&dest);
        ifcnext_write::atomic::commit(&tmp, &dest).map_err(|e| in_use(OpError::io(e.to_string(), &e)))?;
        Ok(json!({"path": client_path(rel), "bytes": n}))
    }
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

/// `bad_request` with `message` unless `p` names an .ifc file.
fn require_ifc_ext(p: &Path, message: &str) -> OpResult<()> {
    if is_ifc(p) {
        Ok(())
    } else {
        Err(OpError::new(ErrorCode::BadRequest, message))
    }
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
    req.get("model").and_then(Json::as_str).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing string argument \"model\" (a path from /v1/models)"))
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
        assert_eq!(writable.upload("..\\..\\x.ifc", &mut &b"ISO-10303-21;END-ISO-10303-21;"[..], 0, None).unwrap_err().code, "forbidden");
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
