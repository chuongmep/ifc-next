//! The routes, one module per group; what belongs to none is here.

mod auth;
mod files;
mod ops;
mod projects;

use super::content::{header_value, EXPOSED};
use super::reply::{json, json_bytes, Answer};
use super::request::{JsonBytes, RoutePath};
use super::{App, Session};
use axum::extract::State;
use axum::http::{header as names, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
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
        .route("/mcp", post(mcp))
        .route("/v1/auth/status", get(auth::status))
        .route("/v1/auth/api-keys", get(auth::list_keys).post(auth::create_key))
        .route("/v1/auth/api-keys/{key}", get(auth::get_key).delete(auth::revoke_key))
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
        "endpoints": ["POST /api/v1/auth/login", "GET /api/v1/auth/status", "GET|POST /api/v1/auth/api-keys", "GET|DELETE /api/v1/auth/api-keys/{key_id}", "GET|POST /api/v1/projects", "GET|PATCH|DELETE /api/v1/projects/{p}", "GET /api/v1/projects/{p}/models", "PUT|GET|DELETE /api/v1/projects/{p}/models/{path}", "GET /api/v1/projects/{p}/models/{path}/versions", "GET|HEAD /api/v1/projects/{p}/models/{path}/content", "GET /api/v1/projects/{p}/models/{path}/link", "GET|POST /api/v1/projects/{p}/models/{path}/{op}", "GET /api/v1/models", "GET|POST /api/v1/{op}", "PUT /api/v1/files/{path}", "GET /api/v1/files/{id|path}", "GET|HEAD /api/v1/files/{id|path}/content", "GET /api/v1/files/{id|path}/link", "DELETE /api/v1/files/{id|path}", "POST /api/v1/create", "POST /api/v1/edit", "POST /api/v1/clash", "POST /api/v1/validate", "POST /api/v1/evaluate", "POST /api/v1/validate_check", "GET|POST /api/v1/convert", "POST /mcp"],
    });
    json(StatusCode::OK, &v)
}

/// `POST /mcp`: one JSON-RPC message or batch; 202 when there is nothing to answer.
async fn mcp(State(app): State<App>, session: Session, JsonBytes(body, held): JsonBytes<MCP_BODY_LIMIT>) -> Answer {
    let reply = app.work(move || {
        let _held = held;
        Ok(crate::mcp::handle_bytes(&session, &body))
    });
    Ok(match reply.await? {
        Some(reply) => json_bytes(StatusCode::OK, reply.into_bytes()),
        None => json_bytes(StatusCode::ACCEPTED, Vec::new()),
    })
}
