//! Model objects (`open`): read-only queries over an IFC file.

use super::{arg_str, unknown};
use crate::args::str_list;
use crate::{ErrorCode, Object, OpError, OpResult, Out, Records};
use ifcnext::query::{self, Filter, Query};
use ifcnext::Model;
use serde_json::{json, Value as Json};
use std::sync::Arc;

pub const OPS: &[&str] = &["info", "get", "count", "group", "entities (stream)", "elements (stream)"];

/// Element records queued ahead of a slow reader of an `elements` stream.
const ELEMENTS_QUEUE: usize = 4096;

pub struct ModelObj {
    pub path: String,
    pub model: Model,
}

pub fn open(req: &Json) -> OpResult<Arc<dyn Object>> {
    let path = arg_str(req, "path")?.to_string();
    let model = Model::open(&path)?;
    Ok(Arc::new(ModelObj { path, model }))
}

/// One entity as a JSON record: {"id":1,"type":"IFCWALL","args":[...]}.
/// An entity whose arguments do not parse is
/// `{"id","type","args":null,"error":{"code":"ifc","message"}}`, never `"args":[]`.
pub fn entity_json(e: &ifcnext::Entity) -> String {
    match e.args() {
        Ok(a) => ifcnext::common::entity_json(e.id(), e.type_name(), &a),
        Err(err) => json!({"id": e.id(), "type": e.type_name(), "args": null, "error": {"code": ErrorCode::Ifc.as_str(), "message": format!("#{}: {}", e.id(), err.0)}}).to_string(),
    }
}

/// Build an element query from `{"types":[..],"where":[..],"select":[..],"limit":n}`
/// (shared with the CLI `elements` command); a list may also be one
/// comma-separated string (see [`crate::args`]).
pub fn element_query(req: &Json) -> OpResult<Query> {
    let filters = str_list(req, "where")?.unwrap_or_default().iter().map(|f| Filter::parse(f).map_err(|e| OpError::new(ErrorCode::BadRequest, e.0))).collect::<OpResult<Vec<_>>>()?;
    let select = str_list(req, "select")?;
    Ok(Query { types: str_list(req, "types")?.unwrap_or_default(), filters, select, limit: req.get("limit").and_then(Json::as_u64).map(|l| l as usize) })
}

fn ids(req: &Json) -> OpResult<Vec<u64>> {
    let v = req.get("ids").and_then(Json::as_array).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing array argument \"ids\""))?;
    v.iter().map(|x| x.as_u64().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "ids must be integers"))).collect()
}

/// `info`: `{"schema","entities","bytes","duplicates","types":{TYPE: count}}`;
/// `{"top": n}` keeps the n most frequent types (0 or absent: all).
pub fn info(m: &Model, req: &Json) -> Json {
    let counts = m.type_counts();
    let top = req.get("top").and_then(Json::as_u64).map(|t| t as usize).filter(|&t| t > 0).unwrap_or(counts.len());
    let types: serde_json::Map<String, Json> = counts.iter().take(top).map(|(t, n)| (t.to_string(), json!(n))).collect();
    json!({
        "schema": m.schema(),
        "entities": m.len(),
        "bytes": m.file_size(),
        "duplicates": m.duplicates.len(),
        "type_count": counts.len(),
        "types": types,
    })
}

/// `get`: `{"ids":[..]}` → `[record or null, ...]` (pre-serialised).
pub fn get(m: &Model, req: &Json) -> OpResult<String> {
    let recs: Vec<String> = ids(req)?.into_iter().map(|id| m.get(id).map(|e| entity_json(&e)).unwrap_or_else(|| "null".into())).collect();
    Ok(format!("[{}]", recs.join(",")))
}

/// `count`: `{"types"?,"where"?,"limit"?}` → `{"count": n}`.
pub fn count(m: &Model, req: &Json) -> OpResult<Json> {
    Ok(json!({"count": element_query(req)?.count(m)?}))
}

/// `group`: `{"types"?,"where"?,"by":[..],"sum"?:[..]}` →
/// `{"by":[..],"sum":[..],"rows":[{"keys":[..],"count":n,"sums":[..]}]}`.
pub fn group(m: &Model, req: &Json) -> OpResult<Json> {
    let q = element_query(req)?;
    let (keys, sums) = (str_list(req, "by")?.unwrap_or_default(), str_list(req, "sum")?.unwrap_or_default());
    let rows: Vec<Json> = query::group(m, &q, &keys, &sums)?.into_iter().map(|(k, n, s)| json!({"keys": k, "count": n, "sums": s})).collect();
    Ok(json!({"by": keys, "sum": sums, "rows": rows}))
}

impl Object for ModelObj {
    fn describe(&self) -> Json {
        json!({"kind": "model", "path": self.path, "schema": self.model.schema(), "entities": self.model.len()})
    }

    fn call(&self, op: &str, req: &Json, _input: &[u8]) -> OpResult<Out> {
        let m = &self.model;
        match op {
            "info" => Ok(Out::json(info(m, req))),
            "get" => Ok(Out::raw(get(m, req)?)),
            "count" => Ok(Out::json(count(m, req)?)),
            "group" => Ok(Out::json(group(m, req)?)),
            _ => Err(unknown(op)),
        }
    }

    fn stream(self: Arc<Self>, op: &str, req: &Json, _input: &[u8]) -> OpResult<Records> {
        match op {
            "entities" => {
                let ty = req.get("type").and_then(Json::as_str).map(str::to_string);
                let ids: Vec<u64> = match &ty {
                    Some(t) => self.model.by_type(t).map(|e| e.id()).collect(),
                    None => self.model.iter().map(|e| e.id()).collect(),
                };
                let me = self.clone();
                Ok(Box::new(ids.into_iter().filter_map(move |id| me.model.get(id).map(|e| Ok(Out::raw(entity_json(&e)))))))
            }
            "elements" => {
                // records are produced in bounded batches on a worker thread
                let q = element_query(req)?;
                let (tx, rx) = std::sync::mpsc::sync_channel::<OpResult<Out>>(ELEMENTS_QUEUE);
                let me = self.clone();
                std::thread::spawn(move || {
                    let sel = q.select.clone();
                    if let Err(e) = q.run(&me.model, |r| tx.send(Ok(Out::raw(r.to_json(sel.as_deref())))).is_ok()) {
                        let _ = tx.send(Err(e.into()));
                    }
                });
                Ok(Box::new(rx.into_iter()))
            }
            _ => Err(unknown(op)),
        }
    }
}
