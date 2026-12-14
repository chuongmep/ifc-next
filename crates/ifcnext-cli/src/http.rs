//! `ifcnext serve`: the HTTP API (and MCP over HTTP at /mcp).
//!
//!   GET  /health                      liveness, no auth
//!   GET  /api/v1/auth/status              who the caller is (its key, permissions, scopes)
//!   GET|POST /api/v1/auth/api-keys, GET|DELETE /api/v1/auth/api-keys/{key_id}   API keys (admin)
//!   GET|POST /api/v1/projects             the projects the caller may see; create one (admin)
//!   GET|PATCH|DELETE /api/v1/projects/{p} a project; change it; delete it (?cascade=true: its models too) (admin)
//!   GET  /api/v1/projects/{p}/models      its models: limit, offset, search, sort_by, order, fields
//!   PUT|GET|DELETE /api/v1/projects/{p}/models/{path}   upload a version; its record; delete
//!   GET  /api/v1/projects/{p}/models/{path}/versions|content   its versions; its bytes (?version=N)
//!   GET|POST /api/v1/projects/{p}/models/{path}/{op}    an operation on the model
//!   GET  /api/v1/models                   the models: files written through the API, IFC files in the folder
//!   GET  /api/v1/{op}?model=..&types=..   any operation; arguments from the query string
//!   POST /api/v1/{op}                     any operation; arguments as a JSON body
//!   PUT  /api/v1/files/{path}             upload an .ifc file: a new version of `path` (--allow-upload)
//!   GET  /api/v1/files/{id|path}          a file's record, or the versions of a path
//!   GET  /api/v1/files/{id|path}/content  a file's bytes (a path: its latest version)
//!   DELETE /api/v1/files/{id|path}        delete a version, or every version of a path (--allow-upload)
//!   POST /api/v1/clash                    clash detection: {"model"|"models", "tests"}
//!   POST /api/v1/validate                 rule-based data checks: {"model", "rules"|"rules_file", ..}
//!   POST /api/v1/evaluate                 a formula's value per element: {"model", "formula", "types"?, "where"?}
//!   POST /api/v1/validate_check           compile a formula, no model: {"formula"}
//!   GET  /api/v1/convert?model=..&format=.. the model in another format, as a download
//!   POST /api/v1/convert                  {"model", "output", ..}: written in the folder (--allow-write)
//!   POST /mcp                         Model Context Protocol (JSON-RPC), unless --no-mcp
//!
//! One-reply operations answer `application/json`; `elements` and `entities`
//! stream `application/x-ndjson`, one record per line, so memory stays flat on
//! any model size. Errors are `{"error":{"code","message"}}` with an HTTP status.
//!
//! Browser protection (a web page must not be able to drive a local server,
//! which needs no token): on a loopback address without a token the `Host` header must name
//! the loopback (`localhost`, `127.0.0.1`, `[::1]`) with the server's port,
//! which defeats DNS rebinding; a request with an `Origin` header must come
//! from the server's own origin or one given with `--cors`; request bodies
//! must be `application/json`, which no HTML form can send; writes
//! (`create`, `edit`) need POST; uploads and deletes need PUT and DELETE,
//! which no form sends either (a script from elsewhere is stopped by the
//! `Origin` check, and its browser asks first: CORS preflight).
//!
//! Models are named by path or by the id of a file (see [`crate::files`]):
//! `model=Project/A/ARC.ifc` is its latest version, `model=<id>` one version.
//!
//! The HTTP/1.1 protocol itself is [`crate::httpd`]: request heads, bodies
//! and connections are bounded there, before any of the checks above.
//!
//! Every request but `/health` and a preflight is authenticated (`X-API-Key`
//! or `Authorization: Bearer`): the server's token (`--token`: an admin), an
//! API key (`ifk_...`, see [`crate::access`]: what it may read and write), or
//! nothing on a server without a token. Then it is counted (`--rate-limit` a
//! minute per key, `--rate-limit-anonymous` per client address without one
//! and for wrong credentials; the server's token is not counted): over
//! the limit it gets `429 rate_limited` and `Retry-After`. Every reply says
//! where the caller stands: `RateLimit-Limit`, `RateLimit-Remaining`,
//! `RateLimit-Reset` (seconds).
//!
//! Each request is logged at `info` (`-v`): method, path without the query
//! string, status, time and bytes sent; never headers, tokens or queries.

use crate::access::{self, Caller};
use crate::mcp;
use crate::workspace::{in_use, Workspace, STREAM_OPS};
use ifcnext_ops::{args, ErrorCode, OpError, Records};
use serde_json::{json, Map, Value as Json};
use std::io::{self, Read};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use crate::httpd::{Header, Request, Response, Server};

pub struct Config {
    /// The environment (`[env.NAME]` of an `ifcnext.toml`; `default` without one).
    pub name: String,
    pub bind: String,
    pub token: Option<String>,
    /// The admin's login (`POST /api/v1/auth/login`), when configured.
    pub admin: Option<Arc<crate::login::Admin>>,
    /// Signs and checks download links (`GET .../link`).
    pub links: crate::login::LazyLinks,
    /// Origins (exact, e.g. `https://app.example.com`) that browsers may call from; `*` (any) needs a token.
    pub cors: Vec<String>,
    pub workers: usize,
    pub allow_upload: bool,
    pub max_upload_bytes: u64,
    pub mcp: bool,
    /// A loopback address without a token (not behind a proxy): the `Host` header is checked.
    pub local: bool,
    /// The port listened on (filled in by [`run`]).
    pub port: u16,
    /// Connections served at once; more get a 503 (`--max-connections`).
    pub max_connections: usize,
    /// Requests per minute per API key (`--rate-limit`; 0: none).
    pub rate_limit: u32,
    /// Requests per minute per client address without a key, and for wrong
    /// credentials (`--rate-limit-anonymous`; 0: none).
    pub rate_limit_anonymous: u32,
}

impl Config {
    /// Whether requests must authenticate (a token, or an admin login, is configured).
    pub fn auth_enabled(&self) -> bool {
        self.token.is_some() || self.admin.is_some()
    }
}

/// What a server accepts, for its start-up line: `token, admin login and API keys`.
pub fn auth_label(cfg: &Config) -> String {
    match (cfg.token.is_some(), cfg.admin.is_some()) {
        (true, true) => "token, admin login and API keys".into(),
        (true, false) => "token and API keys".into(),
        (false, true) => "admin login and API keys".into(),
        (false, false) => "none".into(),
    }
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
    let server = Server::bind(&cfg.bind, cfg.max_connections).map_err(|e| io::Error::new(e.kind(), format!("cannot listen on {}: {e}", cfg.bind)))?;
    let local = server.local_addr().ok();
    cfg.port = local.map(|a| a.port()).unwrap_or(0);
    // the address actually bound: with `--bind 127.0.0.1:0` it names the port the OS picked
    eprintln!(
        "ifcnext {} {}serving {} on http://{} (api: /api/v1, auth: {}, mcp: {}, uploads: {}, writes: {}, rate limit: {})",
        env!("CARGO_PKG_VERSION"),
        if cfg.name == "default" { String::new() } else { format!("[env.{}] ", cfg.name) },
        ws.root_display(),
        local.map(|a| a.to_string()).unwrap_or_else(|| cfg.bind.clone()),
        auth_label(&cfg),
        if cfg.mcp { "/mcp" } else { "off" },
        if cfg.allow_upload { "on" } else { "off" },
        if ws.is_writable() { "on" } else { "off" },
        rate_limits(&cfg),
    );
    // Every connection gets its own thread (at most `max_connections`; see
    // `httpd`), so a client that stalls while sending a body (or reading a
    // reply) holds only that thread: /health and other requests keep being
    // answered. The work on models (opening, queries, writes) is limited to
    // `workers` requests at a time by `permits`.
    let permits = Permits::new(cfg.workers.max(1));
    let limiter = Limiter::default();
    server.run(move |req| handle(&ws, &cfg, &permits, &limiter, req))
}

/// Requests counted per caller (a token bucket each): `limit` a minute, as
/// many at once (a burst) after a quiet minute.
#[derive(Default)]
struct Limiter {
    buckets: Mutex<std::collections::HashMap<String, (f64, std::time::Instant)>>,
}

/// Callers counted at once; past it the full buckets (quiet callers) are dropped.
const MAX_BUCKETS: usize = 10_000;

impl Limiter {
    /// Count one request of `who`: `Ok(remaining)`, or `Err(seconds to wait)`.
    fn take(&self, who: &str, limit: u32) -> Result<u32, u64> {
        let now = std::time::Instant::now();
        let per_sec = f64::from(limit) / 60.0;
        let full = f64::from(limit);
        let mut b = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if b.len() >= MAX_BUCKETS && !b.contains_key(who) {
            b.retain(|_, (tokens, at)| *tokens + now.duration_since(*at).as_secs_f64() * per_sec < full);
        }
        let (tokens, at) = b.entry(who.to_string()).or_insert((full, now));
        *tokens = (*tokens + now.duration_since(*at).as_secs_f64() * per_sec).min(full);
        *at = now;
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            Ok(*tokens as u32)
        } else {
            Err(((1.0 - *tokens) / per_sec).ceil().max(1.0) as u64)
        }
    }
}

thread_local! {
    /// Headers every reply to this thread's request carries (the rate limit).
    static EXTRA: std::cell::RefCell<Vec<Header>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn set_extra(h: Vec<Header>) {
    EXTRA.with(|e| *e.borrow_mut() = h);
}

/// Largest body of a POST to /mcp.
const MCP_BODY_LIMIT: usize = 1 << 20;
/// Largest body of a POST to /api/v1/{op}.
const OP_BODY_LIMIT: usize = 16 << 20;
/// Request bodies held in memory at once, in all: past it, a request gets
/// `503 busy` (else 512 connections of 16 MB could take 8 GB).
const BODIES_BUDGET: usize = 64 << 20;
static BODIES: AtomicUsize = AtomicUsize::new(0);

/// Bytes of [`BODIES_BUDGET`] a request holds while it is answered.
struct Held(usize);

impl Drop for Held {
    fn drop(&mut self) {
        BODIES.fetch_sub(self.0, Ordering::Relaxed);
    }
}
/// NDJSON bytes produced per batch (under one permit).
const NDJSON_CHUNK: usize = 64 << 10;

/// A counting semaphore: at most `n` requests work on models at once (`-j`).
struct Permits {
    free: Mutex<usize>,
    cv: Condvar,
}

struct Permit<'a>(&'a Permits);

impl Permits {
    fn new(n: usize) -> Permits {
        Permits { free: Mutex::new(n), cv: Condvar::new() }
    }
    fn acquire(&self) -> Permit<'_> {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        while *free == 0 {
            free = self.cv.wait(free).unwrap_or_else(|e| e.into_inner());
        }
        *free -= 1;
        Permit(self)
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.0.cv.notify_one();
    }
}

fn header(k: &str, v: &str) -> Header {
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

/// The value of header `name`, if present.
fn header_value<'a>(req: &'a Request<'_>, name: &'static str) -> Option<&'a str> {
    req.header(name)
}

/// CORS headers for a request from an origin given with `--cors` (none otherwise:
/// the browser then keeps the reply from the page).
fn cors_headers(req: &Request<'_>, cfg: &Config) -> Vec<Header> {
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

fn with_cors<'a>(mut r: Response<'a>, req: &Request<'_>, cfg: &Config) -> Response<'a> {
    for h in cors_headers(req, cfg) {
        r = r.with_header(h);
    }
    for h in EXTRA.with(|e| e.borrow().clone()) {
        r = r.with_header(h);
    }
    r
}

/// Send a reply; the bytes of its body.
fn send(req: Request<'_>, cfg: &Config, status: u16, body: Vec<u8>, ctype: &str) -> usize {
    let n = body.len();
    let r = Response::bytes(status, body).with_header(header("Content-Type", ctype));
    let r = with_cors(r, &req, cfg);
    let _ = req.respond(r);
    n
}

/// `Host` and `Origin` checks (see the module documentation).
fn check_host_and_origin(req: &Request<'_>, cfg: &Config) -> Result<(), OpError> {
    let host = header_value(req, "Host").map(str::trim);
    if cfg.local {
        // clients without a Host header (HTTP/1.0 tools) are not browsers
        if let Some(h) = host {
            if !local_host_ok(h, cfg.port) {
                return Err(OpError::new(ErrorCode::Forbidden, format!("Host {h:?} is not this server: use http://localhost:{0}, http://127.0.0.1:{0} or http://[::1]:{0}", cfg.port)));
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
        Err(OpError::new(ErrorCode::Forbidden, format!("requests from origin {origin:?} are not allowed (start the server with --cors {origin}, or IFCNEXT_CORS, to allow a browser app)")))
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
fn check_content_type(req: &Request<'_>, allowed: &[&str]) -> Result<(), OpError> {
    let ct = header_value(req, "Content-Type").unwrap_or("");
    let media = ct.split(';').next().unwrap_or("").trim();
    if allowed.iter().any(|a| media.eq_ignore_ascii_case(a)) {
        Ok(())
    } else {
        Err(OpError::new(ErrorCode::UnsupportedMediaType, format!("Content-Type must be {} (got {:?})", allowed.join(" or "), ct)))
    }
}

fn send_json(req: Request<'_>, cfg: &Config, status: u16, v: &Json) -> usize {
    send(req, cfg, status, v.to_string().into_bytes(), "application/json")
}

/// Send an error reply; the bytes of its body.
fn send_err(req: Request<'_>, cfg: &Config, e: &OpError) -> usize {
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

/// Records as NDJSON; an error after the first record becomes the last line.
/// Records are made in batches, each under a permit: a client that reads
/// slowly holds none while a batch is sent.
struct Ndjson<'a> {
    recs: Records,
    permits: &'a Permits,
    buf: Vec<u8>,
    pos: usize,
    done: bool,
    /// Bytes handed out so far (for the request log).
    sent: &'a AtomicUsize,
}

impl Ndjson<'_> {
    /// Replace `buf` with the next records (about [`NDJSON_CHUNK`] bytes).
    fn refill(&mut self) {
        let _p = self.permits.acquire();
        self.buf.clear();
        self.pos = 0;
        while !self.done && self.buf.len() < NDJSON_CHUNK {
            match self.recs.next() {
                Some(Ok(o)) => self.buf.extend_from_slice(&o.json),
                Some(Err(e)) => {
                    self.buf.extend_from_slice(e.to_json().to_string().as_bytes());
                    self.done = true;
                }
                None => {
                    self.done = true;
                    break;
                }
            }
            self.buf.push(b'\n');
        }
    }
}

impl Read for Ndjson<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos == self.buf.len() {
            if self.done {
                return Ok(0);
            }
            self.refill();
            if self.buf.is_empty() {
                return Ok(0);
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        self.sent.fetch_add(n, Ordering::Relaxed);
        Ok(n)
    }
}

/// Who sends the request, and what its requests are counted as (a bucket
/// and its limit a minute; `None`: not counted, the server's token).
/// `unauthorized` for a wrong token or key. The credentials are `X-API-Key`
/// or `Authorization: Bearer` (either holds an API key or the server's token).
fn caller_of(ws: &Workspace, cfg: &Config, req: &Request<'_>) -> Result<(Caller, Option<(String, u32)>), OpError> {
    let anonymous = || {
        let ip = client_ip(req);
        // this machine's own clients (a viewer, scripts) are not counted
        let local = ip.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback());
        (Caller::Anonymous, (!local).then(|| (format!("ip:{ip}"), cfg.rate_limit_anonymous)))
    };
    let given = req.headers().iter().find(|h| h.is("X-API-Key")).map(|h| h.value.trim()).filter(|v| !v.is_empty()).or_else(|| req.headers().iter().filter(|h| h.is("Authorization")).find_map(|h| bearer(&h.value)));
    let Some(given) = given else {
        if !cfg.auth_enabled() {
            // a server without a token (local, or behind an auth proxy): everyone is its admin
            return Ok(anonymous());
        }
        return Err(OpError::new(ErrorCode::Unauthorized, "missing credentials: send X-API-Key: <API key> or Authorization: Bearer <token, access token or API key>"));
    };
    if given.starts_with(crate::login::TOKEN_PREFIX) {
        // the admin's access token (POST /api/v1/auth/login): not counted, as the server's token
        return match cfg.admin.as_ref().and_then(|a| a.verify(given).map(|exp| (a, exp))) {
            Some((a, expires)) => Ok((Caller::Login { user: a.user.clone(), expires }, None)),
            None => Err(OpError::new(ErrorCode::Unauthorized, "expired or unknown access token: log in again (POST /api/v1/auth/login)")),
        };
    }
    if access::is_api_key(given) {
        return match access::authenticate(ws, given)? {
            Some(c) => {
                let bucket = match &c {
                    Caller::Key(k) => format!("key:{}", k.id),
                    _ => String::new(),
                };
                let limit = c.rate_limit().unwrap_or(cfg.rate_limit);
                Ok((c, Some((bucket, limit))))
            }
            None => Err(OpError::new(ErrorCode::Unauthorized, "unknown, revoked or expired API key")),
        };
    }
    match &cfg.token {
        Some(token) if ct_eq(given.as_bytes(), token.as_bytes()) => Ok((Caller::Token, None)),
        // a server without a token or login ignores other credentials, as it always did
        _ if !cfg.auth_enabled() => Ok(anonymous()),
        _ => Err(OpError::new(ErrorCode::Unauthorized, "wrong token or API key")),
    }
}

/// `1000/min per key, 100/min per address`, for the start-up line.
fn rate_limits(cfg: &Config) -> String {
    let per = |n: u32| if n == 0 { "none".to_string() } else { format!("{n}/min") };
    format!("{} per key, {} per address", per(cfg.rate_limit), per(cfg.rate_limit_anonymous))
}

/// The route of a request path: the API is under `/api/v1` (and, as in
/// 0.4 and before, under `/v1`), so a proxy on a domain may send it `/api/*` alone;
/// `/api/health` and `/api/mcp` are `/health` and `/mcp`. Routes are
/// matched on what follows: `/v1/...`, `/health`, `/mcp`.
fn api_path(path: &str) -> String {
    match path.strip_prefix("/api") {
        Some(p) if p == "/health" || p == "/mcp" || p == "/v1" || p.starts_with("/v1/") => p.to_string(),
        _ => path.to_string(),
    }
}

/// The credentials of `Authorization: Bearer <token>`; the scheme is case-insensitive (RFC 7235).
fn bearer(value: &str) -> Option<&str> {
    let (scheme, given) = value.trim().split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| given.trim())
}

/// The client's address: behind a proxy on this machine, the one it adds
/// last to `X-Forwarded-For` (the address it took the request from).
fn client_ip(req: &Request<'_>) -> String {
    let peer = req.peer_ip();
    if peer.is_some_and(|p| p.is_loopback()) {
        let forwarded = req.headers().iter().rfind(|h| h.is("X-Forwarded-For")).and_then(|h| h.value.rsplit(',').next()).and_then(|v| v.trim().parse::<std::net::IpAddr>().ok());
        if let Some(ip) = forwarded {
            return ip.to_string();
        }
    }
    peer.map_or_else(|| "unknown".to_string(), |p| p.to_string())
}

/// Count the request against `bucket`'s `limit` a minute; the `RateLimit-*`
/// headers of the reply; `rate_limited` over it.
fn count(limiter: &Limiter, bucket: &str, limit: u32) -> Result<(), OpError> {
    if limit == 0 {
        return Ok(());
    }
    let reset = |remaining: u32| (u64::from(limit - remaining.min(limit)) * 60).div_ceil(u64::from(limit));
    match limiter.take(bucket, limit) {
        Ok(remaining) => {
            set_extra(vec![header("RateLimit-Limit", &limit.to_string()), header("RateLimit-Remaining", &remaining.to_string()), header("RateLimit-Reset", &reset(remaining).to_string())]);
            Ok(())
        }
        Err(wait) => {
            set_extra(vec![header("RateLimit-Limit", &limit.to_string()), header("RateLimit-Remaining", "0"), header("RateLimit-Reset", &wait.to_string()), header("Retry-After", &wait.to_string())]);
            Err(OpError::new(ErrorCode::RateLimited, format!("more than {limit} requests a minute: retry in {wait} s")))
        }
    }
}

/// Constant-time comparison: the time depends only on the length of `given`
/// (sent by the client), never on the secret's bytes or length.
fn ct_eq(given: &[u8], secret: &[u8]) -> bool {
    if secret.is_empty() {
        return false;
    }
    let mut diff = u8::from(given.len() != secret.len());
    for (i, g) in given.iter().enumerate() {
        diff |= g ^ secret[i % secret.len()];
    }
    std::hint::black_box(diff) == 0
}

fn read_body(req: &mut Request<'_>, limit: usize) -> Result<(Vec<u8>, Held), OpError> {
    // refused before a byte is read: the connection then closes instead of skipping it
    if let Some(n) = req.body_length().filter(|&n| n > limit as u64) {
        return Err(OpError::new(ErrorCode::TooLarge, format!("request body of {n} bytes is over {limit} bytes")));
    }
    // the bytes it will hold: its length, or (chunked) as many as it may send
    let want = req.body_length().map_or(limit, |n| n as usize);
    let held = Held(want);
    if BODIES.fetch_add(want, Ordering::Relaxed) + want > BODIES_BUDGET && want > 0 {
        return Err(OpError::new(ErrorCode::Busy, "too many large requests at once: retry"));
    }
    let mut body = Vec::new();
    req.as_reader().take(limit as u64 + 1).read_to_end(&mut body).map_err(|e| OpError::new(ErrorCode::BadRequest, format!("cannot read the request body: {e}")))?;
    if body.len() > limit {
        return Err(OpError::new(ErrorCode::TooLarge, format!("request body over {limit} bytes")));
    }
    Ok((body, held))
}

/// What a route answers with (errors are `Err(OpError)`).
enum Reply {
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
    File(crate::workspace::Content),
    /// `304 Not Modified` for this entity tag.
    NotModified(String),
}

fn handle(ws: &Workspace, cfg: &Config, permits: &Permits, limiter: &Limiter, mut req: Request<'_>) {
    let t = ifcnext_ops::log::Timer::start();
    let method = req.method().to_string();
    // the path only: a query string may carry anything
    let path = req.url().split('?').next().unwrap_or_default().to_string();
    set_extra(Vec::new());
    let routed = route(ws, cfg, permits, limiter, &mut req);
    let (status, bytes) = match routed {
        Ok(Reply::Json(status, v)) => (status, send_json(req, cfg, status, &v)),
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
            let body = Ndjson { recs, permits, buf: Vec::new(), pos: 0, done: false, sent: &sent };
            let r = Response::stream(200, body).with_header(header("Content-Type", "application/x-ndjson"));
            let r = with_cors(r, &req, cfg);
            let _ = req.respond(r);
            (200, sent.load(Ordering::Relaxed))
        }
        Err(e) => (status_of(e.code), send_err(req, cfg, &e)),
    };
    set_extra(Vec::new());
    ifcnext_ops::log::record(log::Level::Info, "ifcnext::http", format_args!("{method} {path} {status} {t} {bytes} bytes"));
}

/// Dispatch a request; the checks run in this order (see the module docs).
fn route(ws: &Workspace, cfg: &Config, permits: &Permits, limiter: &Limiter, req: &mut Request<'_>) -> Result<Reply, OpError> {
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let path = api_path(&percent_decode(path, false));
    let method = req.method().to_string();

    // before anything else: a browser page from elsewhere (or a rebound DNS name) gets nothing
    check_host_and_origin(req, cfg)?;
    if method == "OPTIONS" {
        return Ok(route_options(req, cfg));
    }
    if path == "/health" || path == "/" {
        return Ok(route_health(ws));
    }
    if path == "/v1/auth/login" {
        return route_login(cfg, limiter, req, &method);
    }
    let (caller, bucket) = match link_params(query) {
        // a download link is the credential of its own path (see `crate::login::Links`)
        Some((expires, sig)) => {
            let valid = matches!(method.as_str(), "GET" | "HEAD") && path.ends_with("/content") && cfg.links.get(ws.store(), false).is_some_and(|l| l.verify(&path, expires, sig));
            if !valid {
                count(limiter, &format!("ip:{}", client_ip(req)), cfg.rate_limit_anonymous)?;
                return Err(OpError::new(ErrorCode::Unauthorized, "expired or invalid download link: ask for a new one (GET .../link)"));
            }
            (Caller::Token, None)
        }
        None => match caller_of(ws, cfg, req) {
            Ok(c) => c,
            Err(e) => {
                // wrong tokens are counted per address: guessing keys is slow
                count(limiter, &format!("ip:{}", client_ip(req)), cfg.rate_limit_anonymous)?;
                return Err(e);
            }
        },
    };
    if let Some((b, limit)) = &bucket {
        count(limiter, b, *limit)?;
    }
    access::with_caller(caller, || {
        if path == "/mcp" {
            return route_mcp(ws, cfg, permits, req, &method);
        }
        let Some(rest) = path.strip_prefix("/v1/") else {
            return Err(OpError::new(ErrorCode::NotFound, format!("no route {path}; see GET /")));
        };
        let (first, tail) = rest.split_once('/').unwrap_or((rest, ""));
        match first {
            "files" if !tail.is_empty() => route_files(ws, cfg, permits, req, &method, tail, query),
            "auth" => match tail.split_once('/').unwrap_or((tail, "")) {
                ("status", "") => match method.as_str() {
                    "GET" => Ok(Reply::Json(200, access::status(cfg.auth_enabled()))),
                    _ => Err(OpError::new(ErrorCode::MethodNotAllowed, "GET /api/v1/auth/status")),
                },
                ("api-keys", id) => route_keys(ws, req, &method, id, query),
                _ => Err(OpError::new(ErrorCode::NotFound, format!("no route {path}: /api/v1/auth/status, /api/v1/auth/api-keys"))),
            },
            "projects" => route_projects(ws, cfg, permits, req, &method, tail, query),
            _ => route_op(ws, permits, req, &method, rest, query, None),
        }
    })
}

/// The JSON object of a request body (none: an empty object).
fn json_body(req: &mut Request<'_>, limit: usize) -> Result<(Map<String, Json>, Held), OpError> {
    check_content_type(req, &["application/json"])?;
    let (body, held) = read_body(req, limit)?;
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok((Map::new(), held));
    }
    match serde_json::from_slice::<Json>(&body) {
        Ok(Json::Object(m)) => Ok((m, held)),
        Ok(_) => Err(OpError::new(ErrorCode::BadRequest, "the body must be a JSON object")),
        Err(e) => Err(OpError::new(ErrorCode::BadRequest, format!("body is not JSON: {e}"))),
    }
}

/// `POST /api/v1/auth/login` `{"username", "password"}`: the admin's access
/// token (see [`crate::login`]), for 12 hours. Every attempt, right or wrong,
/// is counted per client address (10 a minute): guessing the password is slow.
fn route_login(cfg: &Config, limiter: &Limiter, req: &mut Request<'_>, method: &str) -> Result<Reply, OpError> {
    let ip = client_ip(req);
    count(limiter, &format!("login:{ip}"), crate::login::ATTEMPTS_PER_MINUTE)?;
    if method != "POST" {
        return Err(OpError::new(ErrorCode::MethodNotAllowed, "POST /api/v1/auth/login with {\"username\", \"password\"}"));
    }
    let Some(admin) = &cfg.admin else {
        return Err(OpError::new(ErrorCode::NotFound, "this server has no admin login: set IFCNEXT_ADMIN_USER and IFCNEXT_ADMIN_PASSWORD (or use its token, or an API key)"));
    };
    let (body, _held) = json_body(req, SMALL_BODY_LIMIT)?;
    let field = |k: &str| body.get(k).and_then(Json::as_str).unwrap_or("");
    if !admin.check(field("username"), field("password")) {
        log::warn!(target: "ifcnext::http", "wrong admin login from {ip}");
        return Err(OpError::new(ErrorCode::Unauthorized, "wrong username or password"));
    }
    let (token, expires_at) = admin.issue();
    log::info!(target: "ifcnext::http", "admin {:?} logged in from {ip}", admin.user);
    Ok(Reply::Json(200, json!({"access_token": token, "token_type": "bearer", "expires_in": crate::login::SESSION_SECS, "expires_at": expires_at, "username": admin.user})))
}

/// Largest body of a request that changes a project or a key.
const SMALL_BODY_LIMIT: usize = 64 << 10;

/// `/api/v1/auth/api-keys[/{key_id}]`: API keys (admin only, see [`crate::access`]).
fn route_keys(ws: &Workspace, req: &mut Request<'_>, method: &str, id: &str, query: &str) -> Result<Reply, OpError> {
    let id = id.trim_end_matches('/');
    match (method, id.is_empty()) {
        ("GET", true) => Ok(Reply::Json(200, access::list_keys(ws, &query_args(query)?)?)),
        ("POST", true) => {
            let (body, _held) = json_body(req, SMALL_BODY_LIMIT)?;
            Ok(Reply::Json(201, access::create_key(ws, &Json::Object(body))?))
        }
        ("GET", false) => Ok(Reply::Json(200, access::get_key(ws, id)?)),
        ("DELETE", false) => Ok(Reply::Json(200, access::revoke_key(ws, id)?)),
        _ => Err(OpError::new(ErrorCode::MethodNotAllowed, "API keys: GET|POST /api/v1/auth/api-keys, GET|DELETE /api/v1/auth/api-keys/{key_id}")),
    }
}

/// `/api/v1/projects...` (see the module documentation).
fn route_projects(ws: &Workspace, cfg: &Config, permits: &Permits, req: &mut Request<'_>, method: &str, rest: &str, query: &str) -> Result<Reply, OpError> {
    let rest = rest.trim_end_matches('/');
    let (project, tail) = rest.split_once('/').unwrap_or((rest, ""));
    if project.is_empty() {
        return match method {
            "GET" => Ok(Reply::Json(200, access::list_projects(ws, &query_args(query)?)?)),
            "POST" => {
                let (body, _held) = json_body(req, SMALL_BODY_LIMIT)?;
                Ok(Reply::Json(201, access::create_project(ws, &Json::Object(body))?))
            }
            _ => Err(OpError::new(ErrorCode::MethodNotAllowed, "projects: GET|POST /api/v1/projects")),
        };
    }
    // a project the caller may not see does not exist for it
    access::project(ws, project)?;
    if tail.is_empty() {
        return match method {
            "GET" => Ok(Reply::Json(200, access::get_project(ws, project)?)),
            "PATCH" => {
                let (body, _held) = json_body(req, SMALL_BODY_LIMIT)?;
                Ok(Reply::Json(200, access::update_project(ws, project, &Json::Object(body))?))
            }
            "DELETE" => {
                let q = query_args(query)?;
                let cascade = q.get("cascade").is_some_and(|v| v.as_bool().unwrap_or(false) || v.as_str().is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")));
                if cascade {
                    uploads_allowed(cfg)?;
                }
                let _p = permits.acquire();
                Ok(Reply::Json(200, access::delete_project(ws, project, cascade)?))
            }
            _ => Err(OpError::new(ErrorCode::MethodNotAllowed, "a project: GET|PATCH|DELETE /api/v1/projects/{id}")),
        };
    }
    let Some(models) = tail.strip_prefix("models").filter(|m| m.is_empty() || m.starts_with('/')) else {
        return Err(OpError::new(ErrorCode::NotFound, format!("no route /api/v1/projects/{project}/{tail}: its models are at /api/v1/projects/{project}/models")));
    };
    let models = models.trim_start_matches('/');
    // the model is the path up to its `.ifc`; what follows names what to do with it
    let mut end = None;
    let mut at = 0;
    for seg in models.split('/') {
        at += seg.len();
        if seg.to_ascii_lowercase().ends_with(".ifc") {
            end = Some(at);
            break;
        }
        at += 1;
    }
    let mut q = query_args(query)?;
    let Some(end) = end else {
        // no model: the models (of a folder)
        if method != "GET" {
            return Err(OpError::new(ErrorCode::MethodNotAllowed, format!("models are .ifc files: PUT /api/v1/projects/{project}/models/{{folder/name.ifc}}")));
        }
        q.insert("project_id".into(), json!(project));
        if !models.is_empty() {
            q.insert("under".into(), json!(models));
        }
        let _p = permits.acquire();
        return Ok(Reply::Json(200, ws.list_query(&Json::Object(q), false)?));
    };
    let model = format!("{project}/{}", &models[..end]);
    let sub = models[end..].trim_start_matches('/');
    let version = match q.remove("version") {
        None => None,
        Some(v) => Some(v.as_str().and_then(|s| s.trim().parse::<u64>().ok()).or_else(|| v.as_u64()).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "\"version\" must be a whole number"))?),
    };
    match (method, sub) {
        ("PUT", "") => {
            uploads_allowed(cfg)?;
            let only_new = header_value(req, "If-None-Match").is_some_and(|v| v.trim() == "*");
            let expected = req.body_length();
            let v = ifcnext_ops::log::traced("upload", || ws.upload(&model, &mut req.as_reader(), cfg.max_upload_bytes, expected, only_new)).map_err(in_use)?;
            Ok(Reply::Json(201, v))
        }
        ("GET", "") => {
            let _p = permits.acquire();
            let mut v = ws.file_info(&model)?;
            let latest = match version {
                Some(n) => v["versions"].as_array().and_then(|a| a.iter().find(|m| m["version"] == n)).cloned().ok_or_else(|| OpError::new(ErrorCode::NotFound, format!("{model} has no version {n}")))?,
                None => v["versions"].as_array().and_then(|a| a.last()).cloned().unwrap_or(Json::Null),
            };
            let count = v["versions"].as_array().map_or(0, Vec::len);
            if let Some(o) = latest.as_object() {
                let mut out = o.clone();
                out.insert("version_count".into(), json!(count));
                v = Json::Object(out);
            }
            Ok(Reply::Json(200, v))
        }
        ("DELETE", "") => {
            uploads_allowed(cfg)?;
            let _p = permits.acquire();
            let target = match version {
                Some(n) => ws.version_id(&model, Some(n))?,
                None => model.clone(),
            };
            Ok(Reply::Json(200, ifcnext_ops::log::traced("delete", || ws.delete(&target)).map_err(in_use)?))
        }
        ("GET", "versions") => {
            let _p = permits.acquire();
            Ok(Reply::Json(200, ws.versions(&model, &q)?))
        }
        ("GET" | "HEAD", "content") => {
            let _p = permits.acquire();
            let target = match version {
                Some(n) => ws.version_id(&model, Some(n))?,
                None => model.clone(),
            };
            ws.file_content(&target, wants_gzip(req)).map(Reply::File)
        }
        ("GET", "link") => {
            let target = match version {
                Some(n) => ws.version_id(&model, Some(n))?,
                None => model.clone(),
            };
            link(ws, cfg, req, &target, &q)
        }
        (_, "" | "versions" | "content" | "link") => Err(OpError::new(ErrorCode::MethodNotAllowed, "a model: PUT|GET|DELETE .../models/{path}, GET .../versions, GET|HEAD .../content, GET .../link")),
        (_, op) if !op.contains('/') => {
            let id = match version {
                Some(n) => ws.version_id(&model, Some(n))?,
                None => model.clone(),
            };
            // the query as sent, but `version` (the model's, given above)
            let query: String = query.split('&').filter(|p| !p.is_empty() && percent_decode(p.split('=').next().unwrap_or(""), true) != "version").collect::<Vec<_>>().join("&");
            route_op(ws, permits, req, method, op, &query, Some(id))
        }
        _ => Err(OpError::new(ErrorCode::NotFound, format!("no route for {model}: {sub}"))),
    }
}

fn uploads_allowed(cfg: &Config) -> Result<(), OpError> {
    if cfg.allow_upload {
        Ok(())
    } else {
        Err(OpError::new(ErrorCode::Forbidden, "uploads are disabled (start the server with --allow-upload, or IFCNEXT_ALLOW_UPLOAD=true)"))
    }
}

/// CORS preflight: the allowed methods and headers, for an origin given with `--cors`.
fn route_options(req: &Request<'_>, cfg: &Config) -> Reply {
    let mut headers = cors_headers(req, cfg);
    if !headers.is_empty() {
        headers.push(header("Access-Control-Allow-Methods", "GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS"));
        headers.push(header("Access-Control-Expose-Headers", &format!("{EXPOSED}, RateLimit-Limit, RateLimit-Remaining, RateLimit-Reset, Retry-After")));
        headers.push(header("Access-Control-Allow-Headers", "Authorization, X-API-Key, Content-Type, If-None-Match, If-Range, Range, Mcp-Session-Id, Mcp-Protocol-Version"));
    }
    Reply::Preflight(headers)
}

/// `GET /health` (and `/`): liveness and the endpoints, without auth.
fn route_health(ws: &Workspace) -> Reply {
    let mb = |b: u64| b >> 20;
    Reply::Json(
        200,
        json!({
            "name": "ifcnext",
            "version": env!("CARGO_PKG_VERSION"),
            "status": "ok",
            // the memory the open models take (about), and their limit: when it is
            // always full, give the server more (memory_mb)
            "memory_mb": {"models": mb(ws.memory_used()), "limit": ws.memory().map(mb)},
            "endpoints": ["POST /api/v1/auth/login", "GET /api/v1/auth/status", "GET|POST /api/v1/auth/api-keys", "GET|DELETE /api/v1/auth/api-keys/{key_id}", "GET|POST /api/v1/projects", "GET|PATCH|DELETE /api/v1/projects/{p}", "GET /api/v1/projects/{p}/models", "PUT|GET|DELETE /api/v1/projects/{p}/models/{path}", "GET /api/v1/projects/{p}/models/{path}/versions", "GET|HEAD /api/v1/projects/{p}/models/{path}/content", "GET /api/v1/projects/{p}/models/{path}/link", "GET|POST /api/v1/projects/{p}/models/{path}/{op}", "GET /api/v1/models", "GET|POST /api/v1/{op}", "PUT /api/v1/files/{path}", "GET /api/v1/files/{id|path}", "GET|HEAD /api/v1/files/{id|path}/content", "GET /api/v1/files/{id|path}/link", "DELETE /api/v1/files/{id|path}", "POST /api/v1/create", "POST /api/v1/edit", "POST /api/v1/clash", "POST /api/v1/validate", "POST /api/v1/evaluate", "POST /api/v1/validate_check", "GET|POST /api/v1/convert", "POST /mcp"],
        }),
    )
}

/// `POST /mcp`: one JSON-RPC message or batch; 202 when there is nothing to answer.
fn route_mcp(ws: &Workspace, cfg: &Config, permits: &Permits, req: &mut Request<'_>, method: &str) -> Result<Reply, OpError> {
    if !cfg.mcp {
        return Err(OpError::new(ErrorCode::NotFound, "MCP is disabled (--no-mcp)"));
    }
    if method != "POST" {
        return Err(OpError::new(ErrorCode::MethodNotAllowed, "MCP over HTTP: POST JSON-RPC messages to /mcp"));
    }
    check_content_type(req, &["application/json"])?;
    let (body, _held) = read_body(req, MCP_BODY_LIMIT)?;
    let reply = {
        let _p = permits.acquire();
        mcp::handle_bytes(ws, &body)
    };
    Ok(match reply {
        Some(reply) => Reply::Bytes(200, reply.into_bytes()),
        None => Reply::Bytes(202, Vec::new()),
    })
}

/// `/api/v1/files/...`: upload (`PUT {path}`), read (`GET {id|path}`, `GET
/// {id|path}/content`) and delete (`DELETE {id|path}`) files. Writing and
/// deleting need `--allow-upload`. An upload with `If-None-Match: *` is
/// refused when the path names a model already.
fn route_files(ws: &Workspace, cfg: &Config, permits: &Permits, req: &mut Request<'_>, method: &str, file: &str, query: &str) -> Result<Reply, OpError> {
    let writes = || uploads_allowed(cfg);
    match method {
        "PUT" => {
            writes()?;
            let only_new = header_value(req, "If-None-Match").is_some_and(|v| v.trim() == "*");
            let expected = req.body_length();
            let v = ifcnext_ops::log::traced("upload", || ws.upload(file, &mut req.as_reader(), cfg.max_upload_bytes, expected, only_new)).map_err(in_use)?;
            Ok(Reply::Json(201, v))
        }
        "DELETE" => {
            writes()?;
            let _p = permits.acquire();
            Ok(Reply::Json(200, ifcnext_ops::log::traced("delete", || ws.delete(file)).map_err(in_use)?))
        }
        "GET" | "HEAD" => {
            let _p = permits.acquire();
            if let Some(target) = file.strip_suffix("/content") {
                return ws.file_content(target, wants_gzip(req)).map(Reply::File);
            }
            match file.strip_suffix("/link") {
                Some(target) if method == "GET" => link(ws, cfg, req, target, &query_args(query)?),
                _ if method == "HEAD" => Err(OpError::new(ErrorCode::MethodNotAllowed, "HEAD /api/v1/files/{id|path}/content")),
                _ => ws.file_info(file).map(|v| Reply::Json(200, v)),
            }
        }
        _ => Err(OpError::new(ErrorCode::MethodNotAllowed, "files: PUT /api/v1/files/{path}, GET /api/v1/files/{id|path}[/content|/link], DELETE /api/v1/files/{id|path}")),
    }
}

/// The last part of a path, as a `Content-Disposition` file name holds it (printable ASCII).
/// Whether the client takes a gzip body (`Accept-Encoding: gzip`, not `gzip;q=0`).
/// Send the stored gzip as it is: the client takes gzip and asks for no range
/// (a range is of the IFC file itself).
fn wants_gzip(req: &Request<'_>) -> bool {
    accepts_gzip(req) && header_value(req, "Range").is_none()
}

/// Headers a browser script may read on a file or download.
// Content-Encoding too: Content-Length is that of the gzip, and a script that reads
// the length (the web viewer, for its progress) must know the body is unpacked
const EXPOSED: &str = "Content-Disposition, Content-Encoding, ETag, Last-Modified, Content-Range, Accept-Ranges, Content-Length";

/// `GET .../link`: a signed URL of the content of `target` (one stored
/// version), for `expires_in` seconds (900 by default, at most a day).
fn link(ws: &Workspace, cfg: &Config, req: &Request<'_>, target: &str, q: &Map<String, Json>) -> Result<Reply, OpError> {
    use crate::login::{LINK_MAX_SECS, LINK_SECS};
    let secs = match q.get("expires_in") {
        None => LINK_SECS,
        Some(v) => v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).filter(|s| (1..=LINK_MAX_SECS).contains(s)).ok_or_else(|| OpError::new(ErrorCode::BadRequest, format!("\"expires_in\": seconds, 1 to {LINK_MAX_SECS}")))?,
    };
    let id = ws.link_target(target)?;
    let expires = crate::login::unix_now() + secs;
    let links = cfg.links.get(ws.store(), true).ok_or_else(|| OpError::new(ErrorCode::Internal, "no signing secret"))?;
    let sig = links.sign(&format!("/v1/files/{id}/content"), expires);
    let encoded: Vec<String> = id.split('/').map(percent_encode_segment).collect();
    let path = format!("/api/v1/files/{}/content?expires={expires}&sig={sig}", encoded.join("/"));
    // behind a reverse proxy the Host is the public name; the proxy says the scheme
    let host = header_value(req, "Host").filter(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_graphic()));
    let scheme = header_value(req, "X-Forwarded-Proto").and_then(|p| p.split(',').next()).map(str::trim).filter(|p| matches!(*p, "http" | "https")).unwrap_or("http");
    let url = host.map_or_else(|| path.clone(), |h| format!("{scheme}://{h}{path}"));
    Ok(Reply::Json(200, json!({"url": url, "path": path, "expires_in": secs, "expires_at": crate::remote::utc_after(secs)})))
}

/// `expires` and `sig` of a download link, from a query string.
fn link_params(query: &str) -> Option<(&str, &str)> {
    let get = |k: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(n, _)| *n == k).map(|(_, v)| v));
    match (get("expires"), get("sig")) {
        (Some(e), Some(s)) => Some((e, s)),
        // half a link is still a link: refused, not taken for something else
        (Some(e), None) => Some((e, "")),
        (None, Some(s)) => Some(("", s)),
        (None, None) => None,
    }
}

/// A path segment, percent-encoded (unreserved characters as they are).
fn percent_encode_segment(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Whether `If-None-Match` names `tag` (the same version in either encoding, or `*`).
fn tag_matches(inm: &str, tag: &str) -> bool {
    let base = |t: &str| t.trim().trim_start_matches("W/").trim_matches('"').trim_end_matches(".gz").to_string();
    inm.split(',').any(|t| t.trim() == "*" || base(t) == base(tag))
}

/// A single byte range of `len` bytes: `Some(Ok((first, last)))`, `Some(Err)`
/// when it cannot be met (416), `None` for no range or one not served (the
/// whole file: several ranges, other units, nonsense).
fn byte_range(v: &str, len: u64) -> Option<Result<(u64, u64), ()>> {
    let spec = v.trim().strip_prefix("bytes=")?.trim();
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        return Some(if n == 0 || len == 0 { Err(()) } else { Ok((len.saturating_sub(n), len - 1)) });
    }
    let first: u64 = a.parse().ok()?;
    let last = if b.is_empty() { u64::MAX } else { b.parse().ok()? };
    Some(if first >= len || last < first { Err(()) } else { Ok((first, last.min(len - 1))) })
}

/// Send a file: 304 when the client has this version, 206 for a byte range
/// (of the IFC file), else 200; always with its length, tag and date.
fn send_content(req: Request<'_>, cfg: &Config, c: crate::workspace::Content) -> (u16, usize) {
    use std::io::{Seek, SeekFrom};
    let tag = format!("\"{}\"", c.etag);
    let cache = if c.immutable { "private, max-age=31536000, immutable" } else { "private, no-cache" };
    let mut common = vec![header("ETag", &tag), header("Cache-Control", cache), header("Vary", "Accept-Encoding"), header("Access-Control-Expose-Headers", EXPOSED)];
    if let Some(t) = c.modified {
        common.push(header("Last-Modified", &crate::remote::http_date(t)));
    }
    let finish = |r: Response<'_>, req: Request<'_>, status: u16, sent: usize| {
        let mut r = r;
        for h in &common {
            r = r.with_header(h.clone());
        }
        let r = with_cors(r, &req, cfg);
        let _ = req.respond(r);
        (status, sent)
    };
    if header_value(&req, "If-None-Match").is_some_and(|v| tag_matches(v, &c.etag)) {
        return finish(Response::empty(304), req, 304, 0);
    }
    let range = match (&c.body, header_value(&req, "Range")) {
        // If-Range: the range only of the version the client has
        (crate::files::Sent::Plain(_), Some(v)) if header_value(&req, "If-Range").is_none_or(|ir| ir.trim() == tag) => byte_range(v, c.len),
        _ => None,
    };
    let name = header_file_name(&c.name);
    let mut body = c.body;
    let (status, first, n) = match range {
        Some(Err(())) => {
            let r = Response::empty(416).with_header(header("Content-Range", &format!("bytes */{}", c.len)));
            return finish(r, req, 416, 0);
        }
        Some(Ok((a, b))) => {
            if let crate::files::Sent::Plain(f) = &mut body {
                if f.seek(SeekFrom::Start(a)).is_err() {
                    return (500, send_err(req, cfg, &OpError::new(ErrorCode::Io, "cannot read the file")));
                }
            }
            (206, a, b - a + 1)
        }
        None => (200, 0, c.len),
    };
    let sent = AtomicUsize::new(0);
    let mut r = Response::sized(status, CountRead { inner: Box::new(body), sent: &sent }, n)
        .with_header(header("Content-Type", "application/octet-stream"))
        .with_header(header("Content-Disposition", &format!("attachment; filename=\"{name}\"")));
    if c.gzip {
        r = r.with_header(header("Content-Encoding", "gzip"));
    } else {
        r = r.with_header(header("Accept-Ranges", "bytes"));
    }
    if status == 206 {
        r = r.with_header(header("Content-Range", &format!("bytes {first}-{}/{}", first + n - 1, c.len)));
    }
    let (st, _) = finish(r, req, status, 0);
    (st, sent.load(Ordering::Relaxed))
}

fn accepts_gzip(req: &Request<'_>) -> bool {
    req.header("Accept-Encoding").is_some_and(|v| {
        v.split(',').any(|c| {
            let mut parts = c.split(';').map(str::trim);
            let name = parts.next().unwrap_or_default();
            let q0 = parts.any(|p| p.strip_prefix("q=").is_some_and(|q| q.trim().parse::<f32>().is_ok_and(|q| q == 0.0)));
            (name.eq_ignore_ascii_case("gzip") || name.eq_ignore_ascii_case("x-gzip")) && !q0
        })
    })
}

/// A body that counts the bytes sent (for the log).
struct CountRead<'a> {
    inner: Box<dyn Read + Send>,
    sent: &'a AtomicUsize,
}

impl Read for CountRead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let k = self.inner.read(buf)?;
        self.sent.fetch_add(k, Ordering::Relaxed);
        Ok(k)
    }
}

fn header_file_name(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name: String = name.chars().map(|c| if c == ' ' || (c.is_ascii_graphic() && !matches!(c, '"' | '\\' | ';')) { c } else { '_' }).collect();
    if name.trim_matches(['.', ' ', '_']).is_empty() { "model.ifc".to_string() } else { name }
}

/// `GET|POST /api/v1/{op}`: arguments from the query string, plus a JSON body for POST.
fn route_op(ws: &Workspace, permits: &Permits, req: &mut Request<'_>, method: &str, rest: &str, query: &str, model: Option<String>) -> Result<Reply, OpError> {
    let op = rest.trim_end_matches('/').to_string();
    let mut args = query_args(query)?;
    let mut _held = None;
    match method {
        "GET" if matches!(op.as_str(), "create" | "edit") => {
            return Err(OpError::new(ErrorCode::MethodNotAllowed, format!("{op} writes files: POST /api/v1/{op} with a JSON body")));
        }
        "GET" if op == "clash" => {
            return Err(OpError::new(ErrorCode::MethodNotAllowed, "clash takes a list of tests: POST /api/v1/clash with a JSON body"));
        }
        "GET" => {}
        "POST" => {
            let (body, held) = json_body(req, OP_BODY_LIMIT)?;
            _held = Some(held);
            args.extend(body);
        }
        _ => return Err(OpError::new(ErrorCode::MethodNotAllowed, "use GET or POST")),
    }
    if let Some(m) = model {
        // the model of the URL: a body cannot name another
        if matches!(op.as_str(), "models" | "version" | "create") || args.contains_key("models") {
            return Err(OpError::new(ErrorCode::BadRequest, format!("{op} takes no model of the URL: use /api/v1/{op}")));
        }
        args.insert("model".into(), json!(m));
    }
    args.insert("op".into(), Json::String(op.clone()));
    let args = Json::Object(args);

    let _p = permits.acquire();
    if op == "convert" && args.get("output").is_none_or(Json::is_null) {
        return download(ws, req, &args);
    }
    if op == "convert" && method == "GET" {
        return Err(OpError::new(ErrorCode::MethodNotAllowed, "convert writes a file with \"output\": POST /api/v1/convert with a JSON body"));
    }
    if STREAM_OPS.contains(&op.as_str()) {
        // the permit is released before streaming: each batch takes its own
        return ws.stream(&op, &args).map(Reply::Stream);
    }
    let v = ws.call(&op, &args).map_err(in_use)?;
    // a new file is a new resource, like an upload
    Ok(Reply::Json(if op == "create" { 201 } else { 200 }, v))
}

/// `convert` without `output`: the converted model as a download, named
/// after the model.
fn download(ws: &Workspace, req: &Request<'_>, args: &Json) -> Result<Reply, OpError> {
    // the same version of the model and the same arguments make the same file
    let tag = match args.get("model").and_then(Json::as_str) {
        Some(m) if args.get("models").is_none() => ws.model_tag(m).ok().map(|t| {
            use sha2::{Digest, Sha256};
            let mut a = args.clone();
            if let Some(o) = a.as_object_mut() {
                o.remove("op");
            }
            let d = Sha256::digest(format!("{}\n{}\n{}", env!("CARGO_PKG_VERSION"), t.trim_end_matches(".gz"), a).as_bytes());
            d.iter().take(16).map(|b| format!("{b:02x}")).collect::<String>()
        }),
        _ => None,
    };
    if let Some(t) = &tag {
        if header_value(req, "If-None-Match").is_some_and(|v| tag_matches(v, t)) {
            return Ok(Reply::NotModified(t.clone()));
        }
    }
    let out = ifcnext_ops::log::traced("convert", || ws.convert(args))?;
    let report: Json = serde_json::from_slice(&out.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
    // `formats=true`: the list, no file
    if report.get("formats").is_some() {
        return Ok(Reply::Json(200, report));
    }
    let format = report["format"].as_str().and_then(|f| ifcnext_convert::Format::parse(f).ok()).ok_or_else(|| OpError::new(ErrorCode::Internal, "the report names no format"))?;
    let model = args.get("model").and_then(Json::as_str).unwrap_or("model");
    // a header holds printable ASCII only
    let stem: String = ifcnext_ops::ops::clash::model_name(model).chars().map(|c| if c == ' ' || (c.is_ascii_graphic() && !matches!(c, '"' | '\\' | ';')) { c } else { '_' }).collect();
    let stem = if stem.trim_matches(['.', ' ', '_']).is_empty() { "model".to_string() } else { stem };
    let name = format!("{stem}.{}", format.info().extensions[0]);
    Ok(Reply::Download(content_type(format), name, out.bin, tag))
}

/// The media type of a converted file.
fn content_type(f: ifcnext_convert::Format) -> &'static str {
    use ifcnext_convert::Format as F;
    match f {
        F::Csv => "text/csv; charset=utf-8",
        F::Tsv => "text/tab-separated-values; charset=utf-8",
        F::Json => "application/json",
        F::Ndjson => "application/x-ndjson",
        F::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        F::Sqlite => "application/vnd.sqlite3",
        F::Parquet => "application/vnd.apache.parquet",
        F::Stl => "model/stl",
        F::Glb => "model/gltf-binary",
        F::Gltf => "model/gltf+json",
        _ => "application/octet-stream",
    }
}

/// Query string to arguments. List arguments ([`args::LIST_ARGS`]) take
/// comma-separated values and may repeat; `where` only repeats (filters may
/// contain commas).
fn query_args(q: &str) -> Result<Map<String, Json>, OpError> {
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
        } else if k == "limit" {
            let n = v.parse::<u64>().map_err(|_| OpError::new(ErrorCode::BadRequest, format!("limit must be an integer: {v:?}")))?;
            m.insert(k, Json::from(n));
        } else {
            m.insert(k, Json::String(v));
        }
    }
    Ok(m)
}

/// `%XX` escapes; `+` is a space only in query strings (form encoding), never in paths.
fn percent_decode(s: &str, plus_as_space: bool) -> String {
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
        assert_eq!(percent_decode("%41%zz%4", true), "A%zz%4");
        assert_eq!(percent_decode("/api/v1/files/a+b%20c.ifc", false), "/api/v1/files/a+b c.ifc");
        assert_eq!(percent_decode("a+b", true), "a b");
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
        assert!(!ct_eq(b"Bearer abcabc", b"Bearer abc"));
        assert!(!ct_eq(b"", b"abc") && !ct_eq(b"x", b""));
        assert!(bearer("Bearer abc") == Some("abc") && bearer("bearer abc") == Some("abc") && bearer("BEARER  abc ") == Some("abc"));
        assert!(bearer("Basic abc").is_none() && bearer("Bearerabc").is_none());
    }
}
