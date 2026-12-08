//! IFC writer objects (`writer.new`). Owned by the writer work stream; see
//! docs/ABI.md for the planned operations.

use crate::{Object, OpError, OpResult};
use serde_json::Value as Json;
use std::sync::Arc;

pub const OPS: &[&str] = &[];

pub fn new(_req: &Json) -> OpResult<Arc<dyn Object>> {
    Err(OpError::new("not_implemented", "the IFC writer is not available in this build yet"))
}
