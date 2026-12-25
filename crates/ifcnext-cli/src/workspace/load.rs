//! Reading a model for the cache: mapped, unpacked to disk, or held in memory.

use ifcnext_ops::{ops, ErrorCode, Object, OpError, OpResult};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Memory an open model takes per entity, for its index (measured: 3.4
/// million entities, 50 MB); a model read into memory adds its bytes.
const INDEX_BYTES_PER_ENTITY: u64 = 16;

/// Where a model's bytes come from (see [`load_model`]).
pub(super) enum Source<'a> {
    /// A file under a local root: mapped, or unpacked into memory (`.ifc.gz`).
    File { path: &'a Path, use_index: bool },
    /// The body of a remote object; `rel` is its client path.
    Stream { rel: String, body: Box<dyn Read + Send> },
}

#[derive(Default)]
pub(super) struct Loader {
    /// The largest model unpacked or read from a remote root (into memory,
    /// or onto disk with `spool`), in bytes; `None`: no limit.
    max_model_bytes: Option<u64>,
    /// Where such models are written to be mapped, instead of held in
    /// memory (the cache folder's `open`); `None`: in memory.
    spool: Option<PathBuf>,
    /// Held while a model is read into memory (a `.ifc.gz`, a remote model):
    /// one at a time, so two large ones never add up past the limit.
    reading: Mutex<()>,
}

impl Loader {
    /// Unpack models into `dir`, and delete what earlier runs left there.
    pub(super) fn set_spool(&mut self, dir: PathBuf) {
        // only old files: another server may be writing a new one (one it has
        // mapped cannot be deleted on Windows, and stays mapped elsewhere)
        crate::files::remove_stale(&dir);
        self.spool = Some(dir);
    }

    /// See [`super::Workspace::with_max_model_bytes`].
    pub(super) fn set_max_bytes(&mut self, max: u64) {
        self.max_model_bytes = Some(max).filter(|&m| m > 0);
    }

    /// The largest model [`Loader::load`] takes when the open models may take
    /// `memory` together: one held in memory, at most half of it.
    pub(super) fn max_bytes(&self, memory: Option<u64>) -> Option<u64> {
        match memory.map(|m| m / 2).filter(|_| self.spool.is_none()) {
            Some(half) => Some(self.max_model_bytes.map_or(half, |m| m.min(half))),
            None => self.max_model_bytes,
        }
    }

    /// Open a model: a gzip file or a remote model is written to `spool` and
    /// mapped, or, without one, read into memory, one at a time. Returns it
    /// with the memory it takes. A gzip file or a remote model over `max_bytes` is refused.
    pub(super) fn load(&self, src: Source, max_bytes: Option<u64>) -> OpResult<(Arc<dyn Object>, u64)> {
        let unpacked = match &src {
            Source::File { path, .. } => ops::model::is_packed_file(path),
            Source::Stream { .. } => true,
        };
        if let (true, Some(dir)) = (unpacked, &self.spool) {
            let obj = load_spooled(src, dir, max_bytes)?;
            let weight = weight(obj.as_ref(), false);
            return Ok((obj, weight));
        }
        let _one = unpacked.then(|| self.reading.lock().unwrap_or_else(|e| e.into_inner()));
        let obj = load_model(src, max_bytes)?;
        let weight = weight(obj.as_ref(), unpacked);
        Ok((obj, weight))
    }
}

/// Write a model (unpacked when gzip) to a file in `dir`, and map it.
fn load_spooled(src: Source, dir: &Path, max_bytes: Option<u64>) -> OpResult<Arc<dyn Object>> {
    let (shown, raw): (String, Box<dyn Read>) = match src {
        Source::File { path, .. } => (path.to_string_lossy().into_owned(), Box::new(fs::File::open(path).map_err(|e| OpError::io(format!("{}: {e}", path.display()), &e))?)),
        Source::Stream { rel, body } => (rel, body),
    };
    let fail = |e: std::io::Error| OpError::new(ErrorCode::Io, format!("{shown}: {e}"));
    let mut buf = std::io::BufReader::with_capacity(1 << 20, raw);
    let head = std::io::BufRead::fill_buf(&mut buf).map_err(fail)?;
    let (gzip, zip) = (head.starts_with(&[0x1f, 0x8b]), head.starts_with(b"PK\x03\x04"));
    let packed = gzip || zip;
    let mut body: Box<dyn Read> = match (gzip, zip) {
        (true, _) => Box::new(flate2::read::MultiGzDecoder::new(buf)),
        (_, true) => ops::model::model_in_zip(buf).map_err(|e| OpError::new(ErrorCode::Ifc, format!("{shown}: {e}")))?,
        _ => Box::new(buf),
    };
    fs::create_dir_all(dir).map_err(|e| OpError::io(format!("{}: {e}", dir.display()), &e))?;
    let file = dir.join(format!("{}.ifc", crate::files::new_id()));
    let spooled = (|| -> OpResult<()> {
        let mut out = std::io::BufWriter::with_capacity(1 << 20, fs::File::create(&file).map_err(fail)?);
        let n = std::io::copy(&mut (&mut body).take(max_bytes.map_or(u64::MAX, |m| m + 1)), &mut out).map_err(fail)?;
        if let Some(m) = max_bytes.filter(|&m| n > m) {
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
        // it is deleted when a server starts, an hour later or more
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

/// The memory an open model takes, about: its index, and its bytes when
/// they were read into memory (a mapped file's pages are the system's to drop).
fn weight(obj: &dyn Object, in_memory: bool) -> u64 {
    let (entities, bytes) = match obj.ifc_model() {
        Some(m) => (m.len() as u64, m.file_size() as u64),
        None => (obj.describe()["entities"].as_u64().unwrap_or(0), 0),
    };
    entities * INDEX_BYTES_PER_ENTITY + if in_memory { bytes } else { 0 }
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
        Source::File { path, use_index } if ops::model::is_packed_file(path) => {
            let shown = path.to_string_lossy();
            let _ = use_index; // a packed file has no saved index
            let model = ops::model::open_model(&shown, max_bytes)?;
            Ok(Arc::new(ops::model::ModelObj { path: shown.into_owned(), model }))
        }
        Source::File { path, use_index: true } => {
            let obj = ops::new_object("open", &json!({"path": path.to_string_lossy()}))?;
            // the questions about it come later: they are answered at once then
            if let Some(m) = obj.ifc_model() {
                ifcnext::cache::prepare_table(m);
            }
            Ok(obj)
        }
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

#[cfg(test)]
mod tests {
    use super::super::Workspace;
    use super::*;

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
        let capped = Workspace::new(&dir, 2).unwrap().with_max_model_bytes(256 << 10).local();
        assert_eq!(capped.model("bomb.ifc.gz").err().map(|e| e.code), Some(ErrorCode::TooLarge));
        assert_ne!(capped.model("plain.ifc").err().map(|e| e.code), Some(ErrorCode::TooLarge));
        let open = Workspace::new(&dir, 2).unwrap().with_max_model_bytes(0).local();
        assert_ne!(open.model("bomb.ifc.gz").err().map(|e| e.code), Some(ErrorCode::TooLarge));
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
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
        fs::File::options().append(true).open(cache.join("open").join("left.ifc")).unwrap().set_modified(old).unwrap();
        let ws = Workspace::new(&dir, 1).unwrap().with_cache(cache.clone(), 0).with_memory(1 << 20).local();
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
        let capped = Workspace::new(&dir, 1).unwrap().with_cache(cache.clone(), 0).with_max_model_bytes(1000).local();
        assert_eq!(capped.model("a.ifc.gz").err().map(|e| e.code), Some(ErrorCode::TooLarge));
        // a zip archive goes the same way
        let mut zip = [&b"PK\x03\x04\x14\x00\x08\x00\x08\x00"[..], &[0; 16], &[5, 0, 0, 0], b"a.ifc"].concat();
        let mut packed = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        packed.write_all(&body).unwrap();
        zip.extend(packed.finish().unwrap());
        fs::write(dir.join("c.ifczip"), zip).unwrap();
        assert_eq!(ws.model("c.ifczip").unwrap().describe()["entities"], 19_999);
        assert_eq!(capped.model("c.ifczip").err().map(|e| e.code), Some(ErrorCode::TooLarge));
        assert_eq!(ws.readable_paths().unwrap().0.len(), 3);
        ws.model("b.ifc").unwrap();
        assert_eq!(fs::read_dir(cache.join("open")).unwrap().count(), 0, "nothing left");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&cache);
    }

    /// A model another server on the same cache folder is unpacking is not deleted.
    #[test]
    fn a_model_being_unpacked_by_another_server_stays() {
        let dir = std::env::temp_dir().join(format!("ifcnext_ws_stale_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("new.ifc"), b"x").unwrap();
        fs::write(dir.join("old.ifc"), b"x").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
        fs::File::options().append(true).open(dir.join("old.ifc")).unwrap().set_modified(old).unwrap();
        Loader::default().set_spool(dir.clone());
        assert!(dir.join("new.ifc").is_file() && !dir.join("old.ifc").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
