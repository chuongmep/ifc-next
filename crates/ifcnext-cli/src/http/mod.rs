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

mod checks;
mod content;
mod limits;
mod reply;
mod request;
mod routes;

use crate::access::{self, Caller};
use crate::httpd::{Request, Server};
use crate::workspace::Workspace;
use checks::{caller_of, check_host_and_origin, client_ip};
use ifcnext_ops::{ErrorCode, OpError};
use limits::{count, rate_limits, Limiter, Permits};
use reply::{send_reply, set_extra, Reply};
use request::{api_path, link_params, percent_decode};
use std::io;
use std::sync::Arc;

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
    server.run(move |req| handle(Context { ws: &ws, cfg: &cfg, permits: &permits }, &limiter, req))
}

/// What every route works with.
#[derive(Clone, Copy)]
struct Context<'a> {
    ws: &'a Workspace,
    cfg: &'a Config,
    permits: &'a Permits,
}

fn handle(ctx: Context<'_>, limiter: &Limiter, mut req: Request<'_>) {
    let t = ifcnext_ops::log::Timer::start();
    let method = req.method().to_string();
    // the path only: a query string may carry anything
    let path = req.url().split('?').next().unwrap_or_default().to_string();
    set_extra(Vec::new());
    let routed = route(ctx, limiter, &mut req);
    let (status, bytes) = send_reply(req, ctx.cfg, ctx.permits, routed);
    set_extra(Vec::new());
    ifcnext_ops::log::record(log::Level::Info, "ifcnext::http", format_args!("{method} {path} {status} {t} {bytes} bytes"));
}

/// Dispatch a request; the checks run in this order (see the module docs).
fn route(ctx: Context<'_>, limiter: &Limiter, req: &mut Request<'_>) -> Result<Reply, OpError> {
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let path = api_path(&percent_decode(path, false));
    let method = req.method().to_string();

    // before anything else: a browser page from elsewhere (or a rebound DNS name) gets nothing
    check_host_and_origin(req, ctx.cfg)?;
    if method == "OPTIONS" {
        return Ok(routes::options(req, ctx.cfg));
    }
    if path == "/health" || path == "/" {
        return Ok(routes::health(ctx.ws));
    }
    if path == "/v1/auth/login" {
        return routes::auth::login(ctx.cfg, limiter, req, &method);
    }
    let caller = authenticate(ctx, limiter, req, &method, &path, query)?;
    access::with_caller(caller, || {
        if path == "/mcp" {
            return routes::mcp(ctx, req, &method);
        }
        let Some(rest) = path.strip_prefix("/v1/") else {
            return Err(OpError::new(ErrorCode::NotFound, format!("no route {path}; see GET /")));
        };
        let (first, tail) = rest.split_once('/').unwrap_or((rest, ""));
        match first {
            "files" if !tail.is_empty() => routes::files::files(ctx, req, &method, tail, query),
            "auth" => routes::auth::auth(ctx, req, &method, &path, tail, query),
            "projects" => routes::projects::projects(ctx, req, &method, tail, query),
            _ => routes::ops::op(ctx, req, &method, rest, query, None),
        }
    })
}

/// Who asks, counted against its limit: by a download link, or by its credentials.
fn authenticate(ctx: Context<'_>, limiter: &Limiter, req: &Request<'_>, method: &str, path: &str, query: &str) -> Result<Caller, OpError> {
    let Context { ws, cfg, .. } = ctx;
    let (caller, bucket) = match link_params(query) {
        // a download link is the credential of its own path (see `crate::login::Links`)
        Some((expires, sig)) => {
            let valid = matches!(method, "GET" | "HEAD") && path.ends_with("/content") && cfg.links.get(ws.store(), false).is_some_and(|l| l.verify(path, expires, sig));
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
    Ok(caller)
}
