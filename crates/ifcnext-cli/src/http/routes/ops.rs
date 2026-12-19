//! `/api/v1/{op}`: any operation, on any model; `convert` as a download.

use crate::http::content::{header_file_name, tag_matches};
use crate::http::reply::Reply;
use crate::http::request::{json_body, query_args};
use crate::http::Context;
use crate::httpd::Request;
use crate::workspace::{in_use, Workspace};
use ifcnext_ops::ops::model::model_op;
use ifcnext_ops::{ErrorCode, OpError};
use serde_json::{json, Value as Json};

/// Largest body of a POST to /api/v1/{op}.
const OP_BODY_LIMIT: usize = 16 << 20;

/// `GET|POST /api/v1/{op}`: arguments from the query string, plus a JSON body
/// for POST. `model`: the model the URL names, if it does.
pub(in crate::http) fn op(ctx: Context<'_>, req: &mut Request<'_>, method: &str, rest: &str, query: &str, model: Option<String>) -> Result<Reply, OpError> {
    let op = rest.trim_end_matches('/').to_string();
    let mut args = query_args(query)?;
    let mut _held = None;
    match method {
        "GET" if matches!(op.as_str(), "create" | "edit") => {
            return Err(OpError::new(ErrorCode::MethodNotAllowed, format!("{op} writes files: POST /api/v1/{op} with a JSON body")));
        }
        "GET" if op == "clash" => {
            return Err(OpError::new(ErrorCode::MethodNotAllowed, "clash takes a list of tests: POST /api/v1/clash with a JSON body"));
        }
        "GET" => {}
        "POST" => {
            let (body, held) = json_body(req, OP_BODY_LIMIT)?;
            _held = Some(held);
            args.extend(body);
        }
        _ => return Err(OpError::new(ErrorCode::MethodNotAllowed, "use GET or POST")),
    }
    if let Some(m) = model {
        // the model of the URL: a body cannot name another
        if matches!(op.as_str(), "models" | "version" | "create") || args.contains_key("models") {
            return Err(OpError::new(ErrorCode::BadRequest, format!("{op} takes no model of the URL: use /api/v1/{op}")));
        }
        args.insert("model".into(), json!(m));
    }
    args.insert("op".into(), Json::String(op.clone()));
    let args = Json::Object(args);

    let _p = ctx.permits.acquire();
    if op == "convert" && args.get("output").is_none_or(Json::is_null) {
        return download(ctx.ws, req, &args);
    }
    if op == "convert" && method == "GET" {
        return Err(OpError::new(ErrorCode::MethodNotAllowed, "convert writes a file with \"output\": POST /api/v1/convert with a JSON body"));
    }
    if model_op(&op).is_some_and(|o| o.is_stream()) {
        // the permit is released before streaming: each batch takes its own
        return ctx.ws.stream(&op, &args).map(Reply::Stream);
    }
    let v = ctx.ws.call(&op, &args).map_err(in_use)?;
    // a new file is a new resource, like an upload
    Ok(Reply::Json(if op == "create" { 201 } else { 200 }, v))
}

/// `convert` without `output`: the converted model as a download, named
/// after the model.
fn download(ws: &Workspace, req: &Request<'_>, args: &Json) -> Result<Reply, OpError> {
    // the same version of the model and the same arguments make the same file
    let tag = match args.get("model").and_then(Json::as_str) {
        Some(m) if args.get("models").is_none() => ws.model_tag(m).ok().map(|t| {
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
        if req.header("If-None-Match").is_some_and(|v| tag_matches(v, t)) {
            return Ok(Reply::NotModified(t.clone()));
        }
    }
    let out = ifcnext_ops::log::traced("convert", || ws.convert(args))?;
    let report: Json = serde_json::from_slice(&out.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
    // `formats=true`: the list, no file
    if report.get("formats").is_some() {
        return Ok(Reply::Json(200, report));
    }
    let format = report["format"].as_str().and_then(|f| ifcnext_convert::Format::parse(f).ok()).ok_or_else(|| OpError::new(ErrorCode::Internal, "the report names no format"))?;
    let model = args.get("model").and_then(Json::as_str).unwrap_or("model");
    let stem = header_file_name(&ifcnext_ops::ops::clash::model_name(model), "model");
    let name = format!("{stem}.{}", format.info().extensions[0]);
    Ok(Reply::Download(content_type(format), name, out.bin, tag))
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
