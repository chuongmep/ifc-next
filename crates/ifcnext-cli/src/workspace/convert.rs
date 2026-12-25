//! `convert`: a model to another format, as bytes or written in the folder.

use super::paths::{check_rel, client_path};
use super::{explain_write_error, model_arg, Session};
use crate::access::Access;
use ifcnext_ops::{ops, ErrorCode, OpError, OpResult};
use serde_json::{json, Value as Json};
use std::path::PathBuf;
use std::sync::Mutex;

/// Held while a model is converted (see [`Session::convert`]). The HTTP
/// server waits for its turn before (see `http::conversion_turn`), so that a
/// conversion that waits here holds none of its workers.
pub(crate) static CONVERTING: Mutex<()> = Mutex::new(());

/// Whether `convert` is only asked for the list of formats (`formats=true`
/// in a query string is text).
pub fn asks_for_formats(req: &Json) -> bool {
    matches!(req.get("formats"), Some(Json::Bool(true))) || req.get("formats").and_then(Json::as_str).is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | ""))
}

impl Session {
    /// `convert`: the model `model` (relative to the root) to another format
    /// (see `ifcnext_ops::ops::convert`). With `output` (relative, needs
    /// writes) the result is written there, atomically, and the reply is the
    /// report with paths relative to the root; without it `format` is needed
    /// and the bytes come back in [`ifcnext_ops::Out::bin`] (reading only, so
    /// any server may do it). The `duckdb` program is the server's own
    /// (`IFCNEXT_DUCKDB` or the `PATH`): a client cannot name one.
    pub fn convert(&self, args: &Json) -> OpResult<ifcnext_ops::Out> {
        let mut req = convert_args(args)?;
        // the formats need no model
        if asks_for_formats(&req) {
            return Ok(ifcnext_ops::Out::json(json!({"formats": ifcnext_convert::json::formats_json()})));
        }
        let out_rel = match req.get("output") {
            None | Some(Json::Null) => None,
            Some(Json::String(o)) => Some(o.clone()),
            Some(_) => return Err(OpError::new(ErrorCode::BadRequest, "\"output\" must be a path relative to the served folder")),
        };
        // option errors before the model is opened
        ops::convert::options(&req)?;
        // a conversion builds its tables or meshes, and a download its whole
        // file, in memory: one at a time in the server, whatever the environment
        let _one = CONVERTING.lock().unwrap_or_else(|e| e.into_inner());
        let Some(out_rel) = out_rel else {
            let obj = self.model(model_arg(&req)?)?;
            return obj.call("convert", &req, &[]).map_err(|e| self.hide_server_paths(e));
        };
        let dry_run = self.wants_dry_run(&req, "converting to")?;
        if let Some(m) = req.as_object_mut() {
            m.remove("dry_run");
        }
        if self.root.is_remote() {
            return Err(OpError::new(ErrorCode::Forbidden, format!("converting to files needs a local --root: this server reads its models from {} (download the result instead: convert without \"output\")", self.root.display())));
        }
        let relp = check_rel(&out_rel)?;
        self.caller.require_access(&client_path(&out_rel), Access::Write)?;
        // the output names a format, so it never replaces a model (.ifc) or an index (.ifcx)
        ifcnext_convert::Format::from_path(&relp).map_err(|e| OpError::new(ErrorCode::BadRequest, format!("{}: {}", client_path(&out_rel), e.message)))?;
        let model = model_arg(&req)?.to_string();
        // a missing model creates no folder
        let obj = self.model(&model)?;
        if dry_run {
            let overwrites = self.root.folder().join(&relp).exists();
            if overwrites && req.get("overwrite").and_then(Json::as_bool) != Some(true) {
                return Err(OpError::new(ErrorCode::Exists, format!("{} exists (pass \"overwrite\": true to replace it)", client_path(&out_rel))));
            }
            let count = obj.call("count", &json!({"types": req.get("types"), "where": req.get("where"), "select": req.get("select")}), &[]).map_err(|e| self.hide_server_paths(e))?;
            let count: Json = serde_json::from_slice(&count.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
            let mut reply = json!({"dry_run": true, "model": client_path(&model), "files": [client_path(&out_rel)], "replaces": overwrites, "elements": count["count"]});
            if let Some(w) = count.get("warnings") {
                reply["warnings"] = w.clone();
            }
            return Ok(ifcnext_ops::Out::json(reply));
        }
        let dest = self.root.make_parent(&out_rel, &self.root.folder().join(&relp))?.join(relp.file_name().unwrap_or_default());
        self.root.refuse_link_out(&out_rel, &dest)?;
        req["output"] = json!(dest.to_string_lossy());
        // messages name the output as the client does: relative, with `/`
        let os_parent = dest.parent().and_then(|p| p.strip_prefix(self.root.folder()).ok()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let client_names = |mut e: OpError| {
            e = self.hide_server_paths(explain_write_error(e));
            if !os_parent.is_empty() {
                e.message = e.message.replace(&format!("{os_parent}{}", std::path::MAIN_SEPARATOR), &format!("{}/", client_path(&os_parent)));
            }
            e
        };
        let mut out = obj.call("convert", &req, &[]).map_err(client_names)?;
        let mut report: Json = serde_json::from_slice(&out.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
        if let Some(files) = report.get_mut("files").and_then(Json::as_array_mut) {
            for f in files.iter_mut() {
                let p = PathBuf::from(f.as_str().unwrap_or_default());
                let rel = p.strip_prefix(self.root.folder()).map(|r| client_path(&r.to_string_lossy())).unwrap_or_else(|_| client_path(&out_rel));
                *f = json!(rel);
            }
        }
        report["model"] = json!(client_path(&model));
        out.json = report.to_string().into_bytes();
        Ok(out)
    }
}

/// The arguments of a client's `convert`, with the strings of a query string
/// (`wide=true`, `segments=12`) turned into booleans and numbers. A client
/// cannot choose the program that makes a DuckDB file.
fn convert_args(args: &Json) -> OpResult<Json> {
    let mut req = args.clone();
    let Some(m) = req.as_object_mut() else { return Err(OpError::new(ErrorCode::BadRequest, "the arguments must be an object")) };
    if m.get("duckdb").is_some_and(|v| !v.is_null()) {
        return Err(OpError::new(ErrorCode::Forbidden, "the duckdb program is the server's (IFCNEXT_DUCKDB or the PATH): \"duckdb\" cannot be set by a client"));
    }
    for k in ["overwrite", "wide", "properties", "openings", "y_up", "center", "embed", "for_excel", "dry_run"] {
        if let Some(Json::String(v)) = m.get(k) {
            let b = match v.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "" => true,
                "false" | "0" | "no" => false,
                _ => return Err(OpError::new(ErrorCode::BadRequest, format!("{k:?} must be true or false"))),
            };
            m.insert(k.into(), json!(b));
        }
    }
    for k in ["segments", "split_mb", "instances"] {
        if let Some(Json::String(v)) = m.get(k) {
            let n: u64 = v.parse().map_err(|_| OpError::new(ErrorCode::BadRequest, format!("{k:?} must be an integer")))?;
            m.insert(k.into(), json!(n));
        }
    }
    Ok(req)
}
