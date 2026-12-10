//! Errors of the operation set: a stable machine-readable code plus a message.
//!
//! The codes are part of the wire format of every front end (the C ABI's
//! `{"error":{"code","message"}}`, HTTP statuses, MCP tool errors, the
//! browser module), so [`ErrorCode::as_str`] must never change for a variant.

use serde_json::Value as Json;
use std::fmt;

/// Every error code an operation (or a front end running one) can report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    /// The request is malformed or names something impossible.
    BadRequest,
    /// Reading or writing a file failed.
    Io,
    /// The IFC file cannot be parsed or queried.
    Ifc,
    /// No such model, file, object or route.
    NotFound,
    /// The request is not allowed (outside the served folder, writes disabled, ...).
    Forbidden,
    /// The output file exists and overwriting was not asked for.
    Exists,
    /// The file is in use or changed concurrently: retry.
    Conflict,
    /// The operation panicked (or an object failed earlier in a panic).
    Panic,
    /// No operation of this name.
    UnknownOp,
    /// No MCP tool of this name.
    UnknownTool,
    /// Missing or wrong bearer token.
    Unauthorized,
    /// Wrong HTTP method for the route.
    MethodNotAllowed,
    /// The request body (or upload) is too large.
    TooLarge,
    /// Wrong `Content-Type` for the request body.
    UnsupportedMediaType,
    /// Too many requests in progress.
    Busy,
    /// A bug: an invariant of ifcnext itself failed.
    Internal,
    /// The browser module was given a handle that is not open.
    BadHandle,
}

impl ErrorCode {
    /// The code as it appears on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            ErrorCode::BadRequest => "bad_request",
            ErrorCode::Io => "io",
            ErrorCode::Ifc => "ifc",
            ErrorCode::NotFound => "not_found",
            ErrorCode::Forbidden => "forbidden",
            ErrorCode::Exists => "exists",
            ErrorCode::Conflict => "conflict",
            ErrorCode::Panic => "panic",
            ErrorCode::UnknownOp => "unknown_op",
            ErrorCode::UnknownTool => "unknown_tool",
            ErrorCode::Unauthorized => "unauthorized",
            ErrorCode::MethodNotAllowed => "method_not_allowed",
            ErrorCode::TooLarge => "too_large",
            ErrorCode::UnsupportedMediaType => "unsupported_media_type",
            ErrorCode::Busy => "busy",
            ErrorCode::Internal => "internal",
            ErrorCode::BadHandle => "bad_handle",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq<&str> for ErrorCode {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<str> for ErrorCode {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

#[derive(Debug)]
pub struct OpError {
    pub code: ErrorCode,
    pub message: String,
}

impl OpError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> OpError {
        OpError { code, message: message.into() }
    }
    pub fn to_json(&self) -> Json {
        serde_json::json!({"error": {"code": self.code.as_str(), "message": self.message}})
    }
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for OpError {}

impl From<ifcnext::Error> for OpError {
    fn from(e: ifcnext::Error) -> Self {
        OpError::new(ErrorCode::Ifc, e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_compare_with_their_wire_text() {
        assert_eq!(ErrorCode::BadRequest, "bad_request");
        assert_eq!(OpError::new(ErrorCode::UnsupportedMediaType, "x").to_json()["error"]["code"], "unsupported_media_type");
        assert_eq!(ErrorCode::BadHandle.to_string(), "bad_handle");
    }
}
