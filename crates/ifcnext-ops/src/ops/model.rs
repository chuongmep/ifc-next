//! Model objects (`open`): read-only queries over an IFC file.

use super::{arg_str, unknown};
use crate::args::str_list;
use crate::{ErrorCode, Object, OpError, OpResult, Out, Records};
use ifcnext::query::{self, Filter, HostStorey, Query};
use ifcnext::meta::json_str;
use ifcnext::{Entity, FxMap, Indexer, Model, Value};
use serde_json::{json, Value as Json};
use std::sync::Arc;

pub const OPS: &[&str] = &["info", "get", "count", "group", "tree", "props", "fields", "units", "clash", "convert", "validate", "evaluate", "entities (stream)", "elements (stream)"];

/// Element records queued ahead of a slow reader of an `elements` stream.
const ELEMENTS_QUEUE: usize = 4096;

pub struct ModelObj {
    pub path: String,
    pub model: Model,
}

/// `open`: `{"path", "max_bytes"?}`.
pub fn open(req: &Json) -> OpResult<Arc<dyn Object>> {
    let path = arg_str(req, "path")?.to_string();
    let model = open_model(&path, max_bytes(req)?)?;
    Ok(Arc::new(ModelObj { path, model }))
}

/// The model of the file at `path`: mapped, or unpacked into memory when it
/// is gzip (`.ifc.gz`, told by its first bytes). With `max_bytes`, a model
/// larger than that (the file, or the data unpacked from it) fails with
/// [`ErrorCode::TooLarge`] before much more than that is held in memory: a
/// small gzip file can unpack to many gigabytes.
pub fn open_model(path: &str, max_bytes: Option<u64>) -> OpResult<Model> {
    if is_gzip_file(path) {
        let f = std::fs::File::open(path).map_err(|e| OpError::io(format!("{path}: {e}"), &e))?;
        let packed = f.metadata().map(|m| m.len()).unwrap_or(0);
        crate::log::record(log::Level::Debug, "ifcnext::open", format_args!("{path}: gzip ({packed} bytes), unpacked into memory{}", max_bytes.map(|m| format!(" (at most {m} bytes)")).unwrap_or_default()));
        return read_model_max(f, max_bytes).map_err(|e| OpError { message: format!("{path}: {}", e.message), ..e });
    }
    if let Some(max) = max_bytes {
        let len = std::fs::metadata(path).map_err(|e| OpError::io(format!("{path}: {e}"), &e))?.len();
        if len > max {
            crate::log::record(log::Level::Debug, "ifcnext::open", format_args!("{path}: {len} bytes, over max_bytes ({max})"));
            let e = too_large(max);
            return Err(OpError { message: format!("{path}: {}", e.message), ..e });
        }
    }
    Ok(Model::open(path)?)
}

/// The optional `max_bytes` of a request: the largest model (in bytes, after
/// unpacking gzip) to load. Absent, `null` or 0: no limit.
pub fn max_bytes(req: &Json) -> OpResult<Option<u64>> {
    match req.get("max_bytes") {
        None | Some(Json::Null) => Ok(None),
        Some(v) => v.as_u64().map(|n| Some(n).filter(|&n| n > 0)).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "max_bytes must be a non-negative integer")),
    }
}

fn too_large(max: u64) -> OpError {
    OpError::new(ErrorCode::TooLarge, format!("the model is larger than max_bytes ({max} bytes)"))
}

/// The error a [`Blocks`] writer returns past its limit, carried through the
/// gzip decoder as an `io::Error`.
#[derive(Debug)]
struct OverLimit(u64);

impl std::fmt::Display for OverLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "more than {} bytes", self.0)
    }
}

impl std::error::Error for OverLimit {}

/// The limit `e` reports, when it is an [`OverLimit`].
fn over_limit(e: &std::io::Error) -> Option<u64> {
    e.get_ref().and_then(|x| x.downcast_ref::<OverLimit>()).map(|o| o.0)
}

const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

/// Read a whole model from `r` (a pipe, a socket, a download, ...): plain or
/// gzip (told by its first bytes), held in memory once.
pub fn read_model(r: impl std::io::Read) -> OpResult<Model> {
    read_model_max(r, None)
}

/// [`read_model`], failing with [`ErrorCode::TooLarge`] as soon as the model
/// (the bytes read, or the data unpacked from them when gzip) grows past
/// `max_bytes`: for an upload or a download from an untrusted source.
pub fn read_model_max(mut r: impl std::io::Read, max_bytes: Option<u64>) -> OpResult<Model> {
    let mut l = Loading::Empty { size: 0, max: max_bytes };
    let mut piece = vec![0u8; 1 << 20];
    loop {
        match r.read(&mut piece) {
            Ok(0) => break,
            Ok(n) => l.append(&piece[..n])?,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(OpError::io(format!("read failed: {e}"), &e)),
        }
    }
    let (buf, ix) = l.finish()?;
    Ok(ix.finish(buf)?)
}

/// Whether the file at `path` starts with the gzip magic bytes.
pub fn is_gzip_file(path: impl AsRef<std::path::Path>) -> bool {
    let mut head = [0u8; 2];
    std::fs::File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && head == GZIP_MAGIC
}

/// A model read from bytes sent in pieces (`open.stream`): from memory, a
/// network stream, object storage (S3, Azure Blob, ...) or anything else, with
/// no file on disk. `append` adds a piece, `finish` indexes the whole and turns
/// the object into a model; every model operation works after that. Only one
/// piece at a time needs to be in the caller's memory. Gzip data (magic bytes
/// 1f 8b) is unpacked as it arrives. The bytes are indexed as they arrive
/// too ([`Indexer`]), so `finish` has little left to do.
pub struct StreamModelObj {
    name: String,
    /// Bytes received so far (as sent: compressed for gzip).
    received: std::sync::atomic::AtomicU64,
    loading: std::sync::Mutex<Option<Loading>>,
    model: std::sync::OnceLock<Arc<ModelObj>>,
    /// Why `finish` failed: the bytes were consumed, so the object can only be closed.
    failed: std::sync::OnceLock<OpError>,
}

enum Loading {
    /// Nothing yet: the first bytes tell whether the data is gzip. `size`:
    /// bytes announced; `max`: the largest model to accept.
    Empty { size: usize, max: Option<u64> },
    /// Plain data of a known size: straight into one buffer (at most the
    /// third field's bytes).
    Sized(Vec<u8>, Box<Indexer>, Option<u64>),
    /// Plain data of unknown size.
    Plain(Blocks),
    Gzip(Inflater),
}

/// Bytes of unknown total size, kept in blocks and joined once at the end: a
/// growing buffer would copy everything again at each doubling (a gigabyte
/// arrived in pieces took 3.1 s instead of 1.9 s).
#[derive(Default)]
struct Blocks {
    full: Vec<Vec<u8>>,
    cur: Vec<u8>,
    /// Where `cur` starts.
    cur_at: usize,
    len: usize,
    ix: Box<Indexer>,
    /// More bytes than this fail the write with [`OverLimit`].
    max: Option<u64>,
}

const BLOCK: usize = 64 << 20;
/// Bytes handed to the indexer at a time: a few chunks of its parallel scan.
const FEED: usize = 64 << 20;

/// Hand `buf[ix.len()..]` (the bytes from offset `at` on) to the indexer
/// when there are at least `min` of them.
fn feed(ix: &mut Indexer, buf: &[u8], at: usize, min: usize) {
    let new = &buf[ix.len() - at..];
    if !new.is_empty() && new.len() >= min {
        ix.push(new);
    }
}

impl std::io::Write for Blocks {
    fn write(&mut self, mut b: &[u8]) -> std::io::Result<usize> {
        let n = b.len();
        if let Some(max) = self.max.filter(|&m| (self.len + n) as u64 > m) {
            return Err(std::io::Error::other(OverLimit(max)));
        }
        while !b.is_empty() {
            if self.cur.len() == self.cur.capacity() {
                feed(&mut self.ix, &self.cur, self.cur_at, 0);
                let full = std::mem::replace(&mut self.cur, Vec::with_capacity(BLOCK));
                self.cur_at += full.len();
                if !full.is_empty() {
                    self.full.push(full);
                }
            }
            let k = b.len().min(self.cur.capacity() - self.cur.len());
            self.cur.extend_from_slice(&b[..k]);
            b = &b[k..];
        }
        feed(&mut self.ix, &self.cur, self.cur_at, FEED);
        self.len += n;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Blocks {
    /// One buffer, and its indexer: each block is freed once copied, so the
    /// peak is the data plus one block.
    fn into_vec(mut self) -> (Vec<u8>, Box<Indexer>) {
        feed(&mut self.ix, &self.cur, self.cur_at, 0);
        if self.full.is_empty() {
            return (self.cur, self.ix);
        }
        let mut v = Vec::with_capacity(self.len);
        for b in self.full {
            v.extend_from_slice(&b);
        }
        v.extend_from_slice(&self.cur);
        (v, self.ix)
    }
}

/// Pieces of compressed data are unpacked (and indexed) on a thread of their
/// own, so the caller goes on reading the next piece (from the network, a
/// disk) meanwhile;
/// where no thread can be started (single-threaded wasm) they are unpacked
/// on the caller's.
enum Inflater {
    Thread { tx: Option<std::sync::mpsc::SyncSender<Vec<u8>>>, worker: Option<std::thread::JoinHandle<std::io::Result<Blocks>>> },
    Inline(Box<flate2::write::MultiGzDecoder<Blocks>>),
}

/// Compressed pieces waiting to be unpacked, at most (about 64 MB of 1 MB pieces).
const INFLATE_QUEUE: usize = 64;

impl Inflater {
    /// `max`: the most bytes to unpack.
    fn new(max: Option<u64>) -> Inflater {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(INFLATE_QUEUE);
        let work = move || -> std::io::Result<Blocks> {
            use std::io::Write;
            let mut d = flate2::write::MultiGzDecoder::new(Blocks { max, ..Blocks::default() });
            for piece in rx {
                d.write_all(&piece)?;
            }
            d.finish()
        };
        match std::thread::Builder::new().name("ifcnext-inflate".into()).spawn(work) {
            Ok(worker) => Inflater::Thread { tx: Some(tx), worker: Some(worker) },
            Err(_) => Inflater::Inline(Box::new(flate2::write::MultiGzDecoder::new(Blocks { max, ..Blocks::default() }))),
        }
    }

    fn append(&mut self, piece: &[u8]) -> OpResult<()> {
        use std::io::Write;
        match self {
            Inflater::Inline(d) => d.write_all(piece).map_err(bad_gzip),
            Inflater::Thread { tx, worker } => {
                if tx.as_ref().is_some_and(|tx| tx.send(piece.to_vec()).is_ok()) {
                    return Ok(());
                }
                // the worker stopped: it found an error, which this reports
                *tx = None;
                match worker.take().map(|w| w.join()) {
                    Some(Ok(Err(e))) => Err(bad_gzip(e)),
                    Some(Err(p)) => Err(gzip_worker_panicked(p.as_ref())),
                    _ => Err(OpError::new(ErrorCode::Ifc, "not a valid gzip stream")),
                }
            }
        }
    }

    fn finish(self) -> OpResult<(Vec<u8>, Box<Indexer>)> {
        match self {
            Inflater::Inline(d) => d.finish().map(Blocks::into_vec).map_err(cut_gzip),
            Inflater::Thread { tx, worker } => {
                drop(tx); // no more pieces: the worker ends
                match worker.map(|w| w.join()) {
                    Some(Ok(r)) => r.map(Blocks::into_vec).map_err(cut_gzip),
                    Some(Err(p)) => Err(gzip_worker_panicked(p.as_ref())),
                    None => Err(OpError::new(ErrorCode::Ifc, "not a valid gzip stream")),
                }
            }
        }
    }
}

fn gzip_worker_panicked(p: &(dyn std::any::Any + Send)) -> OpError {
    crate::log::panicked("the gzip worker", &crate::panic_message(p));
    OpError::new(ErrorCode::Internal, "the gzip worker panicked")
}

fn bad_gzip(e: std::io::Error) -> OpError {
    match over_limit(&e) {
        Some(max) => too_large(max),
        None => OpError::new(ErrorCode::Ifc, format!("not a valid gzip stream: {e}")),
    }
}

fn cut_gzip(e: std::io::Error) -> OpError {
    match over_limit(&e) {
        Some(max) => too_large(max),
        None => OpError::new(ErrorCode::Ifc, format!("gzip stream cut short or damaged: {e}")),
    }
}

impl Loading {
    fn append(&mut self, piece: &[u8]) -> OpResult<()> {
        if let Loading::Empty { size, max } = *self {
            if piece.is_empty() {
                return Ok(());
            }
            // a piece of one byte cannot show the magic: the first byte of a
            // gzip stream is 1f, which never starts an IFC file (it is "ISO-")
            *self = if piece[0] == GZIP_MAGIC[0] {
                Loading::Gzip(Inflater::new(max))
            } else {
                // reserve what was announced (never more than the limit); a
                // size that cannot be reserved is not an error: the bytes are
                // then kept in blocks as they come, like those of unknown size
                let size = max.map_or(size, |m| size.min(usize::try_from(m).unwrap_or(usize::MAX)));
                let mut v = Vec::new();
                if size > 0 && v.try_reserve_exact(size).is_ok() {
                    Loading::Sized(v, Box::default(), max)
                } else {
                    Loading::Plain(Blocks { max, ..Blocks::default() })
                }
            };
        }
        match self {
            Loading::Sized(v, ix, max) => {
                if let Some(m) = max.filter(|&m| (v.len() + piece.len()) as u64 > m) {
                    return Err(too_large(m));
                }
                v.extend_from_slice(piece);
                feed(ix, v, 0, FEED);
                Ok(())
            }
            Loading::Plain(b) => std::io::Write::write_all(b, piece).map_err(|e| match over_limit(&e) {
                Some(max) => too_large(max),
                None => OpError::new(ErrorCode::Internal, format!("writing to memory failed: {e}")),
            }),
            Loading::Gzip(d) => d.append(piece),
            Loading::Empty { .. } => unreachable!(),
        }
    }

    /// The whole file, and its indexer (fed all of it).
    fn finish(self) -> OpResult<(Vec<u8>, Box<Indexer>)> {
        match self {
            Loading::Empty { .. } => Ok((Vec::new(), Box::default())),
            Loading::Sized(v, mut ix, _) => {
                feed(&mut ix, &v, 0, 0);
                Ok((v, ix))
            }
            Loading::Plain(b) => Ok(b.into_vec()),
            Loading::Gzip(d) => d.finish(),
        }
    }
}

/// `open.stream`: `{"size"?: bytes expected (reserves them), "name"?: shown
/// as "path", "max_bytes"?: the largest model to accept (after unpacking gzip)}`.
pub fn open_stream(req: &Json) -> OpResult<Arc<dyn Object>> {
    let size = req.get("size").and_then(Json::as_u64).unwrap_or(0);
    // reserve what was announced, within reason (a wrong size only costs a
    // reallocation, and a size that cannot be reserved is not an error)
    let size = usize::try_from(size.min(1 << 34)).unwrap_or(usize::MAX);
    let name = req.get("name").and_then(Json::as_str).unwrap_or("<stream>").to_string();
    let loading = Loading::Empty { size, max: max_bytes(req)? };
    Ok(Arc::new(StreamModelObj { name, received: Default::default(), loading: std::sync::Mutex::new(Some(loading)), model: std::sync::OnceLock::new(), failed: std::sync::OnceLock::new() }))
}

impl StreamModelObj {
    /// The error that every later call gets once `finish` failed.
    fn load_failed(&self) -> Option<OpError> {
        self.failed.get().map(|e| OpError::new(e.code, format!("loading the model failed: {}; close it and open the data again", e.message)))
    }

    fn model(&self) -> OpResult<&Arc<ModelObj>> {
        if let Some(e) = self.load_failed() {
            return Err(e);
        }
        self.model.get().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "the model is still loading: send its bytes with \"append\", then call \"finish\""))
    }

    fn loading(&self) -> OpResult<std::sync::MutexGuard<'_, Option<Loading>>> {
        let g = self.loading.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(e) = self.load_failed() {
            return Err(e);
        }
        if g.is_none() {
            return Err(OpError::new(ErrorCode::BadRequest, "the model is already loaded (\"finish\" was called)"));
        }
        Ok(g)
    }
}

impl Object for StreamModelObj {
    fn describe(&self) -> Json {
        match self.model.get() {
            Some(m) => m.describe(),
            None => json!({"kind": "model", "path": self.name, "loading": true, "ops": ["append", "finish"]}),
        }
    }

    fn call(&self, op: &str, req: &Json, input: &[u8]) -> OpResult<Out> {
        match op {
            "append" => {
                let mut g = self.loading()?;
                g.as_mut().expect("checked").append(input)?;
                let received = self.received.fetch_add(input.len() as u64, std::sync::atomic::Ordering::Relaxed) + input.len() as u64;
                Ok(Out::json(json!({"bytes": received})))
            }
            "finish" => {
                // the bytes are consumed here: a failure is kept, so later calls
                // say why instead of "still loading" / "already loaded"
                let mut g = self.loading()?;
                let loading = g.take().expect("checked");
                let model = match loading.finish().and_then(|(buf, ix)| ix.finish(buf).map_err(OpError::from)) {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = self.failed.set(e.clone());
                        return Err(e);
                    }
                };
                drop(g);
                let m = Arc::new(ModelObj { path: self.name.clone(), model });
                let desc = m.describe();
                let _ = self.model.set(m);
                Ok(Out::json(desc))
            }
            _ => self.model()?.call(op, req, input),
        }
    }

    fn stream(self: Arc<Self>, op: &str, req: &Json, input: &[u8]) -> OpResult<Records> {
        self.model()?.clone().stream(op, req, input)
    }

    fn ifc_model(&self) -> Option<&Model> {
        self.model.get().map(|m| &m.model)
    }
}

/// One entity as a JSON record: {"id":1,"type":"IFCWALL","args":[...]}.
/// An entity whose arguments do not parse is
/// `{"id","type","args":null,"error":{"code":"ifc","message"}}`, never `"args":[]`.
pub fn entity_json(e: &ifcnext::Entity) -> String {
    match e.args() {
        Ok(a) => ifcnext::common::entity_json(e.id(), e.type_name(), &a),
        Err(err) => json!({"id": e.id(), "type": e.type_name(), "args": null, "error": {"code": ErrorCode::Ifc.as_str(), "message": format!("#{}: {}", e.id(), err.0)}}).to_string(),
    }
}

/// Build an element query from `{"types":[..],"where":[..],"select":[..],"limit":n}`
/// (shared with the CLI `elements` command); a list may also be one
/// comma-separated string (see [`crate::args`]).
pub fn element_query(req: &Json) -> OpResult<Query> {
    let filters = str_list(req, "where")?.unwrap_or_default().iter().map(|f| Filter::parse(f).map_err(|e| OpError::new(ErrorCode::BadRequest, e.0))).collect::<OpResult<Vec<_>>>()?;
    let select = str_list(req, "select")?;
    Ok(Query { types: str_list(req, "types")?.unwrap_or_default(), filters, select, limit: req.get("limit").and_then(Json::as_u64).map(|l| l as usize) })
}

fn ids(req: &Json) -> OpResult<Vec<u64>> {
    let v = req.get("ids").and_then(Json::as_array).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing array argument \"ids\""))?;
    v.iter().map(|x| x.as_u64().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "ids must be integers"))).collect()
}

/// `info`: `{"schema","entities","bytes","duplicates","types":{TYPE: count}}`;
/// `{"top": n}` keeps the n most frequent types (0 or absent: all).
pub fn info(m: &Model, req: &Json) -> Json {
    let counts = m.type_counts();
    let top = req.get("top").and_then(Json::as_u64).map(|t| t as usize).filter(|&t| t > 0).unwrap_or(counts.len());
    let types: serde_json::Map<String, Json> = counts.iter().take(top).map(|(t, n)| (t.to_string(), json!(n))).collect();
    let mut out = json!({
        "schema": m.schema(),
        "entities": m.len(),
        "bytes": m.file_size(),
        "duplicates": m.duplicates.len(),
        "type_count": counts.len(),
        "types": types,
    });
    if let Some(w) = incomplete_warning(m) {
        out["warnings"] = json!([w]);
    }
    out
}

/// The warning for a file without its `END-ISO-10303-21;` trailer (see
/// [`Model::is_complete`]): `info`, `count` and `group` carry it.
fn incomplete_warning(m: &Model) -> Option<String> {
    (!m.is_complete()).then(|| {
        "the file does not end with END-ISO-10303-21;: it may be cut off (still being copied, written or downloaded), so it may hold only part of the model and counts may be short".to_string()
    })
}

/// `units`: `{"fields"?: ["Pset.Prop", ..]}` → `{"project": {"LENGTHUNIT": "mm", ..},
/// "fields": {"Pset.Prop": "mm", ..}}`: the project's units by unit type, and the unit of
/// each property field that has one (as the file states it: on the property, else the
/// project's unit of the value's kind). Fields without a unit are left out.
pub fn units(m: &Model, req: &Json) -> OpResult<Json> {
    let u = ifcnext::units::Units::of(m);
    let fields = str_list(req, "fields")?.unwrap_or_default();
    let project: serde_json::Map<String, Json> = u.all().map(|(k, v)| (k.to_string(), json!(v))).collect();
    let by_field: serde_json::Map<String, Json> = ifcnext::meta::field_units(m, &u, &fields).into_iter().map(|(k, v)| (k, json!(v))).collect();
    Ok(json!({"project": project, "fields": by_field}))
}

/// `tree`: the spatial structure, one root per `IfcProject`: `[{id, type, name,
/// guid, children}]` (aggregated, nested and contained objects, each once).
pub fn tree(m: &Model) -> Json {
    fn node(n: &ifcnext::meta::Node) -> Json {
        json!({"id": n.id, "type": n.ty, "name": n.name, "guid": n.guid, "children": n.children.iter().map(node).collect::<Vec<_>>()})
    }
    Json::Array(ifcnext::meta::spatial_tree(m).iter().map(node).collect())
}

/// One object and its property and quantity sets: a record of `props`.
pub struct ObjectProps {
    pub id: u64,
    pub type_name: String,
    pub guid: Option<String>,
    pub name: Option<String>,
    /// `{"Pset": {"Prop": value}}`, as JSON text.
    pub properties: String,
}

impl ObjectProps {
    /// `args`: the arguments of `e`; `psets`: the `pset_index` of the model.
    pub fn new(m: &Model, psets: &FxMap<u64, Vec<u64>>, e: &Entity, args: &[Value]) -> ObjectProps {
        let text = |i: usize| args.get(i).and_then(|v| v.as_str()).map(|s| s.into_owned());
        ObjectProps {
            id: e.id(),
            type_name: e.type_name().to_string(),
            // IfcRoot.GlobalId and IfcRoot.Name
            guid: text(0),
            name: text(2),
            properties: ifcnext::meta::properties_json(m, psets, e.id()),
        }
    }

    /// `{"id","type","guid","name","properties"}`; a missing GlobalId or name is `null`.
    pub fn to_json(&self) -> String {
        let text = |v: &Option<String>| v.as_deref().map_or_else(|| "null".to_string(), json_str);
        format!(r#"{{"id":{},"type":{},"guid":{},"name":{},"properties":{}}}"#, self.id, json_str(&self.type_name), text(&self.guid), text(&self.name), self.properties)
    }
}

/// Objects `props` answers when no `limit` is given, and at most.
pub const PROPS_DEFAULT_LIMIT: usize = 100;
pub const PROPS_MAX: usize = 1000;

/// `props`: every property and quantity set of objects (type values first,
/// the object's own over them), as `ifcnext props` prints them. The objects:
/// `{"ids":[..]}`, or `{"types"?,"where"?,"limit"?}` (100 by default, at
/// most 1000) → `[{"id","type","guid","name","properties":{"Pset":{"Prop":
/// value}}} or null, ...]` (pre-serialised; null: no such entity).
pub fn props(m: &Model, req: &Json) -> OpResult<String> {
    let too_many = |n: usize| OpError::new(ErrorCode::BadRequest, format!("props answers at most {PROPS_MAX} objects a call ({n} asked): page with ids, or narrow types and where"));
    let wanted: Vec<u64> = if req.get("ids").is_some() {
        ids(req)?
    } else {
        let mut q = element_query(req)?;
        let limit = q.limit.unwrap_or(PROPS_DEFAULT_LIMIT);
        if limit > PROPS_MAX {
            return Err(too_many(limit));
        }
        q.limit = Some(limit);
        q.select = Some(vec!["id".into()]);
        let mut v = Vec::new();
        q.run(m, |r| {
            v.push(r.id);
            true
        })?;
        v
    };
    if wanted.len() > PROPS_MAX {
        return Err(too_many(wanted.len()));
    }
    let idx = ifcnext::meta::pset_index(m);
    let rows: Vec<String> = wanted
        .iter()
        .map(|&id| {
            let Some(e) = m.get(id) else { return "null".to_string() };
            ObjectProps::new(m, &idx, &e, &e.args().unwrap_or_default()).to_json()
        })
        .collect();
    Ok(format!("[{}]", rows.join(",")))
}

/// `fields`: what `select` and `where` may name for the matching objects:
/// `{"types"?,"where"?}` → `{"elements": n, "fields": [built-in fields],
/// "properties": [{"field": "Pset.Prop", "count": objects with it}]}`, the
/// properties by name.
pub fn fields(m: &Model, req: &Json) -> OpResult<Json> {
    let mut q = element_query(req)?;
    q.select = None;
    q.limit = None;
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut n = 0usize;
    q.run(m, |r| {
        n += 1;
        let mut mine: Vec<String> = r.props.iter().map(|(s, p, _)| format!("{s}.{p}")).collect();
        mine.sort_unstable();
        mine.dedup();
        for f in mine {
            *seen.entry(f).or_default() += 1;
        }
        true
    })?;
    let mut props: Vec<(String, usize)> = seen.into_iter().collect();
    props.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()).then_with(|| a.0.cmp(&b.0)));
    Ok(json!({
        "elements": n,
        "fields": query::FIELDS,
        "properties": props.into_iter().map(|(f, c)| json!({"field": f, "count": c})).collect::<Vec<_>>(),
    }))
}

/// `get`: `{"ids":[..]}` → `[record or null, ...]` (pre-serialised).
pub fn get(m: &Model, req: &Json) -> OpResult<String> {
    let recs: Vec<String> = ids(req)?.into_iter().map(|id| m.get(id).map(|e| entity_json(&e)).unwrap_or_else(|| "null".into())).collect();
    Ok(format!("[{}]", recs.join(",")))
}

/// `count`: `{"types"?,"where"?,"limit"?}` → `{"count": n}`. When a filter reads
/// `storey` or `container`, also `"spatial"` and `"warnings"` (see [`spatial_report`]);
/// `"warnings"` also when the file is incomplete (see [`incomplete_warning`]).
pub fn count(m: &Model, req: &Json) -> OpResult<Json> {
    let q = element_query(req)?;
    let mut out = json!({"count": q.count(m)?});
    let mut warnings: Option<Vec<String>> = None;
    if let Some((spatial, w)) = spatial_report(m, &q)? {
        out["spatial"] = spatial;
        warnings = Some(w);
    }
    if let Some(w) = incomplete_warning(m) {
        warnings.get_or_insert_with(Vec::new).insert(0, w);
    }
    if let Some(w) = warnings {
        out["warnings"] = json!(w);
    }
    Ok(out)
}

/// For a query whose filters read `storey` or `container`: `{"fields",
/// "candidates", "unassigned", "duplicate_storeys": [{"name","count"}]}` (the
/// objects that pass the other filters, how many of them have no storey /
/// container, so that no filter on those fields can match them, and storey
/// names several storeys share or none has), with a storey filter also
/// `"host_mismatch": n, "host_mismatches": [{"id","name","storey","host",
/// "host_name","host_storey"}]` (the doors, windows, ... not on the storey of
/// the element whose opening they fill; the first [`HOST_LISTED`]), and
/// plain-language warnings.
fn spatial_report(m: &Model, q: &Query) -> OpResult<Option<(Json, Vec<String>)>> {
    let Some(c) = q.spatial_coverage(m)? else { return Ok(None) };
    let mut w = Vec::new();
    if c.unassigned > 0 {
        let f = c.fields.join(" / ");
        w.push(format!(
            "{} of the {} spaces and elements that pass the other filters have no {f} ({NO_PATH}), so no {f} filter can match them and they are not in this answer; list them with where=[\"!{}?\"]",
            c.unassigned, c.candidates, c.fields[0],
        ));
    }
    w.extend(storey_name_warnings(&c.duplicate_storeys));
    w.extend(host_warnings(&c.host_storeys, true));
    let mut spatial = json!({
        "fields": c.fields,
        "candidates": c.candidates,
        "unassigned": c.unassigned,
        "duplicate_storeys": c.duplicate_storeys.iter().map(|(n, k)| json!({"name": n, "count": k})).collect::<Vec<_>>(),
    });
    if c.fields.iter().any(|f| f == "storey") {
        spatial["host_mismatch"] = json!(c.host_storeys.len());
        spatial["host_mismatches"] = c.host_storeys.iter().take(HOST_LISTED).map(|h| json!({"id": h.id, "name": h.name, "storey": h.storey, "host": h.host, "host_name": h.host_name, "host_storey": h.host_storey})).collect();
    }
    Ok(Some((spatial, w)))
}

/// Host mismatches listed in a reply (all are counted).
const HOST_LISTED: usize = 20;

/// Notes on elements filling an opening of a host on another storey; `listed`:
/// the reply carries them in `spatial.host_mismatches`.
fn host_warnings(hs: &[HostStorey], listed: bool) -> Vec<String> {
    let n = |k: usize| if k == 1 { "1 element".to_string() } else { format!("{k} elements") };
    let see = if listed { "; see spatial.host_mismatches" } else { "; a count with where=[\"storey=...\"] lists them" };
    let name = |id: u64, n: &Option<String>| match n {
        Some(n) => format!("#{id} {n:?}"),
        None => format!("#{id}"),
    };
    let on = |s: &str| if s.is_empty() { "an unnamed storey".to_string() } else { format!("{s:?}") };
    let mut w = Vec::new();
    let other: Vec<&HostStorey> = hs.iter().filter(|h| h.storey.is_some()).collect();
    if let Some(h) = other.first() {
        w.push(format!(
            "{} that {} an opening {} on another storey than the element the opening is in (e.g. {} is on {}, its host {} on {}): the storey in the model may be wrong, so a storey count may be off{see}",
            n(other.len()),
            if other.len() == 1 { "fills" } else { "fill" },
            if other.len() == 1 { "is" } else { "are" }, name(h.id, &h.name), on(h.storey.as_deref().unwrap_or_default()), name(h.host, &h.host_name), on(&h.host_storey),
        ));
    }
    let none: Vec<&HostStorey> = hs.iter().filter(|h| h.storey.is_none()).collect();
    if let Some(h) = none.first() {
        w.push(format!(
            "{} on no storey {} an opening in an element that is on one (e.g. {} in {} on {}): {} probably {} on the host's storey{see}",
            n(none.len()),
            if none.len() == 1 { "fills" } else { "fill" }, name(h.id, &h.name), name(h.host, &h.host_name), on(&h.host_storey),
            if none.len() == 1 { "it" } else { "they" },
            if none.len() == 1 { "belongs" } else { "belong" },
        ));
    }
    w
}

/// Why an object has no storey / container.
const NO_PATH: &str = "no IfcRelContainedInSpatialStructure / IfcRelAggregates / IfcRelNests path to a named one";

/// Notes on storey names several storeys share (or none has).
fn storey_name_warnings(dups: &[(String, usize)]) -> Vec<String> {
    let mut w = Vec::new();
    for (name, n) in dups {
        if name.is_empty() {
            let (s, v) = if *n == 1 { ("storey has", "it") } else { ("storeys have", "them") };
            w.push(format!("{n} {s} no name: elements on {v} have no storey value"));
        } else {
            w.push(format!("{n} storeys are named {name:?}: a storey filter matches them together"));
        }
    }
    w
}

/// `group`: `{"types"?,"where"?,"by":[..],"sum"?:[..]}` →
/// `{"by":[..],"sum":[..],"rows":[{"keys":[..],"count":n,"sums":[..]}]}`. With a
/// `storey` / `container` filter also `"spatial"` (see [`spatial_report`]); with a
/// filter `"warnings"` too, and with a key on those fields `"warnings"` when there
/// is something to say (objects without a storey / container are the rows whose
/// key for it is empty).
pub fn group(m: &Model, req: &Json) -> OpResult<Json> {
    let q = element_query(req)?;
    let (keys, sums) = (str_list(req, "by")?.unwrap_or_default(), str_list(req, "sum")?.unwrap_or_default());
    let groups = query::group(m, &q, &keys, &sums)?;
    let mut out = json!({"by": keys, "sum": sums});
    let mut warnings: Option<Vec<String>> = None;
    if let Some((spatial, w)) = spatial_report(m, &q)? {
        out["spatial"] = spatial;
        warnings = Some(w);
    }
    // grouping by a spatial field: the "" group holds the objects without one
    let mut fields: Vec<String> = Vec::new();
    for k in &keys {
        let k = k.to_ascii_lowercase();
        if (k == "storey" || k == "container") && !fields.contains(&k) {
            fields.push(k);
        }
    }
    if !fields.is_empty() {
        let w = warnings.get_or_insert_with(Vec::new);
        let c = q.coverage(m, fields)?;
        if c.unassigned > 0 {
            let f = c.fields.join(" / ");
            w.push(format!("{} of the {} spaces and elements matched have no {f} ({NO_PATH}): they are in the rows whose {f} key is empty", c.unassigned, c.candidates));
        }
        // a storey filter has already reported the host mismatches, with the list
        let hosts = if out["spatial"].get("host_mismatch").is_some() { Vec::new() } else { host_warnings(&c.host_storeys, false) };
        for n in storey_name_warnings(&c.duplicate_storeys).into_iter().chain(hosts) {
            if !w.contains(&n) {
                w.push(n);
            }
        }
    }
    if let Some(w) = incomplete_warning(m) {
        warnings.get_or_insert_with(Vec::new).insert(0, w);
    }
    out["rows"] = Json::Array(groups.into_iter().map(|(k, n, s)| json!({"keys": k, "count": n, "sums": s})).collect());
    // a spatial filter always reports (an empty list says the data was checked);
    // a spatial key only when there is something to say
    if let Some(w) = warnings.filter(|w| out.get("spatial").is_some() || !w.is_empty()) {
        out["warnings"] = json!(w);
    }
    Ok(out)
}

/// `elements` as one JSON array (for hosts that cannot stream records, such as
/// the browser): `{"types"?,"where"?,"select"?,"limit"?}` → `[record, ..]`.
pub fn elements_array(m: &Model, req: &Json) -> OpResult<String> {
    let q = element_query(req)?;
    let sel = q.select.clone();
    let mut out = String::from("[");
    q.run(m, |r| {
        if out.len() > 1 {
            out.push(',');
        }
        out.push_str(&r.to_json(sel.as_deref()));
        true
    })?;
    out.push(']');
    Ok(out)
}

impl Object for ModelObj {
    fn describe(&self) -> Json {
        json!({"kind": "model", "path": self.path, "schema": self.model.schema(), "entities": self.model.len()})
    }

    fn ifc_model(&self) -> Option<&Model> {
        Some(&self.model)
    }

    fn call(&self, op: &str, req: &Json, _input: &[u8]) -> OpResult<Out> {
        let m = &self.model;
        match op {
            "info" => Ok(Out::json(info(m, req))),
            "get" => Ok(Out::raw(get(m, req)?)),
            "count" => Ok(Out::json(count(m, req)?)),
            "group" => Ok(Out::json(group(m, req)?)),
            "tree" => Ok(Out::json(tree(m))),
            "props" => Ok(Out::raw(props(m, req)?)),
            "fields" => Ok(Out::json(fields(m, req)?)),
            "units" => Ok(Out::json(units(m, req)?)),
            "clash" => {
                let name = req.get("name").and_then(Json::as_str).map(str::to_string).unwrap_or_else(|| crate::ops::clash::model_name(&self.path));
                crate::ops::clash::run(&[(name.as_str(), m)], req).map(Out::json)
            }
            "convert" => crate::ops::convert::run(m, &self.path, req),
            "validate" => crate::ops::validate::run(m, req).map(Out::json),
            "evaluate" => crate::ops::validate::evaluate(m, req).map(Out::json),
            _ => Err(unknown(op)),
        }
    }

    fn stream(self: Arc<Self>, op: &str, req: &Json, _input: &[u8]) -> OpResult<Records> {
        match op {
            "entities" => {
                let ty = req.get("type").and_then(Json::as_str).map(str::to_string);
                let ids: Vec<u64> = match &ty {
                    Some(t) => self.model.by_type(t).map(|e| e.id()).collect(),
                    None => self.model.iter().map(|e| e.id()).collect(),
                };
                let me = self.clone();
                Ok(Box::new(ids.into_iter().filter_map(move |id| me.model.get(id).map(|e| Ok(Out::raw(entity_json(&e)))))))
            }
            "elements" => {
                let q = element_query(req)?;
                let me = self.clone();
                worker_records("elements", move |emit| {
                    let sel = q.select.clone();
                    q.run(&me.model, |r| emit(Out::raw(r.to_json(sel.as_deref()))))?;
                    Ok(())
                })
            }
            _ => Err(unknown(op)),
        }
    }
}

/// Records produced by `produce` on a worker thread, in bounded batches:
/// `emit` queues one and says whether the reader still wants more. An error
/// `produce` returns, or a panic in it, ends the records with an error record,
/// never with a plain end (which a reader would take for the whole result).
fn worker_records(op: &'static str, produce: impl FnOnce(&mut dyn FnMut(Out) -> bool) -> OpResult<()> + Send + 'static) -> OpResult<Records> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<OpResult<Out>>(ELEMENTS_QUEUE);
    let work = move || {
        // what is logged on the worker is logged as part of the operation
        let _scope = crate::log::OpScope::enter(op);
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| produce(&mut |o| tx.send(Ok(o)).is_ok())));
        let err = match run {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e,
            Err(p) => {
                let msg = crate::panic_message(p.as_ref());
                crate::log::panicked(&format!("the {op} worker"), &msg);
                OpError::new(ErrorCode::Panic, format!("{op} failed: {msg}"))
            }
        };
        let _ = tx.send(Err(err));
    };
    std::thread::Builder::new().name(format!("ifcnext-{op}")).spawn(work).map_err(|e| OpError::new(ErrorCode::Internal, format!("cannot start a thread for {op}: {e}")))?;
    Ok(Box::new(rx.into_iter()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that packs well (as real ones do).
    fn sample() -> Vec<u8> {
        let mut s = String::from("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n");
        for i in 1..5000 {
            s.push_str(&format!("#{i}=IFCCARTESIANPOINT((0.,0.,{i}.));\n"));
        }
        s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        s.into_bytes()
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    /// Send `bytes` to an `open.stream` object made from `req`, in pieces of
    /// `piece`; the first error, or the description `finish` returns.
    fn streamed(req: Json, bytes: &[u8], piece: usize) -> OpResult<Json> {
        let o = open_stream(&req)?;
        for p in bytes.chunks(piece) {
            o.call("append", &json!({}), p)?;
        }
        Ok(serde_json::from_slice(&o.call("finish", &json!({}), &[])?.json).unwrap())
    }

    #[test]
    fn units_of_the_project_and_of_fields() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");
        let m = Model::from_bytes(std::fs::read(path).unwrap()).unwrap();
        let fields = ["Qto_WallBaseQuantities.Length", "qto_wallbasequantities.length", "Pset_WallCommon.FireRating", "Nope.X", "name"];
        let u = units(&m, &json!({"fields": fields})).unwrap();
        assert_eq!(u["project"]["LENGTHUNIT"], "mm", "{u}");
        assert_eq!(u["fields"], json!({"Qto_WallBaseQuantities.Length": "mm", "qto_wallbasequantities.length": "mm"}), "{u}");
        assert_eq!(units(&m, &json!({})).unwrap()["fields"], json!({}));
        assert!(units(&m, &json!({"fields": 5})).is_err());
    }

    #[test]
    fn props_and_fields() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");
        let m = Model::from_bytes(std::fs::read(path).unwrap()).unwrap();
        let by_id: Json = serde_json::from_str(&props(&m, &json!({"ids": [100, 999_999]})).unwrap()).unwrap();
        assert_eq!((&by_id[0]["id"], &by_id[0]["type"], &by_id[1]), (&json!(100), &json!("IFCWALL"), &Json::Null), "{by_id}");
        assert!(by_id[0]["properties"].as_object().is_some_and(|o| !o.is_empty()), "{by_id}");
        let by_type: Json = serde_json::from_str(&props(&m, &json!({"types": "IfcWall"})).unwrap()).unwrap();
        assert_eq!(by_type, Json::Array(vec![by_id[0].clone()]));
        assert!(props(&m, &json!({"limit": 5000})).is_err() && props(&m, &json!({"ids": (0..1001).collect::<Vec<u64>>()})).is_err());
        let f = fields(&m, &json!({"types": "IfcWall"})).unwrap();
        assert_eq!(f["elements"], json!(1));
        assert!(f["fields"].as_array().unwrap().contains(&json!("storey")));
        let names: Vec<&str> = f["properties"].as_array().unwrap().iter().map(|p| p["field"].as_str().unwrap()).collect();
        assert!(names.contains(&"Qto_WallBaseQuantities.Length"), "{names:?}");
        assert!(f["properties"].as_array().unwrap().iter().all(|p| p["count"] == json!(1)));
    }

    /// `Node::to_json` (the library, which has no JSON dependency) and `tree` write the same.
    #[test]
    fn tree_agrees_with_the_library() {
        let m = Model::open(concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc")).unwrap();
        let library: Vec<Json> = m.tree().iter().map(|n| serde_json::from_str(&n.to_json()).unwrap()).collect();
        assert!(!library.is_empty());
        assert_eq!(tree(&m), Json::Array(library));
    }

    #[test]
    fn tree_is_the_spatial_structure() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");
        let m = Model::from_bytes(std::fs::read(path).unwrap()).unwrap();
        let t = tree(&m);
        let roots = t.as_array().unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0]["type"], "IFCPROJECT");
        // every node has the same fields, and the walls sit somewhere below the project
        fn walk<'a>(n: &'a Json, out: &mut Vec<&'a Json>) {
            for k in ["id", "type", "name", "guid", "children"] {
                assert!(n.get(k).is_some(), "{k} missing in {n}");
            }
            out.push(n);
            n["children"].as_array().unwrap().iter().for_each(|c| walk(c, out));
        }
        let mut all = Vec::new();
        walk(&roots[0], &mut all);
        assert!(all.iter().any(|n| n["type"].as_str().unwrap().starts_with("IFCWALL")), "{t}");
    }

    #[test]
    fn max_bytes_caps_the_model_plain_or_unpacked() {
        let data = sample();
        let n = data.len() as u64;
        let packed = gzip(&data);
        assert!((packed.len() as u64) < n / 2);
        for bytes in [&data, &packed] {
            for piece in [7, 4096, usize::MAX] {
                for size in [None, Some(n), Some(1u64 << 40)] {
                    let req = |max: Json| {
                        let mut r = json!({"max_bytes": max});
                        if let Some(s) = size {
                            r["size"] = json!(s);
                        }
                        r
                    };
                    // the exact size, no limit, and 0 (no limit) are accepted
                    for max in [json!(n), json!(null), json!(0)] {
                        let d = streamed(req(max.clone()), bytes, piece).unwrap_or_else(|e| panic!("max {max}: {e}"));
                        assert!(d["entities"].as_u64().unwrap() > 0);
                    }
                    // one byte less is refused, even when the compressed data is far smaller
                    let e = streamed(req(json!(n - 1)), bytes, piece).unwrap_err();
                    assert_eq!(e.code, ErrorCode::TooLarge, "{e}");
                    assert!(e.message.contains(&format!("{}", n - 1)), "{e}");
                }
            }
            let e = read_model_max(bytes.as_slice(), Some(100)).err().unwrap();
            assert_eq!(e.code, ErrorCode::TooLarge, "{e}");
            assert!(read_model_max(bytes.as_slice(), Some(n)).is_ok());
        }
        for bad in [json!(-1), json!("10"), json!(1.5)] {
            assert_eq!(open_stream(&json!({"max_bytes": bad})).err().unwrap().code, ErrorCode::BadRequest);
        }
    }

    #[test]
    fn max_bytes_in_open_counts_the_file_or_the_unpacked_data() {
        let dir = std::env::temp_dir().join(format!("ifcnext_ops_max_bytes_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let data = sample();
        let n = data.len() as u64;
        let (plain, packed) = (dir.join("m.ifc"), dir.join("m.ifc.gz"));
        std::fs::write(&plain, &data).unwrap();
        std::fs::write(&packed, gzip(&data)).unwrap();
        for p in [&plain, &packed] {
            let path = p.to_string_lossy();
            assert!(open(&json!({"path": path})).is_ok());
            assert!(open(&json!({"path": path, "max_bytes": n})).is_ok());
            let e = open(&json!({"path": path, "max_bytes": n - 1})).err().unwrap();
            assert_eq!(e.code, ErrorCode::TooLarge, "{e}");
            assert!(e.message.starts_with(path.as_ref()), "{e}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_huge_announced_size_is_not_reserved_up_front() {
        // more than any machine can reserve: kept in blocks instead of aborting
        for size in [u64::MAX, 1 << 34, (1 << 34) + 1] {
            let d = streamed(json!({"size": size}), &sample(), 4096).unwrap();
            assert!(d["entities"].as_u64().unwrap() > 0);
        }
    }

    #[test]
    fn a_panic_in_a_stream_worker_is_an_error_record() {
        let recs: Vec<OpResult<Out>> = worker_records("test", |emit| {
            assert!(emit(Out::raw("1".into())));
            panic!("boom");
        })
        .unwrap()
        .collect();
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].as_ref().unwrap().json, b"1");
        let e = recs[1].as_ref().err().unwrap();
        assert_eq!(e.code, ErrorCode::Panic);
        assert!(e.message.contains("boom"), "{e}");
        // an error is a record too; a plain end is only a full result
        let recs: Vec<_> = worker_records("test", |_| Err(OpError::new(ErrorCode::Ifc, "bad"))).unwrap().collect();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].as_ref().err().unwrap().code, ErrorCode::Ifc);
        assert_eq!(worker_records("test", |_| Ok(())).unwrap().count(), 0);
    }

    /// Doors on "Level 3": two contained there (in two storeys sharing the
    /// name), one only filling an opening of a wall on it, one on an unnamed
    /// storey. D2 and D4 also fill openings in that wall, which is on the
    /// first "Level 3".
    fn doors() -> Model {
        let data = "\
#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,$);
#2=IFCBUILDINGSTOREY('1aS3BCk291UvhgP2a6eflL',$,'Level 3',$,$,$,$,$,.ELEMENT.,6000.);
#3=IFCBUILDINGSTOREY('2aS3BCk291UvhgP2a6eflL',$,'level 3',$,$,$,$,$,.ELEMENT.,6000.);
#4=IFCBUILDINGSTOREY('3aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$,.ELEMENT.,9000.);
#5=IFCRELAGGREGATES('4aS3BCk291UvhgP2a6eflL',$,$,$,#1,(#2,#3,#4));
#10=IFCDOOR('5aS3BCk291UvhgP2a6eflL',$,'D1',$,$,$,$,$,2100.,900.,$,$,$);
#11=IFCDOOR('6aS3BCk291UvhgP2a6eflL',$,'D2',$,$,$,$,$,2100.,900.,$,$,$);
#12=IFCDOOR('7aS3BCk291UvhgP2a6eflL',$,'D3',$,$,$,$,$,2100.,900.,$,$,$);
#13=IFCDOOR('8aS3BCk291UvhgP2a6eflL',$,'D4',$,$,$,$,$,2100.,900.,$,$,$);
#20=IFCWALL('9aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);
#21=IFCOPENINGELEMENT('AaS3BCk291UvhgP2a6eflL',$,'O1',$,$,$,$,$,$);
#22=IFCRELVOIDSELEMENT('BaS3BCk291UvhgP2a6eflL',$,$,$,#20,#21);
#23=IFCRELFILLSELEMENT('CaS3BCk291UvhgP2a6eflL',$,$,$,#21,#12);
#24=IFCOPENINGELEMENT('GaS3BCk291UvhgP2a6eflL',$,'O2',$,$,$,$,$,$);
#25=IFCRELVOIDSELEMENT('HaS3BCk291UvhgP2a6eflL',$,$,$,#20,#24);
#26=IFCRELFILLSELEMENT('IaS3BCk291UvhgP2a6eflL',$,$,$,#24,#13);
#27=IFCOPENINGELEMENT('JaS3BCk291UvhgP2a6eflL',$,'O3',$,$,$,$,$,$);
#28=IFCRELVOIDSELEMENT('KaS3BCk291UvhgP2a6eflL',$,$,$,#20,#27);
#29=IFCRELFILLSELEMENT('LaS3BCk291UvhgP2a6eflL',$,$,$,#27,#11);
#30=IFCRELCONTAINEDINSPATIALSTRUCTURE('DaS3BCk291UvhgP2a6eflL',$,$,$,(#10,#20),#2);
#31=IFCRELCONTAINEDINSPATIALSTRUCTURE('EaS3BCk291UvhgP2a6eflL',$,$,$,(#11),#3);
#32=IFCRELCONTAINEDINSPATIALSTRUCTURE('FaS3BCk291UvhgP2a6eflL',$,$,$,(#13),#4);
";
        let f = format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
        Model::from_bytes(f.into_bytes()).unwrap()
    }

    #[test]
    fn storey_counts_report_what_they_cannot_see() {
        let m = doors();
        let r = count(&m, &json!({"types": ["IfcDoor"], "where": ["storey=Level 3"]})).unwrap();
        assert_eq!(r["count"], 2, "{r}");
        assert_eq!(
            r["spatial"],
            json!({
                "fields": ["storey"], "candidates": 4, "unassigned": 2,
                "duplicate_storeys": [{"name": "", "count": 1}, {"name": "Level 3", "count": 2}],
                // storeys compare as objects: "level 3" is not the wall's "Level 3"
                "host_mismatch": 3,
                "host_mismatches": [
                    {"id": 11, "name": "D2", "storey": "level 3", "host": 20, "host_name": "W1", "host_storey": "Level 3"},
                    {"id": 12, "name": "D3", "storey": null, "host": 20, "host_name": "W1", "host_storey": "Level 3"},
                    {"id": 13, "name": "D4", "storey": "", "host": 20, "host_name": "W1", "host_storey": "Level 3"},
                ],
            })
        );
        let w: Vec<&str> = r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
        assert_eq!(w.len(), 5, "{w:?}");
        assert!(w[0].starts_with("2 of the 4 spaces and elements that pass the other filters have no storey"), "{w:?}");
        assert!(w[1].contains("1 storey has no name"), "{w:?}");
        assert!(w[2].contains("2 storeys are named \"Level 3\""), "{w:?}");
        assert!(w[3].starts_with("2 elements that fill an opening are on another storey than the element the opening is in (e.g. #11 \"D2\" is on \"level 3\", its host #20 \"W1\" on \"Level 3\")"), "{w:?}");
        assert!(w[3].ends_with("see spatial.host_mismatches"), "{w:?}");
        assert!(w[4].starts_with("1 element on no storey fills an opening in an element that is on one (e.g. #12 \"D3\" in #20 \"W1\" on \"Level 3\"): it probably belongs"), "{w:?}");
        // the wall is on the storey: no warning about it, but the storey names still
        let r = count(&m, &json!({"types": ["IfcWall"], "where": ["storey=Level 3"]})).unwrap();
        assert_eq!((&r["count"], &r["spatial"]["unassigned"], r["warnings"].as_array().unwrap().len()), (&json!(1), &json!(0), 2));
        // no spatial filter: the reply is unchanged
        assert_eq!(count(&m, &json!({"types": ["IfcDoor"]})).unwrap(), json!({"count": 4}));
        assert_eq!(count(&m, &json!({"types": ["IfcDoor"], "where": ["name=D1"]})).unwrap(), json!({"count": 1}));
        // no types: the project, storeys and the opening are not "unassigned"
        assert_eq!(count(&m, &json!({"where": ["storey=Level 3"]})).unwrap()["spatial"]["candidates"], 5);
        // container filters do not mention storey names (D4's container is the unnamed storey)
        let r = count(&m, &json!({"types": ["IfcDoor"], "where": ["container~level"]})).unwrap();
        assert_eq!((&r["spatial"]["unassigned"], r["warnings"].as_array().unwrap().len()), (&json!(2), 1), "{r}");
    }

    #[test]
    fn storey_groups_report_what_they_cannot_see() {
        let m = doors();
        let r = group(&m, &json!({"types": ["IfcDoor"], "by": ["storey"]})).unwrap();
        let empty = r["rows"].as_array().unwrap().iter().find(|g| g["keys"] == json!([""])).unwrap();
        assert_eq!(empty["count"], 2);
        assert!(r.get("spatial").is_none(), "{r}");
        let w = r["warnings"].as_array().unwrap();
        assert_eq!(w.len(), 5, "{w:?}");
        assert!(w[0].as_str().unwrap().starts_with("2 of the 4 spaces and elements matched have no storey"), "{w:?}");
        // no spatial.host_mismatches here: the warning says how to get them
        assert!(w[3].as_str().unwrap().ends_with("a count with where=[\"storey=...\"] lists them"), "{w:?}");
        // with a storey filter too: one report, no repeated storey names or hosts
        // (and no empty-key row: the filter leaves only storeys named "Level 3")
        let r = group(&m, &json!({"types": ["IfcDoor"], "where": ["storey=Level 3"], "by": ["storey"]})).unwrap();
        assert_eq!((&r["spatial"]["unassigned"], &r["spatial"]["host_mismatch"]), (&json!(2), &json!(3)));
        assert_eq!(r["warnings"].as_array().unwrap().len(), 5, "{r}");
        // nothing to say: no warnings key
        let r = group(&m, &json!({"types": ["IfcWall"], "by": ["type"]})).unwrap();
        assert!(r.get("warnings").is_none(), "{r}");
    }

    #[test]
    fn cut_off_files_are_reported() {
        let full = String::from_utf8(doors().bytes().to_vec()).unwrap();
        // cut after a whole statement: it still opens, with fewer doors
        let cut = &full[..full.find("#12=").unwrap()];
        let m = Model::from_bytes(cut.as_bytes().to_vec()).unwrap();
        assert!(!m.is_complete());
        let r = count(&m, &json!({"types": ["IfcDoor"]})).unwrap();
        assert_eq!(r["count"], 2);
        assert!(r["warnings"][0].as_str().unwrap().contains("may be cut off"), "{r}");
        assert!(info(&m, &json!({}))["warnings"][0].as_str().unwrap().contains("may be cut off"));
        let g = group(&m, &json!({"types": ["IfcDoor"], "by": ["type"]})).unwrap();
        assert_eq!(g["warnings"].as_array().unwrap().len(), 1, "{g}");
        // the whole file, also with whitespace, a comment or padding after the trailer
        for tail in ["", "\n\n", "\n/* end */\n", "\0\0"] {
            let m = Model::from_bytes(format!("{full}{tail}").into_bytes()).unwrap();
            assert!(m.is_complete(), "{tail:?}");
            assert!(info(&m, &json!({})).get("warnings").is_none());
        }
        assert_eq!(count(&doors(), &json!({"types": ["IfcDoor"]})).unwrap(), json!({"count": 4}));
    }
}
