//! `open.stream`: a model from bytes sent in pieces, unpacked and indexed as they arrive.

use super::open::{max_bytes, too_large, GZIP_MAGIC};
use super::zipped::{model_in_zip, not_read, ZIP_MAGIC};
use super::ModelObj;
use crate::{ErrorCode, Object, OpError, OpResult, Out, Records};
use ifcnext::{Indexer, Model};
use serde_json::{json, Value as Json};
use std::sync::Arc;

/// A model read from bytes sent in pieces (`open.stream`): from memory, a
/// network stream, object storage (S3, Azure Blob, ...) or anything else, with
/// no file on disk. `append` adds a piece, `finish` indexes the whole and turns
/// the object into a model; every model operation works after that. Only one
/// piece at a time needs to be in the caller's memory. Gzip data (magic bytes
/// 1f 8b) is unpacked as it arrives, a zip archive (`.ifczip`) at the end. The bytes are indexed as they arrive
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

pub(super) enum Loading {
    /// Nothing yet: the first bytes tell whether the data is packed. `size`:
    /// bytes announced; `max`: the largest model to accept.
    Empty { size: usize, max: Option<u64> },
    /// Plain data of a known size: straight into one buffer (at most the
    /// third field's bytes).
    Sized(Vec<u8>, Box<Indexer>, Option<u64>),
    /// Plain data of unknown size.
    Plain(Blocks),
    Gzip(Inflater),
    /// A zip archive, as it is (at most the second field's bytes): unpacked in the end.
    Zip(Vec<u8>, Option<u64>),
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

/// Bytes of unknown total size, kept in blocks and joined once at the end: a
/// growing buffer would copy everything again at each doubling (a gigabyte
/// arrived in pieces took 3.1 s instead of 1.9 s).
#[derive(Default)]
pub(super) struct Blocks {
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
pub(super) enum Inflater {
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
    pub(super) fn append(&mut self, piece: &[u8]) -> OpResult<()> {
        if let Loading::Empty { size, max } = *self {
            if piece.is_empty() {
                return Ok(());
            }
            // a piece of one byte cannot show the magic: the first byte of a
            // gzip stream is 1f and of a zip archive P, which never start an
            // IFC file (it is "ISO-")
            *self = if piece[0] == GZIP_MAGIC[0] {
                Loading::Gzip(Inflater::new(max))
            } else if piece[0] == ZIP_MAGIC[0] {
                Loading::Zip(Vec::new(), max)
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
            Loading::Zip(v, max) => {
                if let Some(m) = max.filter(|&m| (v.len() + piece.len()) as u64 > m) {
                    return Err(too_large(m));
                }
                v.extend_from_slice(piece);
                Ok(())
            }
            Loading::Empty { .. } => unreachable!(),
        }
    }

    /// The model of all the pieces.
    pub(super) fn model(self) -> OpResult<Model> {
        let not_read = if let Loading::Zip(v, _) = &self { not_read(v) } else { None };
        let (buf, ix) = self.finish()?;
        let mut m = ix.finish(buf)?;
        m.not_read = not_read;
        Ok(m)
    }

    /// The whole file, and its indexer (fed all of it).
    pub(super) fn finish(self) -> OpResult<(Vec<u8>, Box<Indexer>)> {
        match self {
            Loading::Empty { .. } => Ok((Vec::new(), Box::default())),
            Loading::Sized(v, mut ix, _) => {
                feed(&mut ix, &v, 0, 0);
                Ok((v, ix))
            }
            Loading::Plain(b) => Ok(b.into_vec()),
            Loading::Gzip(d) => d.finish(),
            // not an archive after all: the reader says what it is not
            Loading::Zip(v, _) if !v.starts_with(&ZIP_MAGIC) => {
                let mut ix = Box::<Indexer>::default();
                feed(&mut ix, &v, 0, 0);
                Ok((v, ix))
            }
            Loading::Zip(v, max) => {
                let mut b = Blocks { max, ..Blocks::default() };
                let unpacked = model_in_zip(&v[..]).and_then(|mut r| std::io::copy(&mut r, &mut b));
                match unpacked {
                    Ok(_) => Ok(b.into_vec()),
                    Err(e) => Err(over_limit(&e).map_or_else(|| OpError::new(ErrorCode::Ifc, e.to_string()), too_large)),
                }
            }
        }
    }
}

/// `open.stream`: `{"size"?: bytes expected (reserves them), "name"?: shown
/// as "path", "max_bytes"?: the largest model to accept (after unpacking)}`.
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
                let model = match loading.model() {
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

#[cfg(test)]
pub(super) mod tests {
    use super::super::open::read_model_max;
    use super::*;

    /// A file that packs well (as real ones do).
    pub(in crate::ops::model) fn sample() -> Vec<u8> {
        let mut s = String::from("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n");
        for i in 1..5000 {
            s.push_str(&format!("#{i}=IFCCARTESIANPOINT((0.,0.,{i}.));\n"));
        }
        s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        s.into_bytes()
    }

    pub(in crate::ops::model) fn gzip(data: &[u8]) -> Vec<u8> {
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
    fn a_huge_announced_size_is_not_reserved_up_front() {
        // more than any machine can reserve: kept in blocks instead of aborting
        for size in [u64::MAX, 1 << 34, (1 << 34) + 1] {
            let d = streamed(json!({"size": size}), &sample(), 4096).unwrap();
            assert!(d["entities"].as_u64().unwrap() > 0);
        }
    }
}
