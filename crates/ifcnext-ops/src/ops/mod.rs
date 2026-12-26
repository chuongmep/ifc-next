//! Operation registry. Each object kind lives in its own module so that
//! features can be added without touching the ABI or other modules.

pub mod clash;
pub mod convert;
pub mod diag;
pub mod edit;
pub mod merge;
pub mod model;
pub mod validate;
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

/// Operations that need no handle ([`call_static`]).
pub const STATIC_OPS: &[&str] = &["version", "create", "edit", "merge", "clash", "convert", "validate", "validate_check", "log", "diagnostics"];

/// Operations that need no handle.
/// The `version` reply: ABI version, crate version and the operation names.
pub fn version() -> Json {
    json!({
        "abi": crate::ABI_VERSION,
        "version": env!("CARGO_PKG_VERSION"),
        "objects": ["open", "open.stream", "writer.new", "editor.open"],
        "static_ops": STATIC_OPS,
        "model_ops": model::OPS,
        "writer_ops": write::OPS,
        "editor_ops": edit::OPS,
    })
}

pub fn call_static(op: &str, req: &Json, _input: &[u8]) -> OpResult<Out> {
    match op {
        "create" => write::create(req).map(Out::json),
        "edit" => edit::edit(req).map(Out::json),
        "merge" => merge::merge(req).map(Out::json),
        "clash" => clash::run_files(req).map(Out::json),
        "convert" => convert::run_file(req),
        "validate" => validate::run_file(req).map(Out::json),
        "validate_check" => validate::check(req).map(Out::json),
        "log" => diag::log(req).map(Out::json),
        "diagnostics" => diag::diagnostics(req).map(Out::json),
        "version" => Ok(Out::json(version())),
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
