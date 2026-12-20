//! `/api/v1/files/...`: the files the API keeps, and their download links.

use crate::http::checks::uploads_allowed;
use crate::http::content::wants_gzip;
use crate::http::reply::Reply;
use crate::http::request::{percent_encode_segment, query_args};
use crate::http::Context;
use crate::httpd::Request;
use crate::login::{LINK_MAX_SECS, LINK_SECS};
use crate::workspace::in_use;
use ifcnext_ops::{ErrorCode, OpError};
use serde_json::{json, Map, Value as Json};

/// `/api/v1/files/...`: upload (`PUT {path}`), read (`GET {id|path}`, `GET
/// {id|path}/content`) and delete (`DELETE {id|path}`) files. Writing and
/// deleting need `--allow-upload`. An upload with `If-None-Match: *` is
/// refused when the path names a model already.
pub(in crate::http) fn files(ctx: Context<'_>, req: &mut Request<'_>, method: &str, file: &str, query: &str) -> Result<Reply, OpError> {
    match method {
        "PUT" => upload(ctx, req, file),
        "DELETE" => {
            uploads_allowed(ctx.cfg)?;
            let _p = ctx.permits.acquire();
            Ok(Reply::Json(200, ifcnext_ops::log::traced("delete", || ctx.ws.delete(file)).map_err(in_use)?))
        }
        "GET" | "HEAD" => {
            let _p = ctx.permits.acquire();
            if let Some(target) = file.strip_suffix("/content") {
                return ctx.ws.file_content(target, wants_gzip(req)).map(Reply::File);
            }
            match file.strip_suffix("/link") {
                Some(target) if method == "GET" => link(ctx, req, target, &query_args(query)?),
                _ if method == "HEAD" => Err(OpError::new(ErrorCode::MethodNotAllowed, "HEAD /api/v1/files/{id|path}/content")),
                _ => ctx.ws.file_info(file).map(|v| Reply::Json(200, v)),
            }
        }
        _ => Err(OpError::new(ErrorCode::MethodNotAllowed, "files: PUT /api/v1/files/{path}, GET /api/v1/files/{id|path}[/content|/link], DELETE /api/v1/files/{id|path}")),
    }
}

/// Store the body as the next version of `path` (`If-None-Match: *`: only as the first).
pub(super) fn upload(ctx: Context<'_>, req: &mut Request<'_>, path: &str) -> Result<Reply, OpError> {
    uploads_allowed(ctx.cfg)?;
    let only_new = req.header("If-None-Match").is_some_and(|v| v.trim() == "*");
    let expected = req.body_length();
    let v = ifcnext_ops::log::traced("upload", || ctx.ws.upload(path, &mut req.as_reader(), ctx.cfg.max_upload_bytes, expected, only_new)).map_err(in_use)?;
    Ok(Reply::Json(201, v))
}

/// `GET .../link`: a signed URL of the content of `target` (one stored
/// version), for `expires_in` seconds (900 by default, at most a day).
pub(super) fn link(ctx: Context<'_>, req: &Request<'_>, target: &str, q: &Map<String, Json>) -> Result<Reply, OpError> {
    let secs = match q.get("expires_in") {
        None => LINK_SECS,
        Some(v) => v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).filter(|s| (1..=LINK_MAX_SECS).contains(s)).ok_or_else(|| OpError::new(ErrorCode::BadRequest, format!("\"expires_in\": seconds, 1 to {LINK_MAX_SECS}")))?,
    };
    let id = ctx.ws.link_target(target)?;
    let expires = crate::login::unix_now() + secs;
    let links = ctx.cfg.links.get(ctx.ws.store(), true).ok_or_else(|| OpError::new(ErrorCode::Internal, "no signing secret"))?;
    let sig = links.sign(&format!("/v1/files/{id}/content"), expires);
    let encoded: Vec<String> = id.split('/').map(percent_encode_segment).collect();
    let path = format!("/api/v1/files/{}/content?expires={expires}&sig={sig}", encoded.join("/"));
    // behind a reverse proxy the Host is the public name; the proxy says the scheme
    let host = req.header("Host").filter(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_graphic()));
    let scheme = req.header("X-Forwarded-Proto").and_then(|p| p.split(',').next()).map(str::trim).filter(|p| matches!(*p, "http" | "https")).unwrap_or("http");
    let url = host.map_or_else(|| path.clone(), |h| format!("{scheme}://{h}{path}"));
    Ok(Reply::Json(200, json!({"url": url, "path": path, "expires_in": secs, "expires_at": crate::remote::utc_after(secs)})))
}
