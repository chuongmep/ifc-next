//! `ifcnext fields`: the properties and quantities the elements have.

use super::{found, Ctx};
use crate::cli::{FieldsArgs, Format, Shown};
use crate::error::{op_fail, CommandResult};
use crate::output::{Out, RecordSink};
use crate::table::{self, Table};
use ifcnext_ops::ops::model as model_ops;
use serde_json::{json, Value as Json};
use std::io::Write;

pub fn run(cx: &Ctx, a: FieldsArgs) -> CommandResult {
    let req = json!({"types": a.types, "where": a.filters});
    let query = model_ops::element_query(&req).map_err(op_fail)?;
    let (m, _) = cx.load(&a.file)?;
    // the `fields` operation of the ABI / HTTP
    let mut reply = model_ops::fields(&m, &req).map_err(op_fail)?;
    let elements = reply["elements"].as_u64().unwrap_or(0) as usize;
    if elements == 0 {
        for w in model_ops::name_hints(&m, &query, &[], false) {
            eprintln!("warning: {w}");
        }
    }
    let search = a.search.unwrap_or_default().to_lowercase();
    let name = |p: &Json| p["field"].as_str().unwrap_or_default().to_string();
    if let Some(list) = reply["properties"].as_array_mut() {
        list.retain(|p| name(p).to_lowercase().contains(&search));
    }
    let list = reply["properties"].as_array().map(Vec::as_slice).unwrap_or_default();
    let columns = vec!["field".to_string(), "count".to_string()];
    let cells = |p: &Json| vec![name(p), p["count"].to_string()];
    let mut out = Out::new(cx.fmt);
    if cx.shown == Some(Shown::Table) || (cx.shown.is_none() && table::is_read_by_people()) {
        Table { columns, rows: list.iter().map(cells).collect(), total: list.len(), more: "" }.print(&mut out.w)?;
    } else if cx.fmt == Format::Json {
        out.doc(&reply)?;
        out.w.flush()?;
    } else {
        let mut sink = RecordSink::new(&mut out, columns)?;
        for p in list {
            sink.push(&p.to_string(), || cells(p))?;
        }
        sink.finish()?;
    }
    Ok(found(list.len()))
}
