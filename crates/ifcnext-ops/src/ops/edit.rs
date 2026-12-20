//! Editor objects (`editor.open`): edit an existing IFC file through an
//! overlay on the memory-mapped original, then `save` it (to a new path, or
//! atomically in place). See docs/ABI.md, "Editor".

use super::{arg_str, unknown};
use crate::{ErrorCode, Object, OpError, OpResult, Out, Records};
use ifcnext_edit::Editor;
use serde_json::{json, Value as Json};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub use ifcnext_edit::json::{OPS, WRITER_OPS};

pub struct EditorObj {
    path: String,
    editor: Mutex<Editor>,
}

/// The code of an editor error. `ifcnext_edit::Error` is text only (no
/// `io::ErrorKind`), so the code is read from its message.
pub fn op_err(e: ifcnext_edit::Error) -> OpError {
    let code = if e.0.starts_with("io:") || e.0.starts_with("cannot create ") || e.0.starts_with("cannot write ") {
        ErrorCode::Io
    } else if e.0.contains("does not exist") || e.0.starts_with("no object") {
        ErrorCode::NotFound
    } else if e.0.contains("exists (pass") {
        ErrorCode::Exists
    } else if e.0.starts_with("conflict:") {
        ErrorCode::Conflict
    } else {
        ErrorCode::BadRequest
    };
    OpError::new(code, e.0)
}

/// `{"op":"editor.open","path":"model.ifc"}`
pub fn open(req: &Json) -> OpResult<Arc<dyn Object>> {
    let path = arg_str(req, "path")?.to_string();
    let editor = Editor::open(&path).map_err(|e| OpError::new(ErrorCode::Ifc, e.0))?;
    Ok(Arc::new(EditorObj { path, editor: Mutex::new(editor) }))
}

impl Object for EditorObj {
    fn describe(&self) -> Json {
        let ed = self.editor.lock().unwrap_or_else(|e| e.into_inner());
        json!({"kind": "editor", "path": self.path, "schema": ed.schema(), "entities": ed.len(), "ops": OPS, "writer_ops": WRITER_OPS})
    }

    fn call(&self, op: &str, req: &Json, input: &[u8]) -> OpResult<Out> {
        if !OPS.contains(&op) && !WRITER_OPS.contains(&op) && op != "delete" {
            return Err(unknown(op));
        }
        // a panic inside the editor poisons the lock; the edits are lost then
        let mut ed = self.editor.lock().map_err(|_| OpError::new(ErrorCode::Panic, "the editor failed earlier; open the file again"))?;
        ed.call(op, req, input).map(Out::json).map_err(op_err)
    }

    fn stream(self: Arc<Self>, op: &str, _req: &Json, _input: &[u8]) -> OpResult<Records> {
        Err(unknown(op))
    }
}

/// `{"op":"edit","path":"in.ifc","output"?:"out.ifc","overwrite"?:false,"ops":[...]}`:
/// open, run the operations, save (in place when `output` is absent). An
/// error names the operation and writes nothing.
pub fn edit(req: &Json) -> OpResult<Json> {
    let input = arg_str(req, "path")?;
    let output = req.get("output").and_then(Json::as_str);
    edit_at(Path::new(input), output.map(Path::new), req, req.get("overwrite").and_then(Json::as_bool).unwrap_or(false))
}

/// Shared by the ABI `edit` op, the CLI and the served folder (MCP / HTTP).
pub fn edit_at(input: &Path, output: Option<&Path>, spec: &Json, overwrite: bool) -> OpResult<Json> {
    if let Some(o) = output {
        if o.exists() && !overwrite && !same(o, input) {
            return Err(OpError::new(ErrorCode::Exists, format!("{} exists (pass \"overwrite\": true to replace it)", o.display())));
        }
    }
    // checked again, atomically, when the output is created
    ifcnext_edit::json::edit_with(input, output, spec, overwrite).map_err(op_err)
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}
