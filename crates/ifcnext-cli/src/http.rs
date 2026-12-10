//! `ifcnext serve`: the HTTP API (and MCP over HTTP at /mcp).
//!
//!   GET  /health                      liveness, no auth
//!   GET  /v1/models                   IFC files in the served folder
//!   GET  /v1/{op}?model=..&types=..   any operation; arguments from the query string
//!   POST /v1/{op}                     any operation; arguments as a JSON body
//!   PUT  /v1/files/{path}             upload an .ifc file (only with --allow-upload)
//!   POST /mcp                         Model Context Protocol (JSON-RPC), unless --no-mcp
//!
//! One-reply operations answer `application/json`; `elements` and `entities`
//! stream `application/x-ndjson`, one record per line, so memory stays flat on
//! any model size. Errors are `{"error":{"code","message"}}` with an HTTP status.
//!
//! Browser protection (a web page must not be able to drive a local server,
//! which needs no token): on a loopback address the `Host` header must name
//! the loopback (`localhost`, `127.0.0.1`, `[::1]`) with the server's port,
//! which defeats DNS rebinding; a request with an `Origin` header must come
//! from the server's own origin or one given with `--cors`; request bodies
//! must be `application/json` (uploads: `application/octet-stream`), which
//! no HTML form can send; writes (`create`, `edit`) need POST.

use crate::mcp;
use crate::workspace::{Workspace, STREAM_OPS};
use ifcnext_ops::{OpError, Records};
use serde_json::{json, Map, Value as Json};
use std::io::{self, Read};
use std::sync::Arc;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

pub struct Config {
    pub bind: String,
    pub token: Option<String>,
    /// Origins (exact, e.g. `https://app.example.com`) that browsers may call from; `*` (any) needs a token.
    pub cors: Vec<String>,
    pub workers: usize,
    pub allow_upload: bool,
    pub max_upload_bytes: u64,
    pub mcp: bool,
    /// Bound to a loopback address: the `Host` header is checked.
    pub local: bool,
    /// The port listened on (filled in by [`run`]).
    pub port: u16,
}

/// Whether a `--bind` host is a loopback address.
pub fn is_loopback(host: &str) -> bool {
    let h = host.trim_matches(['[', ']']);
    h.eq_ignore_ascii_case("localhost") || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// `--cors` values: a comma-separated list of origins, or `*`.
pub fn parse_cors(v: Option<&str>) -> Vec<String> {
    v.map(|s| s.split(',').map(|o| o.trim().trim_end_matches('/').to_string()).filter(|o| !o.is_empty()).collect()).unwrap_or_default()
}

pub fn run(ws: Arc<Workspace>, mut cfg: Config) -> io::Result<()> {
    let server = Arc::new(Server::http(&cfg.bind).map_err(|e| io::Error::new(io::ErrorKind::AddrInUse, format!("cannot listen on {}: {e}", cfg.bind)))?);
    cfg.port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
    eprintln!(
        "ifcnext {} serving {} on http://{} (auth: {}, mcp: {}, uploads: {})",
        env!("CARGO_PKG_VERSION"),
        ws.root_display(),
        cfg.bind,
        if cfg.token.is_some() { "bearer token" } else { "none" },
        if cfg.mcp { "/mcp" } else { "off" },
        if cfg.allow_upload { "on" } else { "off" },
    );
    let cfg = Arc::new(cfg);
    let workers: Vec<_> = (0..cfg.workers.max(1))
        .map(|_| {
            let (server, ws, cfg) = (server.clone(), ws.clone(), cfg.clone());
            std::thread::spawn(move || {
                while let Ok(req) = server.recv() {
                    // a panic in one request must not take the worker down
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(&ws, &cfg, req)));
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    Ok(())
}

fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).expect("valid header")
}

fn status_of(code: &str) -> u16 {
    match code {
        "bad_request" | "bad_input" => 400,
        "unauthorized" => 401,
        "forbidden" => 403,
        "not_found" | "unknown_op" => 404,
        "method_not_allowed" => 405,
        "exists" => 409,
        "too_large" => 413,
        "unsupported_media_type" => 415,
        "ifc" => 422,
        _ => 500,
    }
}

/// The value of header `name`, if present.
fn header_value<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}

/// CORS headers for a request from an origin given with `--cors` (none otherwise:
/// the browser then keeps the reply from the page).
fn cors_headers(req: &Request, cfg: &Config) -> Vec<Header> {
    let Some(origin) = header_value(req, "Origin") else { return vec![] };
    let allow = if cfg.cors.iter().any(|c| c == "*") {
        "*".to_string()
    } else if cfg.cors.iter().any(|c| c.eq_ignore_ascii_case(origin)) {
        origin.to_string()
    } else {
        return vec![];
    };
    vec![header("Access-Control-Allow-Origin", &allow), header("Vary", "Origin")]
}

fn with_cors<R: Read>(mut r: Response<R>, req: &Request, cfg: &Config) -> Response<R> {
    for h in cors_headers(req, cfg) {
        r = r.with_header(h);
    }
    r
}

fn send(req: Request, cfg: &Config, status: u16, body: Vec<u8>, ctype: &str) {
    let r = Response::from_data(body).with_status_code(StatusCode(status)).with_header(header("Content-Type", ctype));
    let r = with_cors(r, &req, cfg);
    let _ = req.respond(r);
}

/// `Host` and `Origin` checks (see the module documentation).
fn check_host_and_origin(req: &Request, cfg: &Config) -> Result<(), OpError> {
    let host = header_value(req, "Host").map(str::trim);
    if cfg.local {
        // clients without a Host header (HTTP/1.0 tools) are not browsers
        if let Some(h) = host {
            if !local_host_ok(h, cfg.port) {
                return Err(OpError::new("forbidden", format!("Host {h:?} is not this server: use http://localhost:{0}, http://127.0.0.1:{0} or http://[::1]:{0}", cfg.port)));
            }
        }
    }
    let Some(origin) = header_value(req, "Origin") else { return Ok(()) };
    let origin = origin.trim();
    let own = |o: &str| -> bool {
        if cfg.local {
            ["localhost", "127.0.0.1", "[::1]"].iter().any(|n| o.eq_ignore_ascii_case(&format!("http://{n}:{}", cfg.port)) || (cfg.port == 80 && o.eq_ignore_ascii_case(&format!("http://{n}"))))
        } else {
            host.is_some_and(|h| o.eq_ignore_ascii_case(&format!("http://{h}")) || o.eq_ignore_ascii_case(&format!("https://{h}")))
        }
    };
    if own(origin) || cfg.cors.iter().any(|c| c == "*" || c.eq_ignore_ascii_case(origin)) {
        Ok(())
    } else {
        Err(OpError::new("forbidden", format!("requests from origin {origin:?} are not allowed (start the server with --cors {origin} to allow a browser app)")))
    }
}

/// `localhost:PORT`, `127.0.0.1:PORT` or `[::1]:PORT` (the port may be left out for 80).
fn local_host_ok(h: &str, port: u16) -> bool {
    let (name, p) = match h.rsplit_once(':') {
        Some((n, p)) if !p.contains(']') => (n, Some(p)),
        _ => (h, None),
    };
    let port_ok = match p {
        Some(p) => p.parse::<u16>() == Ok(port),
        None => port == 80,
    };
    port_ok && (name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1" || name == "[::1]")
}

/// The media type of the body must be one of `allowed` (parameters such as `charset` are ignored).
fn check_content_type(req: &Request, allowed: &[&str]) -> Result<(), OpError> {
    let ct = header_value(req, "Content-Type").unwrap_or("");
    let media = ct.split(';').next().unwrap_or("").trim();
    if allowed.iter().any(|a| media.eq_ignore_ascii_case(a)) {
        Ok(())
    } else {
        Err(OpError::new("unsupported_media_type", format!("Content-Type must be {} (got {:?})", allowed.join(" or "), ct)))
    }
}

fn send_json(req: Request, cfg: &Config, status: u16, v: &Json) {
    send(req, cfg, status, v.to_string().into_bytes(), "application/json");
}

fn send_err(req: Request, cfg: &Config, e: &OpError) {
    send_json(req, cfg, status_of(e.code), &e.to_json());
}

/// Records as NDJSON; an error after the first record becomes the last line.
struct Ndjson {
    recs: Records,
    buf: Vec<u8>,
    pos: usize,
    done: bool,
}

impl Read for Ndjson {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos == self.buf.len() {
            if self.done {
                return Ok(0);
            }
            self.pos = 0;
            match self.recs.next() {
                Some(Ok(o)) => self.buf = o.json,
                Some(Err(e)) => {
                    self.buf = e.to_json().to_string().into_bytes();
                    self.done = true;
                }
                None => {
                    self.buf.clear();
                    self.done = true;
                    return Ok(0);
                }
            }
            self.buf.push(b'\n');
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

fn authorized(req: &Request, cfg: &Config) -> bool {
    let Some(token) = &cfg.token else { return true };
    let want = format!("Bearer {token}");
    req.headers().iter().any(|h| h.field.equiv("Authorization") && ct_eq(h.value.as_str().as_bytes(), want.as_bytes()))
}

/// Constant-time comparison (the token must not leak through timing).
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn read_body(req: &mut Request, limit: usize) -> Result<Vec<u8>, OpError> {
    let mut body = Vec::new();
    req.as_reader().take(limit as u64 + 1).read_to_end(&mut body).map_err(|e| OpError::new("io", e.to_string()))?;
    if body.len() > limit {
        return Err(OpError::new("too_large", format!("request body over {limit} bytes")));
    }
    Ok(body)
}

fn handle(ws: &Workspace, cfg: &Config, mut req: Request) {
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let path = percent_decode(path);
    let method = req.method().clone();

    // before anything else: a browser page from elsewhere (or a rebound DNS name) gets nothing
    if let Err(e) = check_host_and_origin(&req, cfg) {
        return send_err(req, cfg, &e);
    }
    if method == Method::Options {
        let mut r = Response::empty(StatusCode(204));
        let cors = cors_headers(&req, cfg);
        if !cors.is_empty() {
            for h in cors {
                r = r.with_header(h);
            }
            r = r
                .with_header(header("Access-Control-Allow-Methods", "GET, POST, PUT, OPTIONS"))
                .with_header(header("Access-Control-Allow-Headers", "Authorization, Content-Type, Mcp-Session-Id, Mcp-Protocol-Version"));
        }
        let _ = req.respond(r);
        return;
    }
    if path == "/health" || path == "/" {
        let v = json!({
            "name": "ifcnext",
            "version": env!("CARGO_PKG_VERSION"),
            "status": "ok",
            "endpoints": ["GET /v1/models", "GET|POST /v1/{op}", "PUT /v1/files/{path}", "POST /mcp"],
        });
        return send_json(req, cfg, 200, &v);
    }
    if !authorized(&req, cfg) {
        return send_err(req, cfg, &OpError::new("unauthorized", "missing or wrong bearer token (Authorization: Bearer <token>)"));
    }

    if path == "/mcp" {
        if !cfg.mcp {
            return send_err(req, cfg, &OpError::new("not_found", "MCP is disabled (--no-mcp)"));
        }
        if method != Method::Post {
            return send_err(req, cfg, &OpError::new("method_not_allowed", "MCP over HTTP: POST JSON-RPC messages to /mcp"));
        }
        if let Err(e) = check_content_type(&req, &["application/json"]) {
            return send_err(req, cfg, &e);
        }
        let body = match read_body(&mut req, 1 << 20) {
            Ok(b) => b,
            Err(e) => return send_err(req, cfg, &e),
        };
        return match mcp::handle_bytes(ws, &body) {
            Some(reply) => send(req, cfg, 200, reply.into_bytes(), "application/json"),
            None => send(req, cfg, 202, Vec::new(), "application/json"),
        };
    }

    let Some(rest) = path.strip_prefix("/v1/") else {
        return send_err(req, cfg, &OpError::new("not_found", format!("no route {path}; see GET /")));
    };

    if let Some(file) = rest.strip_prefix("files/") {
        if method != Method::Put {
            return send_err(req, cfg, &OpError::new("method_not_allowed", "upload with PUT /v1/files/{path}"));
        }
        if !cfg.allow_upload {
            return send_err(req, cfg, &OpError::new("forbidden", "uploads are disabled (start the server with --allow-upload)"));
        }
        if let Err(e) = check_content_type(&req, &["application/octet-stream", "application/json"]) {
            return send_err(req, cfg, &e);
        }
        let file = file.to_string();
        let r = ws.upload(&file, req.as_reader(), cfg.max_upload_bytes);
        return match r {
            Ok(v) => send_json(req, cfg, 201, &v),
            Err(e) => send_err(req, cfg, &e),
        };
    }

    let op = rest.trim_end_matches('/').to_string();
    let mut args = match query_args(query) {
        Ok(a) => a,
        Err(e) => return send_err(req, cfg, &e),
    };
    match method {
        Method::Get if matches!(op.as_str(), "create" | "edit") => {
            return send_err(req, cfg, &OpError::new("method_not_allowed", format!("{op} writes files: POST /v1/{op} with a JSON body")));
        }
        Method::Get => {}
        Method::Post => {
            if let Err(e) = check_content_type(&req, &["application/json"]) {
                return send_err(req, cfg, &e);
            }
            let body = match read_body(&mut req, 16 << 20) {
                Ok(b) => b,
                Err(e) => return send_err(req, cfg, &e),
            };
            if !body.iter().all(u8::is_ascii_whitespace) {
                match serde_json::from_slice::<Json>(&body) {
                    Ok(Json::Object(m)) => args.extend(m),
                    Ok(_) => return send_err(req, cfg, &OpError::new("bad_request", "the body must be a JSON object of arguments")),
                    Err(e) => return send_err(req, cfg, &OpError::new("bad_request", format!("body is not JSON: {e}"))),
                }
            }
        }
        _ => return send_err(req, cfg, &OpError::new("method_not_allowed", "use GET or POST")),
    }
    args.insert("op".into(), Json::String(op.clone()));
    let args = Json::Object(args);

    if STREAM_OPS.contains(&op.as_str()) {
        match ws.stream(&op, &args) {
            Ok(recs) => {
                let body = Ndjson { recs, buf: Vec::new(), pos: 0, done: false };
                let r = Response::new(StatusCode(200), vec![header("Content-Type", "application/x-ndjson")], body, None, None);
                let r = with_cors(r, &req, cfg);
                let _ = req.respond(r);
            }
            Err(e) => send_err(req, cfg, &e),
        }
    } else {
        match ws.call(&op, &args) {
            Ok(v) => send_json(req, cfg, 200, &v),
            Err(e) => send_err(req, cfg, &e),
        }
    }
}

/// Query string to arguments. List arguments take comma-separated values and
/// may repeat; `where` only repeats (filters may contain commas).
fn query_args(q: &str) -> Result<Map<String, Json>, OpError> {
    const LISTS: &[&str] = &["types", "select", "by", "sum", "ids"];
    let mut m = Map::new();
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let (k, v) = (percent_decode(k), percent_decode(v));
        if k == "where" || LISTS.contains(&k.as_str()) {
            let parts: Vec<String> = if k == "where" { vec![v] } else { v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect() };
            let arr = m.entry(k.clone()).or_insert_with(|| Json::Array(Vec::new()));
            for p in parts {
                let item = if k == "ids" {
                    Json::from(p.parse::<u64>().map_err(|_| OpError::new("bad_request", format!("ids must be integers: {p:?}")))?)
                } else {
                    Json::String(p)
                };
                if let Json::Array(a) = arr {
                    a.push(item);
                }
            }
        } else if k == "limit" {
            let n = v.parse::<u64>().map_err(|_| OpError::new("bad_request", format!("limit must be an integer: {v:?}")))?;
            m.insert(k, Json::from(n));
        } else {
            m.insert(k, Json::String(v));
        }
    }
    Ok(m)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_strings() {
        let a = query_args("model=a%20b.ifc&types=IfcWall,IfcSlab&types=IfcDoor&where=name~a,b&where=storey%3DLevel+1&limit=5&ids=1,2").unwrap();
        assert_eq!(a["model"], "a b.ifc");
        assert_eq!(a["types"], json!(["IfcWall", "IfcSlab", "IfcDoor"]));
        assert_eq!(a["where"], json!(["name~a,b", "storey=Level 1"]));
        assert_eq!(a["limit"], 5);
        assert_eq!(a["ids"], json!([1, 2]));
        assert!(query_args("limit=x").is_err());
        assert_eq!(percent_decode("%41%zz%4"), "A%zz%4");
    }

    #[test]
    fn host_and_bind_checks() {
        assert!(local_host_ok("localhost:8080", 8080));
        assert!(local_host_ok("127.0.0.1:8080", 8080));
        assert!(local_host_ok("[::1]:8080", 8080));
        assert!(local_host_ok("localhost", 80));
        assert!(!local_host_ok("localhost", 8080));
        assert!(!local_host_ok("localhost:8081", 8080));
        assert!(!local_host_ok("evil.example:8080", 8080));
        assert!(!local_host_ok("localhost.evil.example:8080", 8080));
        assert!(!local_host_ok("[::1]", 8080));
        assert!(is_loopback("127.0.0.1") && is_loopback("localhost") && is_loopback("[::1]") && is_loopback("127.0.0.2"));
        assert!(!is_loopback("0.0.0.0") && !is_loopback("192.168.1.2") && !is_loopback("[::]"));
        assert_eq!(parse_cors(Some("https://a.example/, http://b.example:3000")), ["https://a.example", "http://b.example:3000"]);
        assert!(parse_cors(None).is_empty());
    }

    #[test]
    fn token_compare() {
        assert!(ct_eq(b"Bearer abc", b"Bearer abc"));
        assert!(!ct_eq(b"Bearer abd", b"Bearer abc"));
        assert!(!ct_eq(b"Bearer ab", b"Bearer abc"));
    }
}
