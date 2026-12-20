//! `ifcnext serve` (HTTP API + MCP over HTTP) and `ifcnext mcp` (MCP on stdio).

use crate::cli::ServeArgs;
use crate::config::{self, Environment};
use crate::error::{Fail, CommandResult};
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

pub fn serve(threads: Option<usize>, a: ServeArgs, no_index: bool) -> CommandResult {
    let check = a.check;
    let flag_memory = a.memory_mb.and_then(|m| m.0);
    let (mut environments, file_memory) = environments(a)?;
    share_memory(&mut environments, flag_memory.or(file_memory).unwrap_or_else(default_memory_mb));
    let mut ready = Vec::with_capacity(environments.len());
    for s in environments {
        ready.push(prepare(s, threads, no_index)?);
    }
    if check {
        for (ws, cfg) in &ready {
            let mb = |b: Option<u64>| b.map_or("no limit".to_string(), |b| format!("{} MB", b / MB));
            println!(
                "{}: {} on {} (auth: {}, uploads: {}, writes: {}, memory: {}, largest model unpacked: {})",
                cfg.name,
                ws.root_display(),
                cfg.bind,
                http::auth_label(cfg),
                on_off(cfg.allow_upload),
                on_off(ws.is_writable()),
                mb(ws.memory()),
                mb(ws.max_model_bytes())
            );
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
            // an environment that panics stops the server too, instead of
            // leaving it up with one environment gone
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| http::run(std::sync::Arc::new(ws), cfg))).unwrap_or_else(|_| Err(std::io::Error::other("stopped by a panic")));
            let _ = done.send((name, res));
        });
    }
    drop(done);
    let (name, res) = stopped.recv().map_err(|e| Fail::internal(e.to_string()))?;
    res.map_err(|e| Fail::input(if name == DEFAULT_ENVIRONMENT { e.to_string() } else { format!("[env.{name}] {e}") }))?;
    Ok(ExitCode::SUCCESS)
}

/// The name of the one environment served without --config.
const DEFAULT_ENVIRONMENT: &str = "default";

fn on_off(b: bool) -> &'static str {
    if b {
        "on"
    } else {
        "off"
    }
}

/// The memory the server may use for open models, in MB, when nothing says:
/// 40% of the machine's (or, in a container, of its limit): on a 2 GB
/// machine, 800 MB, and a model being read (at most half of it) still fits.
fn default_memory_mb() -> u64 {
    machine_memory_mb().map_or(1024, |m| (m * 2 / 5).max(256))
}

/// The memory of the machine, or the limit of the container it runs in, in MB (Linux).
fn machine_memory_mb() -> Option<u64> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let read = |p: &str| std::fs::read_to_string(p).ok();
    let mut found = Vec::new();
    // cgroup v2, then v1 (a huge value is "no limit")
    for p in ["/sys/fs/cgroup/memory.max", "/sys/fs/cgroup/memory/memory.limit_in_bytes"] {
        if let Some(b) = read(p).and_then(|s| s.trim().parse::<u64>().ok()).filter(|&b| b < 1 << 50) {
            found.push(b >> 20);
        }
    }
    let total_kb = read("/proc/meminfo").and_then(|s| s.lines().find_map(|l| l.strip_prefix("MemTotal:").and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())));
    found.extend(total_kb.map(|kb| kb >> 10));
    found.into_iter().min()
}

/// Give the environments that set no `memory_mb` of their own an equal
/// share of what is left of `total_mb` (0: no limit).
fn share_memory(environments: &mut [Environment], total_mb: u64) {
    let own: u64 = environments.iter().filter_map(|s| s.memory_mb).sum();
    let rest = environments.iter().filter(|s| s.memory_mb.is_none()).count() as u64;
    let each = if total_mb == 0 { 0 } else { (total_mb.saturating_sub(own) / rest.max(1)).max(64) };
    for s in environments.iter_mut().filter(|s| s.memory_mb.is_none()) {
        s.memory_mb = Some(each);
    }
}

/// The environments to serve: those of `--config`, or the one the flags
/// describe; and the memory `[defaults]` gives the whole server.
fn environments(a: ServeArgs) -> Result<(Vec<Environment>, Option<u64>), Fail> {
    // PaaS hosts (Render, Railway, Cloud Run, Heroku) say which port to use in PORT
    let bind = a.bind.clone().unwrap_or_else(|| std::env::var("PORT").ok().filter(|p| p.parse::<u16>().is_ok()).map_or_else(|| "127.0.0.1:8080".to_string(), |p| format!("0.0.0.0:{p}")));
    let cache_dir = a.cache_dir.clone().unwrap_or_else(default_cache_dir);
    let d = config::Defaults { bind, max_upload_mb: a.max_upload_mb, max_model_mb: a.max_model_mb, max_models: a.max_models, max_connections: a.max_connections, rate_limit: a.rate_limit, rate_limit_anonymous: a.rate_limit_anonymous, cache_dir, cache_max_mb: a.cache_max_mb };
    if let Some(path) = &a.config {
        return config::load(path, &a.env, &d);
    }
    Ok((
        vec![Environment {
        name: DEFAULT_ENVIRONMENT.into(),
        root: a.root,
        bind: d.bind,
        token: a.token,
        admin_user: a.admin_user,
        admin_password: a.admin_password,
        no_auth: a.no_auth,
        cors: http::parse_cors(a.cors.as_deref()),
        allow_upload: a.allow_upload,
        allow_write: a.allow_write,
        mcp: !a.no_mcp,
        max_upload_mb: d.max_upload_mb,
        max_model_mb: d.max_model_mb,
        max_models: d.max_models,
        max_connections: d.max_connections,
        rate_limit: d.rate_limit,
        rate_limit_anonymous: d.rate_limit_anonymous,
        cache_dir: d.cache_dir,
            cache_max_mb: d.cache_max_mb,
            memory_mb: None,
            credentials: None,
        }],
        None,
    ))
}

/// Check an environment's settings and open its store: everything that can
/// be wrong fails here, before any port is opened.
fn prepare(s: Environment, threads: Option<usize>, no_index: bool) -> Result<(Workspace, http::Config), Fail> {
    let named = |m: String| if s.name == DEFAULT_ENVIRONMENT { m } else { format!("[env.{}] {m}", s.name) };
    let bind = s.bind.clone();
    let token = s.token.clone().filter(|t| !t.is_empty());
    let host = bind.rsplit_once(':').map(|(h, _)| h).unwrap_or(&bind);
    let local = http::is_loopback(host);
    // an environment of ifcnext.toml is a deployment: it usually listens on
    // 127.0.0.1 behind a reverse proxy that puts it on the internet, so it
    // needs a token wherever it listens
    let public = !local || s.name != DEFAULT_ENVIRONMENT;
    let admin_user = s.admin_user.clone().map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    let admin_password = s.admin_password.clone().filter(|p| !p.is_empty());
    match (&admin_user, &admin_password) {
        (Some(_), None) | (None, Some(_)) => return Err(Fail::input(named("the admin login needs both a username and a password (IFCNEXT_ADMIN_USER and IFCNEXT_ADMIN_PASSWORD)".into()))),
        (Some(u), _) if u.chars().count() > 64 || u.chars().any(char::is_control) => return Err(Fail::input(named("the admin username: at most 64 characters, no control characters".into()))),
        _ => {}
    }
    if let Some(why) = admin_password.as_deref().filter(|_| public).and_then(crate::login::weak_password) {
        return Err(Fail::input(named(format!("refusing to serve {bind}: the admin password {why}; use a long one, e.g. IFCNEXT_ADMIN_PASSWORD=$(openssl rand -base64 18)"))));
    }
    if public && token.is_none() && admin_user.is_none() && !s.no_auth {
        let how = if s.name == DEFAULT_ENVIRONMENT { "set --token or IFCNEXT_TOKEN (or an admin login: IFCNEXT_ADMIN_USER and IFCNEXT_ADMIN_PASSWORD), or --no-auth behind your own auth proxy" } else { "set token = { env = \"IFCNEXT_TOKEN\" } (or a file) or admin_user and admin_password, or no_auth = true behind your own auth proxy" };
        return Err(Fail::input(named(format!("refusing to serve {bind} without authentication: {how}"))));
    }
    if let Some(why) = token.as_deref().filter(|_| public).and_then(weak_token) {
        return Err(Fail::input(named(format!("refusing to serve {bind}: the token {why}; use a random one, e.g. IFCNEXT_TOKEN=$(openssl rand -hex 32)"))));
    }
    let cors = s.cors.iter().map(|o| o.trim().trim_end_matches('/').to_string()).filter(|o| !o.is_empty()).collect::<Vec<_>>();
    if cors.iter().any(|c| c == "*") && token.is_none() && admin_user.is_none() {
        return Err(Fail::input(named("--cors '*' would let any web page use this server: name the origins (--cors https://app.example.com) or set --token".into())));
    }
    if let Some(bad) = cors.iter().find(|c| *c != "*" && !(c.starts_with("http://") || c.starts_with("https://"))) {
        return Err(Fail::input(named(format!("--cors {bad:?}: give origins as scheme://host[:port], comma separated"))));
    }
    if !local {
        eprintln!("{}", named(public_bind_warning(&bind)));
    }
    let shown = s.root.to_str().and_then(crate::remote::Location::parse).map_or_else(|| s.root.display().to_string(), |l| l.to_string());
    let shown = format!("{} {shown}", if s.name == DEFAULT_ENVIRONMENT { "--root" } else { "store" });
    let ws = Workspace::with_credentials(&s.root, s.max_models, s.credentials.as_ref()).map_err(|e| Fail::input(named(format!("{shown}: {e}"))))?;
    if !ws.is_remote() && (s.allow_upload || s.allow_write) {
        warn_if_read_only(&s.root);
    }
    let ws = ws
        .with_writes(s.allow_write)
        .with_index(!no_index)
        .with_max_model_bytes(s.max_model_mb.saturating_mul(MB))
        .with_memory(s.memory_mb.unwrap_or(0).saturating_mul(MB))
        .with_cache(s.cache_dir.clone(), s.cache_max_mb.saturating_mul(MB));
    // a bucket that does not exist, or credentials that do not work, fail now
    ws.check().map_err(|e| Fail::input(named(format!("{shown}: {}", e.message))))?;
    // the signing secret of access tokens is kept in the store: tokens work after a restart and on every server of it
    // made (and kept in the store) only for a login, or when a first link is signed
    let secret = if admin_user.is_some() { Some(crate::login::store_secret(ws.store()).map_err(|e| Fail::input(named(format!("{shown}: {}", e.message))))?) } else { None };
    let admin = admin_user.zip(admin_password).zip(secret.as_ref()).map(|((u, p), s)| std::sync::Arc::new(crate::login::Admin::new(&u, &p, s)));
    let links = crate::login::LazyLinks::new(secret.as_deref());
    let host_checked = !public && token.is_none() && admin.is_none();
    let workers = threads.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(DEFAULT_WORKERS)).max(2);
    let cfg = http::Config {
        name: s.name,
        bind,
        token,
        admin,
        links,
        cors,
        workers,
        allow_upload: s.allow_upload,
        max_upload_bytes: s.max_upload_mb.saturating_mul(MB),
        mcp: s.mcp,
        // the Host and Origin checks keep web pages from a local server without a
        // token; behind a reverse proxy the Host is the public name, and a token
        // keeps them out anyway
        local: host_checked,
        port: 0,
        max_connections: usize::try_from(s.max_connections).unwrap_or(usize::MAX),
        rate_limit: s.rate_limit,
        rate_limit_anonymous: s.rate_limit_anonymous,
    };
    Ok((ws, cfg))
}

/// `ifcnext mcp`: ifc_create and ifc_edit only with `--allow-write`.
pub fn mcp(root: &Path, max_models: usize, max_model_mb: u64, memory_mb: Option<crate::cli::MemoryMb>, allow_write: bool, no_index: bool) -> CommandResult {
    let ws = workspace(root, max_models)?;
    let ws = ws
        .with_cache(default_cache_dir(), crate::cli::DEFAULT_CACHE_MAX_MB.saturating_mul(MB))
        .with_writes(allow_write)
        .with_index(!no_index)
        .with_max_model_bytes(max_model_mb.saturating_mul(MB))
        .with_memory(memory_mb.and_then(|m| m.0).unwrap_or_else(default_memory_mb).saturating_mul(MB));
    mcp::run_stdio(&ws.local())?;
    Ok(ExitCode::SUCCESS)
}

/// The user's own cache folder: models are served from it as they are, so it
/// must not be one other users of the machine can write to (a shared
/// temporary folder): `%LOCALAPPDATA%\ifcnext\cache`, `$XDG_CACHE_HOME/ifcnext`
/// or `~/.cache/ifcnext`.
fn default_cache_dir() -> std::path::PathBuf {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    let dir = if cfg!(windows) { var("LOCALAPPDATA").map(|d| d.join("ifcnext").join("cache")) } else { var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache"))).map(|d| d.join("ifcnext")) };
    dir.unwrap_or_else(|| std::env::temp_dir().join("ifcnext-cache"))
}

/// The served folder (`--root`): a local folder, or `s3://`, `az://`, `https://`.
/// The store `root` (a folder, or a bucket with the credentials in the
/// environment), checked, for `ifcnext keys` and `ifcnext projects`.
pub fn open_store(root: &Path) -> Result<Workspace, Fail> {
    let ws = workspace(root, 1)?;
    ws.check().map_err(|e| Fail::input(format!("--root: {}", e.message)))?;
    Ok(ws)
}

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
