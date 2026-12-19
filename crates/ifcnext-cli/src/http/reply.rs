//! Sending replies: their status, headers and body.

use super::checks::cors_headers;
use super::content::{send_content, Ndjson, EXPOSED};
use super::limits::Permits;
use super::Config;
use crate::httpd::{Header, Request, Response};
use crate::workspace::Content;
use ifcnext_ops::{ErrorCode, OpError, Records};
use serde_json::Value as Json;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What a route answers with (errors are `Err(OpError)`).
pub(super) enum Reply {
    /// A JSON document.
    Json(u16, Json),
    /// Pre-serialised `application/json` bytes (may be empty).
    Bytes(u16, Vec<u8>),
    /// A CORS preflight: 204 with these headers.
    Preflight(Vec<Header>),
    /// Records streamed as NDJSON (200).
    Stream(Records),
    /// A file to download (200): content type, file name, bytes, entity tag.
    Download(&'static str, String, Vec<u8>, Option<String>),
    /// A stored file or a model of the folder (200, 206 for a range, 304).
    File(Content),
    /// `304 Not Modified` for this entity tag.
    NotModified(String),
}

thread_local! {
    /// Headers every reply to this thread's request carries (the rate limit).
    static EXTRA: std::cell::RefCell<Vec<Header>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn set_extra(h: Vec<Header>) {
    EXTRA.with(|e| *e.borrow_mut() = h);
}

pub(super) fn header(k: &str, v: &str) -> Header {
    Header::new(k, v)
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

pub(super) fn with_cors<'a>(mut r: Response<'a>, req: &Request<'_>, cfg: &Config) -> Response<'a> {
    for h in cors_headers(req, cfg) {
        r = r.with_header(h);
    }
    for h in EXTRA.with(|e| e.borrow().clone()) {
        r = r.with_header(h);
    }
    r
}

/// Send what a route answered; the status and the bytes of the body.
pub(super) fn send_reply(req: Request<'_>, cfg: &Config, permits: &Permits, routed: Result<Reply, OpError>) -> (u16, usize) {
    match routed {
        Ok(Reply::Json(status, v)) => (status, send(req, cfg, status, v.to_string().into_bytes(), "application/json")),
        Ok(Reply::Bytes(status, body)) => (status, send(req, cfg, status, body, "application/json")),
        Ok(Reply::Download(ctype, name, body, tag)) => {
            let n = body.len();
            let mut r = Response::bytes(200, body).with_header(header("Content-Type", ctype)).with_header(header("Content-Disposition", &format!("attachment; filename=\"{name}\"")))
                // a browser script may read the file name and the tag
                .with_header(header("Access-Control-Expose-Headers", EXPOSED));
            if let Some(t) = tag {
                // the same model and arguments make the same file: a client asks with If-None-Match
                r = r.with_header(header("ETag", &format!("\"{t}\""))).with_header(header("Cache-Control", "private, no-cache"));
            }
            let r = with_cors(r, &req, cfg);
            let _ = req.respond(r);
            (200, n)
        }
        Ok(Reply::NotModified(tag)) => {
            let r = Response::empty(304).with_header(header("ETag", &format!("\"{tag}\""))).with_header(header("Access-Control-Expose-Headers", EXPOSED));
            let r = with_cors(r, &req, cfg);
            let _ = req.respond(r);
            (304, 0)
        }
        Ok(Reply::File(c)) => send_content(req, cfg, c),
        Ok(Reply::Preflight(headers)) => {
            let mut r = Response::empty(204);
            for h in headers {
                r = r.with_header(h);
            }
            let _ = req.respond(r);
            (204, 0)
        }
        Ok(Reply::Stream(recs)) => {
            let sent = AtomicUsize::new(0);
            let body = Ndjson::new(recs, permits, &sent);
            let r = Response::stream(200, body).with_header(header("Content-Type", "application/x-ndjson"));
            let r = with_cors(r, &req, cfg);
            let _ = req.respond(r);
            (200, sent.load(Ordering::Relaxed))
        }
        Err(e) => (status_of(e.code), send_err(req, cfg, &e)),
    }
}

/// Send a reply; the bytes of its body.
fn send(req: Request<'_>, cfg: &Config, status: u16, body: Vec<u8>, ctype: &str) -> usize {
    let n = body.len();
    let r = Response::bytes(status, body).with_header(header("Content-Type", ctype));
    let r = with_cors(r, &req, cfg);
    let _ = req.respond(r);
    n
}

/// Send an error reply; the bytes of its body.
pub(super) fn send_err(req: Request<'_>, cfg: &Config, e: &OpError) -> usize {
    let status = status_of(e.code);
    let body = e.to_json().to_string().into_bytes();
    let n = body.len();
    let mut r = Response::bytes(status, body).with_header(header("Content-Type", "application/json"));
    if status == 401 {
        // RFC 6750: tell the client which scheme to use
        r = r.with_header(header("WWW-Authenticate", "Bearer realm=\"ifcnext\""));
    }
    let r = with_cors(r, &req, cfg);
    let _ = req.respond(r);
    n
}
