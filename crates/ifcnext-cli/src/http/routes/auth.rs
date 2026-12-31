//! `/api/v1/auth/...`: the admin's login, the caller's status and API keys.

use crate::access;
use crate::http::limits::count;
use crate::http::openapi::check_query;
use crate::http::reply::{json, Answer, ApiError};
use crate::http::request::{JsonBody, Query, SMALL_BODY_LIMIT};
use crate::http::{blocking, request_ip, App};
use crate::workspace::Session;
use axum::extract::{FromRequest, Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ifcnext_ops::{ErrorCode, OpError};
use serde_json::{json, Value as Json};

/// `POST /api/v1/auth/login` `{"username", "password"}`: the admin's access
/// token (see [`crate::login`]), for 12 hours. Every attempt, right or wrong,
/// is counted per client address (10 a minute): guessing the password is slow.
pub(super) async fn login(State(app): State<App>, req: Request) -> Response {
    let ip = request_ip(&app, req.headers(), req.extensions());
    let (rate, counted) = count(&app.limiter, &format!("login:{ip}"), crate::login::ATTEMPTS_PER_MINUTE);
    let answer = match counted {
        Ok(()) => access_token(&app, &ip, req).await,
        Err(e) => Err(e.into()),
    };
    let mut reply = answer.unwrap_or_else(ApiError::into_response);
    reply.headers_mut().extend(rate);
    reply
}

async fn access_token(app: &App, ip: &str, req: Request) -> Answer {
    let Some(admin) = &app.cfg.admin else {
        return Err(OpError::new(ErrorCode::NotFound, "this server has no admin login: set IFCNEXT_ADMIN_USER and IFCNEXT_ADMIN_PASSWORD (or use its token, or an API key)").into());
    };
    let JsonBody(body, _held) = JsonBody::<SMALL_BODY_LIMIT>::from_request(req, app).await?;
    let field = |k: &str| body.get(k).and_then(Json::as_str).unwrap_or("");
    if !admin.is_login(field("username"), field("password")) {
        log::warn!(target: "ifcnext::http", "wrong admin login from {ip}");
        return Err(OpError::new(ErrorCode::Unauthorized, "wrong username or password").into());
    }
    let (token, expires_at) = admin.issue();
    log::info!(target: "ifcnext::http", "admin {:?} logged in from {ip}", admin.user);
    Ok(json(StatusCode::OK, &json!({"access_token": token, "token_type": "bearer", "expires_in": crate::login::SESSION_SECS, "expires_at": expires_at, "username": admin.user})))
}

/// `GET /api/v1/auth/status`
pub(super) async fn status(State(app): State<App>, session: Session) -> Answer {
    Ok(json(StatusCode::OK, &access::status(session.caller(), app.cfg.auth_enabled())))
}

/// `GET /api/v1/auth/api-keys` (API keys are for the admin, see [`crate::access`])
pub(super) async fn list_keys(session: Session, Query(q): Query) -> Answer {
    check_query("/api/v1/auth/api-keys", &q)?;
    Ok(json(StatusCode::OK, &blocking(move || access::list_keys(&session, &q)).await?))
}

/// `POST /api/v1/auth/api-keys`
pub(super) async fn create_key(session: Session, JsonBody(body, _held): JsonBody<SMALL_BODY_LIMIT>) -> Answer {
    Ok(json(StatusCode::CREATED, &blocking(move || access::create_key(&session, &Json::Object(body))).await?))
}

/// `GET /api/v1/auth/api-keys/{key_id}`
pub(super) async fn get_key(session: Session, Path(id): Path<String>) -> Answer {
    Ok(json(StatusCode::OK, &blocking(move || access::get_key(&session, &id)).await?))
}

/// `DELETE /api/v1/auth/api-keys/{key_id}`
pub(super) async fn revoke_key(session: Session, Path(id): Path<String>) -> Answer {
    Ok(json(StatusCode::OK, &blocking(move || access::revoke_key(&session, &id)).await?))
}
