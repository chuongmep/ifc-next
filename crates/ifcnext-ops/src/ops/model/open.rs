//! Opening a model from a path or a reader: plain, gzip or zip, with a size limit.

use super::stream_open::Loading;
use super::zipped::ZIP_MAGIC;
use super::ModelObj;
use crate::ops::arg_str;
use crate::{ErrorCode, Object, OpError, OpResult};
use ifcnext::Model;
use serde_json::Value as Json;
use std::sync::Arc;

/// `open`: `{"path", "max_bytes"?}`.
pub fn open(req: &Json) -> OpResult<Arc<dyn Object>> {
    let path = arg_str(req, "path")?.to_string();
    let model = open_model(&path, max_bytes(req)?)?;
    Ok(Arc::new(ModelObj { path, model }))
}

/// The model of the file at `path`: mapped, or unpacked into memory when it
/// is gzip (`.ifc.gz`) or a zip archive (`.ifczip`), told by its first bytes. With `max_bytes`, a model
/// larger than that (the file, or the data unpacked from it) fails with
/// [`ErrorCode::TooLarge`] before much more than that is held in memory: a
/// small packed file can unpack to many gigabytes.
pub fn open_model(path: &str, max_bytes: Option<u64>) -> OpResult<Model> {
    if std::path::Path::new(path).is_dir() {
        return Err(OpError::new(ErrorCode::Io, format!("{path} is a folder, not a file")));
    }
    // a file that is not there or may not be read is `io`; from here on it is the data that is wrong
    let f = std::fs::File::open(path).map_err(|e| OpError::io(format!("{path}: {e}"), &e))?;
    if is_packed_file(path) {
        let packed = f.metadata().map(|m| m.len()).unwrap_or(0);
        crate::log::record(log::Level::Debug, "ifcnext::open", format_args!("{path}: {packed} bytes, unpacked into memory{}", max_bytes.map(|m| format!(" (at most {m} bytes)")).unwrap_or_default()));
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
/// unpacking) to load. Absent, `null` or 0: no limit.
pub fn max_bytes(req: &Json) -> OpResult<Option<u64>> {
    match req.get("max_bytes") {
        None | Some(Json::Null) => Ok(None),
        Some(v) => v.as_u64().map(|n| Some(n).filter(|&n| n > 0)).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "max_bytes must be a non-negative integer")),
    }
}

pub(super) fn too_large(max: u64) -> OpError {
    OpError::new(ErrorCode::TooLarge, format!("the model is larger than max_bytes ({max} bytes)"))
}

pub(super) const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

/// Read a whole model from `r` (a pipe, a socket, a download, ...): plain or
/// gzip or a zip archive (told by its first bytes), held in memory once.
pub fn read_model(r: impl std::io::Read) -> OpResult<Model> {
    read_model_max(r, None)
}

/// [`read_model`], failing with [`ErrorCode::TooLarge`] as soon as the model
/// (the bytes read, or the data unpacked from them) grows past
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

/// Whether the file at `path` starts like a gzip file or a zip archive.
pub fn is_packed_file(path: impl AsRef<std::path::Path>) -> bool {
    let mut head = [0u8; 4];
    std::fs::File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && (head.starts_with(&GZIP_MAGIC) || head == ZIP_MAGIC)
}

#[cfg(test)]
mod tests {
    use super::super::stream_open::tests::{gzip, sample};
    use super::*;
    use serde_json::json;

    #[test]
    fn what_is_not_there_is_an_io_error() {
        let dir = std::env::temp_dir();
        let missing = dir.join("ifcnext_no_such_file.ifc");
        let code = |p: &std::path::Path| open_model(&p.to_string_lossy(), None).err().map(|e| (e.code, e.message)).unwrap();
        assert_eq!(code(&missing).0, ErrorCode::Io);
        let folder = code(&dir);
        assert!(folder.0 == ErrorCode::Io && folder.1.ends_with("is a folder, not a file"), "{folder:?}");
        let text = dir.join(format!("ifcnext_not_ifc_{}.ifc", std::process::id()));
        std::fs::write(&text, "hello").unwrap();
        assert_eq!(code(&text).0, ErrorCode::Ifc);
        let _ = std::fs::remove_file(&text);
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
}
