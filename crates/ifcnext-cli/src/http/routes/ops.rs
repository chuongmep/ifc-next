//! `/api/v1/{op}`: any operation, on any model; `convert` as a download.

use crate::http::content::{header_file_name, tag_matches};
use crate::http::limits::Held;
use crate::http::reply::{Answer, Made};
use crate::http::request::{header, JsonBody, Query};
use crate::http::App;
use crate::workspace::{in_use, Session};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use ifcnext_ops::ops::model::model_op;
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::{json, Map, Value as Json};

/// Largest body of a POST to /api/v1/{op}.
pub(super) const OP_BODY_LIMIT: usize = 16 << 20;

/// An operation asked for.
pub(super) struct Call {
    pub(super) op: String,
    /// The arguments of the query string.
    pub(super) args: Map<String, Json>,
    /// Those of the JSON body of a POST; `None` for a GET.
    pub(super) body: Option<(Map<String, Json>, Held)>,
}

/// `GET /api/v1/{op}`: arguments from the query string.
pub(super) async fn get_op(State(app): State<App>, session: Session, Path(op): Path<String>, Query(args): Query, headers: HeaderMap) -> Answer {
    run(&app, session, Call { op, args, body: None }, &headers, || Ok(None)).await
}

/// `POST /api/v1/{op}`: from a JSON body too.
pub(super) async fn post_op(State(app): State<App>, session: Session, Path(op): Path<String>, Query(args): Query, headers: HeaderMap, JsonBody(body, held): JsonBody<OP_BODY_LIMIT>) -> Answer {
    run(&app, session, Call { op, args, body: Some((body, held)) }, &headers, || Ok(None)).await
}

/// Run `call`; `model` finds the model the URL names, if it does.
pub(super) async fn run(app: &App, session: Session, call: Call, headers: &HeaderMap, model: impl FnOnce() -> OpResult<Option<String>> + Send + 'static) -> Answer {
    let Call { op, mut args, body } = call;
    let is_get = body.is_none();
    if is_get && matches!(op.as_str(), "create" | "edit") {
        return Err(OpError::new(ErrorCode::MethodNotAllowed, format!("{op} writes files: POST /api/v1/{op} with a JSON body")).into());
    }
    if is_get && op == "clash" {
        return Err(OpError::new(ErrorCode::MethodNotAllowed, "clash takes a list of tests: POST /api/v1/clash with a JSON body").into());
    }
    let (body, held) = body.unzip();
    args.extend(body.unwrap_or_default());
    let if_none_match = header(headers, "If-None-Match").map(str::to_string);
    let made = app.work(move || {
        let _held = held;
        if let Some(m) = model()? {
            // the model of the URL: a body cannot name another
            if matches!(op.as_str(), "models" | "version" | "create") || args.contains_key("models") {
                return Err(OpError::new(ErrorCode::BadRequest, format!("{op} takes no model of the URL: use /api/v1/{op}")));
            }
            args.insert("model".into(), json!(m));
        }
        args.insert("op".into(), Json::String(op.clone()));
        let args = Json::Object(args);
        if op == "convert" && args.get("output").is_none_or(Json::is_null) {
            return download(&session, &args, if_none_match.as_deref());
        }
        if op == "convert" && is_get {
            return Err(OpError::new(ErrorCode::MethodNotAllowed, "convert writes a file with \"output\": POST /api/v1/convert with a JSON body"));
        }
        if model_op(&op).is_some_and(|o| o.is_stream()) {
            // the records are made later, each batch under a permit of its own
            return session.stream(&op, &args).map(Made::Stream);
        }
        let v = session.call(&op, &args).map_err(in_use)?;
        // a new file is a new resource, like an upload
        Ok(Made::Json(if op == "create" { StatusCode::CREATED } else { StatusCode::OK }, v))
    });
    made.await?.respond(app, headers)
}

/// `convert` without `output`: the converted model as a download, named
/// after the model.
fn download(session: &Session, args: &Json, if_none_match: Option<&str>) -> OpResult<Made> {
    // the same version of the model and the same arguments make the same file
    let tag = match args.get("model").and_then(Json::as_str) {
        Some(m) if args.get("models").is_none() => session.model_tag(m).ok().map(|t| {
            use sha2::{Digest, Sha256};
            let mut a = args.clone();
            if let Some(o) = a.as_object_mut() {
                o.remove("op");
            }
            let d = Sha256::digest(format!("{}\n{}\n{}", env!("CARGO_PKG_VERSION"), t.trim_end_matches(".gz"), a).as_bytes());
            crate::hex::encode(&d[..16])
        }),
        _ => None,
    };
    if let Some(t) = &tag {
        if if_none_match.is_some_and(|v| tag_matches(v, t)) {
            return Ok(Made::NotModified(t.clone()));
        }
    }
    let out = ifcnext_ops::log::traced("convert", || session.convert(args))?;
    let report: Json = serde_json::from_slice(&out.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
    // `formats=true`: the list, no file
    if report.get("formats").is_some() {
        return Ok(Made::Json(StatusCode::OK, report));
    }
    let format = report["format"].as_str().and_then(|f| ifcnext_convert::Format::parse(f).ok()).ok_or_else(|| OpError::new(ErrorCode::Internal, "the report names no format"))?;
    let model = args.get("model").and_then(Json::as_str).unwrap_or("model");
    let stem = header_file_name(&ifcnext_ops::ops::clash::model_name(model), "model");
    let name = format!("{stem}.{}", format.info().extensions[0]);
    Ok(Made::Download(content_type(format), name, out.bin, tag))
}

/// The media type of a converted file.
fn content_type(f: ifcnext_convert::Format) -> &'static str {
    use ifcnext_convert::Format as F;
    match f {
        F::Csv => "text/csv; charset=utf-8",
        F::Tsv => "text/tab-separated-values; charset=utf-8",
        F::Json => "application/json",
        F::Ndjson => "application/x-ndjson",
        F::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        F::Sqlite => "application/vnd.sqlite3",
        F::Parquet => "application/vnd.apache.parquet",
        F::Stl => "model/stl",
        F::Glb => "model/gltf-binary",
        F::Gltf => "model/gltf+json",
        _ => "application/octet-stream",
    }
}
