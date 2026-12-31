//! `/api/v1/projects/...`: projects, their models, and what is done with a model.

use super::files::{signed_link, store};
use super::ops::{run, Call, OP_BODY_LIMIT};
use crate::access;
use crate::http::checks::uploads_allowed;
use crate::http::content::wants_gzip;
use crate::http::openapi::check_query;
use crate::http::reply::{json, Answer, ApiError, ReplyContent};
use crate::http::request::{is_model_path, JsonBody, Query, SMALL_BODY_LIMIT};
use crate::http::{blocking, App};
use crate::workspace::{explain_write_error, Session};
use axum::body::Body;
use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::{json, Map, Value as Json};

/// `GET /api/v1/projects`
pub(super) async fn list(session: Session, Query(q): Query) -> Answer {
    check_query("/api/v1/projects", &q)?;
    Ok(json(StatusCode::OK, &blocking(move || access::list_projects(&session, &q)).await?))
}

/// `POST /api/v1/projects`
pub(super) async fn create(session: Session, JsonBody(body, _held): JsonBody<SMALL_BODY_LIMIT>) -> Answer {
    Ok(json(StatusCode::CREATED, &blocking(move || access::create_project(&session, &Json::Object(body))).await?))
}

/// `GET /api/v1/projects/{project}`
pub(super) async fn read(session: Session, Path(id): Path<String>) -> Answer {
    Ok(json(StatusCode::OK, &blocking(move || access::get_project(&session, &id)).await?))
}

/// `PATCH /api/v1/projects/{project}`
pub(super) async fn update(session: Session, Path(id): Path<String>, JsonBody(body, _held): JsonBody<SMALL_BODY_LIMIT>) -> Answer {
    let updated = blocking(move || {
        // a project the caller may not see does not exist for it
        access::project(&session, &id)?;
        access::update_project(&session, &id, &Json::Object(body))
    });
    Ok(json(StatusCode::OK, &updated.await?))
}

/// `DELETE /api/v1/projects/{project}[?cascade=true]`
pub(super) async fn delete(State(app): State<App>, session: Session, Path(id): Path<String>, Query(q): Query) -> Answer {
    let cascade = q.get("cascade").and_then(Json::as_str).is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"));
    let allowed = if cascade { uploads_allowed(&app.cfg) } else { Ok(()) };
    let deleted = app.work(move || {
        access::project(&session, &id)?;
        allowed?;
        access::delete_project(&session, &id, cascade)
    });
    Ok(json(StatusCode::OK, &deleted.await?))
}

/// `GET /api/v1/projects/{project}/models`
pub(super) async fn models(State(app): State<App>, session: Session, Path(project): Path<String>, Query(q): Query) -> Answer {
    list_models(&app, session, project, "", q).await
}

async fn list_models(app: &App, session: Session, project: String, folder: &str, mut q: Map<String, Json>) -> Answer {
    check_query("/api/v1/projects/{project}/models", &q)?;
    q.insert("project_id".into(), json!(project));
    if !folder.is_empty() {
        q.insert("under".into(), json!(folder));
    }
    Ok(json(StatusCode::OK, &app.work(move || session.list_query(&Json::Object(q), false)).await?))
}

/// The model a URL names (`.../models/{path}[...?version=N]`), in a project
/// the caller may see, and the other arguments of the query string.
pub(super) struct Model {
    session: Session,
    /// `project/folder/name.ifc`
    path: String,
    version: Option<u64>,
    args: Map<String, Json>,
}

impl Model {
    /// The version asked for, by its id, or the path: its latest.
    fn target(&self) -> OpResult<String> {
        self.version.map_or_else(|| Ok(self.path.clone()), |n| self.session.version_id(&self.path, Some(n)))
    }
}

impl FromRequestParts<App> for Model {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, ApiError> {
        let session = Session::from_request_parts(parts, app).await?;
        let names = Path::<Vec<(String, String)>>::from_request_parts(parts, app).await.map_err(|e| OpError::new(ErrorCode::BadRequest, e.to_string()))?;
        let name = |k: &str| names.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
        let (project, model) = (name("project"), name("model"));
        let path = format!("{project}/{model}");
        let seen = session.clone();
        let id = project.clone();
        blocking(move || access::project(&seen, &id)).await?;
        if !is_model_path(&model) {
            return Err(OpError::new(ErrorCode::MethodNotAllowed, format!("models are .ifc files: PUT /api/v1/projects/{project}/models/{{folder/name.ifc}}")).into());
        }
        let Query(mut args) = Query::from_request_parts(parts, app).await?;
        let version = match args.remove("version") {
            None => None,
            Some(v) => Some(v.as_str().and_then(|s| s.trim().parse().ok()).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "\"version\" must be a whole number"))?),
        };
        Ok(Model { session, path, version, args })
    }
}

/// `PUT .../models/{path}`
pub(super) async fn upload(State(app): State<App>, model: Model, headers: HeaderMap, body: Body) -> Answer {
    store(&app, model.session, model.path, &headers, body).await
}

/// `GET .../models/{path}`: the record of a model, or the models of a folder.
pub(super) async fn model(State(app): State<App>, session: Session, Path((project, path)): Path<(String, String)>, mut parts: Parts) -> Answer {
    if !is_model_path(&path) {
        let Query(q) = Query::from_request_parts(&mut parts, &app).await?;
        return list_models(&app, session, project, &path, q).await;
    }
    let m = Model::from_request_parts(&mut parts, &app).await?;
    Ok(json(StatusCode::OK, &app.work(move || model_record(&m.session, &m.path, m.version)).await?))
}

/// `DELETE .../models/{path}`
pub(super) async fn delete_model(State(app): State<App>, model: Model) -> Answer {
    uploads_allowed(&app.cfg)?;
    let deleted = app.work(move || {
        let target = model.target()?;
        ifcnext_ops::log::traced("delete", || model.session.delete(&target)).map_err(explain_write_error)
    });
    Ok(json(StatusCode::OK, &deleted.await?))
}

/// `GET .../models/{path}/versions`
pub(super) async fn versions(State(app): State<App>, model: Model) -> Answer {
    check_query("/api/v1/projects/{project}/models/{model}/versions", &model.args)?;
    Ok(json(StatusCode::OK, &app.work(move || model.session.versions(&model.path, &model.args)).await?))
}

/// `GET .../models/{path}/content`
pub(super) async fn content(State(app): State<App>, model: Model, headers: HeaderMap) -> Answer {
    let gzip = wants_gzip(&headers);
    app.work(move || model.session.file_content(&model.target()?, gzip).map(ReplyContent::File)).await?.respond(&app, &headers)
}

/// `GET .../models/{path}/link`
pub(super) async fn link(State(app): State<App>, model: Model, headers: HeaderMap) -> Answer {
    let state = app.clone();
    Ok(json(StatusCode::OK, &app.work(move || signed_link(&state, &model.session, &model.target()?, &model.args, &headers)).await?))
}

/// The operation a URL names on its model: `.../models/{path}/{op}`.
type OpPath = Path<(String, String, String)>;

/// `GET .../models/{path}/{op}`
pub(super) async fn get_op(State(app): State<App>, Path((_, _, op)): OpPath, mut model: Model, headers: HeaderMap) -> Answer {
    let args = std::mem::take(&mut model.args);
    run(&app, model.session.clone(), Call { op, args, body: None }, &headers, move || model.target().map(Some)).await
}

/// `POST .../models/{path}/{op}`
pub(super) async fn post_op(State(app): State<App>, Path((_, _, op)): OpPath, mut model: Model, headers: HeaderMap, JsonBody(body, held): JsonBody<OP_BODY_LIMIT>) -> Answer {
    let args = std::mem::take(&mut model.args);
    run(&app, model.session.clone(), Call { op, args, body: Some((body, held)) }, &headers, move || model.target().map(Some)).await
}

/// The record of one version of `model` (`None`: the latest), with how many there are.
fn model_record(session: &Session, model: &str, version: Option<u64>) -> OpResult<Json> {
    let v = session.file_info(model)?;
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
