//! `/api/v1/{op}`: any operation, on any model; `convert` as a download.

use crate::http::content::{header_file_name, tag_matches};
use crate::http::limits::HeldBodyBytes;
use crate::http::openapi::{check_arguments, needs_post};
use crate::http::reply::{Answer, ReplyContent};
use crate::http::request::{header, JsonBody, Query};
use crate::http::{conversion_turn, App};
use crate::workspace::{asks_for_formats, explain_write_error, Session};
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
    pub(super) body: Option<(Map<String, Json>, HeldBodyBytes)>,
}

/// `GET /api/v1/{op}`: arguments from the query string.
pub(super) async fn get_op(State(app): State<App>, session: Session, Path(op): Path<String>, Query(args): Query, headers: HeaderMap) -> Answer {
    run(&app, session, Call { op, args, body: None }, &headers, || Ok(None)).await
}

/// `POST /api/v1/{op}`: from a JSON body too.
pub(super) async fn post_op(State(app): State<App>, session: Session, Path(op): Path<String>, Query(args): Query, headers: HeaderMap, JsonBody(body, held): JsonBody<OP_BODY_LIMIT>) -> Answer {
    run(&app, session, Call { op, args, body: Some((body, held)) }, &headers, || Ok(None)).await
}

/// What the first part of the work on a request came to.
enum Step {
    Done(ReplyContent),
    /// A conversion, still to run when it is its turn.
    Conversion(Box<dyn FnOnce() -> OpResult<ReplyContent> + Send>),
}

/// Run `call`; `model` finds the model the URL names, if it does.
pub(super) async fn run(app: &App, session: Session, call: Call, headers: &HeaderMap, model: impl FnOnce() -> OpResult<Option<String>> + Send + 'static) -> Answer {
    let Call { op, mut args, body } = call;
    let is_get = body.is_none();
    if is_get && needs_post(&op) {
        return Err(OpError::new(ErrorCode::MethodNotAllowed, format!("{op}: POST /api/v1/{op} with a JSON body")).into());
    }
    check_arguments(&op, &args)?;
    let (body, held) = body.unzip();
    args.extend(body.unwrap_or_default());
    let if_none_match = header(headers, "If-None-Match").map(str::to_string);
    let first = app.work(move || {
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
            let tag = download_tag(&session, &args);
            if let Some(t) = tag.as_ref().filter(|t| if_none_match.as_deref().is_some_and(|v| tag_matches(v, t))) {
                return Ok(Step::Done(ReplyContent::NotModified(t.clone())));
            }
            if asks_for_formats(&args) {
                return download(&session, &args, tag).map(Step::Done);
            }
            return Ok(Step::Conversion(Box::new(move || {
                let _held = held;
                download(&session, &args, tag)
            })));
        }
        if op == "convert" && is_get {
            return Err(OpError::new(ErrorCode::MethodNotAllowed, "convert writes a file with \"output\": POST /api/v1/convert with a JSON body"));
        }
        if op == "convert" {
            return Ok(Step::Conversion(Box::new(move || {
                let _held = held;
                session.call("convert", &args).map_err(explain_write_error).map(|v| ReplyContent::Json(StatusCode::OK, v))
            })));
        }
        if model_op(&op).is_some_and(|o| o.is_stream()) {
            // the records are made later, each batch under a permit of its own
            return session.stream(&op, &args).map(ReplyContent::Stream).map(Step::Done);
        }
        let v = session.call(&op, &args).map_err(explain_write_error)?;
        // a new file is a new resource, like an upload (a dry run makes none)
        Ok(Step::Done(ReplyContent::Json(if op == "create" && v["dry_run"] != true { StatusCode::CREATED } else { StatusCode::OK }, v)))
    });
    let made = match first.await? {
        Step::Done(made) => made,
        Step::Conversion(convert) => {
            let turn = conversion_turn().await?;
            app.work(move || {
                let _turn = turn;
                convert()
            })
            .await?
        }
    };
    made.respond(app, headers)
}

/// The entity tag of a converted model: the same version of the model and the
/// same arguments make the same file.
fn download_tag(session: &Session, args: &Json) -> Option<String> {
    match args.get("model").and_then(Json::as_str) {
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
    }
}

/// `convert` without `output`: the converted model as a download, named
/// after the model.
fn download(session: &Session, args: &Json, tag: Option<String>) -> OpResult<ReplyContent> {
    let out = ifcnext_ops::log::traced("convert", || session.convert(args))?;
    let report: Json = serde_json::from_slice(&out.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
    // `formats=true`: the list, no file
    if report.get("formats").is_some() {
        return Ok(ReplyContent::Json(StatusCode::OK, report));
    }
    let format = report["format"].as_str().and_then(|f| ifcnext_convert::Format::parse(f).ok()).ok_or_else(|| OpError::new(ErrorCode::Internal, "the report names no format"))?;
    let model = args.get("model").and_then(Json::as_str).unwrap_or("model");
    let stem = header_file_name(&ifcnext_ops::ops::clash::model_name(model), "model");
    let name = format!("{stem}.{}", format.info().extensions[0]);
    Ok(ReplyContent::Download(content_type(format), name, out.bin, tag))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Settings;
    use crate::http::{Config, Limiter, Shared};
    use crate::workspace::{Workspace, CONVERTING};
    use std::sync::Arc;
    use std::time::Duration;

    /// Conversions that wait for their turn leave the workers to other requests.
    #[test]
    fn waiting_conversions_hold_no_worker() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ifcnext-core/tests/data");
        let cfg = Config {
            name: "default".into(),
            bind: String::new(),
            token: None,
            admin: None,
            links: crate::login::LazyLinks::new(None),
            workers: 2,
            local: false,
            port: 0,
            settings: Settings { max_connections: 16, rate_limit: 0, rate_limit_anonymous: 0, ..Settings::for_tests() },
        };
        let ws = Arc::new(Workspace::new(&root, 2).unwrap());
        let app = App(Arc::new(Shared { ws: ws.clone(), cfg, permits: Arc::new(tokio::sync::Semaphore::new(2)), limiter: Limiter::default() }));
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let busy = CONVERTING.lock().unwrap_or_else(|e| e.into_inner());
        let mut waiting = Vec::new();
        for _ in 0..4 {
            let (app, session) = (app.clone(), Session::new(ws.clone(), crate::access::Caller::Anonymous));
            let args = json!({"model": "wall_opening.ifc", "format": "csv"}).as_object().unwrap().clone();
            waiting.push(runtime.spawn(async move { run(&app, session, Call { op: "convert".into(), args, body: None }, &HeaderMap::new(), || Ok(None)).await.is_ok() }));
        }
        std::thread::sleep(Duration::from_millis(300));
        let other = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(5), app.work(|| Ok(()))).await });
        drop(busy);
        assert!(other.is_ok(), "no worker was left");
        for conversion in waiting {
            assert!(runtime.block_on(conversion).unwrap());
        }
    }
}
