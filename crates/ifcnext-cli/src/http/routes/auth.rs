//! `/api/v1/auth/...`: the admin's login, the caller's status and API keys.

use crate::access;
use crate::http::checks::client_ip;
use crate::http::limits::{count, Limiter};
use crate::http::reply::Reply;
use crate::http::request::{json_body, query_args, SMALL_BODY_LIMIT};
use crate::http::{Config, Context};
use crate::httpd::Request;
use crate::workspace::Workspace;
use ifcnext_ops::{ErrorCode, OpError};
use serde_json::{json, Value as Json};

/// `POST /api/v1/auth/login` `{"username", "password"}`: the admin's access
/// token (see [`crate::login`]), for 12 hours. Every attempt, right or wrong,
/// is counted per client address (10 a minute): guessing the password is slow.
pub(in crate::http) fn login(cfg: &Config, limiter: &Limiter, req: &mut Request<'_>, method: &str) -> Result<Reply, OpError> {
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

/// `/api/v1/auth/{tail}`, once the caller is known.
pub(in crate::http) fn auth(ctx: Context<'_>, req: &mut Request<'_>, method: &str, path: &str, tail: &str, query: &str) -> Result<Reply, OpError> {
    match tail.split_once('/').unwrap_or((tail, "")) {
        ("status", "") => match method {
            "GET" => Ok(Reply::Json(200, access::status(ctx.cfg.auth_enabled()))),
            _ => Err(OpError::new(ErrorCode::MethodNotAllowed, "GET /api/v1/auth/status")),
        },
        ("api-keys", id) => keys(ctx.ws, req, method, id, query),
        _ => Err(OpError::new(ErrorCode::NotFound, format!("no route {path}: /api/v1/auth/status, /api/v1/auth/api-keys"))),
    }
}

/// `/api/v1/auth/api-keys[/{key_id}]`: API keys (admin only, see [`crate::access`]).
fn keys(ws: &Workspace, req: &mut Request<'_>, method: &str, id: &str, query: &str) -> Result<Reply, OpError> {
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
