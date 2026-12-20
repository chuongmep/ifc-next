//! `/api/v1/files/...`: the files the API keeps, and their download links.
//! Writing and deleting need `--allow-upload`.

use crate::http::checks::uploads_allowed;
use crate::http::content::wants_gzip;
use crate::http::reply::{json, Answer, ReplyContent};
use crate::http::request::{body_length, header, percent_encode_segment, BodyReader, Query};
use crate::http::{blocking, no_secret, App};
use crate::login::{LINK_MAX_SECS, LINK_SECS};
use crate::workspace::{explain_write_error, Session};
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::{json, Map, Value as Json};

/// `PUT /api/v1/files/{path}`
pub(super) async fn upload(State(app): State<App>, session: Session, Path(path): Path<String>, headers: HeaderMap, body: Body) -> Answer {
    store(&app, session, path, &headers, body).await
}

/// `DELETE /api/v1/files/{id|path}`
pub(super) async fn delete(State(app): State<App>, session: Session, Path(file): Path<String>) -> Answer {
    uploads_allowed(&app.cfg)?;
    Ok(json(StatusCode::OK, &app.work(move || ifcnext_ops::log::traced("delete", || session.delete(&file)).map_err(explain_write_error)).await?))
}

/// `GET /api/v1/files/{id|path}`
pub(super) async fn read(State(app): State<App>, session: Session, Path(file): Path<String>) -> Answer {
    Ok(json(StatusCode::OK, &app.work(move || session.file_info(&file)).await?))
}

/// `GET /api/v1/files/{id|path}/content`
pub(super) async fn content(State(app): State<App>, session: Session, Path(file): Path<String>, headers: HeaderMap) -> Answer {
    let gzip = wants_gzip(&headers);
    app.work(move || session.file_content(&file, gzip).map(ReplyContent::File)).await?.respond(&app, &headers)
}

/// `GET /api/v1/files/{id|path}/link`
pub(super) async fn link(State(app): State<App>, session: Session, Path(file): Path<String>, Query(q): Query, headers: HeaderMap) -> Answer {
    let state = app.clone();
    Ok(json(StatusCode::OK, &app.work(move || signed_link(&state, &session, &file, &q, &headers)).await?))
}

/// Store the body as the next version of `path` (`If-None-Match: *`: only as
/// the first, refused when the path names a model already).
pub(super) async fn store(app: &App, session: Session, path: String, headers: &HeaderMap, body: Body) -> Answer {
    uploads_allowed(&app.cfg)?;
    let only_new = header(headers, "If-None-Match").is_some_and(|v| v.trim() == "*");
    let (expected, max) = (body_length(headers), app.cfg.max_upload_bytes());
    let mut body = BodyReader::new(body);
    // no permit: a slow upload does not keep others from the models
    let v = blocking(move || ifcnext_ops::log::traced("upload", || session.upload(&path, &mut body, max, expected, only_new)).map_err(explain_write_error)).await?;
    Ok(json(StatusCode::CREATED, &v))
}

/// `GET .../link`: a signed URL of the content of `target` (one stored
/// version), for `expires_in` seconds (900 by default, at most a day).
pub(super) fn signed_link(app: &App, session: &Session, target: &str, q: &Map<String, Json>, headers: &HeaderMap) -> OpResult<Json> {
    let secs = match q.get("expires_in") {
        None => LINK_SECS,
        Some(v) => v.as_str().and_then(|s| s.trim().parse().ok()).filter(|s| (1..=LINK_MAX_SECS).contains(s)).ok_or_else(|| OpError::new(ErrorCode::BadRequest, format!("\"expires_in\": seconds, 1 to {LINK_MAX_SECS}")))?,
    };
    let id = session.link_target(target)?;
    let expires = crate::login::unix_now() + secs;
    let links = app.cfg.links.get(session.store(), true).map_err(|e| no_secret(&e))?.ok_or_else(|| OpError::new(ErrorCode::Internal, "no signing secret"))?;
    let sig = links.sign(&format!("/v1/files/{id}/content"), expires);
    let encoded: Vec<String> = id.split('/').map(percent_encode_segment).collect();
    let path = format!("/api/v1/files/{}/content?expires={expires}&sig={sig}", encoded.join("/"));
    // behind a reverse proxy the Host is the public name; the proxy says the scheme
    let host = header(headers, "Host").filter(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_graphic()));
    let scheme = header(headers, "X-Forwarded-Proto").and_then(|p| p.split(',').next()).map(str::trim).filter(|p| matches!(*p, "http" | "https")).unwrap_or("http");
    let url = host.map_or_else(|| path.clone(), |h| format!("{scheme}://{h}{path}"));
    Ok(json!({"url": url, "path": path, "expires_in": secs, "expires_at": crate::remote::utc_after(secs)}))
}
