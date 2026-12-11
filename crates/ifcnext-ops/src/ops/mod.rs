//! Operation registry. Each object kind lives in its own module so that
//! features can be added without touching the ABI or other modules.

pub mod edit;
pub mod model;
pub mod write;

use crate::{ErrorCode, Object, OpError, OpResult, Out};
use serde_json::{json, Value as Json};
use std::sync::Arc;

/// Objects created by `ifcnext_new`.
pub fn new_object(op: &str, req: &Json) -> OpResult<Arc<dyn Object>> {
    match op {
        "open" => model::open(req),
        "open.stream" => model::open_stream(req),
        "writer.new" => write::new(req),
        "editor.open" => edit::open(req),
        _ => Err(unknown(op)),
    }
}

/// Operations that need no handle.
pub fn call_static(op: &str, req: &Json, _input: &[u8]) -> OpResult<Out> {
    match op {
        "create" => write::create(req).map(Out::json),
        "edit" => edit::edit(req).map(Out::json),
        "version" => Ok(Out::json(json!({
            "abi": crate::ABI_VERSION,
            "version": env!("CARGO_PKG_VERSION"),
            "objects": ["open", "open.stream", "writer.new", "editor.open"],
            "static_ops": ["version", "create", "edit"],
            "model_ops": model::OPS,
            "writer_ops": write::OPS,
            "editor_ops": edit::OPS,
        }))),
        _ => Err(unknown(op)),
    }
}

pub fn unknown(op: &str) -> OpError {
    OpError::new(ErrorCode::UnknownOp, format!("unknown operation {op:?}"))
}

/// Required string argument.
pub fn arg_str<'a>(req: &'a Json, k: &str) -> OpResult<&'a str> {
    req.get(k).and_then(Json::as_str).ok_or_else(|| OpError::new(ErrorCode::BadRequest, format!("missing string argument {k:?}")))
}
