//! The ifcnext operation set: every feature is a named JSON operation on an object
//! (a model, a writer) or a stateless call. The C ABI (`ifcnext-ffi`), the HTTP API
//! and the MCP server (`ifcnext serve`, `ifcnext mcp`) all run these same operations,
//! so a feature added here is available everywhere at once.

pub mod ops;

use serde_json::Value as Json;
use std::sync::Arc;

pub const ABI_VERSION: u32 = 1;

/// JSON text plus an optional binary side buffer.
#[derive(Default, Debug)]
pub struct Out {
    pub json: Vec<u8>,
    pub bin: Vec<u8>,
}

impl Out {
    pub fn json(v: Json) -> Out {
        Out { json: v.to_string().into_bytes(), bin: Vec::new() }
    }
    /// Pre-serialised JSON (hot paths avoid building a `Json` tree).
    pub fn raw(json: String) -> Out {
        Out { json: json.into_bytes(), bin: Vec::new() }
    }
}

#[derive(Debug)]
pub struct OpError {
    pub code: &'static str,
    pub message: String,
}

impl OpError {
    pub fn new(code: &'static str, message: impl Into<String>) -> OpError {
        OpError { code, message: message.into() }
    }
    pub fn to_json(&self) -> Json {
        serde_json::json!({"error": {"code": self.code, "message": self.message}})
    }
}

impl From<ifcnext::Error> for OpError {
    fn from(e: ifcnext::Error) -> Self {
        OpError::new("ifc", e.to_string())
    }
}

pub type OpResult<T> = Result<T, OpError>;
pub type Records = Box<dyn Iterator<Item = OpResult<Out>> + Send>;

/// Anything a handle can point to.
pub trait Object: Send + Sync {
    fn describe(&self) -> Json;
    fn call(&self, op: &str, req: &Json, input: &[u8]) -> OpResult<Out>;
    fn stream(self: Arc<Self>, op: &str, req: &Json, input: &[u8]) -> OpResult<Records>;
}

/// Parse the request and return (op, request).
pub fn parse_request(s: &str) -> OpResult<(String, Json)> {
    let v: Json = serde_json::from_str(s).map_err(|e| OpError::new("bad_request", format!("request is not JSON: {e}")))?;
    let op = v.get("op").and_then(Json::as_str).ok_or_else(|| OpError::new("bad_request", "missing \"op\""))?.to_string();
    Ok((op, v))
}
