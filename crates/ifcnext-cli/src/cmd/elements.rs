//! `ifcnext elements` (alias `select`): flat records, filters, groups and counts.

use super::{found, Ctx};
use crate::cli::{ElementsArgs, Format};
use crate::error::{op_fail, CommandResult};
use crate::output::{Out, RecordSink};
use ifcnext::query::{Query, FieldValue};
use ifcnext::Model;
use ifcnext_ops::ops::model as model_ops;
use serde_json::{json, Value as Json};
use std::io::Write;

pub fn run(cx: &Ctx, a: ElementsArgs) -> CommandResult {
    // the request of the `count` / `group` / `elements` operations (ABI, HTTP, MCP)
    let req = json!({"types": a.types, "where": a.filters, "select": a.select, "limit": a.limit, "by": a.group_by, "sum": a.sum});
    let query = model_ops::element_query(&req).map_err(op_fail)?;
    let (m, _) = cx.load(&a.file)?;
    let out = Out::new(cx.fmt);
    if a.count {
        print_count(out, &m, &req)
    } else if !a.group_by.is_empty() {
        print_groups(out, &m, &req, &a)
    } else {
        print_elements(out, &m, query)
    }
}

fn print_count(mut out: Out, m: &Model, req: &Json) -> CommandResult {
    let v = model_ops::count(m, req).map_err(op_fail)?;
    warn(&v);
    let n = v["count"].as_u64().unwrap_or(0) as usize;
    if out.machine() {
        out.doc(&v)?;
    } else {
        out.line(&n.to_string())?;
    }
    out.w.flush()?;
    Ok(found(n))
}

/// The rows come from the `group` operation (one implementation); each is
/// printed as a flat record `{<by...>, count, sum(<f>)...}`.
fn print_groups(mut out: Out, m: &Model, req: &Json, a: &ElementsArgs) -> CommandResult {
    let v = model_ops::group(m, req).map_err(op_fail)?;
    warn(&v);
    let rows = v["rows"].as_array().cloned().unwrap_or_default();
    let mut cols = a.group_by.clone();
    cols.push("count".into());
    cols.extend(a.sum.iter().map(|s| format!("sum({s})")));
    let mut sink = RecordSink::new(&mut out, cols)?;
    for row in &rows {
        let mut flat = serde_json::Map::new();
        for (k, val) in a.group_by.iter().zip(row["keys"].as_array().into_iter().flatten()) {
            flat.insert(k.clone(), val.clone());
        }
        flat.insert("count".into(), row["count"].clone());
        for (f, val) in a.sum.iter().zip(row["sums"].as_array().into_iter().flatten()) {
            flat.insert(format!("sum({f})"), val.clone());
        }
        sink.push(&Json::Object(flat).to_string(), || {
            let mut cells: Vec<String> = row["keys"].as_array().into_iter().flatten().map(cell_text).collect();
            cells.push(row["count"].to_string());
            cells.extend(row["sums"].as_array().into_iter().flatten().map(cell_text));
            cells
        })?;
    }
    Ok(found(sink.finish()?))
}

/// A key or a sum of a group, as a CSV or text cell.
fn cell_text(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Null => String::new(),
        Json::Number(n) => n.as_f64().map(|f| f.to_string()).unwrap_or_else(|| n.to_string()),
        _ => v.to_string(),
    }
}

fn print_elements(mut out: Out, m: &Model, mut query: Query) -> CommandResult {
    // CSV / text need fixed columns
    let needs_columns = matches!(out.fmt, Format::Csv | Format::Text);
    if needs_columns && query.select.is_none() {
        query.select = Some(["id", "type", "guid", "name", "storey", "type_name"].map(str::to_string).to_vec());
    }
    let select = query.select.clone();
    let cols = select.clone().unwrap_or_default();
    let mut sink = RecordSink::new(&mut out, cols.clone())?;
    let mut err = None;
    query.run(m, |r| {
        let j = r.to_json(select.as_deref());
        match sink.push(&j, || cols.iter().map(|c| r.get(c).map(FieldValue::to_text).unwrap_or_default()).collect()) {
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
