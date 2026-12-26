//! IFC writer objects (`writer.new`): a streaming IFC2X3 / IFC4 / IFC4X3 writer that
//! host exporters (Revit, ArchiCAD, Blender, ...) feed with storeys,
//! elements, meshes (binary input buffer), extrusions and property sets.
//! See docs/ABI.md, "Writer".
//!
//! The file is written to a temporary file next to `path` and renamed into
//! place only by a successful `finish`: a writer that is closed without
//! `finish`, or whose output became incomplete (an operation failed after
//! writing part of its entities), leaves nothing at `path`.

use super::edit::op_err;
use super::{arg_str, unknown};
use crate::{ErrorCode, Object, OpError, OpResult, Out, Records};
use ifcnext_write::atomic;
use ifcnext_write::json::{self, Session};
use serde_json::{json, Value as Json};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub use ifcnext_write::json::OPS;

pub struct WriterObj {
    path: String,
    schema: &'static str,
    state: Mutex<State>,
}

struct State {
    session: Session<File>,
    /// Where the file is written until `finish` renames it to `target`.
    tmp: PathBuf,
    target: PathBuf,
    /// The reply of the successful `finish` (the file is in place).
    done: Option<Json>,
    /// `finish` completed the output but could not move it into place: every
    /// later `finish` returns this error again.
    commit_error: Option<OpError>,
    /// Whether `finish` may replace an existing file at `target`.
    overwrite: bool,
}

/// `{"op":"writer.new","path":"out.ifc","schema":"IFC4","units":"mm",...}`.
/// `finish` replaces an existing file at `path` unless `"overwrite": false`
/// (then it fails with code `exists` and leaves the file alone).
pub fn new(req: &Json) -> OpResult<Arc<dyn Object>> {
    let path = arg_str(req, "path")?.to_string();
    let overwrite = match req.get("overwrite") {
        None | Some(Json::Null) => true,
        Some(v) => v.as_bool().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "overwrite must be true or false"))?,
    };
    let mut opts = json::options(req).map_err(op_err)?;
    if opts.file_name.is_empty() {
        opts.file_name = Path::new(&path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    let schema = opts.schema.name();
    let target = PathBuf::from(&path);
    let tmp = atomic::temp_path(&target);
    let f = atomic::create(&tmp, &target).map_err(|e| OpError::io(format!("cannot create {path}: {e}"), &e))?;
    let session = match Session::new(f, opts) {
        Ok(mut s) => {
            s.check_options(req);
            s
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(op_err(e));
        }
    };
    Ok(Arc::new(WriterObj { path, schema, state: Mutex::new(State { session, tmp, target, done: None, commit_error: None, overwrite }) }))
}

impl State {
    /// `finish`: complete the temporary file, then move it to the target.
    /// Fails (and writes nothing at the target) when the output is incomplete.
    fn finish(&mut self) -> OpResult<Json> {
        if let Some(d) = &self.done {
            return Ok(d.clone());
        }
        if let Some(e) = &self.commit_error {
            return Err(e.clone());
        }
        let summary = self.session.call("finish", &json!({}), &[]).map_err(op_err)?;
        let res = if self.overwrite { atomic::commit(&self.tmp, &self.target) } else { atomic::commit_new(&self.tmp, &self.target) };
        if let Err(e) = res {
            // the output was completed but is not in place (its temporary file is gone): the writer failed
            let err = if e.kind() == std::io::ErrorKind::AlreadyExists {
                OpError::new(ErrorCode::Exists, format!("{} exists (the writer was opened with \"overwrite\": false)", self.target.display()))
            } else {
                OpError::io(format!("cannot write {}: {e}", self.target.display()), &e)
            };
            self.session.fail(format!("finish: {}", err.message));
            self.commit_error = Some(err.clone());
            return Err(err);
        }
        self.done = Some(summary.clone());
        Ok(summary)
    }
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
        let mut st = self.state.lock().map_err(|_| OpError::new(ErrorCode::Panic, "the writer failed earlier; start a new one"))?;
        if op == "finish" {
            return st.finish().map(Out::json);
        }
        st.session.call(op, req, input).map(Out::json).map_err(op_err)
    }

    fn stream(self: Arc<Self>, op: &str, _req: &Json, _input: &[u8]) -> OpResult<Records> {
        Err(unknown(op))
    }
}

impl Drop for WriterObj {
    /// Closing a writer never completes its file: only `finish` does. The
    /// temporary file of an unfinished (or failed) writer is removed.
    fn drop(&mut self) {
        let st = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        if st.done.is_none() {
            drop(st.session.take_writer()); // close the file before removing it (Windows)
            let _ = std::fs::remove_file(&st.tmp);
        }
    }
}

/// `{"op":"create","path":"out.ifc","schema"?,"units"?,"project"?,...,"overwrite"?:false,"ops":[...]}`:
/// write a whole file in one call (see `ifcnext_write::json::build`). The file
/// is written next to `path` and renamed into place only when every op
/// succeeded. An existing file is an error unless `"overwrite": true`.
pub fn create(req: &Json) -> OpResult<Json> {
    let path = PathBuf::from(arg_str(req, "path")?);
    create_at(&path, req, overwrite_arg(req)?)
}

/// The optional `overwrite` flag (default false).
pub fn overwrite_arg(req: &Json) -> OpResult<bool> {
    match req.get("overwrite") {
        None | Some(Json::Null) => Ok(false),
        Some(v) => v.as_bool().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "overwrite must be true or false")),
    }
}

/// Shared by the ABI `create` op, the CLI and the served folder (MCP / HTTP).
pub fn create_at(path: &Path, spec: &Json, overwrite: bool) -> OpResult<Json> {
    let exists = || OpError::new(ErrorCode::Exists, format!("{} exists (pass \"overwrite\": true to replace it)", path.display()));
    if !overwrite && path.exists() {
        return Err(exists());
    }
    let mut spec = spec.clone();
    if spec.get("file_name").is_none() {
        if let (Some(m), Some(n)) = (spec.as_object_mut(), path.file_name()) {
            m.insert("file_name".into(), json!(n.to_string_lossy()));
        }
    }
    // removed on every error (and when unwinding); gone once committed
    let tmp = atomic::TempFile::new(path);
    let f = atomic::create(tmp.path(), path).map_err(|e| OpError::io(format!("cannot create {}: {e}", tmp.path().display()), &e))?;
    let mut out = json::build(f, &spec).map_err(op_err)?;
    // another request (or process) may have created it meanwhile: without
    // overwrite the file is created without replacing anything
    let res = if overwrite { atomic::commit(tmp.path(), path) } else { atomic::commit_new(tmp.path(), path) };
    res.map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { exists() } else { OpError::io(format!("cannot write {}: {e}", path.display()), &e) })?;
    out["path"] = json!(path.to_string_lossy());
    Ok(out)
}

/// What [`create_at`] would report for `spec`; nothing is written.
pub fn preview(spec: &Json) -> OpResult<Json> {
    json::build(std::io::sink(), spec).map_err(op_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ifcnext_ops_write_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn leftovers(d: &Path) -> Vec<String> {
        std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tmp")).collect()
    }

    const OPS: &str = r#"[{"op":"storey","name":"L1"},{"op":"slab","rect":[0,0,4,3],"thickness":0.2}]"#;

    #[test]
    fn create_honours_overwrite() {
        let d = dir("create");
        let p = d.join("precious.ifc");
        std::fs::write(&p, "precious").unwrap();
        let ops: Json = serde_json::from_str(OPS).unwrap();
        let path = p.to_string_lossy();
        for req in [json!({"path": path, "ops": ops, "overwrite": false}), json!({"path": path, "ops": ops})] {
            let e = create(&req).unwrap_err();
            assert_eq!(e.code, "exists", "{}", e.message);
            assert_eq!(std::fs::read_to_string(&p).unwrap(), "precious");
        }
        assert_eq!(create(&json!({"path": path, "ops": ops, "overwrite": "yes"})).unwrap_err().code, "bad_request");
        let r = create(&json!({"path": path, "ops": ops, "overwrite": true})).unwrap();
        assert_eq!(r["summary"]["elements"], 1);
        assert!(std::fs::read_to_string(&p).unwrap().starts_with("ISO-10303-21;"));
        assert!(leftovers(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn writer_files_appear_only_on_finish() {
        let d = dir("writer");
        let new = |name: &str| new(&json!({"path": d.join(name).to_string_lossy(), "seed": "x"})).unwrap();
        // finished: the file is in place
        let w = new("ok.ifc");
        w.call("storey", &json!({"name": "L1"}), &[]).unwrap();
        assert!(!d.join("ok.ifc").exists(), "nothing at the path before finish");
        let s = w.call("finish", &json!({}), &[]).unwrap();
        assert!(d.join("ok.ifc").exists());
        assert_eq!(w.call("finish", &json!({}), &[]).unwrap().json, s.json, "finish is idempotent");
        drop(w);
        assert!(d.join("ok.ifc").exists());
        // a refused request does not spoil the file
        let w = new("refused.ifc");
        assert_eq!(w.call("wall", &json!({"start": [0, 0], "end": [0, 0], "thickness": 0.2, "height": 3}), &[]).unwrap_err().code, "bad_request");
        w.call("finish", &json!({}), &[]).unwrap();
        drop(w);
        assert!(d.join("refused.ifc").exists());
        // a disk that fails inside an operation of `create` is not the caller's fault
        struct FullDisk;
        impl std::io::Write for FullDisk {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::from_raw_os_error(28))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let long = "x".repeat(3 << 20); // more than the writer buffers
        let e = op_err(json::build(FullDisk, &json!({"ops": [{"op": "material", "name": long}]})).unwrap_err());
        assert_eq!(e.code, "io", "{}", e.message);
        assert_eq!(e.os_errors(), [28]);
        // closed without finish: no file
        let w = new("unfinished.ifc");
        w.call("storey", &json!({"name": "L1"}), &[]).unwrap();
        drop(w);
        assert!(!d.join("unfinished.ifc").exists());
        // a failure after writing: later ops and finish fail, no file
        std::fs::write(d.join("failed.ifc"), "precious").unwrap();
        let w = new("failed.ifc");
        let ext = json!([{"profile": {"type": "rectangle", "x": 1, "y": 1}, "depth": 1}]);
        // a bad argument is refused before anything is written
        assert!(w.call("element", &json!({"class": "IfcWall", "extrusions": ext, "openings": [{"placement": "bad"}]}), &[]).is_err());
        w.call("storey", &json!({"name": "L1"}), &[]).unwrap();
        // a fill's opening reusing the outer key fails after entities were written
        let door = json!({"class": "IfcDoor", "extrusions": ext, "openings": [{"extrusions": ext, "key": "K"}]});
        assert!(w.call("element", &json!({"class": "IfcWall", "extrusions": ext, "openings": [{"extrusions": ext, "key": "K", "fill": door}]}), &[]).is_err());
        assert!(w.call("storey", &json!({"name": "L2"}), &[]).unwrap_err().message.contains("failed earlier"));
        let e = w.call("finish", &json!({}), &[]).unwrap_err();
        assert_eq!(e.code, "bad_request");
        assert!(e.message.contains("incomplete"), "{}", e.message);
        drop(w);
        assert_eq!(std::fs::read_to_string(d.join("failed.ifc")).unwrap(), "precious", "a failed writer leaves the old file alone");
        assert!(leftovers(&d).is_empty(), "{:?}", leftovers(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
