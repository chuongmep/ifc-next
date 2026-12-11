//! Model objects (`open`): read-only queries over an IFC file.

use super::{arg_str, unknown};
use crate::args::str_list;
use crate::{ErrorCode, Object, OpError, OpResult, Out, Records};
use ifcnext::query::{self, Filter, Query};
use ifcnext::{Indexer, Model};
use serde_json::{json, Value as Json};
use std::sync::Arc;

pub const OPS: &[&str] = &["info", "get", "count", "group", "entities (stream)", "elements (stream)"];

/// Element records queued ahead of a slow reader of an `elements` stream.
const ELEMENTS_QUEUE: usize = 4096;

pub struct ModelObj {
    pub path: String,
    pub model: Model,
}

pub fn open(req: &Json) -> OpResult<Arc<dyn Object>> {
    let path = arg_str(req, "path")?.to_string();
    let model = if is_gzip_file(&path) {
        // a gzip file (`.ifc.gz`) is unpacked into memory: it cannot be mapped
        let f = std::fs::File::open(&path).map_err(|e| OpError::io(format!("{path}: {e}"), &e))?;
        read_model(f).map_err(|e| OpError { message: format!("{path}: {}", e.message), ..e })?
    } else {
        Model::open(&path)?
    };
    Ok(Arc::new(ModelObj { path, model }))
}

const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

/// Read a whole model from `r` (a pipe, a socket, a download, ...): plain or
/// gzip (told by its first bytes), held in memory once.
pub fn read_model(mut r: impl std::io::Read) -> OpResult<Model> {
    let mut l = Loading::Empty(0);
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
}

enum Loading {
    /// Nothing yet: the first bytes tell whether the data is gzip.
    Empty(usize),
    /// Plain data of a known size: straight into one buffer.
    Sized(Vec<u8>, Box<Indexer>),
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
    fn new() -> Inflater {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(INFLATE_QUEUE);
        let work = move || -> std::io::Result<Blocks> {
            use std::io::Write;
            let mut d = flate2::write::MultiGzDecoder::new(Blocks::default());
            for piece in rx {
                d.write_all(&piece)?;
            }
            d.finish()
        };
        match std::thread::Builder::new().name("ifcnext-inflate".into()).spawn(work) {
            Ok(worker) => Inflater::Thread { tx: Some(tx), worker: Some(worker) },
            Err(_) => Inflater::Inline(Box::new(flate2::write::MultiGzDecoder::new(Blocks::default()))),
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
                    Some(Err(_)) => Err(OpError::new(ErrorCode::Internal, "the gzip worker panicked")),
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
                    Some(Err(_)) => Err(OpError::new(ErrorCode::Internal, "the gzip worker panicked")),
                    None => Err(OpError::new(ErrorCode::Ifc, "not a valid gzip stream")),
                }
            }
        }
    }
}

fn bad_gzip(e: std::io::Error) -> OpError {
    OpError::new(ErrorCode::Ifc, format!("not a valid gzip stream: {e}"))
}

fn cut_gzip(e: std::io::Error) -> OpError {
    OpError::new(ErrorCode::Ifc, format!("gzip stream cut short or damaged: {e}"))
}

impl Loading {
    fn append(&mut self, piece: &[u8]) -> OpResult<()> {
        if let Loading::Empty(size) = *self {
            if piece.is_empty() {
                return Ok(());
            }
            // a piece of one byte cannot show the magic: the first byte of a
            // gzip stream is 1f, which never starts an IFC file (it is "ISO-")
            *self = if piece[0] == GZIP_MAGIC[0] {
                Loading::Gzip(Inflater::new())
            } else if size > 0 {
                Loading::Sized(Vec::with_capacity(size), Box::default())
            } else {
                Loading::Plain(Blocks::default())
            };
        }
        match self {
            Loading::Sized(v, ix) => {
                v.extend_from_slice(piece);
                feed(ix, v, 0, FEED);
                Ok(())
            }
            Loading::Plain(b) => {
                std::io::Write::write_all(b, piece).expect("writing to memory");
                Ok(())
            }
            Loading::Gzip(d) => d.append(piece),
            Loading::Empty(_) => unreachable!(),
        }
    }

    /// The whole file, and its indexer (fed all of it).
    fn finish(self) -> OpResult<(Vec<u8>, Box<Indexer>)> {
        match self {
            Loading::Empty(_) => Ok((Vec::new(), Box::default())),
            Loading::Sized(v, mut ix) => {
                feed(&mut ix, &v, 0, 0);
                Ok((v, ix))
            }
            Loading::Plain(b) => Ok(b.into_vec()),
            Loading::Gzip(d) => d.finish(),
        }
    }
}

/// `open.stream`: `{"size"?: bytes expected (reserves them), "name"?: shown as "path"}`.
pub fn open_stream(req: &Json) -> OpResult<Arc<dyn Object>> {
    let size = req.get("size").and_then(Json::as_u64).unwrap_or(0);
    // reserve what was announced, within reason (a wrong size only costs a reallocation)
    let size = size.min(1 << 34) as usize;
    let name = req.get("name").and_then(Json::as_str).unwrap_or("<stream>").to_string();
    Ok(Arc::new(StreamModelObj { name, received: Default::default(), loading: std::sync::Mutex::new(Some(Loading::Empty(size))), model: std::sync::OnceLock::new() }))
}

impl StreamModelObj {
    fn model(&self) -> OpResult<&Arc<ModelObj>> {
        self.model.get().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "the model is still loading: send its bytes with \"append\", then call \"finish\""))
    }

    fn loading(&self) -> OpResult<std::sync::MutexGuard<'_, Option<Loading>>> {
        let g = self.loading.lock().unwrap_or_else(|p| p.into_inner());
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
                let (buf, ix) = self.loading()?.take().expect("checked").finish()?;
                let model = ix.finish(buf)?;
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
    json!({
        "schema": m.schema(),
        "entities": m.len(),
        "bytes": m.file_size(),
        "duplicates": m.duplicates.len(),
        "type_count": counts.len(),
        "types": types,
    })
}

/// `get`: `{"ids":[..]}` → `[record or null, ...]` (pre-serialised).
pub fn get(m: &Model, req: &Json) -> OpResult<String> {
    let recs: Vec<String> = ids(req)?.into_iter().map(|id| m.get(id).map(|e| entity_json(&e)).unwrap_or_else(|| "null".into())).collect();
    Ok(format!("[{}]", recs.join(",")))
}

/// `count`: `{"types"?,"where"?,"limit"?}` → `{"count": n}`.
pub fn count(m: &Model, req: &Json) -> OpResult<Json> {
    Ok(json!({"count": element_query(req)?.count(m)?}))
}

/// `group`: `{"types"?,"where"?,"by":[..],"sum"?:[..]}` →
/// `{"by":[..],"sum":[..],"rows":[{"keys":[..],"count":n,"sums":[..]}]}`.
pub fn group(m: &Model, req: &Json) -> OpResult<Json> {
    let q = element_query(req)?;
    let (keys, sums) = (str_list(req, "by")?.unwrap_or_default(), str_list(req, "sum")?.unwrap_or_default());
    let rows: Vec<Json> = query::group(m, &q, &keys, &sums)?.into_iter().map(|(k, n, s)| json!({"keys": k, "count": n, "sums": s})).collect();
    Ok(json!({"by": keys, "sum": sums, "rows": rows}))
}

impl Object for ModelObj {
    fn describe(&self) -> Json {
        json!({"kind": "model", "path": self.path, "schema": self.model.schema(), "entities": self.model.len()})
    }

    fn call(&self, op: &str, req: &Json, _input: &[u8]) -> OpResult<Out> {
        let m = &self.model;
        match op {
            "info" => Ok(Out::json(info(m, req))),
            "get" => Ok(Out::raw(get(m, req)?)),
            "count" => Ok(Out::json(count(m, req)?)),
            "group" => Ok(Out::json(group(m, req)?)),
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
                // records are produced in bounded batches on a worker thread
                let q = element_query(req)?;
                let (tx, rx) = std::sync::mpsc::sync_channel::<OpResult<Out>>(ELEMENTS_QUEUE);
                let me = self.clone();
                std::thread::spawn(move || {
                    let sel = q.select.clone();
                    if let Err(e) = q.run(&me.model, |r| tx.send(Ok(Out::raw(r.to_json(sel.as_deref())))).is_ok()) {
                        let _ = tx.send(Err(e.into()));
                    }
                });
                Ok(Box::new(rx.into_iter()))
            }
            _ => Err(unknown(op)),
        }
    }
}
