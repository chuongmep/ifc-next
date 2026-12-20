//! `ifcnext serve`: the HTTP API (and MCP over HTTP at /mcp).
//!
//!   GET  /health                      liveness, no auth
//!   GET  /api/v1/openapi.json, /api/v1/docs   this API as OpenAPI, and a page to try it, no auth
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
//! A request comes in through [`conn`] (hyper, with bounds on connections,
//! heads and time) and [`answer`] (its path as the router takes it, the log);
//! then the [`routes`] (axum): [`guard`] makes the browser checks, [`auth`]
//! says who asks, and a handler answers. Handlers are async and only wait:
//! what reads a store or works on a model is run by [`blocking`].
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

mod checks;
mod conn;
mod content;
mod limits;
mod openapi;
mod reply;
mod request;
mod routes;

use crate::access::Caller;
use crate::workspace::{Session, Workspace};
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{header as names, Extensions, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Router;
use checks::{caller_of, check_host_and_origin, client_ip, cors_headers, credentials, Identity};
use futures_util::FutureExt;
use hyper::body::{Body as HttpBody, Frame, Incoming, SizeHint};
use ifcnext_ops::log::Timer;
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use limits::{count, rate_limits, Limiter};
use reply::ApiError;
use request::{body_length, link_params, route_uri, RoutePath};
use std::io;
use std::net::IpAddr;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::sync::{Semaphore, SemaphorePermit};
use tower_service::Service;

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

/// Threads that move bytes between the connections; the work is done elsewhere (see [`blocking`]).
const IO_THREADS: usize = 4;

/// Serve `ws` until the process ends; an error when it cannot listen.
pub fn run(ws: Arc<Workspace>, mut cfg: Config) -> io::Result<()> {
    let listener = std::net::TcpListener::bind(&cfg.bind).map_err(|e| io::Error::new(e.kind(), format!("cannot listen on {}: {e}", cfg.bind)))?;
    listener.set_nonblocking(true)?;
    let local = listener.local_addr()?;
    cfg.port = local.port();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cfg.workers.clamp(1, IO_THREADS))
        // every connection may be reading a body for blocking code (an upload)
        // while the workers work: none of them waits for a thread
        .max_blocking_threads(cfg.max_connections.saturating_add(cfg.workers).clamp(1, u16::MAX.into()))
        .thread_name("ifcnext-serve")
        .enable_all()
        .build()?;
    // the address actually bound: with `--bind 127.0.0.1:0` it names the port the OS picked
    eprintln!(
        "ifcnext {} {}serving {} on http://{local} (api: /api/v1, auth: {}, mcp: {}, uploads: {}, writes: {}, rate limit: {})",
        env!("CARGO_PKG_VERSION"),
        if cfg.name == "default" { String::new() } else { format!("[env.{}] ", cfg.name) },
        ws.root_display(),
        auth_label(&cfg),
        if cfg.mcp { "/mcp" } else { "off" },
        if cfg.allow_upload { "on" } else { "off" },
        if ws.is_writable() { "on" } else { "off" },
        rate_limits(&cfg),
    );
    let max_connections = cfg.max_connections;
    let permits = Arc::new(Semaphore::new(cfg.workers.clamp(1, Semaphore::MAX_PERMITS)));
    let app = App(Arc::new(Shared { ws, cfg, permits, limiter: Limiter::default() }));
    let router = routes::router(app);
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::from_std(listener)?;
        conn::serve(listener, max_connections, move |peer, req| answer(router.clone(), peer, req)).await;
        Ok(())
    })
}

/// What every route works with.
#[derive(Clone)]
struct App(Arc<Shared>);

struct Shared {
    ws: Arc<Workspace>,
    cfg: Config,
    /// One for each request that works on models (`-j`).
    permits: Arc<Semaphore>,
    limiter: Limiter,
}

impl std::ops::Deref for App {
    type Target = Shared;
    fn deref(&self) -> &Shared {
        &self.0
    }
}

impl App {
    /// Run `f`, which works on models: at most `workers` at once, the others wait.
    async fn work<T: Send + 'static>(&self, f: impl FnOnce() -> OpResult<T> + Send + 'static) -> OpResult<T> {
        let permit = self.permits.clone().acquire_owned().await.map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
        // the permit is held until `f` ends, also when the client goes away before
        blocking(move || {
            let _permit = permit;
            f()
        })
        .await
    }
}

/// The turn of a conversion: one at a time in the server, whatever the
/// environment. Taken before a worker's permit: conversions that wait leave
/// the workers to other requests.
async fn conversion_turn() -> OpResult<SemaphorePermit<'static>> {
    static TURN: Semaphore = Semaphore::const_new(1);
    TURN.acquire().await.map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))
}

/// Run `f`, which may block (a disk, a bucket, a long computation), on a
/// thread for that. A panic in it is an `internal` error.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> OpResult<T> + Send + 'static) -> OpResult<T> {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|_| Err(unanswered()))
}

fn unanswered() -> OpError {
    OpError::new(ErrorCode::Internal, "the request was not answered")
}

/// Longest request line or header line.
const MAX_LINE: usize = 8 << 10;
/// Most unread body bytes skipped to keep a connection open.
const MAX_DRAIN: u64 = 64 << 10;

/// The address a connection comes from (behind a proxy: the proxy's).
#[derive(Clone, Copy)]
struct Peer(IpAddr);

/// Answer a request that came in from `peer`: every request passes here.
async fn answer(mut router: Router, peer: IpAddr, req: hyper::Request<Incoming>) -> Response {
    let t = Timer::start();
    let method = req.method().clone();
    // the path only: a query string may carry anything
    let path = req.uri().path().to_string();
    let (mut head, body) = req.into_parts();
    let read = Arc::new(AtomicBool::new(body.is_end_stream()));
    let chunked = head.headers.contains_key(names::TRANSFER_ENCODING);
    let expects = head.headers.contains_key(names::EXPECT);
    let long_body = body_length(&head.headers).is_some_and(|n| n > MAX_DRAIN);

    let too_long = head.uri.path_and_query().is_some_and(|u| u.as_str().len() > MAX_LINE) || head.headers.iter().any(|(k, v)| k.as_str().len() + v.len() > MAX_LINE);
    let mut reply = match route_uri(&head.uri) {
        _ if too_long => reply::json(StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE, &OpError::new(ErrorCode::TooLarge, "request header line too long").to_json()),
        Some((route, uri)) if method != Method::CONNECT => {
            head.uri = uri;
            head.extensions.insert(route);
            head.extensions.insert(Peer(peer));
            let req = Request::from_parts(head, Body::new(Tracked { body, read: read.clone() }));
            // a panic in one request must not cost its client an answer
            let called = AssertUnwindSafe(router.call(req)).catch_unwind().await;
            called.map_or_else(|_| ApiError::from(unanswered()).into_response(), |r| r.unwrap_or_else(|never| match never {}))
        }
        _ => ApiError::from(OpError::new(ErrorCode::BadRequest, "malformed request")).into_response(),
    };
    // The connection ends when skipping the rest of the body would take long,
    // or the client still waits to be asked for it; and after a chunked body:
    // hyper takes one that also has a Content-Length as chunked (RFC 9112
    // 6.1), and a proxy that read it otherwise must not get what follows in
    // its body answered as another request.
    if too_long || chunked || (!read.load(Ordering::Acquire) && (long_body || expects)) {
        reply.headers_mut().insert(names::CONNECTION, HeaderValue::from_static("close"));
    }
    let line = format!("{method} {path} {}", reply.status().as_u16());
    reply.map(|body| Body::new(Logged { body, bytes: 0, line, t }))
}

/// A request body that notes when it has been read to its end.
struct Tracked {
    body: Incoming,
    read: Arc<AtomicBool>,
}

impl HttpBody for Tracked {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let frame = Pin::new(&mut self.body).poll_frame(cx);
        if matches!(frame, Poll::Ready(None)) || self.body.is_end_stream() {
            self.read.store(true, Ordering::Release);
        }
        frame
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// A reply body that logs its request once it is sent (or the client is gone).
struct Logged {
    body: Body,
    bytes: usize,
    line: String,
    t: Timer,
}

impl HttpBody for Logged {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let frame = Pin::new(&mut self.body).poll_frame(cx);
        if let Poll::Ready(Some(Ok(f))) = &frame {
            self.bytes += f.data_ref().map_or(0, Bytes::len);
        }
        frame
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

impl Drop for Logged {
    fn drop(&mut self) {
        ifcnext_ops::log::record(log::Level::Info, "ifcnext::http", format_args!("{} {} {} bytes", self.line, self.t, self.bytes));
    }
}

/// The browser checks (see the module docs), CORS and its preflight: before
/// anything else, a page from elsewhere (or a rebound DNS name) gets nothing.
async fn guard(State(app): State<App>, req: Request, next: Next) -> Response {
    let cors = cors_headers(req.headers(), &app.cfg);
    let mut reply = match check_host_and_origin(req.headers(), &app.cfg) {
        Err(e) => ApiError::from(e).into_response(),
        Ok(()) if req.method() == Method::OPTIONS => return routes::preflight(cors),
        Ok(()) => next.run(req).await,
    };
    for (name, value) in &cors {
        reply.headers_mut().append(name, value.clone());
    }
    reply
}

/// Who asks, by a download link or by its credentials, counted against its
/// limit: the routes behind it get the [`Session`] of the caller.
async fn auth(State(app): State<App>, req: Request, next: Next) -> Response {
    let (mut head, body) = req.into_parts();
    let (rate, caller) = match identify(&app, &head).await {
        Ok((caller, None)) => (Default::default(), Ok(caller)),
        Ok((caller, Some((bucket, limit)))) => {
            let (rate, counted) = count(&app.limiter, &bucket, limit);
            (rate, counted.map(|()| caller))
        }
        // wrong credentials are counted per address: guessing keys is slow
        Err(e) => {
            let (rate, counted) = count(&app.limiter, &format!("ip:{}", request_ip(&head.headers, &head.extensions)), app.cfg.rate_limit_anonymous);
            (rate, Err(counted.err().unwrap_or(e)))
        }
    };
    let mut reply = match caller {
        Ok(caller) => {
            head.extensions.insert(Session::new(app.ws.clone(), caller));
            next.run(Request::from_parts(head, body)).await
        }
        Err(e) => ApiError::from(e).into_response(),
    };
    reply.headers_mut().extend(rate);
    reply
}

async fn identify(app: &App, req: &Parts) -> Result<Identity, OpError> {
    if let Some((expires, sig)) = link_params(req.uri.query().unwrap_or("")) {
        // a download link is the credential of its own path (see `crate::login::Links`)
        let path = req.extensions.get::<RoutePath>().map(|p| p.0.clone()).unwrap_or_default();
        let readable = matches!(req.method, Method::GET | Method::HEAD) && path.ends_with("/content");
        let (app, expires, sig) = (app.clone(), expires.to_string(), sig.to_string());
        let valid = readable && blocking(move || Ok(app.cfg.links.get(app.ws.store(), false).map_err(|e| no_secret(&e))?.is_some_and(|l| l.verify(&path, &expires, &sig)))).await?;
        return if valid { Ok((Caller::Token, None)) } else { Err(OpError::new(ErrorCode::Unauthorized, "expired or invalid download link: ask for a new one (GET .../link)")) };
    }
    let ip = request_ip(&req.headers, &req.extensions);
    let given = credentials(&req.headers);
    if given.is_some_and(crate::access::is_api_key) {
        let (app, given) = (app.clone(), given.map(str::to_string));
        return blocking(move || caller_of(&app.ws, &app.cfg, given.as_deref(), &ip)).await;
    }
    caller_of(&app.ws, &app.cfg, given, &ip)
}

/// The secret of links cannot be read: the store's own message is for the log,
/// anyone can send a link.
fn no_secret(e: &OpError) -> OpError {
    log::error!(target: "ifcnext::http", "the signing secret cannot be read: {}", e.message);
    OpError::new(ErrorCode::Io, "the server cannot read its signing secret now: retry")
}

/// The address of the client that sent a request.
fn request_ip(headers: &HeaderMap, extensions: &Extensions) -> String {
    extensions.get::<Peer>().map_or_else(|| "unknown".to_string(), |p| client_ip(headers, p.0))
}
