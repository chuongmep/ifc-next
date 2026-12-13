//! `ifcnext serve` (HTTP API + MCP over HTTP) and `ifcnext mcp` (MCP on stdio).

use crate::cli::ServeArgs;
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
    let ServeArgs { root, bind, token, no_auth, cors, allow_upload, max_upload_mb, max_model_mb, max_models, no_mcp, allow_write, max_connections } = a;
    let token = token.filter(|t| !t.is_empty());
    let host = bind.rsplit_once(':').map(|(h, _)| h).unwrap_or(&bind);
    let local = http::is_loopback(host);
    if !local && token.is_none() && !no_auth {
        return Err(Fail::input(format!("refusing to serve {bind} without authentication: set --token or IFCNEXT_TOKEN (or pass --no-auth behind your own auth proxy)")));
    }
    if let Some(why) = token.as_deref().filter(|_| !local).and_then(weak_token) {
        return Err(Fail::input(format!("refusing to serve {bind}: the token {why}; use a random one, e.g. IFCNEXT_TOKEN=$(openssl rand -hex 32)")));
    }
    if !local {
        eprintln!("{}", public_bind_warning(&bind));
    }
    let cors = http::parse_cors(cors.as_deref());
    if cors.iter().any(|c| c == "*") && token.is_none() {
        return Err(Fail::input("--cors '*' would let any web page use this server: name the origins (--cors https://app.example.com) or set --token"));
    }
    if let Some(bad) = cors.iter().find(|c| *c != "*" && !(c.starts_with("http://") || c.starts_with("https://"))) {
        return Err(Fail::input(format!("--cors {bad:?}: give origins as scheme://host[:port], comma separated")));
    }
    let ws = workspace(&root, max_models)?;
    if ws.is_remote() && (allow_upload || allow_write) {
        return Err(Fail::input(format!("--root {}: models in object storage or on a web server are served read-only; drop --allow-upload / --allow-write (or serve a local folder)", ws.root_display())));
    }
    if allow_upload || allow_write {
        warn_if_read_only(&root);
    }
    let ws = ws.with_writes(allow_write).with_index(!no_index).with_max_model_bytes(max_model_mb.saturating_mul(MB));
    let workers = threads.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(DEFAULT_WORKERS)).max(2);
    let cfg = http::Config { bind, token, cors, workers, allow_upload, max_upload_bytes: max_upload_mb.saturating_mul(MB), mcp: !no_mcp, local, port: 0, max_connections: usize::try_from(max_connections).unwrap_or(usize::MAX) };
    http::run(std::sync::Arc::new(ws), cfg)?;
    Ok(ExitCode::SUCCESS)
}

/// `ifcnext mcp`: ifc_create and ifc_edit only with `--allow-write`.
pub fn mcp(root: &Path, max_models: usize, max_model_mb: u64, allow_write: bool, no_index: bool) -> R {
    let ws = workspace(root, max_models)?;
    if ws.is_remote() && allow_write {
        return Err(Fail::input(format!("--root {}: models in object storage or on a web server are served read-only; drop --allow-write (or serve a local folder)", ws.root_display())));
    }
    let ws = ws.with_writes(allow_write).with_index(!no_index).with_max_model_bytes(max_model_mb.saturating_mul(MB));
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
