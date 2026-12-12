//! End-to-end: the real `ifcnext serve` (HTTP API + MCP over HTTP) and `ifcnext mcp` (stdio).
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ifcnext/tests/data")
}

struct Server {
    child: Child,
    addr: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(extra: &[&str]) -> Server {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let addr = format!("127.0.0.1:{port}");
    let child = Command::new(env!("CARGO_BIN_EXE_ifcnext"))
        .args(["serve", "--root"])
        .arg(data_dir())
        .args(["--bind", &addr])
        .args(extra)
        .env_remove("IFCNEXT_TOKEN")
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let t = Instant::now();
    while TcpStream::connect(&addr).is_err() {
        assert!(t.elapsed() < Duration::from_secs(20), "server did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    Server { child, addr }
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

/// tiny_http has no header-size limit and no socket timeouts: a non-local
/// --bind is warned about, and the help says to put a reverse proxy in front.
#[test]
fn public_bind_recommends_a_reverse_proxy() {
    let missing = std::env::temp_dir().join(format!("ifcnext_no_such_root_{}", std::process::id()));
    let out = Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--bind", "0.0.0.0:1", "--token", "t", "--root"]).arg(&missing).output().unwrap();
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
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let addr = format!("127.0.0.1:{port}");
    let child = Command::new(env!("CARGO_BIN_EXE_ifcnext"))
        .args(["serve", "--allow-upload", "--bind", &addr, "--root"])
        .arg(&dir)
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let s = Server { child, addr };
    let t = Instant::now();
    while TcpStream::connect(&s.addr).is_err() {
        assert!(t.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(50));
    }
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
    assert_eq!(names, ["ifc_list_models", "ifc_info", "ifc_count", "ifc_group", "ifc_elements", "ifc_clash", "ifc_get"]);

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
        &[],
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

    // --read-only: the tool is not offered and cannot be called
    let r = run(&["--read-only"], vec![json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}), call(2, "ifc_create", json!({"path": "x.ifc", "ops": []}))]);
    assert!(!r[0]["result"]["tools"].to_string().contains("ifc_create"));
    assert_eq!(r[1]["error"]["code"], -32602);
    assert!(!dir.join("x.ifc").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_edits_files() {
    let dir = tmp_root("mcp_edit");
    let mut child = Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["mcp", "--root"]).arg(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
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
    let serve = |extra: &[&str]| {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let addr = format!("127.0.0.1:{port}");
        let child = Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--bind", &addr, "--root"]).arg(&dir).args(extra).stderr(Stdio::null()).spawn().unwrap();
        let s = Server { child, addr };
        let t = Instant::now();
        while TcpStream::connect(&s.addr).is_err() {
            assert!(t.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(50));
        }
        s
    };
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
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let addr = format!("127.0.0.1:{port}");
    let child = Command::new(env!("CARGO_BIN_EXE_ifcnext"))
        .args(["serve", "--allow-write", "--allow-upload", "--cors", "https://app.example.com", "--bind", &addr, "--root"])
        .arg(&dir)
        .env_remove("IFCNEXT_TOKEN")
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let s = Server { child, addr: addr.clone() };
    let t = Instant::now();
    while TcpStream::connect(&s.addr).is_err() {
        assert!(t.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(50));
    }
    let a = &s.addr;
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
    let out = Command::new(env!("CARGO_BIN_EXE_ifcnext")).args(["serve", "--cors", "*", "--bind", &addr, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--cors"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `serve -v` logs one line per request: method, path without the query
/// string, status, time, bytes; never a header or the token.
#[test]
fn requests_are_logged_without_queries_or_tokens() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let addr = format!("127.0.0.1:{port}");
    let log = std::env::temp_dir().join(format!("ifcnext-serve-{}.log", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let child = Command::new(env!("CARGO_BIN_EXE_ifcnext"))
        .args(["-v", "serve", "--root"])
        .arg(data_dir())
        .args(["--bind", &addr, "--token", "tok-SECRET-123", "--log-file"])
        .arg(&log)
        .env_remove("IFCNEXT_LOG")
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let s = Server { child, addr };
    let t = Instant::now();
    while TcpStream::connect(&s.addr).is_err() {
        assert!(t.elapsed() < Duration::from_secs(20), "server did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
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
