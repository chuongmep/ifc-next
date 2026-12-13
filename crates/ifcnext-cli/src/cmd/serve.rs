//! `ifcnext serve` (HTTP API + MCP over HTTP) and `ifcnext mcp` (MCP on stdio).

use crate::cli::ServeArgs;
use crate::config::{self, Site};
use crate::error::{Fail, R};
use crate::workspace::Workspace;
use crate::{http, mcp};
use std::path::Path;
use std::process::ExitCode;

/// Bytes in a megabyte (`--max-upload-mb`).
const MB: u64 = 1 << 20;

/// Printed at start-up when `--bind` is not a loopback address (the same
/// advice is in `serve --help`): the server speaks plain HTTP and has no rate
/// limits of its own.
fn public_bind_warning(bind: &str) -> String {
    format!(
        "warning: {bind} accepts connections from other machines over plain HTTP. Put a reverse proxy (nginx, Caddy) in front of it for TLS and rate limits, and let only the proxy reach this address."
    )
}

/// Shortest token accepted on a non-local `--bind`.
const MIN_TOKEN_LEN: usize = 16;
/// Tokens copied from examples, refused on a non-local `--bind` whatever their
/// length (compared without case).
const PLACEHOLDER_TOKENS: &[&str] = &["change-me", "changeme", "change_me", "secret", "token", "password", "your-token", "<token>"];

/// Why `token` is too weak to guard a server other machines can reach.
fn weak_token(token: &str) -> Option<String> {
    let t = token.trim();
    if PLACEHOLDER_TOKENS.iter().any(|p| t.eq_ignore_ascii_case(p)) {
        return Some(format!("{t:?} is a placeholder"));
    }
    if t.chars().count() < MIN_TOKEN_LEN {
        return Some(format!("is shorter than {MIN_TOKEN_LEN} characters"));
    }
    None
}

/// Workers when `-j` is not given and the number of cores is unknown.
const DEFAULT_WORKERS: usize = 4;

pub fn serve(threads: Option<usize>, a: ServeArgs, no_index: bool) -> R {
    let check = a.check;
    let sites = sites(a)?;
    let mut ready = Vec::with_capacity(sites.len());
    for s in sites {
        ready.push(prepare(s, threads, no_index)?);
    }
    if check {
        for (ws, cfg) in &ready {
            println!("{}: {} on {} (auth: {}, uploads: {}, writes: {})", cfg.name, ws.root_display(), cfg.bind, if cfg.token.is_some() { "bearer token" } else { "none" }, on_off(cfg.allow_upload), on_off(ws.is_writable()));
        }
        println!("ok");
        return Ok(ExitCode::SUCCESS);
    }
    // every environment listens on its own port, in its own thread; the
    // first to stop (it could not listen) stops the server
    let (done, stopped) = std::sync::mpsc::channel();
    for (ws, cfg) in ready {
        let done = done.clone();
        std::thread::spawn(move || {
            let name = cfg.name.clone();
            let _ = done.send((name, http::run(std::sync::Arc::new(ws), cfg)));
        });
    }
    let (name, res) = stopped.recv().map_err(|e| Fail::internal(e.to_string()))?;
    res.map_err(|e| Fail::input(if name == DEFAULT_SITE { e.to_string() } else { format!("[env.{name}] {e}") }))?;
    Ok(ExitCode::SUCCESS)
}

/// The name of the one environment served without --config.
const DEFAULT_SITE: &str = "default";

fn on_off(b: bool) -> &'static str {
    if b {
        "on"
    } else {
        "off"
    }
}

/// The environments to serve: those of `--config`, or the one the flags describe.
fn sites(a: ServeArgs) -> Result<Vec<Site>, Fail> {
    // PaaS hosts (Render, Railway, Cloud Run, Heroku) say which port to use in PORT
    let bind = a.bind.clone().unwrap_or_else(|| std::env::var("PORT").ok().filter(|p| p.parse::<u16>().is_ok()).map_or_else(|| "127.0.0.1:8080".to_string(), |p| format!("0.0.0.0:{p}")));
    let cache_dir = a.cache_dir.clone().unwrap_or_else(|| std::env::temp_dir().join("ifcnext-cache"));
    let d = config::Defaults { bind, max_upload_mb: a.max_upload_mb, max_model_mb: a.max_model_mb, max_models: a.max_models, max_connections: a.max_connections, cache_dir, cache_max_mb: a.cache_max_mb };
    if let Some(path) = &a.config {
        return config::load(path, &a.env, &d);
    }
    Ok(vec![Site {
        name: DEFAULT_SITE.into(),
        root: a.root,
        bind: d.bind,
        token: a.token,
        no_auth: a.no_auth,
        cors: http::parse_cors(a.cors.as_deref()),
        allow_upload: a.allow_upload,
        allow_write: a.allow_write,
        mcp: !a.no_mcp,
        max_upload_mb: d.max_upload_mb,
        max_model_mb: d.max_model_mb,
        max_models: d.max_models,
        max_connections: d.max_connections,
        cache_dir: d.cache_dir,
        cache_max_mb: d.cache_max_mb,
        credentials: None,
    }])
}

/// Check an environment's settings and open its store: everything that can
/// be wrong fails here, before any port is opened.
fn prepare(s: Site, threads: Option<usize>, no_index: bool) -> Result<(Workspace, http::Config), Fail> {
    let named = |m: String| if s.name == DEFAULT_SITE { m } else { format!("[env.{}] {m}", s.name) };
    let bind = s.bind.clone();
    let token = s.token.clone().filter(|t| !t.is_empty());
    let host = bind.rsplit_once(':').map(|(h, _)| h).unwrap_or(&bind);
    let local = http::is_loopback(host);
    // an environment of ifcnext.toml is a deployment: it usually listens on
    // 127.0.0.1 behind a reverse proxy that puts it on the internet, so it
    // needs a token wherever it listens
    let public = !local || s.name != DEFAULT_SITE;
    if public && token.is_none() && !s.no_auth {
        let how = if s.name == DEFAULT_SITE { "set --token or IFCNEXT_TOKEN, or --no-auth behind your own auth proxy" } else { "set token = { env = \"IFCNEXT_TOKEN\" } (or a file), or no_auth = true behind your own auth proxy" };
        return Err(Fail::input(named(format!("refusing to serve {bind} without authentication: {how}"))));
    }
    if let Some(why) = token.as_deref().filter(|_| public).and_then(weak_token) {
        return Err(Fail::input(named(format!("refusing to serve {bind}: the token {why}; use a random one, e.g. IFCNEXT_TOKEN=$(openssl rand -hex 32)"))));
    }
    let cors = s.cors.iter().map(|o| o.trim().trim_end_matches('/').to_string()).filter(|o| !o.is_empty()).collect::<Vec<_>>();
    if cors.iter().any(|c| c == "*") && token.is_none() {
        return Err(Fail::input(named("--cors '*' would let any web page use this server: name the origins (--cors https://app.example.com) or set --token".into())));
    }
    if let Some(bad) = cors.iter().find(|c| *c != "*" && !(c.starts_with("http://") || c.starts_with("https://"))) {
        return Err(Fail::input(named(format!("--cors {bad:?}: give origins as scheme://host[:port], comma separated"))));
    }
    if !local {
        eprintln!("{}", named(public_bind_warning(&bind)));
    }
    let shown = s.root.to_str().and_then(crate::remote::Location::parse).map_or_else(|| s.root.display().to_string(), |l| l.to_string());
    let shown = format!("{} {shown}", if s.name == DEFAULT_SITE { "--root" } else { "store" });
    let ws = Workspace::with_credentials(&s.root, s.max_models, s.credentials.as_ref()).map_err(|e| Fail::input(named(format!("{shown}: {e}"))))?;
    if !ws.is_remote() && (s.allow_upload || s.allow_write) {
        warn_if_read_only(&s.root);
    }
    let ws = ws.with_writes(s.allow_write).with_index(!no_index).with_max_model_bytes(s.max_model_mb.saturating_mul(MB)).with_cache(s.cache_dir.clone(), s.cache_max_mb.saturating_mul(MB));
    // a bucket that does not exist, or credentials that do not work, fail now
    ws.check().map_err(|e| Fail::input(named(format!("{shown}: {}", e.message))))?;
    let workers = threads.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(DEFAULT_WORKERS)).max(2);
    let cfg = http::Config {
        name: s.name,
        bind,
        token,
        cors,
        workers,
        allow_upload: s.allow_upload,
        max_upload_bytes: s.max_upload_mb.saturating_mul(MB),
        mcp: s.mcp,
        // the Host and Origin checks keep web pages from a local server without a
        // token; behind a reverse proxy the Host is the public name, and a token
        // keeps them out anyway
        local: !public && s.token.as_deref().is_none_or(str::is_empty),
        port: 0,
        max_connections: usize::try_from(s.max_connections).unwrap_or(usize::MAX),
    };
    Ok((ws, cfg))
}

/// `ifcnext mcp`: ifc_create and ifc_edit only with `--allow-write`.
pub fn mcp(root: &Path, max_models: usize, max_model_mb: u64, allow_write: bool, no_index: bool) -> R {
    let ws = workspace(root, max_models)?;
    let ws = ws.with_cache(std::env::temp_dir().join("ifcnext-cache"), crate::cli::DEFAULT_CACHE_MAX_MB.saturating_mul(MB)).with_writes(allow_write).with_index(!no_index).with_max_model_bytes(max_model_mb.saturating_mul(MB));
    mcp::run_stdio(&ws)?;
    Ok(ExitCode::SUCCESS)
}

/// The served folder (`--root`): a local folder, or `s3://`, `az://`, `https://`.
fn workspace(root: &Path, max_models: usize) -> Result<Workspace, Fail> {
    // a URL is named without its query (a SAS token, a presigned signature)
    let shown = root.to_str().and_then(crate::remote::Location::parse).map_or_else(|| root.display().to_string(), |l| l.to_string());
    Workspace::new(root, max_models).map_err(|e| Fail::input(format!("--root {shown}: {e}")))
}

/// Writes are on but the folder is not writable (typically a Docker bind mount
/// owned by another user): say so at start-up, not on the first upload.
fn warn_if_read_only(root: &Path) {
    let probe = root.join(format!(".ifcnext-write-test-{}", std::process::id()));
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
        }
        Err(e) => eprintln!(
            "warning: uploads/edits are on, but {} is not writable ({e}); they will fail until the folder is writable by this user (Docker: set IFCNEXT_USER to the folder owner's uid:gid)",
            root.display()
        ),
    }
}
