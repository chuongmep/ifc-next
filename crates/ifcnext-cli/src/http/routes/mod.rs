//! The routes, one module per group; what belongs to none is here.

mod auth;
mod files;
mod ops;
mod projects;

use super::content::{header_value, EXPOSED};
use super::reply::{json, json_bytes, Answer};
use super::request::{JsonBytes, RoutePath};
use super::{conversion_turn, openapi, App, Session};
use axum::extract::State;
use axum::http::{header as names, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::from_fn_with_state;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{any, get, post, put};
use axum::{Extension, Router};
use ifcnext_ops::{ErrorCode, OpError};
use serde_json::json;

/// Largest body of a POST to /mcp.
const MCP_BODY_LIMIT: usize = 1 << 20;

/// Every route. A path is matched as [`super::request::route_uri`] gives it:
/// without `/api`, and `{file}` and `{model}` hold a whole path.
pub(super) fn router(app: App) -> Router {
    let model = "/v1/projects/{project}/models/{model}";
    let routes = Router::new()
        .route("/mcp", if app.cfg.settings.mcp { post(mcp) } else { any(no_mcp) })
        .route("/v1/auth/status", get(auth::status))
        .route("/v1/auth/api-keys", get(auth::list_keys).post(auth::create_key))
        .route("/v1/auth/api-keys/{key_id}", get(auth::get_key).delete(auth::revoke_key))
        .route("/v1/projects", get(projects::list).post(projects::create))
        .route("/v1/projects/{project}", get(projects::read).patch(projects::update).delete(projects::delete))
        .route("/v1/projects/{project}/models", get(projects::models))
        .route(model, put(projects::upload).get(projects::model).delete(projects::delete_model))
        .route(&format!("{model}/versions"), get(projects::versions))
        .route(&format!("{model}/content"), get(projects::content))
        .route(&format!("{model}/link"), get(projects::link))
        .route(&format!("{model}/{{op}}"), get(projects::get_op).post(projects::post_op))
        .route("/v1/files/{file}", put(files::upload).get(files::read).delete(files::delete))
        .route("/v1/files/{file}/content", get(files::content))
        .route("/v1/files/{file}/link", get(files::link))
        .route("/v1/{op}", get(ops::get_op).post(ops::post_op))
        .fallback(no_route)
        .method_not_allowed_fallback(wrong_method)
        .layer(from_fn_with_state(app.clone(), super::auth));
    // without credentials
    let open = Router::new()
        .route("/", any(health))
        .route("/health", any(health))
        .route("/v1/openapi.json", get(document))
        .route("/v1/docs", get(|| async { Html(openapi::PAGE) }))
        .route("/v1/auth/login", post(auth::login))
        .method_not_allowed_fallback(wrong_method);
    routes.merge(open).layer(from_fn_with_state(app.clone(), super::guard)).with_state(app)
}

async fn no_route(Extension(RoutePath(path)): Extension<RoutePath>) -> Answer {
    Err(OpError::new(ErrorCode::NotFound, format!("no route {path}; see GET /")).into())
}

/// The methods a path has are in the `Allow` header of the reply.
async fn wrong_method(method: Method, Extension(RoutePath(path)): Extension<RoutePath>) -> Answer {
    Err(OpError::new(ErrorCode::MethodNotAllowed, format!("{method} {path}: the methods it has are in the Allow header; see GET /")).into())
}

/// CORS preflight: the allowed methods and headers, for an origin given with
/// `--cors` (`headers`: its CORS headers; empty for any other).
pub(super) fn preflight(mut headers: HeaderMap) -> Response {
    if !headers.is_empty() {
        headers.insert(names::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS"));
        headers.insert(names::ACCESS_CONTROL_EXPOSE_HEADERS, header_value(&format!("{EXPOSED}, RateLimit-Limit, RateLimit-Remaining, RateLimit-Reset, Retry-After")));
        headers.insert(names::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("Authorization, X-API-Key, Content-Type, If-None-Match, If-Range, Range, Mcp-Session-Id, Mcp-Protocol-Version"));
    }
    (StatusCode::NO_CONTENT, headers).into_response()
}

/// `GET /health` (and `/`): liveness and the endpoints, without auth.
async fn health(State(app): State<App>) -> Response {
    let mb = |b: u64| b >> 20;
    let v = json!({
        "name": "ifcnext",
        "version": env!("CARGO_PKG_VERSION"),
        "status": "ok",
        // the memory the open models take (about), and their limit: when it is
        // always full, give the server more (memory_mb)
        "memory_mb": {"models": mb(app.ws.memory_used()), "limit": app.ws.memory().map(mb)},
        "endpoints": openapi::summary(&app.cfg),
    });
    json(StatusCode::OK, &v)
}

/// `GET /api/v1/openapi.json`
async fn document(State(app): State<App>) -> Response {
    json(StatusCode::OK, &openapi::document(&app.cfg))
}

async fn no_mcp() -> Answer {
    Err(OpError::new(ErrorCode::NotFound, "MCP is disabled (--no-mcp)").into())
}

/// The MCP tool that converts, as a message names it.
const CONVERT_TOOL: &[u8] = b"ifc_convert";

/// `POST /mcp`: one JSON-RPC message or batch; 202 when there is nothing to answer.
async fn mcp(State(app): State<App>, session: Session, JsonBytes(body, held): JsonBytes<MCP_BODY_LIMIT>) -> Answer {
    // a message that may convert waits for its turn first
    let converts = body.windows(CONVERT_TOOL.len()).any(|w| w == CONVERT_TOOL);
    let turn = if converts { Some(conversion_turn().await?) } else { None };
    let reply = app.work(move || {
        let _held = held;
        let _turn = turn;
        Ok(crate::mcp::handle_bytes(&session, &body))
    });
    Ok(match reply.await? {
        Some(reply) => json_bytes(StatusCode::OK, reply.into_bytes()),
        None => json_bytes(StatusCode::ACCEPTED, Vec::new()),
    })
}
