//! IFC writer objects (`writer.new`): a streaming IFC4 / IFC2X3 writer that
//! host exporters (Revit, ArchiCAD, Blender, ...) feed with storeys,
//! elements, meshes (binary input buffer), extrusions and property sets.
//! See docs/ABI.md, "Writer".

use super::{arg_str, unknown};
use crate::{Object, OpError, OpResult, Out, Records};
use ifcnext_write::json::{self, Session};
use serde_json::{json, Value as Json};
use std::fs::File;
use std::sync::{Arc, Mutex};

pub use ifcnext_write::json::OPS;

pub struct WriterObj {
    path: String,
    schema: &'static str,
    session: Mutex<Session<File>>,
}

fn op_err(e: ifcnext_write::Error) -> OpError {
    let code = if e.0.starts_with("io:") || e.0.starts_with("cannot create") { "io" } else { "bad_request" };
    OpError::new(code, e.0)
}

/// `{"op":"writer.new","path":"out.ifc","schema":"IFC4","units":"mm",...}`
pub fn new(req: &Json) -> OpResult<Arc<dyn Object>> {
    let path = arg_str(req, "path")?.to_string();
    let mut opts = json::options(req).map_err(op_err)?;
    if opts.file_name.is_empty() {
        opts.file_name = std::path::Path::new(&path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    let schema = opts.schema.name();
    let f = File::create(&path).map_err(|e| OpError::new("io", format!("cannot create {path}: {e}")))?;
    let session = Session::new(f, opts).map_err(op_err)?;
    Ok(Arc::new(WriterObj { path, schema, session: Mutex::new(session) }))
}

impl Object for WriterObj {
    fn describe(&self) -> Json {
        json!({"kind": "writer", "path": self.path, "schema": self.schema, "ops": OPS})
    }

    fn call(&self, op: &str, req: &Json, input: &[u8]) -> OpResult<Out> {
        if !OPS.contains(&op) {
            return Err(unknown(op));
        }
        // a panic inside the writer poisons the lock; the file is unusable then
        let mut s = self.session.lock().map_err(|_| OpError::new("panic", "the writer failed earlier; start a new one"))?;
        s.call(op, req, input).map(Out::json).map_err(op_err)
    }

    fn stream(self: Arc<Self>, op: &str, _req: &Json, _input: &[u8]) -> OpResult<Records> {
        Err(unknown(op))
    }
}

impl Drop for WriterObj {
    /// Closing a writer that was not finished still produces a complete file.
    fn drop(&mut self) {
        if let Ok(s) = self.session.get_mut() {
            let _ = s.finish();
        }
    }
}

/// `{"op":"create","path":"out.ifc","schema"?,"units"?,"project"?,...,"ops":[...]}`:
/// write a whole file in one call (see `ifcnext_write::json::build`). The file
/// is written next to `path` and renamed into place only when every op succeeded.
pub fn create(req: &Json) -> OpResult<Json> {
    let path = std::path::PathBuf::from(arg_str(req, "path")?);
    create_at(&path, req, true)
}

/// Shared by the ABI `create` op, the CLI and the served folder (MCP / HTTP).
pub fn create_at(path: &std::path::Path, spec: &Json, overwrite: bool) -> OpResult<Json> {
    if !overwrite && path.exists() {
        return Err(OpError::new("exists", format!("{} exists (pass \"overwrite\": true to replace it)", path.display())));
    }
    let mut spec = spec.clone();
    if spec.get("file_name").is_none() {
        if let (Some(m), Some(n)) = (spec.as_object_mut(), path.file_name()) {
            m.insert("file_name".into(), json!(n.to_string_lossy()));
        }
    }
    let tmp = path.with_extension(format!("ifc.{}.tmp", std::process::id()));
    let res = (|| -> OpResult<Json> {
        let f = File::create(&tmp).map_err(|e| OpError::new("io", format!("cannot create {}: {e}", tmp.display())))?;
        let out = json::build(f, &spec).map_err(op_err)?;
        std::fs::rename(&tmp, path).map_err(|e| OpError::new("io", format!("cannot write {}: {e}", path.display())))?;
        Ok(out)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    let mut out = res?;
    out["path"] = json!(path.to_string_lossy());
    Ok(out)
}
