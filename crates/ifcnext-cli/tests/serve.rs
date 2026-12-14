//! End-to-end: the real `ifcnext serve` (HTTP API + MCP over HTTP) and `ifcnext mcp` (stdio).
mod common;

use common::{Server, LOCAL};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ifcnext-core/tests/data")
}

fn start(extra: &[&str]) -> Server {
    common::launch(Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--root"]).arg(data_dir()).args(["--bind", LOCAL]).args(extra).env_remove("IFCNEXT_TOKEN"))
}

/// One HTTP/1.0 request; returns (status, headers, body). HTTP/1.0 keeps the
/// test client trivial: the server closes the connection after the body.
fn http(addr: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    let mut req = format!("{method} {path} HTTP/1.0\r\nContent-Length: {}\r\n", body.len());
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Host")) {
        req += &format!("Host: {addr}\r\n");
    }
    for (k, v) in headers.iter().filter(|(_, v)| !v.is_empty()) {
        req += &format!("{k}: {v}\r\n");
    }
    req += "\r\n";
    s.write_all(req.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let raw = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, head.to_string(), body.to_string())
}

const JSON: &[(&str, &str)] = &[("Content-Type", "application/json")];

fn get(addr: &str, path: &str) -> (u16, Value) {
    let (st, _, body) = http(addr, "GET", path, &[], b"");
    (st, serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}")))
}

#[test]
fn http_api() {
    let s = start(&[]);
    let a = &s.addr;
    assert_eq!(get(a, "/health").1["status"], "ok");

    let (st, v) = get(a, "/v1/models");
    assert_eq!(st, 200);
    let names: Vec<&str> = v["models"].as_array().unwrap().iter().map(|m| m["path"].as_str().unwrap()).collect();
    assert!(names.contains(&"wall_opening.ifc"), "{names:?}");

    let (st, v) = get(a, "/v1/info?model=wall_opening.ifc");
    assert_eq!((st, v["schema"].as_str(), v["entities"].as_u64()), (200, Some("IFC4"), Some(69)));
    assert_eq!(get(a, "/v1/count?model=wall_opening.ifc&types=IfcWall").1, json!({"count": 1}));
    // POST: arguments in a JSON body
    let (st, _, body) = http(a, "POST", "/v1/group", &[("Content-Type", "application/json")], br#"{"model":"wall_opening.ifc","types":["IfcWall","IfcSlab"],"by":["storey"]}"#);
    assert_eq!(st, 200);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["rows"], json!([{"count": 2, "keys": ["Level 1"], "sums": []}]));
    // a list given as one (comma-separated) string is the same list, not ignored
    let (st, _, body) = http(a, "POST", "/v1/count", JSON, br#"{"model":"wall_opening.ifc","types":"IfcWall"}"#);
    assert_eq!((st, serde_json::from_str::<Value>(&body).unwrap()), (200, json!({"count": 1})));
    let (st, _, body) = http(a, "POST", "/v1/group", JSON, br#"{"model":"wall_opening.ifc","types":"IfcWall, IfcSlab","by":"storey"}"#);
    assert_eq!((st, serde_json::from_str::<Value>(&body).unwrap()["rows"].clone()), (200, json!([{"count": 2, "keys": ["Level 1"], "sums": []}])));
    let (st, _, body) = http(a, "POST", "/v1/units", JSON, br#"{"model":"wall_opening.ifc","fields":["Qto_WallBaseQuantities.Length"]}"#);
    let u: Value = serde_json::from_str(&body).unwrap();
    assert_eq!((st, &u["project"]["LENGTHUNIT"], &u["fields"]), (200, &json!("mm"), &json!({"Qto_WallBaseQuantities.Length": "mm"})));
    let (st, _, body) = http(a, "POST", "/v1/count", JSON, br#"{"model":"wall_opening.ifc","types":5}"#);
    assert_eq!((st, serde_json::from_str::<Value>(&body).unwrap()["error"]["code"].clone()), (400, json!("bad_request")));

    // streams are NDJSON
    let (st, head, body) = http(a, "GET", "/v1/elements?model=wall_opening.ifc&types=IfcWall,IfcSlab&select=id,name,storey", &[], b"");
    assert_eq!(st, 200);
    assert!(head.to_ascii_lowercase().contains("content-type: application/x-ndjson"), "{head}");
    assert_eq!(body, "{\"id\":100,\"name\":\"Wall 'A'\",\"storey\":\"Level 1\"}\n{\"id\":300,\"name\":\"Slab\",\"storey\":\"Level 1\"}\n");
    let (_, _, body) = http(a, "GET", "/v1/elements?model=wall_opening.ifc&where=storey%3DLevel+1&where=name~wall&select=id", &[], b"");
    assert_eq!(body, "{\"id\":100}\n");

    // errors: JSON with a code and a matching status
    let (st, v) = get(a, "/v1/elements?model=wall_opening.ifc&where=bad+filter");
    assert_eq!((st, v["error"]["code"].as_str()), (400, Some("bad_request")));
    let (st, v) = get(a, "/v1/info?model=missing.ifc");
    assert_eq!((st, v["error"]["code"].as_str()), (404, Some("not_found")));
    let (st, v) = get(a, "/v1/info?model=../Cargo.toml");
    assert_eq!((st, v["error"]["code"].as_str()), (403, Some("forbidden")));
    let (st, v) = get(a, "/v1/frobnicate?model=wall_opening.ifc");
    assert_eq!((st, v["error"]["code"].as_str()), (404, Some("unknown_op")));
    let (st, v) = get(a, "/v1/info");
    assert_eq!((st, v["error"]["code"].as_str()), (400, Some("bad_request")));
    // uploads are off unless --allow-upload
    let (st, _, _) = http(a, "PUT", "/v1/files/new.ifc", &[], b"ISO-10303-21;");
    assert_eq!(st, 403);
}

#[test]
fn token_auth() {
    let s = start(&["--token", "s3cret"]);
    let a = &s.addr;
    assert_eq!(get(a, "/health").0, 200); // health stays open
    let (st, v) = get(a, "/v1/models");
    assert_eq!((st, v["error"]["code"].as_str()), (401, Some("unauthorized")));
    let (st, hdrs, _) = http(a, "GET", "/v1/models", &[("Authorization", "Bearer wrong")], b"");
    assert_eq!(st, 401);
    assert!(hdrs.to_ascii_lowercase().contains("www-authenticate: bearer realm=\"ifcnext\""), "{hdrs}");
    let (st, _, _) = http(a, "GET", "/v1/models", &[("Authorization", "Bearer s3cret")], b"");
    assert_eq!(st, 200);
    let (st, _, _) = http(a, "POST", "/mcp", &[], br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);
    assert_eq!(st, 401);
}

#[test]
fn refuses_public_bind_without_token() {
    let out = Command::new(env!("CARGO_BIN_EXE_ifcnext"))
        .args(["-f", "json", "serve", "--bind", "0.0.0.0:1"])
        .env_remove("IFCNEXT_TOKEN")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("without authentication"));
}

/// A non-local --bind is warned about (plain HTTP, no rate limits), and the
/// help says to put a reverse proxy in front.
#[test]
fn public_bind_recommends_a_reverse_proxy() {
    let missing = std::env::temp_dir().join(format!("ifcnext_no_such_root_{}", std::process::id()));
    let out = Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--bind", "0.0.0.0:1", "--token", "a-random-token-of-32-characters!", "--root"]).arg(&missing).output().unwrap();
    assert_eq!(out.status.code(), Some(2)); // the root does not exist: nothing is bound
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("warning: 0.0.0.0:1") && err.contains("reverse proxy"), "{err}");
    let local = Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--bind", "127.0.0.1:1", "--root"]).arg(&missing).output().unwrap();
    assert!(!String::from_utf8_lossy(&local.stderr).contains("reverse proxy"));
    let help = Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--help"]).output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(help.contains("reverse proxy") && help.contains("0 = no limit") && help.contains("[default: 1024]"), "{help}");
}

/// A root URL's query (a SAS token, a presigned signature) is not echoed in
/// a start-up error.
#[test]
fn root_errors_do_not_show_the_url_query() {
    let out = Command::new(env!("CARGO_BIN_EXE_ifcnext"))
        .args(["serve", "--bind", "127.0.0.1:1", "--root", "https://example.invalid/m?sig=SECRETSIGNATURE"])
        .env("AZURE_STORAGE_KEY", "not*base64")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.contains("https://example.invalid/m?...") && !err.contains("SECRET"), "{err}");
}

#[test]
fn uploads() {
    let dir = std::env::temp_dir().join(format!("ifcnext_upload_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let s = common::launch(Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--allow-upload", "--bind", LOCAL, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN"));
    let ifc = std::fs::read(data_dir().join("wall_opening.ifc")).unwrap();
    let (st, _, body) = http(&s.addr, "PUT", "/v1/files/projects/a.ifc", &[("Content-Type", "application/octet-stream")], &ifc);
    assert_eq!(st, 201, "{body}");
    assert_eq!(get(&s.addr, "/v1/count?model=projects/a.ifc&types=IfcWall").1, json!({"count": 1}));
    assert_eq!(http(&s.addr, "PUT", "/v1/files/../escape.ifc", &[("Content-Type", "application/octet-stream")], b"x").0, 403);
    assert_eq!(http(&s.addr, "PUT", "/v1/files/notes.txt", &[("Content-Type", "application/octet-stream")], b"x").0, 400);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

fn post(addr: &str, path: &str, body: Value) -> (u16, Value) {
    let (st, _, body) = http(addr, "POST", path, JSON, body.to_string().as_bytes());
    (st, serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}")))
}

// clash.ifc: Wall A and an identical copy, Beam 1 through both, Rail 1 3 cm away, a far column
const WALL: &str = "1imbKJ$rbU8vnC6J$fTCGl";
const BEAM: &str = "01GrTtnQ5V0f7ZzvXeFVBS";

#[test]
fn http_clash() {
    let s = start(&[]);
    let a = &s.addr;
    // one model: the model operation, named after its file (or "name")
    let (st, r) = post(a, "/v1/clash", json!({"model": "clash.ifc", "tests": [{"kind": "hard"}, {"kind": "clearance", "tolerance": 0.05}, {"kind": "duplicate"}]}));
    assert_eq!(st, 200, "{r}");
    assert_eq!((&r["units"], &r["models"], &r["elements"]), (&json!("m"), &json!(["clash"]), &json!(5)));
    let counts: Vec<&Value> = r["tests"].as_array().unwrap().iter().map(|t| &t["count"]).collect();
    assert_eq!(counts, [&json!(3), &json!(5), &json!(1)]);
    let c = &r["tests"][0]["clashes"][1];
    assert_eq!((&c["a"]["guid"], &c["b"]["guid"], &c["distance"]), (&json!(WALL), &json!(BEAM), &json!(-0.2)));
    assert_eq!(c["key"], format!("{BEAM}|{WALL}"));
    let (_, r) = post(a, "/v1/clash", json!({"model": "clash.ifc", "name": "site", "tests": [{"kind": "hard", "limit": 1}]}));
    assert_eq!((&r["models"], &r["tests"][0]["count"], &r["tests"][0]["listed"]), (&json!(["site"]), &json!(3), &json!(1)));

    // several models, by path under the root (the same file twice, named)
    let tests = json!([{"kind": "hard", "a": {"models": ["arch"], "types": ["IfcWall"]}, "b": {"models": ["mep"], "types": ["IfcBeam"]}}]);
    let (st, r) = post(a, "/v1/clash", json!({"models": [{"path": "clash.ifc", "name": "arch"}, {"path": "clash.ifc", "name": "mep"}], "tests": tests}));
    assert_eq!(st, 200, "{r}");
    assert_eq!((&r["models"], &r["elements"], &r["tests"][0]["count"]), (&json!(["arch", "mep"]), &json!(3), &json!(2)));
    let c = &r["tests"][0]["clashes"][0];
    assert_eq!((&c["a"]["model"], &c["a"]["name"], &c["b"]["model"], &c["b"]["name"]), (&json!("arch"), &json!("Wall A"), &json!("mep"), &json!("Beam 1")));
    // two different files, named after them
    let (st, r) = post(a, "/v1/clash", json!({"models": ["clash.ifc", "wall_opening.ifc"], "tests": [{"kind": "duplicate"}]}));
    assert_eq!((st, &r["models"], &r["elements"]), (200, &json!(["clash", "wall_opening"]), &json!(7)));
    assert_eq!(r["tests"][0]["count"], 1);

    // errors
    let err = |body: Value| {
        let (st, r) = post(a, "/v1/clash", body);
        (st, r["error"]["code"].as_str().unwrap_or("").to_string(), r["error"]["message"].as_str().unwrap_or("").to_string())
    };
    let (st, code, msg) = err(json!({"model": "clash.ifc", "tests": [{"kind": "nope"}]}));
    assert_eq!((st, code.as_str()), (400, "bad_request"));
    assert!(msg.contains("unknown kind"), "{msg}");
    assert_eq!(err(json!({"model": "clash.ifc"})).0, 400);
    assert_eq!(err(json!({"tests": [{"kind": "hard"}]})).0, 400);
    let (st, _, msg) = err(json!({"models": ["clash.ifc", "clash.ifc"], "tests": [{"kind": "hard"}]}));
    assert_eq!(st, 400);
    assert!(msg.contains("two models are named"), "{msg}");
    let (st, _, msg) = err(json!({"model": "clash.ifc", "models": ["clash.ifc"], "tests": [{"kind": "hard"}]}));
    assert_eq!(st, 400);
    assert!(msg.contains("not both"), "{msg}");
    assert_eq!(err(json!({"models": [], "tests": [{"kind": "hard"}]})).0, 400);
    assert_eq!(err(json!({"models": ["clash.ifc", "missing.ifc"], "tests": [{"kind": "hard"}]})).1, "not_found");
    // nothing outside the root, neither as "model" nor in "models"
    assert_eq!(err(json!({"model": "../Cargo.toml", "tests": [{"kind": "hard"}]})).1, "forbidden");
    assert_eq!(err(json!({"models": ["clash.ifc", "../../Cargo.toml"], "tests": [{"kind": "hard"}]})).1, "forbidden");
    let outside = data_dir().join("clash.ifc").canonicalize().unwrap();
    assert_eq!(err(json!({"models": [outside.to_string_lossy()], "tests": [{"kind": "hard"}]})).0, 403);
    // tests go in a body: GET says so
    let (st, v) = get(a, "/v1/clash?model=clash.ifc");
    assert_eq!((st, v["error"]["code"].as_str()), (405, Some("method_not_allowed")));
    assert!(get(a, "/health").1["endpoints"].to_string().contains("POST /v1/clash"));
}

#[test]
fn mcp_clash() {
    let s = start(&[]);
    let a = &s.addr;
    let call = |id: u64, args: Value| rpc(a, json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": "ifc_clash", "arguments": args}}));
    let tools = rpc(a, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    let tool = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "ifc_clash").unwrap().clone();
    assert_eq!(tool["inputSchema"]["required"], json!(["tests"]));
    assert_eq!(tool["annotations"]["readOnlyHint"], true);

    let r = call(2, json!({"model": "clash.ifc", "tests": [{"kind": "hard"}]}));
    assert_eq!(r["result"]["isError"], false, "{r}");
    let v = &r["result"]["structuredContent"];
    assert_eq!((&v["models"], &v["tests"][0]["count"], &v["tests"][0]["listed"]), (&json!(["clash"]), &json!(3), &json!(3)));
    // a test without its own limit lists `limit` clashes (default 50); all are counted
    let v = &call(3, json!({"model": "clash.ifc", "limit": 2, "tests": [{"kind": "clearance", "tolerance": 0.05}, {"kind": "hard", "limit": 1}]}))["result"]["structuredContent"];
    assert_eq!((&v["tests"][0]["count"], &v["tests"][0]["listed"]), (&json!(5), &json!(2)));
    assert_eq!((&v["tests"][1]["count"], &v["tests"][1]["listed"]), (&json!(3), &json!(1)));
    assert_eq!(v["tests"][0]["clashes"].as_array().unwrap().len(), 2);
    // several models
    let v = &call(4, json!({"models": [{"path": "clash.ifc", "name": "arch"}, {"path": "clash.ifc", "name": "mep"}], "tests": [{"kind": "hard", "a": {"models": ["arch"], "types": ["IfcWall"]}, "b": {"models": ["mep"], "types": ["IfcBeam"]}}]}))["result"]["structuredContent"];
    assert_eq!((&v["models"], &v["tests"][0]["count"]), (&json!(["arch", "mep"]), &json!(2)));
    // errors are tool errors, and nothing outside the root opens
    for (id, args) in [(5, json!({"model": "clash.ifc", "tests": [{"kind": "nope"}]})), (6, json!({"models": ["../../Cargo.toml"], "tests": [{"kind": "hard"}]})), (7, json!({"model": "clash.ifc", "tests": []}))] {
        let r = call(id, args);
        assert_eq!(r["result"]["isError"], true, "{r}");
    }
}

fn rpc(addr: &str, msg: Value) -> Value {
    let (st, _, body) = http(addr, "POST", "/mcp", &[("Content-Type", "application/json")], msg.to_string().as_bytes());
    assert_eq!(st, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

#[test]
fn mcp_over_http() {
    let s = start(&[]);
    let a = &s.addr;
    let init = rpc(a, json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}}));
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], "ifcnext");
    // notifications get 202 and no body
    let (st, _, body) = http(a, "POST", "/mcp", JSON, br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    assert_eq!((st, body.as_str()), (202, ""));
    let tools = rpc(a, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["ifc_list_models", "ifc_info", "ifc_count", "ifc_group", "ifc_elements", "ifc_clash", "ifc_validate", "ifc_evaluate", "ifc_validate_check", "ifc_get"]);

    let r = rpc(a, json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "ifc_elements", "arguments": {"model": "wall_opening.ifc", "types": ["IfcWall", "IfcSlab"], "select": ["id", "name"], "limit": 1}}}));
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(r["result"]["structuredContent"], json!({"count": 1, "truncated": true, "records": [{"id": 100, "name": "Wall 'A'"}]}));
    let text: Value = serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text, r["result"]["structuredContent"]);

    let r = rpc(a, json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "ifc_count", "arguments": {"model": "wall_opening.ifc", "where": ["nonsense"]}}}));
    assert_eq!(r["result"]["isError"], true);
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("bad_request"));
    let r = rpc(a, json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "nope"}}));
    assert_eq!(r["error"]["code"], -32602);
    let r = rpc(a, json!({"jsonrpc": "2.0", "id": 6, "method": "nope"}));
    assert_eq!(r["error"]["code"], -32601);
}

#[test]
fn mcp_over_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ifcnext"))
        .args(["mcp", "--root"])
        .arg(data_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut ask = |msg: Value| -> Option<Value> {
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        msg.get("id")?; // notifications get no reply
        Some(serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap())
    };
    let init = ask(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}})).unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(ask(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
    let r = ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "ifc_group", "arguments": {"model": "wall_opening.ifc", "types": ["IfcWall", "IfcSlab"], "by": ["storey"]}}})).unwrap();
    assert_eq!(r["result"]["structuredContent"]["rows"], json!([{"count": 2, "keys": ["Level 1"], "sums": []}]));
    assert!(r["result"]["structuredContent"].get("warnings").is_none(), "{r}");
    // a storey filter: the count says how much of the data it could see
    let r = ask(json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "ifc_count", "arguments": {"model": "wall_opening.ifc", "where": ["storey=Level 1"]}}})).unwrap();
    assert_eq!(
        r["result"]["structuredContent"],
        json!({"count": 2, "spatial": {"fields": ["storey"], "candidates": 2, "unassigned": 0, "duplicate_storeys": [], "host_mismatch": 0, "host_mismatches": []}, "warnings": []})
    );
    let r = ask(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "ifc_info", "arguments": {"model": "../../Cargo.toml"}}})).unwrap();
    assert_eq!(r["result"]["isError"], true);
    drop(stdin); // EOF ends the server
    assert!(child.wait().unwrap().success());
}

fn tmp_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ifcnext_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn house_ops() -> Value {
    json!([
        {"op": "storey", "name": "Level 1", "elevation": 0},
        {"op": "wall", "name": "South", "start": [0, 0], "end": [6, 0], "thickness": 0.2, "height": 3, "external": true,
         "openings": [{"offset": 1, "width": 0.9, "height": 2.1}, {"offset": 3, "width": 1.5, "height": 1.2, "sill": 0.9}]},
        {"op": "wall", "name": "East", "start": [6, 0], "end": [6, 4], "thickness": 0.2, "height": 3},
        {"op": "slab", "rect": [0, 0, 6, 4], "thickness": 0.2},
        {"op": "space", "name": "101", "long_name": "Living", "rect": [0, 0, 6, 4], "height": 3},
        {"op": "box", "class": "IfcFurniture", "name": "Sofa", "min": [1, 2, 0], "max": [3, 3, 0.8]}
    ])
}

#[test]
fn mcp_creates_files() {
    let dir = tmp_root("mcp_create");
    let run = |extra: &[&str], msgs: Vec<Value>| -> Vec<Value> {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ifcnext"))
            .args(["mcp", "--root"])
            .arg(&dir)
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut out = vec![];
        for m in msgs {
            writeln!(stdin, "{m}").unwrap();
            stdin.flush().unwrap();
            out.push(serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap());
        }
        drop(stdin);
        assert!(child.wait().unwrap().success());
        out
    };
    let call = |id: u64, name: &str, args: Value| json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}});
    let r = run(
        &["--allow-write"],
        vec![
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            call(2, "ifc_create", json!({"path": "designs/house.ifc", "project": "House", "ops": house_ops()})),
            call(3, "ifc_count", json!({"model": "designs/house.ifc", "types": ["IfcWall"]})),
            call(4, "ifc_count", json!({"model": "designs/house.ifc", "types": ["IfcDoor", "IfcWindow"]})),
            call(5, "ifc_group", json!({"model": "designs/house.ifc", "types": ["IfcWall"], "by": ["Pset_WallCommon.IsExternal"], "sum": ["Qto_WallBaseQuantities.NetSideArea"]})),
            call(6, "ifc_create", json!({"path": "designs/house.ifc", "ops": house_ops()})),
            call(7, "ifc_create", json!({"path": "designs/house.ifc", "ops": house_ops(), "overwrite": true})),
            call(8, "ifc_create", json!({"path": "../escape.ifc", "ops": house_ops()})),
            call(9, "ifc_create", json!({"path": "bad.ifc", "ops": [{"op": "wall", "start": [0, 0]}]})),
        ],
    );
    let names: Vec<&str> = r[0]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"ifc_create"), "{names:?}");
    let c = &r[1]["result"];
    assert_eq!(c["isError"], false, "{c}");
    assert_eq!(c["structuredContent"]["model"], "designs/house.ifc");
    assert_eq!(c["structuredContent"]["summary"]["openings"], 2);
    assert_eq!(c["structuredContent"]["ops"], 6);
    assert_eq!(r[2]["result"]["structuredContent"]["count"], 2);
    assert_eq!(r[3]["result"]["structuredContent"]["count"], 2);
    let rows = &r[4]["result"]["structuredContent"]["rows"];
    let ext = rows.as_array().unwrap().iter().find(|x| x["keys"][0] == "true").unwrap();
    let net = ext["sums"][0].as_f64().unwrap();
    assert!((net - (18.0 - 0.9 * 2.1 - 1.5 * 1.2)).abs() < 1e-6, "{rows}");
    assert_eq!(r[5]["result"]["isError"], true, "no silent overwrite");
    assert!(r[5]["result"]["content"][0]["text"].as_str().unwrap().contains("exists"));
    assert_eq!(r[6]["result"]["isError"], false);
    assert_eq!(r[7]["result"]["isError"], true);
    assert!(!dir.parent().unwrap().join("escape.ifc").exists());
    let bad = r[8]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(bad.contains("ops[0] (wall)"), "{bad}");
    assert!(!dir.join("bad.ifc").exists(), "failed creates leave nothing behind");
    assert_eq!(std::fs::read_dir(dir.join("designs")).unwrap().count(), 1, "no temp files left");

    // without --allow-write (the default), and with the old --read-only (still
    // accepted, and stronger than --allow-write): the tools are not offered
    // and cannot be called
    let modes: [&[&str]; 3] = [&[], &["--read-only"], &["--allow-write", "--read-only"]];
    for extra in modes {
        let r = run(extra, vec![json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}), call(2, "ifc_create", json!({"path": "x.ifc", "ops": []})), call(3, "ifc_edit", json!({"model": "designs/house.ifc", "ops": []}))]);
        assert!(!r[0]["result"]["tools"].to_string().contains("ifc_create"), "{extra:?}");
        assert!(!r[0]["result"]["tools"].to_string().contains("ifc_edit"), "{extra:?}");
        assert_eq!(r[1]["error"]["code"], -32602, "{extra:?}");
        assert_eq!(r[2]["error"]["code"], -32602, "{extra:?}");
        assert!(!dir.join("x.ifc").exists());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_edits_files() {
    let dir = tmp_root("mcp_edit");
    let mut child = Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["mcp", "--allow-write", "--root"]).arg(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut n = 0;
    let mut call = |name: &str, args: Value| -> Value {
        n += 1;
        writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": n, "method": "tools/call", "params": {"name": name, "arguments": args}})).unwrap();
        stdin.flush().unwrap();
        let r: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        r["result"].clone()
    };
    assert_eq!(call("ifc_create", json!({"path": "house.ifc", "ops": house_ops()}))["isError"], false);
    // the model is now open (cached, memory-mapped) in the server
    assert_eq!(call("ifc_count", json!({"model": "house.ifc", "types": ["IfcWall"]}))["structuredContent"]["count"], 2);
    let recs = call("ifc_elements", json!({"model": "house.ifc", "types": ["IfcWall"], "where": ["name=South"], "select": ["id", "guid"]}));
    let south = recs["structuredContent"]["records"][0]["id"].as_u64().unwrap();
    let east_guid = call("ifc_elements", json!({"model": "house.ifc", "where": ["name=East"], "select": ["guid"]}))["structuredContent"]["records"][0]["guid"].clone();
    // edit in place, replacing the cached file
    let r = call("ifc_edit", json!({"model": "house.ifc", "ops": [
        {"op": "set_property", "element": east_guid, "pset": "Pset_WallCommon", "name": "FireRating", "value": "REI90"},
        {"op": "set_attribute", "id": east_guid, "attribute": "Name", "value": "East wall"},
        {"op": "delete_element", "ids": [south]},
        {"op": "wall", "storey": "Level 1", "name": "North", "start": [0, 4], "end": [6, 4], "thickness": 0.2, "height": 3},
    ]}));
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["structuredContent"]["model"], "house.ifc");
    assert_eq!(r["structuredContent"]["results"][2]["deleted"].as_array().unwrap().len(), 5, "wall, 2 openings, door, window");
    assert_eq!(call("ifc_count", json!({"model": "house.ifc", "types": ["IfcDoor", "IfcWindow"]}))["structuredContent"]["count"], 0);
    let east = call("ifc_elements", json!({"model": "house.ifc", "where": ["Pset_WallCommon.FireRating=REI90"], "select": ["name", "storey"]}));
    assert_eq!(east["structuredContent"]["records"], json!([{"name": "East wall", "storey": "Level 1"}]));
    assert_eq!(call("ifc_count", json!({"model": "house.ifc", "types": ["IfcWall"], "where": ["storey=Level 1"]}))["structuredContent"]["count"], 2);
    // to another file; existing outputs need overwrite; failures write nothing
    let r = call("ifc_edit", json!({"model": "house.ifc", "output": "v2/house.ifc", "ops": [{"op": "delete_element", "ids": [east_guid]}]}));
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(call("ifc_count", json!({"model": "v2/house.ifc", "types": ["IfcWall"]}))["structuredContent"]["count"], 1);
    assert_eq!(call("ifc_count", json!({"model": "house.ifc", "types": ["IfcWall"]}))["structuredContent"]["count"], 2);
    let r = call("ifc_edit", json!({"model": "house.ifc", "output": "v2/house.ifc", "ops": []}));
    assert!(r["content"][0]["text"].as_str().unwrap().contains("exists"), "{r}");
    let before = std::fs::read(dir.join("house.ifc")).unwrap();
    let r = call("ifc_edit", json!({"model": "house.ifc", "ops": [{"op": "set_attribute", "id": east_guid, "attribute": "Name", "value": "x"}, {"op": "delete_element", "ids": [999999]}]}));
    assert!(r["content"][0]["text"].as_str().unwrap().contains("ops[1] (delete_element)"), "{r}");
    assert_eq!(std::fs::read(dir.join("house.ifc")).unwrap(), before);
    let r = call("ifc_edit", json!({"model": "../x.ifc", "ops": []}));
    assert_eq!(r["isError"], true);
    drop(stdin);
    assert!(child.wait().unwrap().success());
    let names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.ends_with(".tmp")), "{names:?}");
    // read-only servers do not offer it
    let mut ro = Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["mcp", "--read-only", "--root"]).arg(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut stdin = ro.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).unwrap();
    drop(stdin);
    let mut l = String::new();
    BufReader::new(ro.stdout.take().unwrap()).read_line(&mut l).unwrap();
    assert!(!l.contains("ifc_edit"));
    assert!(ro.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_create_needs_allow_write() {
    let dir = tmp_root("http_create");
    let serve = |extra: &[&str]| common::launch(Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--bind", LOCAL, "--root"]).arg(&dir).args(extra).env_remove("IFCNEXT_TOKEN"));
    let body = json!({"path": "a.ifc", "units": "m", "ops": house_ops()}).to_string();
    let s = serve(&[]);
    let (st, _, b) = http(&s.addr, "POST", "/v1/create", JSON, body.as_bytes());
    assert_eq!(st, 403, "{b}");
    let tools = rpc(&s.addr, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    assert!(!tools.to_string().contains("ifc_create"), "read-only server must not offer ifc_create");
    drop(s);
    let s = serve(&["--allow-write"]);
    let (st, _, b) = http(&s.addr, "POST", "/v1/create", JSON, body.as_bytes());
    assert_eq!(st, 201, "{b}");
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(v["summary"]["elements"], 6, "{v}");
    assert_eq!(v["results"].as_array().unwrap().len(), 6);
    assert_eq!(get(&s.addr, "/v1/count?model=a.ifc&types=IfcWindow").1, json!({"count": 1}));
    // an existing file is kept, and the error names it without the server's absolute path
    let (st, _, b) = http(&s.addr, "POST", "/v1/create", JSON, body.as_bytes());
    assert_eq!(st, 409, "{b}");
    let e: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(e["error"]["code"], "exists", "{b}");
    let msg = e["error"]["message"].as_str().unwrap();
    assert!(msg.starts_with("a.ifc exists"), "{msg}");
    let root = std::fs::canonicalize(&dir).unwrap();
    let root = root.to_string_lossy();
    assert!(!msg.contains(root.trim_start_matches(r"\\?\")), "{msg}");
    let edit = json!({"model": "a.ifc", "output": "b.ifc", "ops": [{"op": "set_attribute", "id": v["results"][1]["id"], "attribute": "Name", "value": "Edited"}]}).to_string();
    let (st, _, b) = http(&s.addr, "POST", "/v1/edit", JSON, edit.as_bytes());
    assert_eq!(st, 200, "{b}");
    assert_eq!(get(&s.addr, "/v1/count?model=b.ifc&types=IfcWall&where=name%3DEdited").1, json!({"count": 1}));
    drop(s);
    let s = serve(&[]);
    let (st, _, b) = http(&s.addr, "POST", "/v1/edit", JSON, edit.as_bytes());
    assert_eq!(st, 403, "{b}");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A web page must not be able to drive a local server (CSRF, DNS rebinding).
#[test]
fn browsers_cannot_drive_a_local_server() {
    let dir = tmp_root("http_csrf");
    let s = common::launch(
        Command::new(env!("CARGO_BIN_EXE_ifcnext"))
            .args(["serve", "--allow-write", "--allow-upload", "--cors", "https://app.example.com", "--bind", LOCAL, "--root"])
            .arg(&dir)
            .env_remove("IFCNEXT_TOKEN"),
    );
    let a = &s.addr;
    let port = a.rsplit_once(':').unwrap().1;
    let body = json!({"path": "evil.ifc", "ops": house_ops()}).to_string();
    let ping = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    // DNS rebinding: the page's host name resolves to 127.0.0.1, but the Host header gives it away
    for host in [format!("evil.example:{port}"), "localhost:1".to_string(), format!("127.0.0.1.evil.example:{port}")] {
        let (st, _, b) = http(a, "GET", "/v1/models", &[("Host", &host)], b"");
        assert_eq!(st, 403, "{host}: {b}");
        assert_eq!(http(a, "POST", "/v1/create", &[("Host", &host), JSON[0]], body.as_bytes()).0, 403, "{host}");
    }
    for host in [format!("localhost:{port}"), format!("127.0.0.1:{port}"), format!("[::1]:{port}"), format!("LOCALHOST:{port}"), String::new()] {
        assert_eq!(http(a, "GET", "/v1/models", &[("Host", &host)], b"").0, 200, "{host:?}");
    }
    // another site's page (form or fetch): its Origin is refused, whatever the content type
    for origin in ["https://evil.example", "null", "http://localhost:1"] {
        for ct in ["application/x-www-form-urlencoded", "text/plain", "application/json"] {
            let (st, head, _) = http(a, "POST", "/v1/create", &[("Origin", origin), ("Content-Type", ct)], body.as_bytes());
            assert_eq!(st, 403, "{origin} {ct}");
            assert!(!head.to_ascii_lowercase().contains("access-control-allow-origin"), "{head}");
        }
        assert_eq!(http(a, "GET", "/v1/models", &[("Origin", origin)], b"").0, 403, "{origin}");
        assert_eq!(http(a, "POST", "/mcp", &[("Origin", origin), JSON[0]], ping).0, 403);
        assert_eq!(http(a, "PUT", "/v1/files/evil.ifc", &[("Origin", origin), ("Content-Type", "application/octet-stream")], b"x").0, 403);
    }
    // a form without an Origin header still cannot send a body a form can make
    for ct in ["application/x-www-form-urlencoded", "multipart/form-data; boundary=x", "text/plain", ""] {
        let (st, _, b) = http(a, "POST", "/v1/create", &[("Content-Type", ct)], body.as_bytes());
        assert_eq!(st, 415, "{ct:?}: {b}");
        assert_eq!(http(a, "POST", "/mcp", &[("Content-Type", ct)], ping).0, 415);
        assert_eq!(http(a, "PUT", "/v1/files/evil.ifc", &[("Content-Type", ct)], b"x").0, 415);
    }
    // writes never go through GET (an <img src> or a link)
    assert_eq!(http(a, "GET", "/v1/create?path=evil.ifc&ops=x", &[], b"").0, 405);
    assert_eq!(http(a, "GET", "/v1/edit?model=evil.ifc&ops=x", &[], b"").0, 405);
    assert!(!dir.join("evil.ifc").exists());
    // the server's own pages and the --cors app may call it; CORS names only that app
    let own = format!("http://localhost:{port}");
    let (st, head, b) = http(a, "POST", "/v1/create", &[("Origin", &own), JSON[0]], body.as_bytes());
    assert_eq!(st, 201, "{b}");
    assert!(!head.contains("Access-Control-Allow-Origin"), "{head}");
    let (st, head, _) = http(a, "GET", "/v1/models", &[("Origin", "https://app.example.com")], b"");
    assert_eq!(st, 200);
    assert!(head.contains("Access-Control-Allow-Origin: https://app.example.com"), "{head}");
    let (st, head, _) = http(a, "OPTIONS", "/v1/create", &[("Origin", "https://app.example.com"), ("Access-Control-Request-Method", "POST")], b"");
    assert_eq!(st, 204);
    assert!(head.contains("Access-Control-Allow-Origin: https://app.example.com") && head.contains("Access-Control-Allow-Methods"), "{head}");
    let (st, head, _) = http(a, "OPTIONS", "/v1/create", &[("Origin", "https://evil.example"), ("Access-Control-Request-Method", "POST")], b"");
    assert_eq!(st, 403);
    assert!(!head.contains("Access-Control-Allow-Origin"), "{head}");
    drop(s);
    // `--cors *` without a token would open the server to every page
    let out = Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--cors", "*", "--bind", LOCAL, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--cors"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `serve -v` logs one line per request: method, path without the query
/// string, status, time, bytes; never a header or the token.
#[test]
fn requests_are_logged_without_queries_or_tokens() {
    let log = std::env::temp_dir().join(format!("ifcnext-serve-{}.log", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let s = common::launch(
        Command::new(env!("CARGO_BIN_EXE_ifcnext"))
            .args(["-v", "serve", "--root"])
            .arg(data_dir())
            .args(["--bind", LOCAL, "--token", "tok-SECRET-123", "--log-file"])
            .arg(&log)
            .env_remove("IFCNEXT_LOG"),
    );
    let auth = [("Authorization", "Bearer tok-SECRET-123")];
    let (st, _, _) = http(&s.addr, "GET", "/v1/count?model=wall_opening.ifc&where=name%3DQUERYSECRET", &auth, b"");
    assert_eq!(st, 200);
    let (st, _, _) = http(&s.addr, "GET", "/v1/info?model=missing.ifc", &auth, b"");
    assert_eq!(st, 404);
    let (st, _, body) = http(&s.addr, "GET", "/v1/elements?model=wall_opening.ifc&limit=2", &auth, b"");
    assert_eq!(st, 200);
    let (st, _, _) = http(&s.addr, "GET", "/v1/models", &[("Authorization", "Bearer wrong-token")], b"");
    assert_eq!(st, 401);
    // the lines are written as the requests end
    let t = Instant::now();
    let text = loop {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains("GET /v1/models 401") || t.elapsed() > Duration::from_secs(10) {
            break text;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(text.contains(" INFO  ifcnext::http GET /v1/count 200 "), "{text}");
    assert!(text.contains("GET /v1/info 404 "), "{text}");
    assert!(text.contains("GET /v1/elements 200 ") && text.contains(&format!(" {} bytes", body.len())), "{text}");
    assert!(text.contains(" WARN  ifcnext::op [info] info failed: not_found: "), "{text}");
    for secret in ["QUERYSECRET", "tok-SECRET-123", "wrong-token", "model=", "Authorization"] {
        assert!(!text.contains(secret), "{secret} in the log: {text}");
    }
    drop(s);
    let _ = std::fs::remove_file(&log);
}

/// A token good enough for a non-local --bind.
const STRONG: &str = "0123456789abcdef0123456789abcdef";

/// Send `req` on a new connection and read until the server closes it (at
/// most 10 s); `None` when the server never closed it.
fn raw(addr: &str, req: &[u8]) -> Option<String> {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    // the server may answer (and close) before all of a refused request is sent
    let _ = s.write_all(req);
    read_to_close(&mut s)
}

fn read_to_close(s: &mut TcpStream) -> Option<String> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match s.read(&mut buf) {
            Ok(0) => return Some(String::from_utf8_lossy(&out).into_owned()),
            Ok(n) => out.extend_from_slice(&buf[..n]),
            // a reset after the reply also ends it
            Err(e) if matches!(e.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted) => return Some(String::from_utf8_lossy(&out).into_owned()),
            Err(_) => return None,
        }
    }
}

fn status_of(reply: &str) -> u16 {
    reply.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
}

fn health_ok(addr: &str) {
    let (st, v) = get(addr, "/health");
    assert_eq!((st, v["status"].as_str()), (200, Some("ok")));
}

/// C1: a `Content-Length` of 100 TB on a request whose body is never read
/// (401, /health, 404, a refused upload) used to make the server allocate
/// that much and abort. The body is now skipped with a fixed buffer, or the
/// connection is closed; the server keeps answering.
#[test]
fn huge_content_length_does_not_kill_the_server() {
    let s = start(&["--token", STRONG]);
    let a = &s.addr;
    let auth = format!("Authorization: Bearer {STRONG}\r\n");
    for (method, path, extra) in [("GET", "/v1/models", ""), ("POST", "/health", ""), ("GET", "/nope", auth.as_str()), ("PUT", "/v1/files/x.ifc", auth.as_str()), ("POST", "/v1/count", auth.as_str())] {
        let req = format!("{method} {path} HTTP/1.1\r\nHost: {a}\r\n{extra}Content-Type: application/json\r\nContent-Length: 100000000000000\r\n\r\n{{\"a\":");
        let reply = raw(a, req.as_bytes()).unwrap_or_else(|| panic!("{method} {path}: the connection was not closed"));
        assert!(matches!(status_of(&reply), 200 | 401 | 403 | 404 | 400 | 413), "{method} {path}: {reply}");
        assert!(reply.to_ascii_lowercase().contains("connection: close"), "{method} {path}: {reply}");
        health_ok(a);
    }
    // a small unread body is skipped and the connection serves the next request
    let req = format!("POST /health HTTP/1.1\r\nHost: {a}\r\nContent-Length: 5\r\n\r\nhelloGET /health HTTP/1.1\r\nHost: {a}\r\nConnection: close\r\n\r\n");
    let reply = raw(a, req.as_bytes()).unwrap();
    assert_eq!(reply.matches("HTTP/1.1 200 OK").count(), 2, "{reply}");
}

/// H1: request heads are bounded (8 KiB a line, 100 headers) before the
/// token is checked; a huge header no longer grows the server's memory.
#[test]
fn request_heads_are_bounded() {
    let s = start(&["--token", STRONG]);
    let a = &s.addr;
    // one 16 MiB header line: refused after 8 KiB
    let mut big = format!("GET /v1/models HTTP/1.1\r\nHost: {a}\r\nX-Big: ").into_bytes();
    big.resize(big.len() + (16 << 20), b'a');
    let reply = raw(a, &big).expect("closed");
    assert_eq!(status_of(&reply), 431, "{reply}");
    let long_url = format!("GET /{} HTTP/1.1\r\nHost: {a}\r\n\r\n", "a".repeat(9000));
    assert_eq!(status_of(&raw(a, long_url.as_bytes()).expect("closed")), 431);
    // 101 headers
    let many = format!("GET /health HTTP/1.1\r\nHost: {a}\r\n{}\r\n", (0..100).map(|i| format!("X-{i}: y\r\n")).collect::<String>());
    assert_eq!(status_of(&raw(a, many.as_bytes()).expect("closed")), 431);
    // 99 headers plus Host are fine
    let ok = format!("GET /health HTTP/1.1\r\nHost: {a}\r\nConnection: close\r\n{}\r\n", (0..98).map(|i| format!("X-{i}: y\r\n")).collect::<String>());
    assert_eq!(status_of(&raw(a, ok.as_bytes()).expect("closed")), 200);
    // malformed heads and framing that could smuggle a request
    for bad in [
        "GET /health HTTP/1.1\r\n folded: x\r\n\r\n".to_string(),
        format!("POST /health HTTP/1.1\r\nHost: {a}\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n"),
        format!("POST /health HTTP/1.1\r\nHost: {a}\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\n"),
        format!("POST /health HTTP/1.1\r\nHost: {a}\r\nContent-Length: -5\r\n\r\n"),
    ] {
        assert_eq!(status_of(&raw(a, bad.as_bytes()).expect("closed")), 400, "{bad:?}");
    }
    assert_eq!(status_of(&raw(a, b"GET / HTTP/2.0\r\n\r\n").expect("closed")), 505);
    health_ok(a);
}

/// M1: past --max-connections new connections get a 503 at once, even while
/// a refused client sends (or stalls in) a large body: the accept loop never
/// reads from or writes to a client.
#[test]
fn busy_server_answers_503_without_stalling() {
    let s = start(&["--max-connections", "2"]);
    let a = &s.addr;
    // two connections that stall in their request heads take both slots
    let mut stalled: Vec<TcpStream> = (0..2)
        .map(|_| {
            let mut c = TcpStream::connect(a).unwrap();
            c.write_all(b"GET /health HTTP/1.1\r\n").unwrap();
            c
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    // a refused client announcing a huge body and sending it slowly
    let mut slow = TcpStream::connect(a).unwrap();
    slow.write_all(format!("POST /v1/count HTTP/1.1\r\nHost: {a}\r\nContent-Type: application/json\r\nContent-Length: 100000000000\r\n\r\n").as_bytes()).unwrap();
    for _ in 0..3 {
        let t = Instant::now();
        let reply = raw(a, format!("GET /health HTTP/1.1\r\nHost: {a}\r\n\r\n").as_bytes()).expect("closed");
        assert_eq!(status_of(&reply), 503, "{reply}");
        assert!(reply.contains("\"busy\"") && reply.contains("Retry-After"), "{reply}");
        assert!(t.elapsed() < Duration::from_secs(3), "the 503 took {:?}", t.elapsed());
    }
    // the stalled connections finish their requests and are answered
    for c in &mut stalled {
        c.write_all(format!("Host: {a}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        assert_eq!(status_of(&read_to_close(c).unwrap()), 200);
    }
    drop((stalled, slow));
    // and the slots free up
    let t = Instant::now();
    loop {
        let reply = raw(a, format!("GET /health HTTP/1.1\r\nHost: {a}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap_or_default();
        if status_of(&reply) == 200 {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(10), "{reply}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// HTTP/1.1 as clients use it: keep-alive with pipelining, chunked request
/// bodies, `Expect: 100-continue` and chunked (streamed) replies.
#[test]
fn http11_keep_alive_chunked_and_continue() {
    let dir = tmp_root("http11");
    let s = common::launch(Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--allow-upload", "--bind", LOCAL, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN"));
    let a = &s.addr;
    // a chunked upload that waits for 100 Continue
    let ifc = std::fs::read(data_dir().join("wall_opening.ifc")).unwrap();
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    c.write_all(format!("PUT /v1/files/up.ifc HTTP/1.1\r\nHost: {a}\r\nContent-Type: application/octet-stream\r\nTransfer-Encoding: chunked\r\nExpect: 100-continue\r\n\r\n").as_bytes()).unwrap();
    let mut first = [0u8; 25];
    c.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"HTTP/1.1 100 Continue\r\n\r\n");
    for part in ifc.chunks(1000) {
        c.write_all(format!("{:x}\r\n", part.len()).as_bytes()).unwrap();
        c.write_all(part).unwrap();
        c.write_all(b"\r\n").unwrap();
    }
    c.write_all(b"0\r\n\r\n").unwrap();
    // then, on the same connection, two pipelined requests: a streamed reply and a last one
    c.write_all(format!("GET /v1/elements?model=up.ifc&types=IfcWall&select=id HTTP/1.1\r\nHost: {a}\r\n\r\nGET /v1/count?model=up.ifc&types=IfcWall HTTP/1.1\r\nHost: {a}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let rest = read_to_close(&mut c).unwrap();
    let replies: Vec<&str> = rest.split("HTTP/1.1 ").filter(|r| !r.is_empty()).collect();
    assert_eq!(replies.len(), 3, "{rest}");
    assert!(replies[0].starts_with("201 "), "{rest}");
    assert!(replies[1].starts_with("200 ") && replies[1].contains("Transfer-Encoding: chunked") && replies[1].contains("{\"id\":100}\n") && replies[1].ends_with("0\r\n\r\n"), "{rest}");
    assert!(replies[2].starts_with("200 ") && replies[2].ends_with("{\"count\":1}"), "{rest}");
    // a broken chunked body is a 400 and closes the connection
    let bad = raw(a, format!("POST /v1/count HTTP/1.1\r\nHost: {a}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n").as_bytes()).unwrap();
    assert_eq!(status_of(&bad), 400, "{bad}");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// M2: a non-local --bind refuses placeholder and short tokens (a local one
/// keeps any token).
#[test]
fn public_bind_refuses_weak_tokens() {
    let missing = std::env::temp_dir().join(format!("ifcnext_no_such_root_weak_{}", std::process::id()));
    let serve = |bind: &str, token: &str, env: bool| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ifcnext"));
        c.args(["serve", "--bind", bind, "--root"]).arg(&missing).env_remove("IFCNEXT_TOKEN");
        if env {
            c.env("IFCNEXT_TOKEN", token);
        } else {
            c.args(["--token", token]);
        }
        let out = c.output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    for (token, why) in [("change-me", "placeholder"), ("CHANGEME", "placeholder"), ("secret", "placeholder"), ("password", "placeholder"), ("token", "placeholder"), ("s3cret-short", "shorter than 16")] {
        for env in [false, true] {
            let (code, err) = serve("0.0.0.0:1", token, env);
            assert_eq!(code, Some(2), "{token}: {err}");
            assert!(err.contains(why) && err.contains("openssl rand"), "{token}: {err}");
            assert!(!err.contains("--root"), "refused before the folder is opened: {err}");
        }
    }
    // a strong token passes the check (then the missing folder stops it)
    let (code, err) = serve("0.0.0.0:1", STRONG, true);
    assert_eq!(code, Some(2));
    assert!(err.contains("--root") && !err.contains("token"), "{err}");
    // on a loopback address any token is accepted
    let (_, err) = serve("127.0.0.1:1", "change-me", false);
    assert!(!err.contains("placeholder"), "{err}");
}

/// L11: edits change .ifc files only; a .ifc.gz is never rewritten in place.
#[test]
fn edits_need_a_plain_ifc_model() {
    use std::io::Write as _;
    let dir = tmp_root("edit_ext");
    let ifc = std::fs::read(data_dir().join("wall_opening.ifc")).unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&ifc).unwrap();
    let gz = gz.finish().unwrap();
    std::fs::write(dir.join("m.ifc.gz"), &gz).unwrap();
    std::fs::write(dir.join("notes.txt"), b"not a model").unwrap();
    std::fs::write(dir.join("m.ifc"), &ifc).unwrap();
    let s = common::launch(Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--allow-write", "--bind", LOCAL, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN"));
    let edit = |model: &str, output: Option<&str>| {
        let mut body = json!({"model": model, "ops": [{"op": "set_attribute", "id": 100, "attribute": "Name", "value": "x"}]});
        if let Some(o) = output {
            body["output"] = json!(o);
        }
        post(&s.addr, "/v1/edit", body)
    };
    for (model, output) in [("m.ifc.gz", None), ("m.ifc.gz", Some("out.ifc")), ("notes.txt", None), ("notes.txt", Some("out.ifc"))] {
        let (st, v) = edit(model, output);
        assert_eq!((st, v["error"]["code"].as_str()), (400, Some("bad_request")), "{model} {output:?}: {v}");
    }
    assert!(edit("m.ifc.gz", None).1["error"]["message"].as_str().unwrap().contains("read-only"));
    assert_eq!(std::fs::read(dir.join("m.ifc.gz")).unwrap(), gz, "the .gz is untouched");
    assert_eq!(std::fs::read(dir.join("notes.txt")).unwrap(), b"not a model");
    assert!(!dir.join("out.ifc").exists());
    assert_eq!(edit("m.ifc", None).0, 200);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_and_mcp_convert() {
    let dir = tmp_root("convert");
    std::fs::copy(data_dir().join("wall_opening.ifc"), dir.join("wall_opening.ifc")).unwrap();
    let serve = |extra: &[&str]| common::launch(Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--bind", LOCAL, "--root"]).arg(&dir).args(extra).env_remove("IFCNEXT_TOKEN"));
    let tool = |addr: &str, args: Value| rpc(addr, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "ifc_convert", "arguments": args}}));

    // read-only: downloads work, writes do not
    let s = serve(&[]);
    let (st, head, body) = http(&s.addr, "GET", "/v1/convert?model=wall_opening.ifc&format=csv&types=IfcWall&select=id,name", &[], b"");
    assert_eq!(st, 200, "{body}");
    let head = head.to_ascii_lowercase();
    assert!(head.contains("content-type: text/csv"), "{head}");
    assert!(head.contains("content-disposition: attachment; filename=\"wall_opening.csv\""), "{head}");
    assert_eq!(body, "id,name\r\n100,Wall 'A'\r\n");
    let (st, _, body) = http(&s.addr, "POST", "/v1/convert", JSON, json!({"model": "wall_opening.ifc", "format": "glb", "y_up": "false"}).to_string().as_bytes());
    assert_eq!(st, 200, "{body}");
    assert!(body.starts_with("glTF"));
    assert_eq!(get(&s.addr, "/v1/convert?model=wall_opening.ifc&format=obj").0, 400, "obj is two files: no download");
    assert_eq!(get(&s.addr, "/v1/convert?model=wall_opening.ifc").0, 400, "a download needs a format");
    assert_eq!(get(&s.addr, "/v1/convert?model=wall_opening.ifc&format=duckdb&duckdb=calc.exe").0, 403, "clients never choose a program");
    assert_eq!(get(&s.addr, "/v1/convert?model=../x.ifc&format=csv").0, 403);
    assert_eq!(post(&s.addr, "/v1/convert", json!({"model": "wall_opening.ifc", "output": "w.csv"})).0, 403);
    assert!(!dir.join("w.csv").exists());
    assert!(!rpc(&s.addr, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).to_string().contains("ifc_convert"));
    drop(s);

    let s = serve(&["--allow-write"]);
    let (st, v) = post(&s.addr, "/v1/convert", json!({"model": "wall_opening.ifc", "output": "out/w.sqlite"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["files"], json!(["out/w.sqlite"]));
    assert_eq!(v["model"], "wall_opening.ifc");
    assert_eq!(v["tables"].as_array().unwrap().len(), 4, "{v}");
    assert!(std::fs::read(dir.join("out/w.sqlite")).unwrap().starts_with(b"SQLite format 3\0"));
    let (st, e) = post(&s.addr, "/v1/convert", json!({"model": "wall_opening.ifc", "output": "out/w.sqlite"}));
    assert_eq!((st, e["error"]["code"].as_str()), (409, Some("exists")), "{e}");
    let msg = e["error"]["message"].as_str().unwrap();
    assert!(msg.starts_with("out/w.sqlite exists"), "{msg}");
    assert_eq!(post(&s.addr, "/v1/convert", json!({"model": "wall_opening.ifc", "output": "out/w.sqlite", "overwrite": true})).0, 200);
    assert_eq!(post(&s.addr, "/v1/convert", json!({"model": "wall_opening.ifc", "output": "../w.csv"})).0, 403);
    assert!(!dir.parent().unwrap().join("w.csv").exists());
    assert_eq!(post(&s.addr, "/v1/convert", json!({"model": "wall_opening.ifc", "output": "wall_opening.ifc", "format": "csv"})).0, 400, "never over a model");
    assert_eq!(get(&s.addr, "/v1/convert?model=wall_opening.ifc&output=w.csv").0, 405, "writes need POST");
    let (st, v) = post(&s.addr, "/v1/convert", json!({"model": "wall_opening.ifc", "output": "w.gltf"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["files"], json!(["w.gltf", "w.bin"]));
    assert_eq!(v["geometry"]["products"], 2);

    // MCP
    let r = tool(&s.addr, json!({"model": "wall_opening.ifc", "output": "exports/w.xlsx"}));
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(r["result"]["structuredContent"]["files"], json!(["exports/w.xlsx"]));
    assert!(dir.join("exports/w.xlsx").is_file());
    let r = tool(&s.addr, json!({"model": "wall_opening.ifc", "output": "w.xer"}));
    assert_eq!(r["result"]["isError"], true, "no tasks: {r}");
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("activities"), "{r}");
    assert!(!dir.join("w.xer").exists());
    let r = tool(&s.addr, json!({"model": "wall_opening.ifc", "output": "w.xer", "activities": "elements"}));
    assert_eq!(r["result"]["isError"], false, "{r}");
    let r = tool(&s.addr, json!({"model": "wall_opening.ifc", "format": "csv"}));
    assert_eq!(r["result"]["isError"], true, "the tool writes a file: {r}");
    let tools = rpc(&s.addr, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    assert!(tools.to_string().contains("ifc_convert"));
    drop(s);
    let names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.contains(".tmp") && !n.starts_with('.')), "no temp files left: {names:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_and_mcp_validate() {
    // a served folder of its own, with a rule set next to the model
    let root = tmp_root("validate");
    std::fs::copy(data_dir().join("wall_opening.ifc"), root.join("m.ifc")).unwrap();
    std::fs::create_dir_all(root.join("rules")).unwrap();
    std::fs::write(root.join("rules/walls.json"), r#"{"name": "walls", "rules": [{"id": "W1", "types": "IfcWall", "check": "[Tag] is not null", "message": "{[Name]} has no tag"}]}"#).unwrap();
    let s = common::launch(Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--root"]).arg(&root).args(["--bind", LOCAL]).env_remove("IFCNEXT_TOKEN"));
    let a = &s.addr;
    let (st, v) = post(a, "/v1/validate", json!({"model": "m.ifc", "rules": ["IfcWall: [Name] =~ '^Wall'"]}));
    assert_eq!((st, v["ok"].as_bool()), (200, Some(true)), "{v}");
    let (st, v) = post(a, "/v1/validate", json!({"model": "m.ifc", "rules_file": "rules/walls.json"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!((v["name"].as_str(), v["ok"].as_bool()), (Some("walls"), Some(false)));
    assert_eq!(v["rules"][0]["failures"][0]["message"], "Wall 'A' has no tag");
    // rules files stay inside the served folder; bad rules are a bad request
    let (st, v) = post(a, "/v1/validate", json!({"model": "m.ifc", "rules_file": "../../Cargo.toml"}));
    assert!(st == 403 || st == 404, "{st} {v}");
    let (st, v) = post(a, "/v1/validate", json!({"model": "m.ifc", "rules": ["IfcWall: [Name] =="]}));
    assert_eq!(st, 400, "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("bad rules"), "{v}");
    let (st, v) = post(a, "/v1/evaluate", json!({"model": "m.ifc", "formula": "upper([Name])", "types": ["IfcWall"]}));
    assert_eq!((st, &v["values"][0]["value"]), (200, &json!("WALL 'A'")), "{v}");
    let (st, v) = post(a, "/v1/validate_check", json!({"formula": "matches([Name], '(')"}));
    assert_eq!((st, v["ok"].as_bool()), (200, Some(false)), "{v}");

    let call = |id: u64, name: &str, args: Value| rpc(a, json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}}));
    let r = call(1, "ifc_validate", json!({"model": "m.ifc", "rules": ["IfcWall: false"], "max_failures": 0}));
    assert_eq!(r["result"]["isError"], false, "{r}");
    let rep = &r["result"]["structuredContent"];
    assert_eq!((rep["rules"][0]["failed"].as_u64(), rep["rules"][0]["failures"].as_array().map(Vec::len)), (Some(1), Some(0)));
    let r = call(2, "ifc_evaluate", json!({"model": "m.ifc", "formula": "count(elements('IfcWall'))"}));
    assert_eq!(r["result"]["structuredContent"]["values"][0]["value"], 1, "{r}");
    let r = call(3, "ifc_validate_check", json!({"formula": "lenn([Name])"}));
    assert!(r["result"]["structuredContent"]["problem"]["message"].as_str().unwrap().contains("did you mean"), "{r}");
    let r = call(4, "ifc_validate_check", json!({}));
    assert!(r["result"]["structuredContent"]["functions"].as_array().unwrap().len() > 100);
    let r = call(5, "ifc_validate", json!({"model": "m.ifc", "rules": "IfcWall: [Name] +"}));
    assert_eq!(r["result"]["isError"], true, "{r}");
}
