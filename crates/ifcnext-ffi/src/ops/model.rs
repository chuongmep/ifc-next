//! Model objects (`open`): read-only queries over an IFC file.

use super::{arg_str, unknown};
use crate::{Object, OpError, OpResult, Out, Records};
use ifcnext::meta::{json_str, value_json};
use ifcnext::query::{self, Filter, Query};
use ifcnext::Model;
use serde_json::{json, Value as Json};
use std::sync::Arc;

pub const OPS: &[&str] = &["info", "get", "count", "group", "entities (stream)", "elements (stream)"];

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
pub fn entity_json(e: &ifcnext::Entity) -> String {
    let args = e.args().unwrap_or_default();
    let mut s = format!("{{\"id\":{},\"type\":{},\"args\":[", e.id(), json_str(e.type_name()));
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&value_json(a));
    }
    s.push_str("]}");
    s
}

/// Build an element query from `{"types":[..],"where":[..],"select":[..],"limit":n}`.
fn element_query(req: &Json) -> OpResult<Query> {
    let strs = |k: &str| -> Vec<String> { req.get(k).and_then(Json::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default() };
    let filters = strs("where").iter().map(|f| Filter::parse(f).map_err(|e| OpError::new("bad_request", e.0))).collect::<OpResult<Vec<_>>>()?;
    let select = req.get("select").and_then(Json::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect());
    Ok(Query { types: strs("types"), filters, select, limit: req.get("limit").and_then(Json::as_u64).map(|l| l as usize) })
}

fn ids(req: &Json) -> OpResult<Vec<u64>> {
    let v = req.get("ids").and_then(Json::as_array).ok_or_else(|| OpError::new("bad_request", "missing array argument \"ids\""))?;
    v.iter().map(|x| x.as_u64().ok_or_else(|| OpError::new("bad_request", "ids must be integers"))).collect()
}

impl Object for ModelObj {
    fn describe(&self) -> Json {
        json!({"kind": "model", "path": self.path, "schema": self.model.schema(), "entities": self.model.len()})
    }

    fn call(&self, op: &str, req: &Json, _input: &[u8]) -> OpResult<Out> {
        let m = &self.model;
        match op {
            "info" => {
                let types: serde_json::Map<String, Json> = m.type_counts().into_iter().map(|(t, n)| (t.to_string(), json!(n))).collect();
                Ok(Out::json(json!({
                    "schema": m.schema(),
                    "entities": m.len(),
                    "bytes": m.file_size(),
                    "duplicates": m.duplicates.len(),
                    "types": types,
                })))
            }
            "get" => {
                let recs: Vec<String> = ids(req)?.into_iter().map(|id| m.get(id).map(|e| entity_json(&e)).unwrap_or_else(|| "null".into())).collect();
                Ok(Out::raw(format!("[{}]", recs.join(","))))
            }
            "count" => {
                let mut q = element_query(req)?;
                q.select = Some(vec!["id".into()]);
                Ok(Out::json(json!({"count": q.run(m, |_| true)?})))
            }
            "group" => {
                let q = element_query(req)?;
                let strs = |k: &str| -> Vec<String> { req.get(k).and_then(Json::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default() };
                let (keys, sums) = (strs("by"), strs("sum"));
                let rows: Vec<Json> = query::group(m, &q, &keys, &sums)?
                    .into_iter()
                    .map(|(k, n, s)| json!({"keys": k, "count": n, "sums": s}))
                    .collect();
                Ok(Out::json(json!({"by": keys, "sum": sums, "rows": rows})))
            }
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
                let (tx, rx) = std::sync::mpsc::sync_channel::<OpResult<Out>>(4096);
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
