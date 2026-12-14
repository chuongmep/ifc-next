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
    /// Too many requests from this caller in a while (HTTP 429): retry after `Retry-After`.
    RateLimited,
    /// A condition of the request (`If-None-Match: *`) does not hold (HTTP 412).
    PreconditionFailed,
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
            ErrorCode::RateLimited => "rate_limited",
            ErrorCode::PreconditionFailed => "precondition_failed",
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

#[derive(Debug, Clone)]
pub struct OpError {
    pub code: ErrorCode,
    pub message: String,
    /// The OS error number, when the error came from an [`std::io::Error`]
    /// (see [`OpError::io`]); front ends classify on it instead of the text.
    pub os_error: Option<i32>,
}

impl OpError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> OpError {
        OpError { code, message: message.into(), os_error: None }
    }
    /// An `io` error from `e`, keeping its OS error number. `message` is the
    /// whole message (it usually ends with `e` itself).
    pub fn io(message: impl Into<String>, e: &std::io::Error) -> OpError {
        OpError { code: ErrorCode::Io, message: message.into(), os_error: e.raw_os_error() }
    }
    /// The OS error numbers of an `io` error: the one kept from the
    /// `io::Error`, else every `(os error N)` in a message that only came as
    /// text (the errors of `ifcnext`, `ifcnext-write` and `ifcnext-edit` are text).
    pub fn os_errors(&self) -> Vec<i32> {
        match self.os_error {
            Some(n) => vec![n],
            None if self.code == ErrorCode::Io => os_errors_in(&self.message),
            None => vec![],
        }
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

/// A panic payload as text (`panic!` gives a `&str` or a `String`; anything else is empty).
pub fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default()
}

/// Every `N` of `(os error N)` in `msg` (as `std::io::Error` prints it).
fn os_errors_in(msg: &str) -> Vec<i32> {
    msg.match_indices("(os error ").filter_map(|(i, m)| {
        let (n, _) = msg[i + m.len()..].split_once(')')?;
        n.parse().ok()
    })
    .collect()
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

    #[test]
    fn panic_payloads() {
        assert_eq!(panic_message(&"boom"), "boom");
        assert_eq!(panic_message(&String::from("bang")), "bang");
        assert_eq!(panic_message(&5), "");
    }

    #[test]
    fn os_errors_from_io_errors_and_text() {
        let e = std::io::Error::from_raw_os_error(32);
        assert_eq!(OpError::io(format!("cannot write x: {e}"), &e).os_errors(), [32]);
        assert_eq!(OpError::new(ErrorCode::Io, "io: Access is denied. (os error 5)").os_errors(), [5]);
        assert_eq!(OpError::new(ErrorCode::Io, "disk full").os_errors(), [0; 0]);
        assert_eq!(OpError::new(ErrorCode::BadRequest, "(os error 5)").os_errors(), [0; 0]);
        assert_eq!(os_errors_in("a (os error x) b (os error 13) c (os error 32)"), [13, 32]);
    }
}
