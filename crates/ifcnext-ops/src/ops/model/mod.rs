//! Model objects (`open`): read-only queries over an IFC file.

mod open;
mod query;
mod spatial_report;
mod stream_open;

pub use open::{is_gzip_file, max_bytes, open, open_model, read_model, read_model_max};
pub use query::{count, element_query, elements_array, entity_json, fields, get, group, info, props, tree, units, ObjectProps, PROPS_DEFAULT_LIMIT, PROPS_MAX};
pub use stream_open::{open_stream, StreamModelObj};

use super::unknown;
use crate::{ErrorCode, Object, OpError, OpResult, Out, Records};
use ifcnext::Model;
use serde_json::{json, Value as Json};
use std::sync::Arc;

pub const OPS: &[&str] = &["info", "get", "count", "group", "tree", "props", "fields", "units", "clash", "convert", "validate", "evaluate", "entities (stream)", "elements (stream)"];

/// Element records queued ahead of a slow reader of an `elements` stream.
const ELEMENTS_QUEUE: usize = 4096;

pub struct ModelObj {
    pub path: String,
    pub model: Model,
}

impl Object for ModelObj {
    fn describe(&self) -> Json {
        json!({"kind": "model", "path": self.path, "schema": self.model.schema(), "entities": self.model.len()})
    }

    fn ifc_model(&self) -> Option<&Model> {
        Some(&self.model)
    }

    fn call(&self, op: &str, req: &Json, _input: &[u8]) -> OpResult<Out> {
        let m = &self.model;
        match op {
            "info" => Ok(Out::json(info(m, req))),
            "get" => Ok(Out::raw(get(m, req)?)),
            "count" => Ok(Out::json(count(m, req)?)),
            "group" => Ok(Out::json(group(m, req)?)),
            "tree" => Ok(Out::json(tree(m))),
            "props" => Ok(Out::raw(props(m, req)?)),
            "fields" => Ok(Out::json(fields(m, req)?)),
            "units" => Ok(Out::json(units(m, req)?)),
            "clash" => {
                let name = req.get("name").and_then(Json::as_str).map(str::to_string).unwrap_or_else(|| crate::ops::clash::model_name(&self.path));
                crate::ops::clash::run(&[(name.as_str(), m)], req).map(Out::json)
            }
            "convert" => crate::ops::convert::run(m, &self.path, req),
            "validate" => crate::ops::validate::run(m, req).map(Out::json),
            "evaluate" => crate::ops::validate::evaluate(m, req).map(Out::json),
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
                let q = element_query(req)?;
                let me = self.clone();
                worker_records("elements", move |emit| {
                    let sel = q.select.clone();
                    q.run(&me.model, |r| emit(Out::raw(r.to_json(sel.as_deref()))))?;
                    Ok(())
                })
            }
            _ => Err(unknown(op)),
        }
    }
}

/// Records produced by `produce` on a worker thread, in bounded batches:
/// `emit` queues one and says whether the reader still wants more. An error
/// `produce` returns, or a panic in it, ends the records with an error record,
/// never with a plain end (which a reader would take for the whole result).
fn worker_records(op: &'static str, produce: impl FnOnce(&mut dyn FnMut(Out) -> bool) -> OpResult<()> + Send + 'static) -> OpResult<Records> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<OpResult<Out>>(ELEMENTS_QUEUE);
    let work = move || {
        // what is logged on the worker is logged as part of the operation
        let _scope = crate::log::OpScope::enter(op);
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| produce(&mut |o| tx.send(Ok(o)).is_ok())));
        let err = match run {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e,
            Err(p) => {
                let msg = crate::panic_message(p.as_ref());
                crate::log::panicked(&format!("the {op} worker"), &msg);
                OpError::new(ErrorCode::Panic, format!("{op} failed: {msg}"))
            }
        };
        let _ = tx.send(Err(err));
    };
    std::thread::Builder::new().name(format!("ifcnext-{op}")).spawn(work).map_err(|e| OpError::new(ErrorCode::Internal, format!("cannot start a thread for {op}: {e}")))?;
    Ok(Box::new(rx.into_iter()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_in_a_stream_worker_is_an_error_record() {
        let recs: Vec<OpResult<Out>> = worker_records("test", |emit| {
            assert!(emit(Out::raw("1".into())));
            panic!("boom");
        })
        .unwrap()
        .collect();
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].as_ref().unwrap().json, b"1");
        let e = recs[1].as_ref().err().unwrap();
        assert_eq!(e.code, ErrorCode::Panic);
        assert!(e.message.contains("boom"), "{e}");
        // an error is a record too; a plain end is only a full result
        let recs: Vec<_> = worker_records("test", |_| Err(OpError::new(ErrorCode::Ifc, "bad"))).unwrap().collect();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].as_ref().err().unwrap().code, ErrorCode::Ifc);
        assert_eq!(worker_records("test", |_| Ok(())).unwrap().count(), 0);
    }
}
