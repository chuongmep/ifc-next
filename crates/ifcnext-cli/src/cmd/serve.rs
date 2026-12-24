//! `ifcnext serve` (HTTP API + MCP over HTTP) and `ifcnext mcp` (MCP on stdio).

use crate::cli::{McpArgs, ServeArgs};
use crate::config::{self, Environment, Settings, MB};
use crate::error::{CommandResult, Fail};
use crate::workspace::Workspace;
use crate::{http, mcp};
use std::path::Path;
use std::process::ExitCode;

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
                on_off(cfg.settings.uploads),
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

/// Keep tables that are made in the background to 40% of the memory, where it is known.
pub fn limit_table_memory() {
    if let Some(mb) = machine_memory_mb() {
        ifcnext::cache::set_table_memory((mb * 2 / 5).saturating_mul(MB));
    }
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
    let own: u64 = environments.iter().filter_map(|s| s.settings.memory_mb).sum();
    let rest = environments.iter().filter(|s| s.settings.memory_mb.is_none()).count() as u64;
    let each = if total_mb == 0 { 0 } else { (total_mb.saturating_sub(own) / rest.max(1)).max(64) };
    for s in environments.iter_mut().filter(|s| s.settings.memory_mb.is_none()) {
        s.settings.memory_mb = Some(each);
    }
}

/// The environments to serve: those of `--config`, or the one the flags
/// describe; and the memory `[defaults]` gives the whole server.
fn environments(a: ServeArgs) -> Result<(Vec<Environment>, Option<u64>), Fail> {
    // PaaS hosts (Render, Railway, Cloud Run, Heroku) say which port to use in PORT
    let bind = a.bind.clone().unwrap_or_else(|| std::env::var("PORT").ok().filter(|p| p.parse::<u16>().is_ok()).map_or_else(|| "127.0.0.1:8080".to_string(), |p| format!("0.0.0.0:{p}")));
    let settings = Settings::from_flags(&a, default_cache_dir);
    if let Some(path) = &a.config {
        return config::load(path, &a.env, &bind, settings);
    }
    let environment = Environment { name: DEFAULT_ENVIRONMENT.into(), root: a.root, bind, token: a.token, admin_user: a.admin_user, admin_password: a.admin_password, credentials: None, settings };
    Ok((vec![environment], None))
}

/// Whether `s` is the server the flags describe, not an environment of a file.
fn is_from_flags(s: &Environment) -> bool {
    s.name == DEFAULT_ENVIRONMENT
}

/// Check an environment's settings and open its store: everything that can
/// be wrong fails here, before any port is opened.
fn prepare(s: Environment, threads: Option<usize>, no_index: bool) -> Result<(Workspace, http::Config), Fail> {
    let named = |m: String| if is_from_flags(&s) { m } else { format!("[env.{}] {m}", s.name) };
    let refused = |m: String| Fail::input(named(m));
    let access = check_access(&s).map_err(refused)?;
    if !access.local {
        eprintln!("{}", named(public_bind_warning(&s.bind)));
    }
    let (ws, secret) = open_environment(&s, no_index, access.admin.is_some()).map_err(refused)?;
    let admin = access.admin.zip(secret.as_ref()).map(|((user, password), secret)| std::sync::Arc::new(crate::login::Admin::new(&user, &password, secret)));
    let cfg = http::Config {
        // the Host and Origin checks keep web pages from a local server without a
        // token; behind a reverse proxy the Host is the public name, and a token
        // keeps them out anyway
        local: !access.public && access.token.is_none() && admin.is_none(),
        name: s.name,
        bind: s.bind,
        token: access.token,
        admin,
        links: crate::login::LazyLinks::new(secret.as_deref()),
        workers: threads.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(DEFAULT_WORKERS)).max(2),
        port: 0,
        settings: Settings { cors: access.cors, ..s.settings },
    };
    Ok((ws, cfg))
}

/// Who may use an environment, checked.
struct CheckedAccess {
    /// It listens on a loopback address.
    local: bool,
    /// Others may reach it: it must authenticate them.
    public: bool,
    token: Option<String>,
    /// The admin's username and password.
    admin: Option<(String, String)>,
    cors: Vec<String>,
}

/// The token, the admin login and the origins of `s`, or why they are refused.
fn check_access(s: &Environment) -> Result<CheckedAccess, String> {
    let host = s.bind.rsplit_once(':').map(|(h, _)| h).unwrap_or(&s.bind);
    let local = http::is_loopback(host);
    // an environment of ifcnext.toml is a deployment: it usually listens on
    // 127.0.0.1 behind a reverse proxy that puts it on the internet, so it
    // needs a token wherever it listens
    let public = !local || !is_from_flags(s);
    let admin = check_login(s, public)?;
    let token = check_token(s, public, admin.is_some())?;
    let cors = check_cors(&s.settings.cors, token.is_some() || admin.is_some())?;
    Ok(CheckedAccess { local, public, token, admin, cors })
}

/// The admin's username and password, if `s` has them.
fn check_login(s: &Environment, public: bool) -> Result<Option<(String, String)>, String> {
    let user = s.admin_user.as_deref().map(str::trim).filter(|u| !u.is_empty());
    let password = s.admin_password.as_deref().filter(|p| !p.is_empty());
    let (user, password) = match (user, password) {
        (None, None) => return Ok(None),
        (Some(user), Some(password)) => (user, password),
        _ => return Err("the admin login needs both a username and a password (IFCNEXT_ADMIN_USER and IFCNEXT_ADMIN_PASSWORD)".into()),
    };
    if user.chars().count() > 64 || user.chars().any(char::is_control) {
        return Err("the admin username: at most 64 characters, no control characters".into());
    }
    if let Some(why) = crate::login::weak_password(password).filter(|_| public) {
        return Err(format!("refusing to serve {}: the admin password {why}; use a long one, e.g. IFCNEXT_ADMIN_PASSWORD=$(openssl rand -base64 18)", s.bind));
    }
    Ok(Some((user.to_string(), password.to_string())))
}

/// The token, if `s` has one; a public server needs one, or a login (`has_login`), or `no_auth`.
fn check_token(s: &Environment, public: bool, has_login: bool) -> Result<Option<String>, String> {
    let token = s.token.clone().filter(|t| !t.is_empty());
    if public && token.is_none() && !has_login && !s.settings.no_auth {
        let how = if is_from_flags(s) { "set --token or IFCNEXT_TOKEN (or an admin login: IFCNEXT_ADMIN_USER and IFCNEXT_ADMIN_PASSWORD), or --no-auth behind your own auth proxy" } else { "set token = { env = \"IFCNEXT_TOKEN\" } (or a file) or admin_user and admin_password, or no_auth = true behind your own auth proxy" };
        return Err(format!("refusing to serve {} without authentication: {how}", s.bind));
    }
    if let Some(why) = token.as_deref().filter(|_| public).and_then(weak_token) {
        return Err(format!("refusing to serve {}: the token {why}; use a random one, e.g. IFCNEXT_TOKEN=$(openssl rand -hex 32)", s.bind));
    }
    Ok(token)
}

/// The origins browsers may call from; any (`*`) only of a server that authenticates.
fn check_cors(origins: &[String], authenticates: bool) -> Result<Vec<String>, String> {
    let origins = origins.iter().map(|o| o.trim().trim_end_matches('/').to_string()).filter(|o| !o.is_empty()).collect::<Vec<_>>();
    if origins.iter().any(|o| o == "*") && !authenticates {
        return Err("--cors '*' would let any web page use this server: name the origins (--cors https://app.example.com) or set --token".into());
    }
    if let Some(bad) = origins.iter().find(|o| *o != "*" && !(o.starts_with("http://") || o.starts_with("https://"))) {
        return Err(format!("--cors {bad:?}: give origins as scheme://host[:port], comma separated"));
    }
    Ok(origins)
}

/// The workspace over the store of `s`, and the secret that signs access
/// tokens, which is kept in the store (tokens work after a restart and on
/// every server of it): made here only for a login (`has_login`), else when
/// a first link is signed.
fn open_environment(s: &Environment, no_index: bool, has_login: bool) -> Result<(Workspace, Option<Vec<u8>>), String> {
    let location = s.root.to_str().and_then(crate::remote::Location::parse).map_or_else(|| s.root.display().to_string(), |l| l.to_string());
    let shown = format!("{} {location}", if is_from_flags(s) { "--root" } else { "store" });
    let settings = &s.settings;
    let ws = Workspace::with_credentials(&s.root, settings.max_models, s.credentials.as_ref()).map_err(|e| format!("{shown}: {e}"))?;
    if !ws.is_remote() && (settings.uploads || settings.writes) {
        warn_if_read_only(&s.root);
    }
    let ws = ws
        .with_writes(settings.writes)
        .with_index(!no_index)
        .with_max_model_bytes(settings.max_model_mb.saturating_mul(MB))
        .with_memory(settings.memory_mb.unwrap_or(0).saturating_mul(MB))
        .with_cache(settings.cache_dir.clone(), settings.cache_max_mb.saturating_mul(MB));
    // a bucket that does not exist, or credentials that do not work, fail now
    ws.check().map_err(|e| format!("{shown}: {}", e.message))?;
    let secret = if has_login { Some(crate::login::store_secret(ws.store()).map_err(|e| format!("{shown}: {}", e.message))?) } else { None };
    Ok((ws, secret))
}

/// `ifcnext mcp`: ifc_create, ifc_edit and ifc_convert write with `--allow-write`;
/// without it they are dry runs.
pub fn mcp(a: McpArgs, no_index: bool) -> CommandResult {
    let ws = workspace(&a.root, a.max_models)?;
    let ws = ws
        .with_cache(default_cache_dir(), crate::cli::DEFAULT_CACHE_MAX_MB.saturating_mul(MB))
        .with_writes(a.allow_write && !a.read_only)
        .with_dry_runs(!a.read_only)
        .with_index(!no_index)
        .with_max_model_bytes(a.max_model_mb.saturating_mul(MB))
        .with_memory(a.memory_mb.and_then(|m| m.0).unwrap_or_else(default_memory_mb).saturating_mul(MB));
    mcp::run_stdio(&ws.local())?;
    Ok(ExitCode::SUCCESS)
}

/// The user's own cache folder: models are served from it as they are, so it
/// must not be one other users of the machine can write to (a shared
/// temporary folder): `%LOCALAPPDATA%\ifcnext\cache`, `$XDG_CACHE_HOME/ifcnext`
/// or `~/.cache/ifcnext`.
fn default_cache_dir() -> std::path::PathBuf {
    ifcnext::cache::Cache::user().map_or_else(|| std::env::temp_dir().join("ifcnext-cache"), |c| c.dir().to_path_buf())
}

/// The store `root` (a folder, or a bucket with the credentials in the
/// environment), checked, for `ifcnext keys` and `ifcnext projects`.
pub fn open_store(root: &Path) -> Result<Workspace, Fail> {
    let ws = workspace(root, 1)?;
    ws.check().map_err(|e| Fail::input(format!("--root: {}", e.message)))?;
    Ok(ws)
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
