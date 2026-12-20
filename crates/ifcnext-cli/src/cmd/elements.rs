//! `ifcnext elements` (alias `select`): flat records, filters, groups and counts.

use super::{found, Ctx};
use crate::cli::{ElementsArgs, Format};
use crate::error::{op_fail, CommandResult};
use crate::output::{Out, RecordSink};
use ifcnext::query::Val;
use ifcnext_ops::ops::model as model_ops;
use serde_json::{json, Value as Json};
use std::io::Write;

pub fn run(cx: &Ctx, a: ElementsArgs) -> CommandResult {
    let ElementsArgs { file, types, filters, select, group_by, sum, limit, count } = a;
    // the request of the `count` / `group` / `elements` operations (ABI, HTTP, MCP)
    let req = json!({"types": types, "where": filters, "select": select, "limit": limit, "by": group_by, "sum": sum});
    let mut q = model_ops::element_query(&req).map_err(op_fail)?;
    let (m, _) = cx.load(&file)?;
    let mut out = Out::new(cx.fmt);
    if count {
        let v = model_ops::count(&m, &req).map_err(op_fail)?;
        warn(&v);
        let n = v["count"].as_u64().unwrap_or(0) as usize;
        if out.machine() {
            out.doc(&v)?;
        } else {
            out.line(&n.to_string())?;
        }
        out.w.flush()?;
        return Ok(found(n));
    }
    if !group_by.is_empty() {
        let v = model_ops::group(&m, &req).map_err(op_fail)?;
        warn(&v);
        let rows = v["rows"].as_array().cloned().unwrap_or_default();
        let mut cols = group_by.clone();
        cols.push("count".into());
        cols.extend(sum.iter().map(|s| format!("sum({s})")));
        let mut sink = RecordSink::new(&mut out, cols)?;
        for row in &rows {
            // The rows come from the `group` operation (one implementation);
            // the CLI prints each as a flat record `{<by...>, count, sum(<f>)...}`.
            let mut flat = serde_json::Map::new();
            for (k, val) in group_by.iter().zip(row["keys"].as_array().into_iter().flatten()) {
                flat.insert(k.clone(), val.clone());
            }
            flat.insert("count".into(), row["count"].clone());
            for (f, val) in sum.iter().zip(row["sums"].as_array().into_iter().flatten()) {
                flat.insert(format!("sum({f})"), val.clone());
            }
            sink.push(&Json::Object(flat).to_string(), || {
                let text = |x: &Json| match x {
                    Json::String(s) => s.clone(),
                    Json::Null => String::new(),
                    Json::Number(n) => n.as_f64().map(|f| f.to_string()).unwrap_or_else(|| n.to_string()),
                    _ => x.to_string(),
                };
                let mut c: Vec<String> = row["keys"].as_array().into_iter().flatten().map(text).collect();
                c.push(row["count"].to_string());
                c.extend(row["sums"].as_array().into_iter().flatten().map(text));
                c
            })?;
        }
        return Ok(found(sink.finish()?));
    }
    // CSV / text need fixed columns
    let cols: Vec<String> = match (&q.select, cx.fmt) {
        (Some(s), _) => s.clone(),
        (None, Format::Csv | Format::Text) => ["id", "type", "guid", "name", "storey", "type_name"].iter().map(|s| s.to_string()).collect(),
        (None, _) => vec![],
    };
    if matches!(cx.fmt, Format::Csv | Format::Text) && q.select.is_none() {
        q.select = Some(cols.clone());
    }
    let select = q.select.clone();
    let mut sink = RecordSink::new(&mut out, cols.clone())?;
    let mut err = None;
    q.run(&m, |r| {
        let j = r.to_json(select.as_deref());
        match sink.push(&j, || cols.iter().map(|c| r.get(c).map(Val::to_text).unwrap_or_default()).collect()) {
            Ok(()) => true,
            Err(e) => {
                err = Some(e);
                false
            }
        }
    })?;
    if let Some(e) = err {
        // a closed pipe (e.g. `| head`) is not an error
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            return Err(e.into());
        }
    }
    Ok(found(sink.finish()?))
}

/// Print the reply's warnings (incomplete storey / container data) to stderr.
fn warn(v: &Json) {
    for w in v["warnings"].as_array().into_iter().flatten().filter_map(Json::as_str) {
        eprintln!("warning: {w}");
    }
}
