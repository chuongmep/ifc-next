//! The MCP tools that list things: how much of a list goes in one reply, and
//! what the reply says about the rest.

use crate::mcp::{limit_arg, number_arg, DEFAULT_LIMIT};
use crate::workspace::Session;
use ifcnext::types::is_spatial;
use ifcnext_ops::{ErrorCode, OpError};
use serde_json::{json, Map, Value as Json};

/// About how many characters the records or groups of one reply may have: more
/// would fill the context of an agent, or be cut off by its host.
const REPLY_CHARS: usize = 60_000;

/// Collects the items of a reply until it is full: `limit` items, or about [`REPLY_CHARS`].
struct Page {
    items: Vec<Json>,
    limit: usize,
    chars: usize,
}

impl Page {
    fn new(limit: u64) -> Page {
        Page { items: Vec::new(), limit: limit as usize, chars: 0 }
    }

    /// Add an item written with `chars` characters; false when it no longer fits. The first always does.
    fn push(&mut self, item: Json, chars: usize) -> bool {
        self.chars += chars;
        let fits = self.items.len() < self.limit && (self.items.is_empty() || self.chars <= REPLY_CHARS);
        if fits {
            self.items.push(item);
        }
        fits
    }
}

/// `ifc_elements`: one page of the records of `req`, how many there are in all, and where the next page starts.
pub fn elements(ws: &Session, mut req: Json) -> Result<Json, OpError> {
    let o = req.as_object_mut().expect("object");
    let (limit, offset) = (limit_arg(o, DEFAULT_LIMIT)?, number_arg(o, "offset", 0)?.unwrap_or(0));
    o.remove("offset");
    o.insert("limit".into(), json!(offset.saturating_add(limit)));
    // without a selection only the record fields: the property sets make a record ten times as long
    let all_fields = o.get("select").is_none_or(Json::is_null);
    if all_fields {
        o.insert("select".into(), json!(ifcnext::query::FIELDS));
    }
    let mut page = Page::new(limit);
    for rec in ws.stream("elements", &req)?.skip(usize::try_from(offset).unwrap_or(usize::MAX)) {
        let text = rec?.json;
        let mut record: Json = serde_json::from_slice(&text).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
        if let Some(r) = record.as_object_mut().filter(|_| all_fields) {
            r.retain(|k, v| !v.is_null() || matches!(k.as_str(), "id" | "type" | "guid" | "name"));
        }
        let chars = if all_fields { record.to_string().len() } else { text.len() };
        if !page.push(record, chars) {
            break;
        }
    }
    let records = page.items;
    // `count` gives the total, and says which names the model does not have, given the columns without any value
    let o = req.as_object_mut().expect("object");
    o.remove("limit");
    if all_fields {
        o.remove("select");
    }
    if let Some(columns) = o.get_mut("select").and_then(Json::as_array_mut) {
        columns.retain(|c| c.as_str().is_some_and(|c| records.iter().all(|r| r.get(c).is_none_or(Json::is_null))));
    }
    let about = ws.call("count", &req)?;
    let total = about["count"].as_u64().unwrap_or(0);
    let next = offset + records.len() as u64;
    let truncated = !records.is_empty() && next < total;
    let mut out = json!({"count": records.len(), "total": total, "truncated": truncated, "records": records});
    if truncated {
        out["next_offset"] = json!(next);
    }
    if let Some(warnings) = about["warnings"].as_array().filter(|w| !w.is_empty()) {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// The list `rows` as it is, or its items with the largest `count` when they do not all fit; and how many there were.
fn largest(rows: Json, limit: u64) -> (Vec<Json>, usize) {
    let Json::Array(rows) = rows else { return (Vec::new(), 0) };
    let total = rows.len();
    let mut rows: Vec<(usize, Json)> = rows.into_iter().map(|r| (r.to_string().len(), r)).collect();
    if total as u64 > limit || rows.iter().map(|r| r.0).sum::<usize>() > REPLY_CHARS {
        rows.sort_by_key(|(_, r)| std::cmp::Reverse(r["count"].as_u64())); // stable: equal counts stay in the order of their names
    }
    let mut page = Page::new(limit);
    for (chars, row) in rows {
        if !page.push(row, chars) {
            break;
        }
    }
    (page.items, total)
}

/// `ifc_group`: the rows of `req`, only the largest groups when there are more than fit.
pub fn groups(ws: &Session, mut req: Json) -> Result<Json, OpError> {
    let o = req.as_object_mut().expect("object");
    let limit = limit_arg(o, DEFAULT_LIMIT)?;
    o.remove("limit");
    let mut out = ws.call("group", &req)?;
    let (rows, total) = largest(out["rows"].take(), limit);
    out["truncated"] = json!(rows.len() < total);
    out["rows"] = json!(rows);
    out["groups"] = json!(total);
    Ok(out)
}

/// `ifc_fields`: the properties the elements have, with their units; only the most common ones when there are many.
pub fn fields(ws: &Session, mut req: Json) -> Result<Json, OpError> {
    let o = req.as_object_mut().expect("object");
    let limit = limit_arg(o, DEFAULT_LIMIT)?;
    let search = match o.remove("search") {
        None | Some(Json::Null) => String::new(),
        Some(Json::String(s)) => s.to_lowercase(),
        Some(_) => return Err(OpError::new(ErrorCode::BadRequest, "\"search\" must be text")),
    };
    o.remove("limit");
    let mut out = ws.call("fields", &req)?;
    let name = |p: &Json| p["field"].as_str().unwrap_or_default().to_string();
    let mut all = out["properties"].take();
    if let Some(list) = all.as_array_mut() {
        list.retain(|p| name(p).to_lowercase().contains(&search));
    }
    let (mut list, total) = largest(all, limit);
    let names: Vec<String> = list.iter().map(name).collect();
    let units = ws.call("units", &json!({"op": "units", "model": req["model"], "fields": names}))?;
    for p in &mut list {
        if let Some(unit) = units["fields"].get(name(p)) {
            p["unit"] = unit.clone();
        }
    }
    out["truncated"] = json!(list.len() < total);
    out["total"] = json!(total);
    out["properties"] = json!(list);
    // no elements: the types or filters may be misspelt
    if out["elements"] == 0 {
        req["op"] = json!("count");
        if let Some(warnings) = ws.call("count", &req)?["warnings"].as_array().filter(|w| !w.is_empty()) {
            out["warnings"] = json!(warnings);
        }
    }
    Ok(out)
}

/// `ifc_info`: the summary of the model, with the name and the units of its project.
pub fn info(ws: &Session, req: Json) -> Result<Json, OpError> {
    let mut out = ws.call("info", &req)?;
    let model = &req["model"];
    let mut names = Vec::new();
    for project in ws.stream("elements", &json!({"op": "elements", "model": model, "types": ["IfcProject"], "select": ["name"], "limit": 1}))? {
        let record: Json = serde_json::from_slice(&project?.json).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
        names.push(record["name"].clone());
    }
    out["project"] = names.pop().unwrap_or(Json::Null);
    out["units"] = ws.call("units", &json!({"op": "units", "model": model}))?["project"].take();
    Ok(out)
}

/// `ifc_tree`: the spatial structure, with the elements counted instead of listed.
pub fn tree(ws: &Session, args: &Map<String, Json>) -> Result<Json, OpError> {
    let roots = ws.call("tree", &json!({"op": "tree", "model": args.get("model")}))?;
    let mut outline = Outline { spaces: args.get("spaces") == Some(&Json::Bool(true)), chars: 0, left_out: 0 };
    let tree: Vec<Json> = roots.as_array().into_iter().flatten().filter_map(|n| outline.node(n)).collect();
    let mut out = json!({"tree": tree, "truncated": outline.left_out > 0});
    if outline.left_out > 0 {
        out["left_out"] = json!(outline.left_out);
    }
    Ok(out)
}

/// Makes the outline of a spatial tree, until the reply is full.
struct Outline {
    /// Whether spaces are listed.
    spaces: bool,
    chars: usize,
    /// The spatial elements that no longer fitted.
    left_out: usize,
}

impl Outline {
    /// Whether an object of this type is an entry of the outline, not counted in one.
    fn lists(&self, ty: &str) -> bool {
        ty == "IFCPROJECT" || (is_spatial(ty) && (self.spaces || ty != "IFCSPACE"))
    }

    fn node(&mut self, n: &Json) -> Option<Json> {
        let (mut elements, mut below) = (Map::new(), Vec::new());
        self.sort_out(n, &mut elements, &mut below);
        if self.chars > REPLY_CHARS {
            self.left_out += 1;
            for c in below {
                self.node(c); // counts them too
            }
            return None;
        }
        let mut entry = json!({"id": n["id"], "type": n["type"], "name": n["name"]});
        if !elements.is_empty() {
            entry["elements"] = Json::Object(elements);
        }
        self.chars += entry.to_string().len();
        let listed: Vec<Json> = below.into_iter().filter_map(|c| self.node(c)).collect();
        if !listed.is_empty() {
            entry["children"] = json!(listed);
        }
        Some(entry)
    }

    /// What is below `n`: the entries of the outline, and how many elements of each type.
    fn sort_out<'a>(&self, n: &'a Json, elements: &mut Map<String, Json>, below: &mut Vec<&'a Json>) {
        for c in children(n) {
            if self.lists(type_of(c)) {
                below.push(c);
            } else {
                let count = elements.get(type_of(c)).and_then(Json::as_u64).unwrap_or(0);
                elements.insert(type_of(c).to_string(), json!(count + 1));
                self.sort_out(c, elements, below);
            }
        }
    }
}

fn children(n: &Json) -> &[Json] {
    n["children"].as_array().map_or(&[], Vec::as_slice)
}

fn type_of(n: &Json) -> &str {
    n["type"].as_str().unwrap_or_default()
}
