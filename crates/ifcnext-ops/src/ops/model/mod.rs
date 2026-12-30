//! Model objects (`open`): read-only queries over an IFC file.

mod materials;
mod name_hints;
mod open;
mod query;
mod spatial_report;
mod stream_open;
mod zipped;

pub use materials::materials;
pub use name_hints::{mixed_unit_warnings, name_hints, similar};
pub use open::{is_packed_file, max_bytes, open, open_model, read_model, read_model_max};
pub use query::{count, element_query, elements_array, entity_json, fields, get, group, file_warnings, incomplete_warning, info, props, tree, units, unplaced_warning, ObjectProps, PROPS_DEFAULT_LIMIT, PROPS_MAX};
pub use stream_open::{open_stream, StreamModelObj};
pub use zipped::model_in_zip;

use super::{clash, convert, unknown, validate};
use crate::{ErrorCode, Object, OpError, OpResult, Out, Records};
use ifcnext::Model;
use serde_json::{json, Value as Json};
use std::sync::Arc;
use OpKind::{Reply, Stream};

/// An operation on an open model: a new one is a row of [`MODEL_OPS`].
#[derive(Clone, Copy)]
pub struct ModelOp {
    pub name: &'static str,
    pub kind: OpKind,
    /// The server has its own handling of it (several models, files under its
    /// root) instead of passing the request on to the model.
    pub server_handles: bool,
    /// The browser module answers it (in one reply, also when `kind` is a stream).
    pub in_browser: bool,
}

impl ModelOp {
    /// Whether it returns a stream of records (NDJSON over HTTP), not one reply.
    pub fn is_stream(&self) -> bool {
        matches!(self.kind, Stream(_))
    }
}

/// What an operation returns, and the function that runs it.
#[derive(Clone, Copy)]
pub enum OpKind {
    Reply(fn(&ModelObj, &Json) -> OpResult<Out>),
    Stream(fn(Arc<ModelObj>, &Json) -> OpResult<Records>),
}

/// Every model operation. A `const`, so that the browser module can pick its
/// rows at compile time and link nothing of the others.
pub const MODEL_OPS: &[ModelOp] = &[
    ModelOp { name: "info", kind: Reply(|o, req| info(&o.model, req).map(Out::json)), server_handles: false, in_browser: true },
    ModelOp { name: "get", kind: Reply(|o, req| get(&o.model, req).map(Out::raw)), server_handles: false, in_browser: true },
    ModelOp { name: "count", kind: Reply(|o, req| count(&o.model, req).map(Out::json)), server_handles: false, in_browser: true },
    ModelOp { name: "group", kind: Reply(|o, req| group(&o.model, req).map(Out::json)), server_handles: false, in_browser: true },
    ModelOp { name: "tree", kind: Reply(|o, _| Ok(Out::json(tree(&o.model)))), server_handles: false, in_browser: true },
    ModelOp { name: "props", kind: Reply(|o, req| props(&o.model, req).map(Out::raw)), server_handles: false, in_browser: false },
    ModelOp { name: "fields", kind: Reply(|o, req| fields(&o.model, req).map(Out::json)), server_handles: false, in_browser: false },
    ModelOp { name: "units", kind: Reply(|o, req| units(&o.model, req).map(Out::json)), server_handles: false, in_browser: true },
    ModelOp { name: "materials", kind: Reply(|o, req| materials(&o.model, req).map(Out::json)), server_handles: false, in_browser: false },
    ModelOp { name: "clash", kind: Reply(run_clash), server_handles: true, in_browser: true },
    ModelOp { name: "convert", kind: Reply(|o, req| convert::run(&o.model, &o.path, req)), server_handles: true, in_browser: false },
    ModelOp { name: "validate", kind: Reply(|o, req| validate::run(&o.model, req).map(Out::json)), server_handles: true, in_browser: true },
    ModelOp { name: "evaluate", kind: Reply(|o, req| validate::evaluate(&o.model, req).map(Out::json)), server_handles: false, in_browser: true },
    ModelOp { name: "entities", kind: Stream(stream_entities), server_handles: false, in_browser: false },
    ModelOp { name: "elements", kind: Stream(stream_elements), server_handles: false, in_browser: true },
];

/// The row of [`MODEL_OPS`] called `name`.
pub fn model_op(name: &str) -> Option<&'static ModelOp> {
    MODEL_OPS.iter().find(|o| o.name == name)
}

/// [`MODEL_OPS`] as `version` lists them (a test keeps the two the same).
pub const OPS: &[&str] = &["info", "get", "count", "group", "tree", "props", "fields", "units", "materials", "clash", "convert", "validate", "evaluate", "entities (stream)", "elements (stream)"];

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
        match model_op(op).map(|o| o.kind) {
            Some(OpKind::Reply(run)) => run(self, req),
            _ => Err(unknown(op)),
        }
    }

    fn stream(self: Arc<Self>, op: &str, req: &Json, _input: &[u8]) -> OpResult<Records> {
        match model_op(op).map(|o| o.kind) {
            Some(OpKind::Stream(run)) => {
                let batch = match req.get("batch") {
                    None | Some(Json::Null) => None,
                    Some(n) => Some(n.as_u64().filter(|&n| n > 0).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "batch must be a whole number above 0"))?),
                };
                let records = run(self, req)?;
                Ok(match batch {
                    Some(n) => Box::new(Batches { records, max: n.min(BATCH_MAX) as usize, size: 1, error: None }),
                    None => records,
                })
            }
            _ => Err(unknown(op)),
        }
    }
}

/// Largest `batch` of a stream: a reader holds one in memory.
const BATCH_MAX: u64 = 4096;

/// Records in JSON arrays, for readers to whom one call per record is dear.
/// The first array holds one and each has up to twice as many as the last, so
/// that the first record comes as soon as without them.
struct Batches {
    records: Records,
    max: usize,
    size: usize,
    /// The error that ended the last array early: the next record.
    error: Option<OpError>,
}

impl Iterator for Batches {
    type Item = OpResult<Out>;
    fn next(&mut self) -> Option<Self::Item> {
        if let Some(e) = self.error.take() {
            return Some(Err(e));
        }
        let mut json = Vec::new();
        for r in self.records.by_ref().take(self.size) {
            match r {
                Ok(o) => {
                    json.push(if json.is_empty() { b'[' } else { b',' });
                    json.extend_from_slice(&o.json);
                }
                Err(e) if json.is_empty() => return Some(Err(e)),
                Err(e) => {
                    self.error = Some(e);
                    break;
                }
            }
        }
        self.size = (self.size * 2).min(self.max);
        (!json.is_empty()).then(|| {
            json.push(b']');
            Ok(Out { json, bin: Vec::new() })
        })
    }
}

fn run_clash(o: &ModelObj, req: &Json) -> OpResult<Out> {
    let name = req.get("name").and_then(Json::as_str).map(str::to_string).unwrap_or_else(|| clash::model_name(&o.path));
    clash::run(&[(name.as_str(), &o.model)], req).map(Out::json)
}

fn stream_entities(o: Arc<ModelObj>, req: &Json) -> OpResult<Records> {
    let ids: Vec<u64> = match req.get("type").and_then(Json::as_str) {
        Some(t) => o.model.by_type(t).map(|e| e.id()).collect(),
        None => o.model.iter().map(|e| e.id()).collect(),
    };
    Ok(Box::new(ids.into_iter().filter_map(move |id| o.model.get(id).map(|e| Ok(Out::raw(entity_json(&e)))))))
}

fn stream_elements(o: Arc<ModelObj>, req: &Json) -> OpResult<Records> {
    let mut q = element_query(req)?;
    let mut skip = query::skipped(req, &mut q)?;
    worker_records("elements", move |emit| {
        let sel = q.select.clone();
        q.run(&o.model, |r| {
            if skip > 0 {
                skip -= 1;
                return true;
            }
            emit(Out::raw(r.to_json(sel.as_deref())))
        })?;
        Ok(())
    })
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
    fn the_listed_names_are_those_of_the_table() {
        let table: Vec<String> = MODEL_OPS.iter().map(|o| if matches!(o.kind, Stream(_)) { format!("{} (stream)", o.name) } else { o.name.to_string() }).collect();
        assert_eq!(table, OPS);
    }

    #[test]
    fn batches_hold_every_record_and_an_error_in_its_place() {
        let got = |records: Vec<OpResult<Out>>, max| -> Vec<String> {
            Batches { records: Box::new(records.into_iter()), max, size: 1, error: None }
                .map(|r| r.map_or_else(|e| format!("error {}", e.message), |o| String::from_utf8(o.json).unwrap()))
                .collect()
        };
        let n = |range: std::ops::Range<u32>| range.map(|i| Ok(Out::raw(i.to_string()))).collect::<Vec<_>>();
        assert_eq!(got(n(0..9), 4), ["[0]", "[1,2]", "[3,4,5,6]", "[7,8]"]);
        assert_eq!(got(n(0..3), 1), ["[0]", "[1]", "[2]"]);
        assert_eq!(got(n(0..0), 4), [""; 0]);
        let mut broken = n(0..2);
        broken.push(Err(OpError::new(ErrorCode::Ifc, "bad")));
        assert_eq!(got(broken, 4), ["[0]", "[1]", "error bad"]);
    }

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
