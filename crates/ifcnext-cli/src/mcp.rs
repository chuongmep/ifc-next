//! Model Context Protocol server: `ifcnext mcp` (stdio) and POST /mcp on `ifcnext serve`.
//!
//! JSON-RPC 2.0 with the methods an MCP client needs: initialize, ping,
//! tools/list and tools/call. Each tool is one of the shared operations, run on
//! a model in the served folder, so agents get the same answers as the CLI,
//! the HTTP API and the language SDKs.

use crate::workspace::Workspace;
use ifcnext_ops::OpError;
use serde_json::{json, Map, Value as Json};
use std::io::{self, BufRead, Write};

/// Protocol revisions this server speaks (newest first).
const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
/// Default and maximum number of records `ifc_elements` returns.
const DEFAULT_LIMIT: u64 = 100;
const MAX_LIMIT: u64 = 5000;

const INSTRUCTIONS: &str = "ifcnext answers questions about IFC (BIM) models in a served folder. \
Start with ifc_list_models, then ifc_info for the schema and the entity types. \
Use ifc_count and ifc_group for totals (they are fast, even on huge models), \
and ifc_elements for records (it returns at most `limit` records and says when it truncated). \
Filters (`where`) are FIELD OP VALUE, e.g. `storey=Level 1`, `name~door`, \
`Pset_WallCommon.IsExternal=true`, `Qto_WallBaseQuantities.NetVolume>2.5`; all must match.";

fn tools() -> Json {
    let model = json!({"type": "string", "description": "Model path, as listed by ifc_list_models"});
    let types = json!({"type": "array", "items": {"type": "string"}, "description": "IFC classes, subtypes included, globs allowed (e.g. [\"IfcWall\", \"IfcDoor*\"]). Omit for all elements."});
    let filters = json!({"type": "array", "items": {"type": "string"}, "description": "Filters, all must match: FIELD OP VALUE with = != ~ (contains) > >= < <=, or FIELD? / !FIELD? for presence. FIELD is a record field or Pset.Property."});
    let fields = ifcnext::query::FIELDS.join(", ");
    json!([
        {
            "name": "ifc_list_models",
            "title": "List IFC models",
            "description": "List the IFC files that can be queried, with size and whether a saved index makes them open instantly.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_info",
            "title": "Model summary",
            "description": "Schema, entity count, file size and the number of entities of each IFC type.",
            "inputSchema": {"type": "object", "properties": {"model": model}, "required": ["model"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_count",
            "title": "Count elements",
            "description": "Count the elements that match the types and filters.",
            "inputSchema": {"type": "object", "properties": {"model": model, "types": types, "where": filters}, "required": ["model"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_group",
            "title": "Group and sum",
            "description": "Group matching elements by one or more fields and count them; optionally sum numeric properties or quantities per group (e.g. by=[\"storey\"], sum=[\"Qto_WallBaseQuantities.NetVolume\"]).",
            "inputSchema": {"type": "object", "properties": {
                "model": model, "types": types, "where": filters,
                "by": {"type": "array", "items": {"type": "string"}, "description": format!("Fields to group by: {fields}, or Pset.Property")},
                "sum": {"type": "array", "items": {"type": "string"}, "description": "Numeric fields to sum per group"},
            }, "required": ["model", "by"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_elements",
            "title": "Element records",
            "description": format!("Element records (one flat object per element) matching the types and filters. Record fields: {fields}, plus any Pset.Property / Qto.Quantity. Returns at most `limit` records (default {DEFAULT_LIMIT}, max {MAX_LIMIT}); `truncated` tells whether there are more. Use `select` to keep answers small."),
            "inputSchema": {"type": "object", "properties": {
                "model": model, "types": types, "where": filters,
                "select": {"type": "array", "items": {"type": "string"}, "description": "Fields to return (default: all fields and properties)"},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT},
            }, "required": ["model"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
        {
            "name": "ifc_get",
            "title": "Raw entities",
            "description": "Raw STEP entities by id (#number): type and attribute values, for following references.",
            "inputSchema": {"type": "object", "properties": {"model": model, "ids": {"type": "array", "items": {"type": "integer"}, "maxItems": 1000}}, "required": ["model", "ids"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        },
    ])
}

/// Run a tool; Ok is the structured result, Err a tool error (reported with isError).
fn call_tool(ws: &Workspace, name: &str, args: &Map<String, Json>) -> Result<Json, OpError> {
    let req = |op: &str| {
        let mut m = args.clone();
        m.insert("op".into(), json!(op));
        Json::Object(m)
    };
    match name {
        "ifc_list_models" => Ok(ws.list()),
        "ifc_info" => ws.call("info", &req("info")),
        "ifc_count" => ws.call("count", &req("count")),
        "ifc_group" => ws.call("group", &req("group")),
        "ifc_get" => Ok(json!({"entities": ws.call("get", &req("get"))?})),
        "ifc_elements" => {
            let limit = args.get("limit").and_then(Json::as_u64).unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
            let mut r = req("elements");
            r["limit"] = json!(limit + 1); // one more, to know whether there are more
            let mut records = Vec::new();
            for rec in ws.stream("elements", &r)? {
                let out = rec?;
                records.push(serde_json::from_slice::<Json>(&out.json).map_err(|e| OpError::new("internal", e.to_string()))?);
            }
            let truncated = records.len() as u64 > limit;
            records.truncate(limit as usize);
            Ok(json!({"count": records.len(), "truncated": truncated, "records": records}))
        }
        _ => Err(OpError::new("unknown_tool", format!("unknown tool {name:?}"))),
    }
}

fn reply(id: &Json, result: Json) -> Json {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: &Json, code: i64, message: impl Into<String>) -> Json {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

/// One JSON-RPC message; None for notifications (no reply).
pub fn handle(ws: &Workspace, msg: &Json) -> Option<Json> {
    let id = msg.get("id").cloned();
    let Some(method) = msg.get("method").and_then(Json::as_str) else {
        // a response from the client (we send no requests), or garbage
        return id.map(|id| rpc_error(&id, -32600, "invalid request: missing method"));
    };
    let id = id?; // notifications (initialized, cancelled, ...) need no reply
    let params = msg.get("params").cloned().unwrap_or(json!({}));
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Json::as_str).unwrap_or(PROTOCOLS[0]);
            let version = if PROTOCOLS.contains(&asked) { asked } else { PROTOCOLS[0] };
            reply(&id, json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "ifcnext", "title": "ifcnext IFC query server", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => reply(&id, json!({})),
        "tools/list" => reply(&id, json!({"tools": tools()})),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Json::as_str) else {
                return Some(rpc_error(&id, -32602, "tools/call needs a tool name"));
            };
            let empty = Map::new();
            let args = params.get("arguments").and_then(Json::as_object).unwrap_or(&empty);
            match call_tool(ws, name, args) {
                Ok(v) => reply(&id, json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v, "isError": false})),
                Err(e) if e.code == "unknown_tool" => rpc_error(&id, -32602, e.message),
                Err(e) => reply(&id, json!({"content": [{"type": "text", "text": e.to_json().to_string()}], "isError": true})),
            }
        }
        "resources/list" => reply(&id, json!({"resources": []})),
        "prompts/list" => reply(&id, json!({"prompts": []})),
        _ => rpc_error(&id, -32601, format!("method not found: {method}")),
    })
}

/// A message or a batch, as bytes; returns the reply text (None: nothing to send).
pub fn handle_bytes(ws: &Workspace, body: &[u8]) -> Option<String> {
    let msg: Json = match serde_json::from_slice(body) {
        Ok(m) => m,
        Err(e) => return Some(rpc_error(&Json::Null, -32700, format!("parse error: {e}")).to_string()),
    };
    match msg {
        Json::Array(batch) => {
            let out: Vec<Json> = batch.iter().filter_map(|m| handle(ws, m)).collect();
            (!out.is_empty()).then(|| Json::Array(out).to_string())
        }
        m => handle(ws, &m).map(|r| r.to_string()),
    }
}

/// stdio transport: one JSON-RPC message per line on stdin, replies on stdout.
pub fn run_stdio(ws: &Workspace) -> io::Result<()> {
    eprintln!("ifcnext {} MCP server on stdio, serving {}", env!("CARGO_PKG_VERSION"), ws.root_display());
    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(r) = handle_bytes(ws, line.as_bytes()) {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(())
}
