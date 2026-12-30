//! `ifcnext elements` (alias `select`): flat records, filters, groups and counts.

use super::{found, Ctx};
use crate::cli::{ElementsArgs, Format, Shown};
use crate::error::{op_fail, CommandResult};
use crate::output::{Out, RecordSink};
use crate::table::{self, Table};
use ifcnext::query::{FieldValue, Query, Record};
use ifcnext::Model;
use ifcnext_ops::ops::model as model_ops;
use serde_json::{json, Value as Json};
use std::io::Write;

pub fn run(cx: &Ctx, a: ElementsArgs) -> CommandResult {
    // the request of the `count` / `group` / `elements` operations (ABI, HTTP, MCP)
    let req = json!({"types": a.types, "where": a.filters, "select": a.select, "limit": a.limit.filter(|_| !a.count), "by": a.group_by, "sum": a.sum});
    let query = model_ops::element_query(&req).map_err(op_fail)?;
    let (m, _) = cx.load(&a.file)?;
    let out = Out::new(cx.fmt);
    // sums without a group: one row, of all elements
    let grouped = !a.group_by.is_empty() || !a.sum.is_empty();
    if grouped && a.select.is_some() {
        eprintln!("warning: -s has no effect with -g or --sum: the columns are the groups, the count and the sums");
    }
    // people in a terminal get a table unless they ask for something else
    let as_table = cx.shown == Some(Shown::Table) || (cx.shown.is_none() && table::is_read_by_people());
    if a.count {
        print_count(out, &m, &req)
    } else if as_table && grouped {
        group_table(out, &m, &req, &a)
    } else if as_table {
        element_table(out, &m, query)
    } else if grouped {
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

/// The groups as a table.
fn group_table(mut out: Out, m: &Model, req: &Json, a: &ElementsArgs) -> CommandResult {
    let v = model_ops::group(m, req).map_err(op_fail)?;
    warn(&v);
    let groups = v["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
    let list = |v: &Json| v.as_array().into_iter().flatten().map(cell_text).collect::<Vec<_>>();
    let row = |g: &Json| -> Vec<String> {
        let keys = list(&g["keys"]).into_iter().map(|k| if k.is_empty() { "(none)".to_string() } else { k });
        keys.chain([g["count"].to_string()]).chain(list(&g["sums"]).into_iter().map(table::short_number)).collect()
    };
    let columns = a.group_by.iter().cloned().chain(["count".to_string()]).chain(a.sum.iter().map(|s| format!("sum({s})"))).collect();
    let table = Table { columns, rows: groups.iter().take(table::GROUPS).map(row).collect(), total: groups.len(), more: "All: -f csv" };
    table.print(&mut out.w)?;
    Ok(found(groups.len()))
}

/// Say what is wrong with the file, and which names of `query` the model does not have. `unfound`: the columns
/// asked for that no element printed had a value in.
fn warn_names(m: &Model, query: &Query, unfound: &[String], found: bool) {
    for w in model_ops::file_warnings(m).into_iter().chain(model_ops::name_hints(m, query, unfound, found)) {
        eprintln!("warning: {w}");
    }
}

/// The columns of `select` still without a value after `records`.
fn still_empty(unfound: &mut Vec<String>, records: &[Record]) {
    unfound.retain(|c| !c.eq_ignore_ascii_case("props") && records.iter().all(|r| r.get(c).is_none_or(|v| *v == FieldValue::Null)));
}

/// The first elements as a table, and how many there are.
fn element_table(mut out: Out, m: &Model, mut query: Query) -> CommandResult {
    let asked = query.select.is_some();
    let columns = query.select.get_or_insert_with(|| ["id", "type", "name", "storey", "type_name"].map(str::to_string).to_vec()).clone();
    let rows_shown = query.limit.unwrap_or(table::ROWS);
    query.limit = None;
    let total = query.count(m)?;
    query.limit = Some(rows_shown);
    let mut rows = Vec::new();
    let mut unfound = if asked { columns.clone() } else { Vec::new() };
    query.run(m, |r| {
        still_empty(&mut unfound, std::slice::from_ref(r));
        rows.push(columns.iter().map(|c| r.get(c).map(|v| table::short_number(v.to_text())).unwrap_or_default()).collect());
        true
    })?;
    let table = Table { columns, rows, total, more: "More: -l 100. All: -f csv" };
    table.print(&mut out.w)?;
    warn_names(m, &query, &unfound, total > 0);
    Ok(found(total))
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
    let mut unfound = query.select.clone().unwrap_or_default();
    // CSV / text need fixed columns
    let needs_columns = matches!(out.fmt, Format::Csv | Format::Text);
    if needs_columns && query.select.is_none() {
        query.select = Some(["id", "type", "guid", "name", "storey", "type_name"].map(str::to_string).to_vec());
    }
    let select = query.select.clone();
    let cols = select.clone().unwrap_or_default();
    let mut sink = RecordSink::new(&mut out, cols.clone())?;
    let mut res = Ok(());
    // each stretch becomes text on a thread of its own; written in order
    query.run_batches(m, 1 << 14, |records| {
        still_empty(&mut unfound, records);
        res = sink.push_all(records, |r| r.to_json(select.as_deref()), |r| cols.iter().map(|c| r.get(c).map(FieldValue::to_text).unwrap_or_default()).collect());
        res.is_ok()
    })?;
    if let Err(e) = res {
        // a closed pipe (e.g. `| head`) is not an error
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            return Err(e.into());
        }
    }
    let n = sink.finish()?;
    warn_names(m, &query, &unfound, n > 0);
    Ok(found(n))
}

/// Print the reply's warnings (incomplete storey / container data) to stderr.
fn warn(v: &Json) {
    for w in v["warnings"].as_array().into_iter().flatten().filter_map(Json::as_str) {
        eprintln!("warning: {w}");
    }
}
