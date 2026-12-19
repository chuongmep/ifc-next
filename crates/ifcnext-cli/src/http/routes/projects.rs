//! `/api/v1/projects/...`: projects, their models, and what is done with a model.

use super::files::{link, upload};
use super::ops::op;
use crate::access;
use crate::http::checks::uploads_allowed;
use crate::http::content::wants_gzip;
use crate::http::reply::Reply;
use crate::http::request::{json_body, percent_decode, query_args, SMALL_BODY_LIMIT};
use crate::http::Context;
use crate::httpd::Request;
use crate::workspace::{in_use, Workspace};
use ifcnext_ops::{ErrorCode, OpError};
use serde_json::{json, Map, Value as Json};

/// `/api/v1/projects[/{project}[/models[/{path}...]]]` (see the module documentation of [`crate::http`]).
pub(in crate::http) fn projects(ctx: Context<'_>, req: &mut Request<'_>, method: &str, rest: &str, query: &str) -> Result<Reply, OpError> {
    let rest = rest.trim_end_matches('/');
    let (project, tail) = rest.split_once('/').unwrap_or((rest, ""));
    if project.is_empty() {
        return all_projects(ctx.ws, req, method, query);
    }
    // a project the caller may not see does not exist for it
    access::project(ctx.ws, project)?;
    if tail.is_empty() {
        return one_project(ctx, req, method, project, query);
    }
    let Some(models) = tail.strip_prefix("models").filter(|m| m.is_empty() || m.starts_with('/')) else {
        return Err(OpError::new(ErrorCode::NotFound, format!("no route /api/v1/projects/{project}/{tail}: its models are at /api/v1/projects/{project}/models")));
    };
    let models = models.trim_start_matches('/');
    let q = query_args(query)?;
    let Some(end) = model_end(models) else { return list_models(ctx, method, project, models, q) };
    let model = format!("{project}/{}", &models[..end]);
    let sub = models[end..].trim_start_matches('/');
    one_model(ctx, req, method, &model, sub, query, q)
}

/// `/api/v1/projects`
fn all_projects(ws: &Workspace, req: &mut Request<'_>, method: &str, query: &str) -> Result<Reply, OpError> {
    match method {
        "GET" => Ok(Reply::Json(200, access::list_projects(ws, &query_args(query)?)?)),
        "POST" => {
            let (body, _held) = json_body(req, SMALL_BODY_LIMIT)?;
            Ok(Reply::Json(201, access::create_project(ws, &Json::Object(body))?))
        }
        _ => Err(OpError::new(ErrorCode::MethodNotAllowed, "projects: GET|POST /api/v1/projects")),
    }
}

/// `/api/v1/projects/{project}`
fn one_project(ctx: Context<'_>, req: &mut Request<'_>, method: &str, project: &str, query: &str) -> Result<Reply, OpError> {
    match method {
        "GET" => Ok(Reply::Json(200, access::get_project(ctx.ws, project)?)),
        "PATCH" => {
            let (body, _held) = json_body(req, SMALL_BODY_LIMIT)?;
            Ok(Reply::Json(200, access::update_project(ctx.ws, project, &Json::Object(body))?))
        }
        "DELETE" => {
            let q = query_args(query)?;
            let cascade = q.get("cascade").is_some_and(|v| v.as_bool().unwrap_or(false) || v.as_str().is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")));
            if cascade {
                uploads_allowed(ctx.cfg)?;
            }
            let _p = ctx.permits.acquire();
            Ok(Reply::Json(200, access::delete_project(ctx.ws, project, cascade)?))
        }
        _ => Err(OpError::new(ErrorCode::MethodNotAllowed, "a project: GET|PATCH|DELETE /api/v1/projects/{id}")),
    }
}

/// Where the model's path ends in `models`: after its `.ifc`; what follows
/// names what to do with it. `None` when it names no model.
fn model_end(models: &str) -> Option<usize> {
    let mut at = 0;
    for seg in models.split('/') {
        at += seg.len();
        if seg.to_ascii_lowercase().ends_with(".ifc") {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// `GET /api/v1/projects/{project}/models[/{folder}]`
fn list_models(ctx: Context<'_>, method: &str, project: &str, folder: &str, mut q: Map<String, Json>) -> Result<Reply, OpError> {
    if method != "GET" {
        return Err(OpError::new(ErrorCode::MethodNotAllowed, format!("models are .ifc files: PUT /api/v1/projects/{project}/models/{{folder/name.ifc}}")));
    }
    q.insert("project_id".into(), json!(project));
    if !folder.is_empty() {
        q.insert("under".into(), json!(folder));
    }
    let _p = ctx.permits.acquire();
    Ok(Reply::Json(200, ctx.ws.list_query(&Json::Object(q), false)?))
}

/// `/api/v1/projects/{project}/models/{path}[/{sub}]`; `q` holds the arguments of `query`.
fn one_model(ctx: Context<'_>, req: &mut Request<'_>, method: &str, model: &str, sub: &str, query: &str, mut q: Map<String, Json>) -> Result<Reply, OpError> {
    let Context { ws, cfg, permits } = ctx;
    let version = match q.remove("version") {
        None => None,
        Some(v) => Some(v.as_str().and_then(|s| s.trim().parse::<u64>().ok()).or_else(|| v.as_u64()).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "\"version\" must be a whole number"))?),
    };
    // the version asked for, by its id, or the path: its latest
    let target = || version.map_or_else(|| Ok(model.to_string()), |n| ws.version_id(model, Some(n)));
    match (method, sub) {
        ("PUT", "") => upload(ctx, req, model),
        ("GET", "") => {
            let _p = permits.acquire();
            Ok(Reply::Json(200, model_record(ws, model, version)?))
        }
        ("DELETE", "") => {
            uploads_allowed(cfg)?;
            let _p = permits.acquire();
            let target = target()?;
            Ok(Reply::Json(200, ifcnext_ops::log::traced("delete", || ws.delete(&target)).map_err(in_use)?))
        }
        ("GET", "versions") => {
            let _p = permits.acquire();
            Ok(Reply::Json(200, ws.versions(model, &q)?))
        }
        ("GET" | "HEAD", "content") => {
            let _p = permits.acquire();
            ws.file_content(&target()?, wants_gzip(req)).map(Reply::File)
        }
        ("GET", "link") => link(ctx, req, &target()?, &q),
        (_, "" | "versions" | "content" | "link") => Err(OpError::new(ErrorCode::MethodNotAllowed, "a model: PUT|GET|DELETE .../models/{path}, GET .../versions, GET|HEAD .../content, GET .../link")),
        (_, name) if !name.contains('/') => {
            let id = target()?;
            // the query as sent, but `version` (the model's, given above)
            let query: String = query.split('&').filter(|p| !p.is_empty() && percent_decode(p.split('=').next().unwrap_or(""), true) != "version").collect::<Vec<_>>().join("&");
            op(ctx, req, method, name, &query, Some(id))
        }
        _ => Err(OpError::new(ErrorCode::NotFound, format!("no route for {model}: {sub}"))),
    }
}

/// The record of one version of `model` (`None`: the latest), with how many there are.
fn model_record(ws: &Workspace, model: &str, version: Option<u64>) -> Result<Json, OpError> {
    let v = ws.file_info(model)?;
    let latest = match version {
        Some(n) => v["versions"].as_array().and_then(|a| a.iter().find(|m| m["version"] == n)).cloned().ok_or_else(|| OpError::new(ErrorCode::NotFound, format!("{model} has no version {n}")))?,
        None => v["versions"].as_array().and_then(|a| a.last()).cloned().unwrap_or(Json::Null),
    };
    let count = v["versions"].as_array().map_or(0, Vec::len);
    let Some(record) = latest.as_object() else { return Ok(v) };
    let mut out = record.clone();
    out.insert("version_count".into(), json!(count));
    Ok(Json::Object(out))
}
