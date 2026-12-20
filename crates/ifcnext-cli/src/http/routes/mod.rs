//! The routes, one module per group; what belongs to none is here.

pub(super) mod auth;
pub(super) mod files;
pub(super) mod ops;
pub(super) mod projects;

use super::checks::cors_headers;
use super::content::EXPOSED;
use super::reply::{header, Reply};
use super::request::{check_content_type, read_body};
use super::{Config, Context};
use crate::httpd::Request;
use crate::workspace::Workspace;
use ifcnext_ops::{ErrorCode, OpError};
use serde_json::json;

/// Largest body of a POST to /mcp.
const MCP_BODY_LIMIT: usize = 1 << 20;

/// CORS preflight: the allowed methods and headers, for an origin given with `--cors`.
pub(super) fn options(req: &Request<'_>, cfg: &Config) -> Reply {
    let mut headers = cors_headers(req, cfg);
    if !headers.is_empty() {
        headers.push(header("Access-Control-Allow-Methods", "GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS"));
        headers.push(header("Access-Control-Expose-Headers", &format!("{EXPOSED}, RateLimit-Limit, RateLimit-Remaining, RateLimit-Reset, Retry-After")));
        headers.push(header("Access-Control-Allow-Headers", "Authorization, X-API-Key, Content-Type, If-None-Match, If-Range, Range, Mcp-Session-Id, Mcp-Protocol-Version"));
    }
    Reply::Preflight(headers)
}

/// `GET /health` (and `/`): liveness and the endpoints, without auth.
pub(super) fn health(ws: &Workspace) -> Reply {
    let mb = |b: u64| b >> 20;
    Reply::Json(
        200,
        json!({
            "name": "ifcnext",
            "version": env!("CARGO_PKG_VERSION"),
            "status": "ok",
            // the memory the open models take (about), and their limit: when it is
            // always full, give the server more (memory_mb)
            "memory_mb": {"models": mb(ws.memory_used()), "limit": ws.memory().map(mb)},
            "endpoints": ["POST /api/v1/auth/login", "GET /api/v1/auth/status", "GET|POST /api/v1/auth/api-keys", "GET|DELETE /api/v1/auth/api-keys/{key_id}", "GET|POST /api/v1/projects", "GET|PATCH|DELETE /api/v1/projects/{p}", "GET /api/v1/projects/{p}/models", "PUT|GET|DELETE /api/v1/projects/{p}/models/{path}", "GET /api/v1/projects/{p}/models/{path}/versions", "GET|HEAD /api/v1/projects/{p}/models/{path}/content", "GET /api/v1/projects/{p}/models/{path}/link", "GET|POST /api/v1/projects/{p}/models/{path}/{op}", "GET /api/v1/models", "GET|POST /api/v1/{op}", "PUT /api/v1/files/{path}", "GET /api/v1/files/{id|path}", "GET|HEAD /api/v1/files/{id|path}/content", "GET /api/v1/files/{id|path}/link", "DELETE /api/v1/files/{id|path}", "POST /api/v1/create", "POST /api/v1/edit", "POST /api/v1/clash", "POST /api/v1/validate", "POST /api/v1/evaluate", "POST /api/v1/validate_check", "GET|POST /api/v1/convert", "POST /mcp"],
        }),
    )
}

/// `POST /mcp`: one JSON-RPC message or batch; 202 when there is nothing to answer.
pub(super) fn mcp(ctx: Context<'_>, req: &mut Request<'_>, method: &str) -> Result<Reply, OpError> {
    if !ctx.cfg.mcp {
        return Err(OpError::new(ErrorCode::NotFound, "MCP is disabled (--no-mcp)"));
    }
    if method != "POST" {
        return Err(OpError::new(ErrorCode::MethodNotAllowed, "MCP over HTTP: POST JSON-RPC messages to /mcp"));
    }
    check_content_type(req, &["application/json"])?;
    let (body, _held) = read_body(req, MCP_BODY_LIMIT)?;
    let reply = {
        let _p = ctx.permits.acquire();
        crate::mcp::handle_bytes(ctx.ws, &body)
    };
    Ok(match reply {
        Some(reply) => Reply::Bytes(200, reply.into_bytes()),
        None => Reply::Bytes(202, Vec::new()),
    })
}
