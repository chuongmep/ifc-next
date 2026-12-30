//! What the API has: [`ENDPOINTS`] and the operations, as the list in
//! `GET /health`, as an OpenAPI document and as a page to try it on.
//!
//! An operation is described by its MCP tool (see [`crate::mcp::tools`]) or,
//! when it has none that fits, by a row of [`OPERATIONS`]. Tests ask the
//! router for every method and path of the document.

use super::Config;
use ifcnext_ops::ops::model::{model_op, MODEL_OPS};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use ifcnext_write::names::{did_you_mean, similar};
use serde_json::{json, Map, Value as Json};
use std::collections::HashMap;
use std::sync::LazyLock;

/// An argument of the query string, or a field of a JSON body.
struct Field {
    name: &'static str,
    kind: Kind,
    required: bool,
    about: &'static str,
}

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Integer,
    Flag,
    /// A list: of text, or (ids) of integers.
    Texts,
    Integers,
}

const fn needs(name: &'static str, kind: Kind, about: &'static str) -> Field {
    Field { name, kind, required: true, about }
}

const fn takes(name: &'static str, kind: Kind, about: &'static str) -> Field {
    Field { name, kind, required: false, about }
}

impl Field {
    fn schema(&self) -> Json {
        let mut s = match self.kind {
            Kind::Text => json!({"type": "string"}),
            Kind::Integer => json!({"type": "integer"}),
            Kind::Flag => json!({"type": "boolean"}),
            Kind::Texts => json!({"type": "array", "items": {"type": "string"}}),
            Kind::Integers => json!({"type": "array", "items": {"type": "integer"}}),
        };
        s["description"] = json!(self.about);
        s
    }
}

/// The JSON schema of an object of `fields`.
fn object(fields: &[Field]) -> Json {
    let properties: Map<String, Json> = fields.iter().map(|f| (f.name.to_string(), f.schema())).collect();
    let required: Vec<&str> = fields.iter().filter(|f| f.required).map(|f| f.name).collect();
    json!({"type": "object", "properties": properties, "required": required})
}

/// What a request sends as its body.
enum Body {
    Nothing,
    Json(&'static [Field]),
    Ifc,
}

/// What it gets back.
enum Reply {
    Json(u16),
    /// The bytes of a file.
    File,
}

struct Endpoint {
    method: &'static str,
    path: &'static str,
    about: &'static str,
    query: &'static [Field],
    body: Body,
    reply: Reply,
    /// Needs no credentials.
    open: bool,
}

const fn get(path: &'static str, about: &'static str, query: &'static [Field]) -> Endpoint {
    Endpoint { method: "GET", path, about, query, body: Body::Nothing, reply: Reply::Json(200), open: false }
}

const fn delete(path: &'static str, about: &'static str, query: &'static [Field]) -> Endpoint {
    Endpoint { method: "DELETE", ..get(path, about, query) }
}

const fn content(path: &'static str, about: &'static str, query: &'static [Field]) -> Endpoint {
    Endpoint { reply: Reply::File, ..get(path, about, query) }
}

/// A request with a JSON body, answered with `status`.
const fn send(method: &'static str, path: &'static str, about: &'static str, body: &'static [Field], status: u16) -> Endpoint {
    Endpoint { method, body: Body::Json(body), reply: Reply::Json(status), ..get(path, about, &[]) }
}

const fn upload(path: &'static str, about: &'static str) -> Endpoint {
    Endpoint { method: "PUT", body: Body::Ifc, reply: Reply::Json(201), ..get(path, about, &[]) }
}

const fn open(e: Endpoint) -> Endpoint {
    Endpoint { open: true, ..e }
}

const VERSION: Field = takes("version", Kind::Integer, "This version, instead of the latest");
const EXPIRES_IN: Field = takes("expires_in", Kind::Integer, "Seconds the link works: 900 by default, at most a day");
const LIMIT: Field = takes("limit", Kind::Integer, "Items in a page: 100 by default, at most 1000");
const OFFSET: Field = takes("offset", Kind::Integer, "Items skipped before the page");
const SEARCH: Field = takes("search", Kind::Text, "Only items whose name has this text");
const SORT_BY: Field = takes("sort_by", Kind::Text, "The field to sort by");
const ORDER: Field = takes("order", Kind::Text, "asc or desc");
const FIELDS: Field = takes("fields", Kind::Text, "Fields of each item to return, with commas between");

/// What every list takes.
const LIST: &[Field] = &[LIMIT, OFFSET, SEARCH, SORT_BY, ORDER, FIELDS];
const UNDER: Field = takes("under", Kind::Text, "Only models in this folder");
const CREATED_AFTER: Field = takes("created_after", Kind::Text, "Only models stored after this time (2026-12-01, or with a time)");
const CREATED_BEFORE: Field = takes("created_before", Kind::Text, "Only models stored before this time");
const PROJECT_NAME: Field = takes("project_name", Kind::Text, "Its name for people");
const DESCRIPTION: Field = takes("description", Kind::Text, "What it is");

const API_KEY: &[Field] = &[
    needs("name", Kind::Text, "Who or what uses the key"),
    takes("permissions", Kind::Texts, "read (default), write, admin"),
    takes("scopes", Kind::Texts, "full_access (default), project:<id>, project:<id>/<folder>"),
    takes("expires_in_days", Kind::Integer, "Days until it stops working (default: never)"),
    takes("expires_at", Kind::Text, "Or the date or UTC time it stops working"),
    takes("rate_limit", Kind::Integer, "Its own requests a minute, instead of the server's limit"),
];

/// Every endpoint but the operations, in the order they are documented.
const ENDPOINTS: &[Endpoint] = &[
    open(get("/health", "Liveness, version and endpoints", &[])),
    open(get("/api/v1/openapi.json", "This document", &[])),
    open(get("/api/v1/docs", "A page to read and try the API", &[])),
    open(send("POST", "/api/v1/auth/login", "Log the admin in: an access token for 12 hours", &[needs("username", Kind::Text, ""), needs("password", Kind::Text, "")], 200)),
    get("/api/v1/auth/status", "Who the caller is, its permissions and scopes", &[]),
    get("/api/v1/auth/api-keys", "List the API keys (admin)", LIST),
    send("POST", "/api/v1/auth/api-keys", "Create an API key, shown this once (admin)", API_KEY, 201),
    get("/api/v1/auth/api-keys/{key_id}", "An API key, without its secret (admin)", &[]),
    delete("/api/v1/auth/api-keys/{key_id}", "Revoke an API key (admin)", &[]),
    get("/api/v1/projects", "List the projects the caller may see", LIST),
    send("POST", "/api/v1/projects", "Create a project (admin)", &[needs("project_id", Kind::Text, "1 to 64 lower case letters, digits, - and _"), PROJECT_NAME, DESCRIPTION], 201),
    get("/api/v1/projects/{project}", "A project", &[]),
    send("PATCH", "/api/v1/projects/{project}", "Rename or describe a project (admin)", &[PROJECT_NAME, DESCRIPTION], 200),
    delete("/api/v1/projects/{project}", "Delete a project (admin)", &[takes("cascade", Kind::Flag, "Delete its models too (--allow-upload)")]),
    get("/api/v1/projects/{project}/models", "List the models of a project", &[LIMIT, OFFSET, SEARCH, SORT_BY, ORDER, FIELDS, UNDER, CREATED_AFTER, CREATED_BEFORE]),
    upload("/api/v1/projects/{project}/models/{model}", "Upload a new version of a model (--allow-upload)"),
    get("/api/v1/projects/{project}/models/{model}", "The record of a model, or the models of a folder", &[VERSION]),
    delete("/api/v1/projects/{project}/models/{model}", "Delete every version of a model, or one (--allow-upload)", &[VERSION]),
    get("/api/v1/projects/{project}/models/{model}/versions", "The versions of a model, newest first", &[LIMIT, OFFSET, SORT_BY, ORDER, FIELDS, takes("version_from", Kind::Integer, "From this version"), takes("version_to", Kind::Integer, "Up to this version")]),
    content("/api/v1/projects/{project}/models/{model}/content", "Download a model", &[VERSION]),
    get("/api/v1/projects/{project}/models/{model}/link", "A download link that needs no credentials", &[VERSION, EXPIRES_IN]),
    get("/api/v1/models", "List the models the caller may read", &[LIMIT, OFFSET, SEARCH, SORT_BY, ORDER, FIELDS, takes("project_id", Kind::Text, "Only models of this project"), UNDER, CREATED_AFTER, CREATED_BEFORE]),
    get("/api/v1/version", "The version of the library and its operations", &[]),
    upload("/api/v1/files/{file}", "Upload an IFC file: a new version of the path (--allow-upload)"),
    get("/api/v1/files/{file}", "The record of a file (its id), or the versions of a path", &[]),
    delete("/api/v1/files/{file}", "Delete one version (its id), or every version of a path (--allow-upload)", &[]),
    content("/api/v1/files/{file}/content", "Download a file", &[]),
    get("/api/v1/files/{file}/link", "A download link that needs no credentials", &[EXPIRES_IN]),
    send("POST", MCP, "Model Context Protocol: one JSON-RPC message", &[needs("jsonrpc", Kind::Text, "2.0"), needs("method", Kind::Text, ""), takes("id", Kind::Integer, "")], 200),
];

const MCP: &str = "/mcp";
/// An operation on a model of a project.
const MODEL_OP: &str = "/api/v1/projects/{project}/models/{model}/{op}";

/// Operations besides [`MODEL_OPS`] with arguments: they need no model or a writable server.
const OTHER_OPS: &[&str] = &["create", "edit", "validate_check"];

const MODEL: Field = needs("model", Kind::Text, "Model path (its latest version) or id (one version)");
const TYPES: Field = takes("types", Kind::Texts, "IFC classes or globs, case-insensitive (IfcWall*, IfcDoor); no subtypes unless a glob matches them; in IFC2X3, an IFC4 class (IfcDuctSegment) also selects the generic occurrences typed for it");
const WHERE: Field = takes("where", Kind::Texts, "Filters, all must match: FIELD OP VALUE with = != ~ > >= < <=, or FIELD? / !FIELD?");
const IDS: Field = takes("ids", Kind::Integers, "These objects (#number)");

/// The operations no MCP tool describes as the HTTP API has them: name, title, arguments.
const OPERATIONS: &[(&str, &str, &[Field])] = &[
    ("info", "Schema, entity count, file size and the number of entities of each IFC type", &[MODEL, takes("top", Kind::Integer, "Only the N most frequent types (default: all)"), takes("points", Kind::Text, "Points of the model to find on the map, in metres: x,y,z; x,y,z")]),
    ("tree", "The spatial structure: projects, sites, buildings, storeys, spaces and their elements", &[MODEL]),
    ("props", "Every property and quantity set of each object", &[MODEL, IDS, TYPES, WHERE, takes("limit", Kind::Integer, "Objects: 100 by default, at most 1000")]),
    ("fields", "What select and where can name for these objects", &[MODEL, TYPES, WHERE]),
    ("units", "The units of the project, and of each field given", &[MODEL, takes("fields", Kind::Texts, "Pset.Property names")]),
    ("materials", "What the elements are made of: layers, profiles and constituents, with volume and weight per material", &[MODEL, TYPES, WHERE, takes("shapes", Kind::Flag, "Measure the shape of an element that states no volume (default true)"), takes("list", Kind::Flag, "Return the elements too, not only the totals (default true)")]),
    ("entities", "Raw entities, one JSON record a line", &[MODEL, takes("type", Kind::Text, "Only entities of this IFC class")]),
    ("elements", "Element records, one JSON record a line", &[MODEL, TYPES, WHERE, takes("select", Kind::Texts, "Fields to return (default: all fields and properties)"), takes("limit", Kind::Integer, "Records (default: all)"), takes("offset", Kind::Integer, "Records skipped before the first")]),
];

/// An operation as the document shows it.
struct Operation {
    name: String,
    title: String,
    about: String,
    /// The schema of its arguments.
    arguments: Json,
}

impl Operation {
    fn all() -> Vec<Operation> {
        let tools = crate::mcp::tools(crate::mcp::Writes::Yes);
        let names = MODEL_OPS.iter().map(|o| o.name).chain(OTHER_OPS.iter().copied());
        names.map(|name| Operation::new(name, &tools)).collect()
    }

    fn new(name: &str, tools: &Json) -> Operation {
        if let Some((_, title, fields)) = OPERATIONS.iter().find(|(n, _, _)| *n == name) {
            return Operation { name: name.into(), title: (*title).into(), about: String::new(), arguments: object(fields) };
        }
        let tool = tools.as_array().into_iter().flatten().find(|t| t["name"].as_str().and_then(|n| n.strip_prefix("ifc_")) == Some(name)).unwrap_or(&Json::Null);
        let text = |k: &str| tool[k].as_str().unwrap_or(name).to_string();
        let mut about = text("description");
        let mut arguments = tool["inputSchema"].clone();
        if let Some(a) = arguments.as_object_mut() {
            a.remove("additionalProperties");
        }
        // the limits the tools set keep an agent's answers small: here there are none
        for limit in ["limit", "max_failures"] {
            if let Some(l) = arguments["properties"].get_mut(limit) {
                *l = json!({"type": "integer", "minimum": 0, "description": "At most this many in the reply"});
            }
        }
        if name == "convert" {
            about = format!("Without `output` the reply is the file, in `format`; with it: {about}");
            arguments["required"] = json!(["model"]);
        }
        if matches!(name, "clash" | "group") {
            // each clash test has its own; groups all come
            arguments["properties"].as_object_mut().map(|p| p.remove("limit"));
        }
        Operation { name: name.into(), title: text("title"), about, arguments }
    }

    /// The OpenAPI operation of `method`: its arguments in the query string or a JSON body.
    fn describe(&self, method: &str) -> Json {
        let args = &self.arguments;
        let mut op = json!({"tags": ["operations"], "operationId": format!("{method}_{}", self.name), "summary": self.title, "description": self.about});
        if method == "get" {
            let required: Vec<&str> = args["required"].as_array().into_iter().flatten().filter_map(Json::as_str).collect();
            let query = args["properties"].as_object().into_iter().flatten().map(|(name, schema)| parameter("query", name, required.contains(&name.as_str()), schema));
            op["parameters"] = query.collect();
        } else {
            op["requestBody"] = json_body(args);
        }
        let reply = match self.name.as_str() {
            "convert" => json!({"description": "The file, or the report of what was written", "content": {"application/octet-stream": {}, "application/json": {}}}),
            n if model_op(n).is_some_and(|o| o.is_stream()) => json!({"description": "One JSON record a line", "content": {"application/x-ndjson": {}}}),
            _ => json_reply(),
        };
        op["responses"] = responses(if self.name == "create" { 201 } else { 200 }, reply);
        op
    }
}

/// Arguments that are read but not in the document: `batch` is for the bindings, the options of
/// a conversion are described by `formats`, and `rule_ids` is an old name.
fn undocumented(op: &str) -> Vec<&'static str> {
    match op {
        "elements" | "entities" => vec!["batch"],
        "convert" => [ifcnext_convert::json::OPTION_KEYS, &["output", "max_bytes", "formats", "model", "dry_run"]].concat(),
        "validate" => vec!["rules_file", "rule_ids", "ids", "values", "format"],
        _ => Vec::new(),
    }
}

/// The arguments operation `op` takes; `None` when there is no such operation.
fn arguments_of(op: &str) -> Option<&'static [String]> {
    static ALL: LazyLock<HashMap<String, Vec<String>>> = LazyLock::new(|| {
        let names = |o: &Operation| o.arguments["properties"].as_object().into_iter().flatten().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        Operation::all().iter().map(|o| (o.name.clone(), names(o).into_iter().chain(undocumented(&o.name).iter().map(ToString::to_string)).collect())).collect()
    });
    ALL.get(op).map(Vec::as_slice)
}

/// Refuse names in the query string of operation `op` that it does not read: `offset`
/// on an operation without pages would give the first page again and again.
pub(super) fn check_arguments(op: &str, query: &Map<String, Json>) -> OpResult<()> {
    match (op, arguments_of(op)) {
        ("models" | "version", _) => check_query(&format!("/api/v1/{op}"), query),
        (_, Some(known)) => only_known(op, query, known.iter().map(String::as_str)),
        // the operation itself is refused
        (_, None) => Ok(()),
    }
}

/// The same for the endpoint `GET path`.
pub(super) fn check_query(path: &str, query: &Map<String, Json>) -> OpResult<()> {
    let endpoint = ENDPOINTS.iter().find(|e| e.path == path && e.method == "GET");
    endpoint.map_or(Ok(()), |e| only_known(path, query, e.query.iter().map(|f| f.name)))
}

fn only_known<'a>(place: &str, query: &Map<String, Json>, known: impl Iterator<Item = &'a str> + Clone) -> OpResult<()> {
    // `_=123` is how pages keep a proxy from answering
    let Some(name) = query.keys().find(|k| !k.starts_with('_') && !known.clone().any(|n| n == *k)) else { return Ok(()) };
    let like = did_you_mean(&similar(&name.to_ascii_uppercase(), known.clone()));
    let all: Vec<&str> = known.collect();
    let takes = if all.is_empty() { "nothing".into() } else { all.join(", ") };
    Err(OpError::new(ErrorCode::BadRequest, format!("{place} has no argument {name:?}.{like} It takes {takes}")))
}

/// Whether `op` writes, or takes what only a JSON body can hold: no GET.
pub(super) fn needs_post(op: &str) -> bool {
    matches!(op, "create" | "edit" | "clash")
}

fn methods_of(op: &str) -> &'static [&'static str] {
    if needs_post(op) {
        &["post"]
    } else {
        &["get", "post"]
    }
}

fn parameter(place: &str, name: &str, required: bool, schema: &Json) -> Json {
    json!({"in": place, "name": name, "required": required, "schema": schema, "description": schema["description"].as_str().unwrap_or_default()})
}

fn json_body(schema: &Json) -> Json {
    json!({"required": true, "content": {"application/json": {"schema": schema}}})
}

fn json_reply() -> Json {
    json!({"description": "OK", "content": {"application/json": {}}})
}

fn responses(status: u16, reply: Json) -> Json {
    let mut r = json!({"default": {"$ref": "#/components/responses/Error"}});
    r[status.to_string()] = reply;
    r
}

impl Endpoint {
    fn describe(&self) -> Json {
        let names: Vec<&str> = self.path.split('/').skip(1).filter(|s| !matches!(*s, "api" | "v1")).map(|s| s.trim_matches(['{', '}'])).collect();
        let tag = match names[0] {
            group @ ("auth" | "projects" | "models" | "files") => group,
            _ => "server",
        };
        let in_path = self.path.split('/').filter_map(|s| s.strip_prefix('{')?.strip_suffix('}')).map(|name| parameter("path", name, true, &path_schema(name)));
        let in_query = self.query.iter().map(|f| parameter("query", f.name, f.required, &f.schema()));
        let mut op = json!({
            "tags": [tag],
            "operationId": format!("{}_{}", self.method.to_ascii_lowercase(), names.join("_").replace(['-', '.'], "_")),
            "summary": self.about,
            "parameters": in_path.chain(in_query).collect::<Json>(),
        });
        match self.body {
            Body::Nothing => {}
            Body::Json(fields) => op["requestBody"] = json_body(&object(fields)),
            Body::Ifc => op["requestBody"] = json!({"required": true, "description": "The IFC file, plain or gzip", "content": {"application/octet-stream": {"schema": {"type": "string", "format": "binary"}}}}),
        }
        op["responses"] = match self.reply {
            Reply::Json(status) => responses(status, json_reply()),
            Reply::File => responses(200, json!({"description": "The file", "content": {"application/octet-stream": {}}})),
        };
        if self.open {
            op["security"] = json!([]);
        }
        op
    }
}

fn path_schema(name: &str) -> Json {
    let about = match name {
        "model" => "Path of the model in the project, ending in .ifc",
        "file" => "Path of the file, or the id of one version",
        "project" => "Project id",
        "op" => return json!({"type": "string", "description": "Any operation on one model", "enum": MODEL_OPS.iter().map(|o| o.name).chain(["edit"]).collect::<Vec<_>>()}),
        _ => "",
    };
    json!({"type": "string", "description": about})
}

/// The endpoints this server has.
fn endpoints(cfg: &Config) -> impl Iterator<Item = &'static Endpoint> + '_ {
    ENDPOINTS.iter().filter(|e| cfg.settings.mcp || e.path != MCP)
}

/// The OpenAPI 3.1 document.
pub(super) fn document(cfg: &Config) -> Json {
    let mut paths = json!({});
    for e in endpoints(cfg) {
        paths[e.path][e.method.to_ascii_lowercase()] = e.describe();
    }
    for op in Operation::all() {
        for method in methods_of(&op.name) {
            paths[format!("/api/v1/{}", op.name)][*method] = op.describe(method);
        }
    }
    for method in ["get", "post"] {
        let about = if method == "get" { "Run an operation on a model" } else { "Run an operation on a model, with a JSON body" };
        let mut e = Endpoint { method, ..get(MODEL_OP, about, &[VERSION]) }.describe();
        e["description"] = json!("The operations of /api/v1/{op}, with the same arguments but `model`, which the URL names");
        if method == "post" {
            e["requestBody"] = json_body(&json!({"type": "object"}));
        } else {
            let args = json!({"type": "object", "description": "The other arguments", "additionalProperties": {"type": "string"}});
            e["parameters"].as_array_mut().expect("array").push(parameter("query", "arguments", false, &args));
        }
        paths[MODEL_OP][method] = e;
    }
    let tags = ["projects", "models", "files", "operations", "auth", "server"].map(|name| json!({"name": name}));
    let error = json!({"type": "object", "required": ["error"], "properties": {"error": {"type": "object", "required": ["code", "message"], "properties": {"code": {"type": "string"}, "message": {"type": "string"}}}}});
    json!({
        "openapi": "3.1.0",
        "info": {"title": "ifcnext", "version": env!("CARGO_PKG_VERSION"), "description": "Query, check, convert and edit IFC (BIM) models.", "license": {"name": env!("CARGO_PKG_LICENSE")}},
        "tags": tags,
        "paths": paths,
        // any one of them; without a token on the server, none is asked for
        "security": if cfg.auth_enabled() { json!([{"bearer": []}, {"api_key": []}]) } else { json!([]) },
        "components": {
            "securitySchemes": {
                "bearer": {"type": "http", "scheme": "bearer", "description": "The server's token, an access token or an API key"},
                "api_key": {"type": "apiKey", "in": "header", "name": "X-API-Key"},
            },
            "schemas": {"Error": error},
            "responses": {"Error": {"description": "The error, with the HTTP status of its code", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Error"}}}}},
        },
    })
}

/// `GET|POST /api/v1/...` of everything, for `GET /health`.
pub(super) fn summary(cfg: &Config) -> Vec<String> {
    let mut lines: Vec<(String, &str)> = Vec::new();
    for e in endpoints(cfg) {
        match lines.last_mut().filter(|(_, path)| *path == e.path) {
            Some((methods, _)) => *methods = format!("{methods}|{}", e.method),
            None => lines.push((e.method.to_string(), e.path)),
        }
    }
    let ops = MODEL_OPS.iter().map(|o| o.name).chain(OTHER_OPS.iter().copied());
    let ops = ops.map(|op| format!("{} /api/v1/{op}", methods_of(op).join("|").to_uppercase()));
    lines.iter().map(|(methods, path)| format!("{methods} {path}")).chain([format!("GET|POST {MODEL_OP}")]).chain(ops).collect()
}

/// The page that shows the document (Swagger UI, from a CDN: its files are
/// pinned by their hashes, so nothing else can run on the server's origin).
pub(super) const PAGE: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>ifcnext API</title>
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5.36.0/swagger-ui.css" integrity="sha384-z/AtSaOHGn5MJ5auAHXUypohywlIWLBZo1jeGmhdpVIbCnFhxAH92cwdV41oyINc" crossorigin="anonymous">
</head>
<body>
<div id="api">This page needs JavaScript and the internet (Swagger UI comes from cdn.jsdelivr.net). The same as data: <a href="openapi.json">openapi.json</a></div>
<script src="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5.36.0/swagger-ui-bundle.js" integrity="sha384-fUpRgC19yPykTqzdrUbdAg8NTiu16NEKf9U12J+IJWCg8/1mEI8f2+PEIz60Wyd+" crossorigin="anonymous"></script>
<script>window.SwaggerUIBundle && SwaggerUIBundle({ url: "openapi.json", dom_id: "#api", docExpansion: "none" })</script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operation_is_described() {
        for op in Operation::all() {
            assert!(op.title != op.name, "{}: give it an MCP tool, or a row of OPERATIONS", op.name);
            assert_eq!(op.arguments["type"], "object", "{}", op.name);
        }
        for (name, ..) in OPERATIONS {
            assert!(model_op(name).is_some(), "{name} is no operation");
        }
    }
}
