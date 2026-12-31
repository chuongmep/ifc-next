//! What a request says: its path, query string and body.

use super::limits::HeldBodyBytes;
use super::reply::ApiError;
use super::App;
use crate::workspace::Session;
use axum::body::{Body, Bytes};
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::uri::PathAndQuery;
use axum::http::{HeaderMap, HeaderValue, Uri};
use http_body_util::BodyExt;
use ifcnext_ops::{args, ErrorCode, OpError};
use serde_json::{Map, Value as Json};
use std::io::{self, Read};
use std::time::Duration;

/// One read from a client that sends a body.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// The value of the first header `name`, if any (text).
pub(super) fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(text)
}

/// The value of a header, when it is text.
pub(super) fn text(value: &HeaderValue) -> Option<&str> {
    std::str::from_utf8(value.as_bytes()).ok()
}

/// The decoded path of a request, as download links sign it: `/v1/...`.
#[derive(Clone)]
pub(super) struct RoutePath(pub(super) String);

/// The path of `uri` (decoded), and `uri` as the router matches it: the path
/// of a file or a model, which may hold any number of `/`, is one segment, so
/// that `/v1/projects/{project}/models/{model}/versions` is a route.
/// `None` for a target that is no path (`GET example`).
pub(super) fn route_uri(uri: &Uri) -> Option<(RoutePath, Uri)> {
    if uri.path().is_empty() {
        return None;
    }
    let path = api_path(&percent_decode(uri.path(), false));
    let segments = segments(&path);
    let mut routed: String = segments.iter().map(|s| format!("/{}", percent_encode_segment(s))).collect();
    if let Some(q) = uri.query() {
        routed = format!("{routed}?{q}");
    }
    let routed = Uri::from(routed.parse::<PathAndQuery>().ok()?);
    Some((RoutePath(path), routed))
}

fn segments(path: &str) -> Vec<&str> {
    if let Some(file) = path.strip_prefix("/v1/files/").filter(|f| !f.is_empty()) {
        let sub = ["content", "link"].into_iter().find_map(|s| Some((file.strip_suffix(s)?.strip_suffix('/')?, s)));
        return match sub {
            Some((file, sub)) => vec!["v1", "files", file, sub],
            None => vec!["v1", "files", file],
        };
    }
    let path = path.trim_end_matches('/');
    let Some((project, models)) = path.strip_prefix("/v1/projects/").and_then(|p| p.split_once("/models/")).filter(|(p, _)| !p.contains('/')) else {
        return path.strip_prefix('/').unwrap_or(path).split('/').collect();
    };
    let models = models.trim_start_matches('/');
    // without an .ifc it is a folder
    let (model, sub) = models.split_at(model_end(models).unwrap_or(models.len()));
    let mut out = vec!["v1", "projects", project, "models", model];
    out.extend(sub.split('/').filter(|s| !s.is_empty()));
    out
}

/// Whether `path` names a model (else a folder).
pub(super) fn is_model_path(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".ifc")
}

/// Where the model's path ends in `models`: after its `.ifc`; what follows
/// names what to do with it. `None` when it names no model.
fn model_end(models: &str) -> Option<usize> {
    let mut at = 0;
    for seg in models.split('/') {
        at += seg.len();
        if is_model_path(seg) {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// The route of a request path: the API is under `/api/v1` (and, as in
/// 0.4 and before, under `/v1`), so a proxy on a domain may send it `/api/*` alone;
/// `/api/health` and `/api/mcp` are `/health` and `/mcp`. Routes are
/// matched on what follows: `/v1/...`, `/health`, `/mcp`.
pub(super) fn api_path(path: &str) -> String {
    match path.strip_prefix("/api") {
        Some(p) if p == "/health" || p == "/mcp" || p == "/v1" || p.starts_with("/v1/") => p.to_string(),
        _ => path.to_string(),
    }
}

/// `expires` and `sig` of a download link, from a query string.
pub(super) fn link_params(query: &str) -> Option<(&str, &str)> {
    let get = |k: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(n, _)| *n == k).map(|(_, v)| v));
    match (get("expires"), get("sig")) {
        (Some(e), Some(s)) => Some((e, s)),
        // half a link is still a link: refused, not taken for something else
        (Some(e), None) => Some((e, "")),
        (None, Some(s)) => Some(("", s)),
        (None, None) => None,
    }
}

/// Query string to arguments. List arguments ([`args::LIST_ARGS`]) take
/// comma-separated values and may repeat; `where` only repeats (filters may
/// contain commas).
pub(super) fn query_args(q: &str) -> Result<Map<String, Json>, OpError> {
    let mut m = Map::new();
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let (k, v) = (percent_decode(k, true), percent_decode(v, true));
        if k == args::FILTER_ARG || args::LIST_ARGS.contains(&k.as_str()) {
            let parts = args::split_list(&k, &v);
            let arr = m.entry(k.clone()).or_insert_with(|| Json::Array(Vec::new()));
            for p in parts {
                let item = if k == "ids" {
                    Json::from(p.parse::<u64>().map_err(|_| OpError::new(ErrorCode::BadRequest, format!("ids must be integers: {p:?}")))?)
                } else {
                    Json::String(p)
                };
                if let Json::Array(a) = arr {
                    a.push(item);
                }
            }
        } else if k == "limit" || k == "offset" {
            let n = v.parse::<u64>().map_err(|_| OpError::new(ErrorCode::BadRequest, format!("{k} must be an integer: {v:?}")))?;
            m.insert(k, Json::from(n));
        } else {
            m.insert(k, Json::String(v));
        }
    }
    Ok(m)
}

/// `%XX` escapes; `+` is a space only in query strings (form encoding), never in paths.
pub(super) fn percent_decode(s: &str, plus_as_space: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' if plus_as_space => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(x) => {
                        out.push(x);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A path segment, percent-encoded (unreserved characters as they are).
pub(super) fn percent_encode_segment(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The media type of the body must be `application/json` (parameters such as `charset` are ignored).
fn check_content_type(headers: &HeaderMap) -> Result<(), OpError> {
    let ct = header(headers, "Content-Type").unwrap_or("");
    if ct.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json") {
        Ok(())
    } else {
        Err(OpError::new(ErrorCode::UnsupportedMediaType, format!("Content-Type must be application/json (got {ct:?})")))
    }
}

/// `Content-Length`, when the body has one (not chunked).
pub(super) fn body_length(headers: &HeaderMap) -> Option<u64> {
    header(headers, "Content-Length")?.parse().ok()
}

/// The next bytes of a body, `None` at its end.
async fn next_chunk(body: &mut Body) -> io::Result<Option<Bytes>> {
    loop {
        let frame = tokio::time::timeout(READ_TIMEOUT, body.frame()).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the client stopped sending"))?;
        let Some(frame) = frame else { return Ok(None) };
        // a frame without data holds trailers, which are ignored
        if let Ok(data) = frame.map_err(io::Error::other)?.into_data() {
            return Ok(Some(data));
        }
    }
}

/// A body read by blocking code: on a thread of [`super::blocking`] only.
pub(super) struct BodyReader {
    body: Body,
    chunk: Bytes,
    runtime: tokio::runtime::Handle,
}

impl BodyReader {
    pub(super) fn new(body: Body) -> BodyReader {
        BodyReader { body, chunk: Bytes::new(), runtime: tokio::runtime::Handle::current() }
    }
}

impl Read for BodyReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.chunk.is_empty() {
            match self.runtime.block_on(next_chunk(&mut self.body))? {
                Some(c) => self.chunk = c,
                None => return Ok(0),
            }
        }
        let n = buf.len().min(self.chunk.len());
        buf[..n].copy_from_slice(&self.chunk.split_to(n));
        Ok(n)
    }
}

/// An `application/json` body of at most `LIMIT` bytes, and its share of the
/// memory for bodies: keep [`HeldBodyBytes`] while the request is answered.
pub(super) struct JsonBytes<const LIMIT: usize>(pub(super) Vec<u8>, pub(super) HeldBodyBytes);

impl<const LIMIT: usize> FromRequest<App> for JsonBytes<LIMIT> {
    type Rejection = ApiError;
    async fn from_request(req: Request, _: &App) -> Result<Self, ApiError> {
        check_content_type(req.headers())?;
        let length = body_length(req.headers());
        // refused before a byte is read: the connection then closes instead of skipping it
        if let Some(n) = length.filter(|&n| n > LIMIT as u64) {
            return Err(OpError::new(ErrorCode::TooLarge, format!("request body of {n} bytes is over {LIMIT} bytes")).into());
        }
        // the bytes it will hold: its length, or (chunked) as many as it may send
        let held = HeldBodyBytes::take(length.map_or(LIMIT, |n| n as usize))?;
        let mut body = req.into_body();
        let mut out = Vec::new();
        while let Some(chunk) = next_chunk(&mut body).await.map_err(|e| OpError::new(ErrorCode::BadRequest, format!("cannot read the request body: {e}")))? {
            if out.len() + chunk.len() > LIMIT {
                return Err(OpError::new(ErrorCode::TooLarge, format!("request body over {LIMIT} bytes")).into());
            }
            out.extend_from_slice(&chunk);
        }
        Ok(JsonBytes(out, held))
    }
}

/// Largest body of a request that changes a project or a key.
pub(super) const SMALL_BODY_LIMIT: usize = 64 << 10;

/// The JSON object of a request body (none: an empty object).
pub(super) struct JsonBody<const LIMIT: usize>(pub(super) Map<String, Json>, pub(super) HeldBodyBytes);

impl<const LIMIT: usize> FromRequest<App> for JsonBody<LIMIT> {
    type Rejection = ApiError;
    async fn from_request(req: Request, app: &App) -> Result<Self, ApiError> {
        let JsonBytes(body, held) = JsonBytes::<LIMIT>::from_request(req, app).await?;
        if body.iter().all(u8::is_ascii_whitespace) {
            return Ok(JsonBody(Map::new(), held));
        }
        match serde_json::from_slice::<Json>(&body) {
            Ok(Json::Object(m)) => Ok(JsonBody(m, held)),
            Ok(_) => Err(OpError::new(ErrorCode::BadRequest, "the body must be a JSON object").into()),
            Err(e) => Err(OpError::new(ErrorCode::BadRequest, format!("body is not JSON: {e}")).into()),
        }
    }
}

/// The arguments of the query string (see [`query_args`]).
pub(super) struct Query(pub(super) Map<String, Json>);

impl FromRequestParts<App> for Query {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, _: &App) -> Result<Self, ApiError> {
        Ok(Query(query_args(parts.uri.query().unwrap_or(""))?))
    }
}

/// The workspace as the request's caller sees it (set by [`super::auth`]).
impl FromRequestParts<App> for Session {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, _: &App) -> Result<Self, ApiError> {
        parts.extensions.get::<Session>().cloned().ok_or_else(|| OpError::new(ErrorCode::Unauthorized, "not authenticated").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn query_strings() {
        let a = query_args("model=a%20b.ifc&types=IfcWall,IfcSlab&types=IfcDoor&where=name~a,b&where=storey%3DLevel+1&limit=5&ids=1,2").unwrap();
        assert_eq!(a["model"], "a b.ifc");
        assert_eq!(a["types"], json!(["IfcWall", "IfcSlab", "IfcDoor"]));
        assert_eq!(a["where"], json!(["name~a,b", "storey=Level 1"]));
        assert_eq!(a["limit"], 5);
        assert_eq!(a["ids"], json!([1, 2]));
        assert!(query_args("limit=x").is_err());
        assert_eq!(percent_decode("%41%zz%4", true), "A%zz%4");
        assert_eq!(percent_decode("/api/v1/files/a+b%20c.ifc", false), "/api/v1/files/a+b c.ifc");
        assert_eq!(percent_decode("a+b", true), "a b");
    }

    #[test]
    fn paths_of_files_and_models_are_one_segment() {
        let route = |p: &str| route_uri(&p.parse().unwrap()).map(|(d, u)| (d.0, u.to_string())).unwrap();
        for (path, routed) in [
            ("/", "/"),
            ("/api/health", "/health"),
            ("/api/v1/count?model=a%20b.ifc", "/v1/count?model=a%20b.ifc"),
            ("/v1/projects/", "/v1/projects"),
            ("/api/v1/projects/p", "/v1/projects/p"),
            ("/api/v1/projects/p/models/", "/v1/projects/p/models"),
            ("/api/v1/projects/p/models/Block%20A/a.ifc", "/v1/projects/p/models/Block%20A%2Fa.ifc"),
            ("/api/v1/projects/p/models/A/a.IFC/versions?limit=1", "/v1/projects/p/models/A%2Fa.IFC/versions?limit=1"),
            ("/api/v1/projects/p/models/A%2Fa.ifc/count", "/v1/projects/p/models/A%2Fa.ifc/count"),
            ("/api/v1/projects/p/models/a.ifc/x/y", "/v1/projects/p/models/a.ifc/x/y"),
            ("/api/v1/projects/p/models/A/B", "/v1/projects/p/models/A%2FB"),
            ("/api/v1/files/p/A/a.ifc", "/v1/files/p%2FA%2Fa.ifc"),
            ("/api/v1/files/p/a.ifc/content?sig=x", "/v1/files/p%2Fa.ifc/content?sig=x"),
            ("/api/v1/files/content", "/v1/files/content"),
            ("/api/v1/files/a+b.ifc/link", "/v1/files/a%2Bb.ifc/link"),
        ] {
            assert_eq!(route(path).1, routed, "{path}");
        }
        assert_eq!(route("/api/v1/files/A%20B/a.ifc/content").0, "/v1/files/A B/a.ifc/content");
    }
}
