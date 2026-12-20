//! Replies: their status, headers and body.

use super::content::{file, header_value, ndjson, EXPOSED};
use super::App;
use crate::workspace::Content;
use axum::http::{header as names, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use ifcnext_ops::{ErrorCode, OpError, Records};
use serde_json::Value as Json;

/// What a route answers with.
pub(super) type Answer = Result<Response, ApiError>;

/// What the work on a model made, to be sent (see [`ReplyContent::respond`]).
pub(super) enum ReplyContent {
    /// A JSON document.
    Json(StatusCode, Json),
    /// Records streamed as NDJSON (200).
    Stream(Records),
    /// A file to download (200): content type, file name, bytes, entity tag.
    Download(&'static str, String, Vec<u8>, Option<String>),
    /// A stored file or a model of the folder (200, 206 for a range, 304).
    File(Content),
    /// `304 Not Modified` for this entity tag.
    NotModified(String),
}

impl ReplyContent {
    /// The reply to a request with the headers `request`.
    pub(super) fn respond(self, app: &App, request: &HeaderMap) -> Answer {
        Ok(match self {
            ReplyContent::Json(status, v) => json(status, &v),
            ReplyContent::Stream(recs) => ([(names::CONTENT_TYPE, "application/x-ndjson")], ndjson(recs, app.clone())).into_response(),
            ReplyContent::Download(ctype, name, body, tag) => {
                let mut r = body.into_response();
                let h = r.headers_mut();
                h.insert(names::CONTENT_TYPE, HeaderValue::from_static(ctype));
                h.insert(names::CONTENT_DISPOSITION, header_value(&format!("attachment; filename=\"{name}\"")));
                // a browser script may read the file name and the tag
                h.insert(names::ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static(EXPOSED));
                if let Some(t) = tag {
                    // the same model and arguments make the same file: a client asks with If-None-Match
                    h.insert(names::ETAG, header_value(&format!("\"{t}\"")));
                    h.insert(names::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
                }
                r
            }
            ReplyContent::File(c) => file(c, request)?,
            ReplyContent::NotModified(tag) => {
                let headers = [(names::ETAG, header_value(&format!("\"{tag}\""))), (names::ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static(EXPOSED))];
                (StatusCode::NOT_MODIFIED, headers).into_response()
            }
        })
    }
}

pub(super) fn json(status: StatusCode, v: &Json) -> Response {
    json_bytes(status, v.to_string().into_bytes())
}

/// Pre-serialised `application/json` bytes (may be empty).
pub(super) fn json_bytes(status: StatusCode, body: Vec<u8>) -> Response {
    (status, [(names::CONTENT_TYPE, "application/json")], body).into_response()
}

/// An error, answered as `{"error": {"code", "message"}}`.
pub(super) struct ApiError(OpError);

impl From<OpError> for ApiError {
    fn from(e: OpError) -> ApiError {
        ApiError(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(status_of(self.0.code)).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut r = json(status, &self.0.to_json());
        if status == StatusCode::UNAUTHORIZED {
            // RFC 6750: tell the client which scheme to use
            r.headers_mut().insert(names::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer realm=\"ifcnext\""));
        }
        r
    }
}

/// The HTTP status of an error code. Exhaustive: a new code must pick one.
fn status_of(code: ErrorCode) -> u16 {
    use ErrorCode::*;
    match code {
        BadRequest => 400,
        Unauthorized => 401,
        Forbidden => 403,
        NotFound | UnknownOp => 404,
        MethodNotAllowed => 405,
        Exists | Conflict => 409,
        PreconditionFailed => 412,
        TooLarge => 413,
        UnsupportedMediaType => 415,
        Ifc => 422,
        Busy => 503,
        RateLimited => 429,
        // a panic or a broken invariant is the server's fault; `unknown_tool`
        // is answered inside MCP (JSON-RPC -32602) and `bad_handle` exists
        // only in the browser module, so neither reaches HTTP
        Io | Panic | Internal | UnknownTool | BadHandle => 500,
    }
}
