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
    let mut req = format!("{method} {path} HTTP/1.0\r\nHost: {addr}\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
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
    let (st, _, _) = http(a, "GET", "/v1/models", &[("Authorization", "Bearer wrong")], b"");
    assert_eq!(st, 401);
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
    let (st, _, body) = http(&s.addr, "PUT", "/v1/files/projects/a.ifc", &[], &ifc);
    assert_eq!(st, 201, "{body}");
    assert_eq!(get(&s.addr, "/v1/count?model=projects/a.ifc&types=IfcWall").1, json!({"count": 1}));
    assert_eq!(http(&s.addr, "PUT", "/v1/files/../escape.ifc", &[], b"x").0, 403);
    assert_eq!(http(&s.addr, "PUT", "/v1/files/notes.txt", &[], b"x").0, 400);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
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
    let (st, _, body) = http(a, "POST", "/mcp", &[], br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    assert_eq!((st, body.as_str()), (202, ""));
    let tools = rpc(a, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["ifc_list_models", "ifc_info", "ifc_count", "ifc_group", "ifc_elements", "ifc_get"]);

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
