//! End-to-end: the real `ifcnext serve` (HTTP API + MCP over HTTP) and `ifcnext mcp` (stdio).
#[path = "common/client.rs"]
mod client;
mod common;

use client::{get, http, rpc, JSON};
use common::{Server, LOCAL};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ifcnext-core/tests/data")
}

fn start(extra: &[&str]) -> Server {
    common::launch(common::ifcnext().args(["serve", "--root"]).arg(data_dir()).args(["--bind", LOCAL]).args(extra).env_remove("IFCNEXT_TOKEN"))
}

#[test]
fn http_api() {
    let s = start(&[]);
    let a = &s.addr;
    assert_eq!(get(a, "/health").1["status"], "ok");

    let (st, v) = get(a, "/api/v1/models");
    assert_eq!(st, 200);
    let names: Vec<&str> = v["models"].as_array().unwrap().iter().map(|m| m["path"].as_str().unwrap()).collect();
    assert!(names.contains(&"wall_opening.ifc"), "{names:?}");

    // /v1 (as in 0.4) is the same API; /api/health and /api/mcp, for a proxy that sends /api/* only
    assert_eq!(get(a, "/v1/count?model=wall_opening.ifc&types=IfcWall").1, json!({"count": 1}));
    assert_eq!(get(a, "/api/health").1["status"], "ok");
    assert_eq!(get(a, "/api/v2/models").0, 404);
    assert_eq!(get(a, "/api/files/x.ifc").0, 404);
    let (st, _, body) = http(a, "POST", "/api/mcp", &[("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#);
    assert!(st == 200 && body.contains("ifc_list_models"), "{st} {body}");

    let (st, v) = get(a, "/api/v1/info?model=wall_opening.ifc");
    assert_eq!((st, v["schema"].as_str(), v["entities"].as_u64()), (200, Some("IFC4"), Some(69)));
    assert_eq!(get(a, "/api/v1/count?model=wall_opening.ifc&types=IfcWall").1, json!({"count": 1}));
    // POST: arguments in a JSON body
    let (st, _, body) = http(a, "POST", "/api/v1/group", &[("Content-Type", "application/json")], br#"{"model":"wall_opening.ifc","types":["IfcWall","IfcSlab"],"by":["storey"]}"#);
    assert_eq!(st, 200);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["rows"], json!([{"count": 2, "keys": ["Level 1"], "sums": []}]));
    // a list given as one (comma-separated) string is the same list, not ignored
    let (st, _, body) = http(a, "POST", "/api/v1/count", JSON, br#"{"model":"wall_opening.ifc","types":"IfcWall"}"#);
    assert_eq!((st, serde_json::from_str::<Value>(&body).unwrap()), (200, json!({"count": 1})));
    let (st, _, body) = http(a, "POST", "/api/v1/group", JSON, br#"{"model":"wall_opening.ifc","types":"IfcWall, IfcSlab","by":"storey"}"#);
    assert_eq!((st, serde_json::from_str::<Value>(&body).unwrap()["rows"].clone()), (200, json!([{"count": 2, "keys": ["Level 1"], "sums": []}])));
    let (st, _, body) = http(a, "POST", "/api/v1/units", JSON, br#"{"model":"wall_opening.ifc","fields":["Qto_WallBaseQuantities.Length"]}"#);
    let u: Value = serde_json::from_str(&body).unwrap();
    assert_eq!((st, &u["project"]["LENGTHUNIT"], &u["fields"]), (200, &json!("mm"), &json!({"Qto_WallBaseQuantities.Length": "mm"})));
    // the spatial structure: project, site, building, storey, then what each contains
    let (st, t) = get(a, "/api/v1/tree?model=wall_opening.ifc");
    assert_eq!((st, &t[0]["type"], t.as_array().map(Vec::len)), (200, &json!("IFCPROJECT"), Some(1)), "{t}");
    let mut seen = Vec::new();
    let mut stack = vec![&t[0]];
    while let Some(n) = stack.pop() {
        seen.push(n["type"].as_str().unwrap_or_default().to_string());
        stack.extend(n["children"].as_array().into_iter().flatten());
    }
    assert!(["IFCSITE", "IFCBUILDING", "IFCBUILDINGSTOREY", "IFCWALL"].iter().all(|ty| seen.iter().any(|s| s == ty)), "{seen:?}");
    let (st, _, body) = http(a, "POST", "/api/v1/count", JSON, br#"{"model":"wall_opening.ifc","types":5}"#);
    assert_eq!((st, serde_json::from_str::<Value>(&body).unwrap()["error"]["code"].clone()), (400, json!("bad_request")));

    // streams are NDJSON
    let (st, head, body) = http(a, "GET", "/api/v1/elements?model=wall_opening.ifc&types=IfcWall,IfcSlab&select=id,name,storey", &[], b"");
    assert_eq!(st, 200);
    assert!(head.to_ascii_lowercase().contains("content-type: application/x-ndjson"), "{head}");
    assert_eq!(body, "{\"id\":100,\"name\":\"Wall 'A'\",\"storey\":\"Level 1\"}\n{\"id\":300,\"name\":\"Slab\",\"storey\":\"Level 1\"}\n");
    let (_, _, body) = http(a, "GET", "/api/v1/elements?model=wall_opening.ifc&where=storey%3DLevel+1&where=name~wall&select=id", &[], b"");
    assert_eq!(body, "{\"id\":100}\n");

    // pages, and names that are not read are refused instead of giving the first page again
    let page = |q: &str| http(a, "GET", &format!("/api/v1/elements?model=wall_opening.ifc&types=IfcWall,IfcSlab&select=id&{q}"), &[], b"");
    assert_eq!(page("offset=1").2, "{\"id\":300}\n");
    assert_eq!(page("limit=1&offset=1").2, "{\"id\":300}\n");
    assert_eq!(page("limit=1").2, "{\"id\":100}\n");
    assert_eq!((page("offset=2").2.as_str(), page("offset=x").0, page("_=17").0), ("", 400, 200));
    for (query, says) in [
        ("elements?model=wall_opening.ifc&type=IfcWall", "Did you mean types?"),
        ("props?model=wall_opening.ifc&offset=5", "has no argument \"offset\""),
        ("models?sort=path", "Did you mean sort_by?"),
        ("projects?serch=x", "Did you mean search?"),
        ("models?fields=path,colour", "there is no \"colour\""),
    ] {
        let (st, v) = get(a, &format!("/api/v1/{query}"));
        let message = v["error"]["message"].as_str().unwrap_or_default();
        assert!(st == 400 && message.contains(says), "{query}: {st} {v}");
    }

    // errors: JSON with a code and a matching status
    let (st, v) = get(a, "/api/v1/elements?model=wall_opening.ifc&where=bad+filter");
    assert_eq!((st, v["error"]["code"].as_str()), (400, Some("bad_request")));
    let (st, v) = get(a, "/api/v1/info?model=missing.ifc");
    assert_eq!((st, v["error"]["code"].as_str()), (404, Some("not_found")));
    let (st, v) = get(a, "/api/v1/info?model=../Cargo.toml");
    assert_eq!((st, v["error"]["code"].as_str()), (403, Some("forbidden")));
    let (st, v) = get(a, "/api/v1/frobnicate?model=wall_opening.ifc");
    assert_eq!((st, v["error"]["code"].as_str()), (404, Some("unknown_op")));
    let (st, v) = get(a, "/api/v1/info");
    assert_eq!((st, v["error"]["code"].as_str()), (400, Some("bad_request")));
    // uploads are off unless --allow-upload
    let (st, _, _) = http(a, "PUT", "/api/v1/files/new.ifc", &[], b"ISO-10303-21;");
    assert_eq!(st, 403);
}

#[test]
fn token_auth() {
    let s = start(&["--token", "s3cret"]);
    let a = &s.addr;
    assert_eq!(get(a, "/health").0, 200); // health stays open
    let (st, v) = get(a, "/api/v1/models");
    assert_eq!((st, v["error"]["code"].as_str()), (401, Some("unauthorized")));
    let (st, hdrs, _) = http(a, "GET", "/api/v1/models", &[("Authorization", "Bearer wrong")], b"");
    assert_eq!(st, 401);
    assert!(hdrs.to_ascii_lowercase().contains("www-authenticate: bearer realm=\"ifcnext\""), "{hdrs}");
    let (st, _, _) = http(a, "GET", "/api/v1/models", &[("Authorization", "Bearer s3cret")], b"");
    assert_eq!(st, 200);
    let (st, _, _) = http(a, "POST", "/mcp", &[], br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);
    assert_eq!(st, 401);
}

#[test]
fn refuses_public_bind_without_token() {
    let out = common::ifcnext()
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
    let out = common::ifcnext().args(["serve", "--bind", "0.0.0.0:1", "--token", "a-random-token-of-32-characters!", "--root"]).arg(&missing).output().unwrap();
    assert_eq!(out.status.code(), Some(2)); // the root does not exist: nothing is bound
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("warning: 0.0.0.0:1") && err.contains("reverse proxy"), "{err}");
    let local = common::ifcnext().args(["serve", "--bind", "127.0.0.1:1", "--root"]).arg(&missing).output().unwrap();
    assert!(!String::from_utf8_lossy(&local.stderr).contains("reverse proxy"));
    let help = common::ifcnext().args(["serve", "--help"]).output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(help.contains("reverse proxy") && help.contains("0: no limit") && help.contains("[default: 1024]"), "{help}");
}

/// A root URL's query (a SAS token, a presigned signature) is not echoed in
/// a start-up error.
#[test]
fn root_errors_do_not_show_the_url_query() {
    let out = common::ifcnext()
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
    let s = common::launch(common::ifcnext().args(["serve", "--allow-upload", "--bind", LOCAL, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN"));
    let ifc = std::fs::read(data_dir().join("wall_opening.ifc")).unwrap();
    let (st, _, body) = http(&s.addr, "PUT", "/api/v1/files/projects/a.ifc", &[("Content-Type", "application/octet-stream")], &ifc);
    assert_eq!(st, 201, "{body}");
    assert_eq!(get(&s.addr, "/api/v1/count?model=projects/a.ifc&types=IfcWall").1, json!({"count": 1}));
    assert_eq!(http(&s.addr, "PUT", "/api/v1/files/../escape.ifc", &[("Content-Type", "application/octet-stream")], b"x").0, 403);
    assert_eq!(http(&s.addr, "PUT", "/api/v1/files/notes.txt", &[("Content-Type", "application/octet-stream")], b"x").0, 400);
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
    let (st, r) = post(a, "/api/v1/clash", json!({"model": "clash.ifc", "tests": [{"kind": "hard"}, {"kind": "clearance", "tolerance": 0.05}, {"kind": "duplicate"}]}));
    assert_eq!(st, 200, "{r}");
    assert_eq!((&r["units"], &r["models"], &r["elements"]), (&json!("m"), &json!(["clash"]), &json!(5)));
    let counts: Vec<&Value> = r["tests"].as_array().unwrap().iter().map(|t| &t["count"]).collect();
    assert_eq!(counts, [&json!(3), &json!(5), &json!(1)]);
    let c = &r["tests"][0]["clashes"][1];
    assert_eq!((&c["a"]["guid"], &c["b"]["guid"], &c["distance"]), (&json!(WALL), &json!(BEAM), &json!(-0.2)));
    assert_eq!(c["key"], format!("{BEAM}|{WALL}"));
    let (_, r) = post(a, "/api/v1/clash", json!({"model": "clash.ifc", "name": "site", "tests": [{"kind": "hard", "limit": 1}]}));
    assert_eq!((&r["models"], &r["tests"][0]["count"], &r["tests"][0]["listed"]), (&json!(["site"]), &json!(3), &json!(1)));

    // several models, by path under the root (the same file twice, named)
    let tests = json!([{"kind": "hard", "a": {"models": ["arch"], "types": ["IfcWall"]}, "b": {"models": ["mep"], "types": ["IfcBeam"]}}]);
    let (st, r) = post(a, "/api/v1/clash", json!({"models": [{"path": "clash.ifc", "name": "arch"}, {"path": "clash.ifc", "name": "mep"}], "tests": tests}));
    assert_eq!(st, 200, "{r}");
    assert_eq!((&r["models"], &r["elements"], &r["tests"][0]["count"]), (&json!(["arch", "mep"]), &json!(3), &json!(2)));
    let c = &r["tests"][0]["clashes"][0];
    assert_eq!((&c["a"]["model"], &c["a"]["name"], &c["b"]["model"], &c["b"]["name"]), (&json!("arch"), &json!("Wall A"), &json!("mep"), &json!("Beam 1")));
    // two different files, named after them
    let (st, r) = post(a, "/api/v1/clash", json!({"models": ["clash.ifc", "wall_opening.ifc"], "tests": [{"kind": "duplicate"}]}));
    assert_eq!((st, &r["models"], &r["elements"]), (200, &json!(["clash", "wall_opening"]), &json!(7)));
    assert_eq!(r["tests"][0]["count"], 1);

    // errors
    let err = |body: Value| {
        let (st, r) = post(a, "/api/v1/clash", body);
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
    let (st, v) = get(a, "/api/v1/clash?model=clash.ifc");
    assert_eq!((st, v["error"]["code"].as_str()), (405, Some("method_not_allowed")));
    assert!(get(a, "/health").1["endpoints"].to_string().contains("POST /api/v1/clash"));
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
    assert_eq!(names, ["ifc_list_models", "ifc_info", "ifc_tree", "ifc_fields", "ifc_count", "ifc_group", "ifc_elements", "ifc_clash", "ifc_validate", "ifc_evaluate", "ifc_validate_check", "ifc_get"]);

    let r = rpc(a, json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "ifc_elements", "arguments": {"model": "wall_opening.ifc", "types": ["IfcWall", "IfcSlab"], "select": ["id", "name"], "limit": 1}}}));
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(r["result"]["structuredContent"], json!({"count": 1, "total": 2, "truncated": true, "next_offset": 1, "records": [{"id": 100, "name": "Wall 'A'"}]}));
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
    let mut child = common::ifcnext()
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
    // the version the client asks for, or the newest when the server does not speak it
    for (asked, answered) in [("2024-11-05", "2024-11-05"), ("2025-06-18", "2025-06-18"), ("2099-01-01", "2025-11-25"), ("2025-11-25", "2025-11-25")] {
        let init = ask(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": asked, "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], answered);
    }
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
    // arguments that do not fit the tool are the tool's error, which the agent can read and correct
    let r = ask(json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "ifc_count", "arguments": {"model": 7}}})).unwrap();
    assert_eq!(r["result"]["isError"], true, "{r}");
    // pages: the last one says so, one after it is empty, and a limit that is none is an error
    let mut elements = |args: Value| {
        let mut arguments = json!({"model": "wall_opening.ifc", "types": ["IfcWall", "IfcSlab"]});
        arguments.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
        ask(json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "ifc_elements", "arguments": arguments}})).unwrap()["result"].clone()
    };
    let last = elements(json!({"select": ["id"], "limit": 1, "offset": 1}))["structuredContent"].clone();
    assert_eq!((&last["total"], &last["truncated"], last.get("next_offset")), (&json!(2), &json!(false), None), "{last}");
    assert_ne!(last["records"][0]["id"], 100);
    assert_eq!(elements(json!({"select": ["id"], "offset": 9}))["structuredContent"], json!({"count": 0, "total": 2, "truncated": false, "records": []}));
    assert_eq!(elements(json!({"limit": -5}))["isError"], true);
    // the properties of a record only when asked for
    let plain = elements(json!({}))["structuredContent"]["records"][0].clone();
    assert!(plain["storey"] == "Level 1" && plain.as_object().unwrap().keys().all(|k| !k.contains('.') && k != "props"), "{plain}");
    assert_eq!(elements(json!({"select": ["props"]}))["structuredContent"]["records"][0]["props"]["Pset_WallCommon"]["IsExternal"], true);
    // more groups than asked for: how many there are
    let r = ask(json!({"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": {"name": "ifc_group", "arguments": {"model": "wall_opening.ifc", "types": ["IfcWall", "IfcSlab"], "by": ["type"], "limit": 1}}})).unwrap();
    let r = &r["result"]["structuredContent"];
    assert_eq!((r["rows"].as_array().unwrap().len(), &r["groups"], &r["truncated"]), (1, &json!(2), &json!(true)), "{r}");
    // the storeys, with their elements counted; and the names of the properties
    let mut tool = |name: &str, args: Value| ask(json!({"jsonrpc": "2.0", "id": 11, "method": "tools/call", "params": {"name": name, "arguments": args}})).unwrap()["result"]["structuredContent"].clone();
    let t = tool("ifc_tree", json!({"model": "wall_opening.ifc"}));
    assert_eq!(t["tree"][0]["children"][0]["children"][0]["children"], json!([{"id": 50, "type": "IFCBUILDINGSTOREY", "name": "Level 1", "elements": {"IFCSLAB": 1, "IFCWALL": 1}}]), "{t}");
    let f = tool("ifc_fields", json!({"model": "wall_opening.ifc", "types": ["IfcWall"], "search": "LENGTH"}));
    assert_eq!((&f["properties"][0]["field"], &f["properties"][0]["count"], &f["total"]), (&json!("Qto_WallBaseQuantities.Length"), &json!(1), &json!(1)), "{f}");
    assert!(f["properties"][0]["unit"].is_string(), "{f}");
    let f = tool("ifc_fields", json!({"model": "wall_opening.ifc", "types": ["Wall"]}));
    assert_eq!(f["warnings"], json!(["the model has no Wall. Did you mean IFCWALL?"]));
    // names the model does not have: the reply says so, also for a column
    let r = ask(json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "ifc_count", "arguments": {"model": "wall_opening.ifc", "types": ["Wall"]}}})).unwrap();
    assert_eq!(r["result"]["structuredContent"], json!({"count": 0, "warnings": ["the model has no Wall. Did you mean IFCWALL?"]}));
    let r = ask(json!({"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": {"name": "ifc_elements", "arguments": {"model": "wall_opening.ifc", "types": ["IfcWall"], "select": ["name", "nam"]}}})).unwrap();
    assert_eq!(r["result"]["structuredContent"]["warnings"], json!(["there is no field nam. Did you mean name?"]), "{r}");
    // an argument the tool does not have is an error too: `type` for `types` must not count everything
    let r = ask(json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "ifc_count", "arguments": {"model": "wall_opening.ifc", "type": "IfcWall"}}})).unwrap();
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("Did you mean types?"), "{r}");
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
        let mut child = common::ifcnext()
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
    // two versions of designs/house.ifc, each an .ifc and its .json; no temp files
    assert_eq!(std::fs::read_dir(dir.join(".ifcnext/files")).unwrap().count(), 4);
    assert_eq!(std::fs::read_dir(dir.join(".ifcnext/tmp")).unwrap().count(), 0, "no temp files left");

    // with the old --read-only (still accepted, and stronger than --allow-write):
    // the tools are not offered and cannot be called
    let modes: [&[&str]; 2] = [&["--read-only"], &["--allow-write", "--read-only"]];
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

/// Every file below `dir` and its contents.
fn snapshot(dir: &std::path::Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut all = std::collections::BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if e.is_dir() {
            all.extend(snapshot(&e));
            all.insert(e, vec![]);
        } else {
            all.insert(e.clone(), std::fs::read(e).unwrap());
        }
    }
    all
}

/// Without --allow-write the tools that write say what they would do, and the
/// folder stays as it is; with it, `dry_run` does the same.
#[test]
fn mcp_dry_runs_write_nothing() {
    let dir = tmp_root("mcp_dry");
    std::fs::write(dir.join("rows.csv"), "mine").unwrap();
    let run = |extra: &[&str], calls: &[(&str, Value)]| -> Vec<Value> {
        let mut child = common::ifcnext().args(["mcp", "--root"]).arg(&dir).args(extra).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut ask = |m: Value| -> Value {
            writeln!(stdin, "{m}").unwrap();
            serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap()
        };
        let mut out = vec![ask(json!({"jsonrpc": "2.0", "id": 0, "method": "tools/list"}))["result"]["tools"].clone()];
        out.extend(calls.iter().map(|(name, args)| ask(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}))["result"].clone()));
        drop(stdin);
        assert!(child.wait().unwrap().success());
        out
    };
    let made = run(&["--allow-write"], &[("ifc_create", json!({"path": "house.ifc", "ops": house_ops()})), ("ifc_elements", json!({"model": "house.ifc", "where": ["name=East"], "select": ["id"]}))]);
    let east = made[2]["structuredContent"]["records"][0]["id"].as_u64().unwrap();
    let before = snapshot(&dir);
    let edit = json!([{"op": "set_attribute", "id": east, "attribute": "Name", "value": "East wall"}, {"op": "wall", "storey": "Level 1", "start": [0, 4], "end": [6, 4], "thickness": 0.2, "height": 3}]);
    let calls = |dry: Option<bool>| {
        let with = |mut v: Value| {
            if let Some(d) = dry {
                v["dry_run"] = json!(d);
            }
            v
        };
        [
            ("ifc_edit", with(json!({"model": "house.ifc", "ops": edit}))),
            ("ifc_create", with(json!({"path": "new/house2.ifc", "ops": house_ops()}))),
            ("ifc_convert", with(json!({"model": "house.ifc", "output": "out/walls.xlsx", "types": ["IfcWall"]}))),
            // refused as the real ones would be
            ("ifc_edit", with(json!({"model": "house.ifc", "ops": [{"op": "delete_element", "ids": [999_999]}]}))),
            ("ifc_create", with(json!({"path": "house.ifc", "ops": house_ops()}))),
            ("ifc_create", with(json!({"path": "../house.ifc", "ops": house_ops()}))),
            ("ifc_convert", with(json!({"model": "house.ifc", "output": "rows.csv"}))),
        ]
    };
    for (extra, dry) in [(&[][..], None), (&[], Some(true)), (&["--allow-write"], Some(true))] {
        let r = run(extra, &calls(dry));
        let tool = r[0].as_array().unwrap().iter().find(|t| t["name"] == "ifc_edit").unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], extra.is_empty(), "{extra:?}");
        assert_eq!(tool["description"].as_str().unwrap().starts_with("DRY RUN ONLY"), extra.is_empty());
        let e = &r[1]["structuredContent"];
        assert_eq!((&e["dry_run"], &e["model"], &e["would_save"]["changed"]), (&json!(true), &json!("house.ifc"), &json!(2)), "{e}");
        assert!(e["note"].as_str().unwrap().starts_with("Nothing was written"));
        let wall = e["changes"].as_array().unwrap().iter().find(|c| c["id"] == east).unwrap();
        assert!(wall["before"].as_str().unwrap().contains("'East'") && wall["after"].as_str().unwrap().contains("'East wall'"), "{wall}");
        assert!(e["changes"].as_array().unwrap().iter().any(|c| c["before"].is_null()), "new entities");
        assert_eq!(e["changes_total"], e["would_save"]["changed"].as_u64().unwrap() + e["would_save"]["added"].as_u64().unwrap());
        let c = &r[2]["structuredContent"];
        assert_eq!((&c["dry_run"], &c["summary"]["openings"], &c["ops"]), (&json!(true), &json!(2), &json!(6)), "{c}");
        let c = &r[3]["structuredContent"];
        assert_eq!((&c["dry_run"], &c["elements"], &c["files"]), (&json!(true), &json!(2), &json!(["out/walls.xlsx"])), "{c}");
        for (k, why) in [(4, "ops[0] (delete_element)"), (5, "exists"), (6, ""), (7, "exists")] {
            assert_eq!(r[k]["isError"], true, "{}", r[k]);
            assert!(r[k]["content"][0]["text"].as_str().unwrap().contains(why), "{}", r[k]);
        }
        assert!(snapshot(&dir) == before, "{extra:?} {dry:?} changed the folder");
    }
    // an agent cannot switch the writing on
    let r = run(&[], &calls(Some(false)));
    for reply in &r[1..] {
        assert_eq!(reply["isError"], true, "{reply}");
    }
    assert!(r[1]["content"][0]["text"].as_str().unwrap().contains("--allow-write"), "{}", r[1]);
    assert!(snapshot(&dir) == before);
    // what the dry run said is what the real one does
    let dry = run(&[], &calls(None)[..1]);
    let real = run(&["--allow-write"], &calls(None)[..1]);
    assert_eq!(dry[1]["structuredContent"]["would_save"], real[1]["structuredContent"]["saved"]);
    assert_ne!(snapshot(&dir), before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_edits_files() {
    let dir = tmp_root("mcp_edit");
    let mut child = common::ifcnext().args(["mcp", "--allow-write", "--root"]).arg(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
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
    let files = || std::fs::read_dir(dir.join(".ifcnext/files")).unwrap().count();
    let before = files();
    let r = call("ifc_edit", json!({"model": "house.ifc", "ops": [{"op": "set_attribute", "id": east_guid, "attribute": "Name", "value": "x"}, {"op": "delete_element", "ids": [999999]}]}));
    assert!(r["content"][0]["text"].as_str().unwrap().contains("ops[1] (delete_element)"), "{r}");
    assert_eq!(files(), before, "a failed edit adds no version");
    let r = call("ifc_edit", json!({"model": "../x.ifc", "ops": []}));
    assert_eq!(r["isError"], true);
    drop(stdin);
    assert!(child.wait().unwrap().success());
    assert_eq!(std::fs::read_dir(dir.join(".ifcnext/tmp")).unwrap().count(), 0, "no temp files left");
    // read-only servers do not offer it
    let mut ro = common::ifcnext().args(["mcp", "--read-only", "--root"]).arg(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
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
    let serve = |extra: &[&str]| common::launch(common::ifcnext().args(["serve", "--bind", LOCAL, "--root"]).arg(&dir).args(extra).env_remove("IFCNEXT_TOKEN"));
    let body = json!({"path": "a.ifc", "units": "m", "ops": house_ops()}).to_string();
    let s = serve(&[]);
    let (st, _, b) = http(&s.addr, "POST", "/api/v1/create", JSON, body.as_bytes());
    assert_eq!(st, 403, "{b}");
    let tools = rpc(&s.addr, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    assert!(!tools.to_string().contains("ifc_create"), "read-only server must not offer ifc_create");
    drop(s);
    let s = serve(&["--allow-write"]);
    let (st, _, b) = http(&s.addr, "POST", "/api/v1/create", JSON, body.as_bytes());
    assert_eq!(st, 201, "{b}");
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(v["summary"]["elements"], 6, "{v}");
    assert_eq!(v["results"].as_array().unwrap().len(), 6);
    assert_eq!(get(&s.addr, "/api/v1/count?model=a.ifc&types=IfcWindow").1, json!({"count": 1}));
    // an existing file is kept, and the error names it without the server's absolute path
    let (st, _, b) = http(&s.addr, "POST", "/api/v1/create", JSON, body.as_bytes());
    assert_eq!(st, 409, "{b}");
    let e: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(e["error"]["code"], "exists", "{b}");
    let msg = e["error"]["message"].as_str().unwrap();
    assert!(msg.starts_with("a.ifc exists"), "{msg}");
    let root = std::fs::canonicalize(&dir).unwrap();
    let root = root.to_string_lossy();
    assert!(!msg.contains(root.trim_start_matches(r"\\?\")), "{msg}");
    let edit = json!({"model": "a.ifc", "output": "b.ifc", "ops": [{"op": "set_attribute", "id": v["results"][1]["id"], "attribute": "Name", "value": "Edited"}]}).to_string();
    let (st, _, b) = http(&s.addr, "POST", "/api/v1/edit", JSON, edit.as_bytes());
    assert_eq!(st, 200, "{b}");
    assert_eq!(get(&s.addr, "/api/v1/count?model=b.ifc&types=IfcWall&where=name%3DEdited").1, json!({"count": 1}));
    drop(s);
    let s = serve(&[]);
    let (st, _, b) = http(&s.addr, "POST", "/api/v1/edit", JSON, edit.as_bytes());
    assert_eq!(st, 403, "{b}");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Edits of one model sent at the same time all end up in its latest version,
/// the first of them included, which starts from a plain file of the folder.
#[test]
fn concurrent_edits_keep_every_change() {
    let dir = tmp_root("concurrent_edits");
    std::fs::copy(data_dir().join("wall_opening.ifc"), dir.join("a.ifc")).unwrap();
    let s = common::launch(common::ifcnext().args(["serve", "--bind", LOCAL, "--allow-write", "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN"));
    let mut versions: Vec<u64> = std::thread::scope(|scope| {
        let edit = |i: u32| {
            let body = json!({"model": "a.ifc", "ops": [{"op": "set_property", "element": 100, "pset": "Test", "name": format!("P{i}"), "value": i}]});
            let (status, v) = post(&s.addr, "/api/v1/edit", body);
            assert_eq!(status, 200, "{v}");
            v["version"].as_u64().unwrap()
        };
        let running: Vec<_> = (0..12).map(|i| scope.spawn(move || edit(i))).collect();
        running.into_iter().map(|t| t.join().unwrap()).collect()
    });
    versions.sort_unstable();
    assert_eq!(versions, (1..=12).collect::<Vec<u64>>());
    for i in 0..12 {
        assert_eq!(get(&s.addr, &format!("/api/v1/count?model=a.ifc&where=Test.P{i}%3D{i}")).1, json!({"count": 1}), "P{i}");
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A web page must not be able to drive a local server (CSRF, DNS rebinding).
#[test]
fn browsers_cannot_drive_a_local_server() {
    let dir = tmp_root("http_csrf");
    let s = common::launch(
        common::ifcnext()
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
        let (st, _, b) = http(a, "GET", "/api/v1/models", &[("Host", &host)], b"");
        assert_eq!(st, 403, "{host}: {b}");
        assert_eq!(http(a, "POST", "/api/v1/create", &[("Host", &host), JSON[0]], body.as_bytes()).0, 403, "{host}");
    }
    for host in [format!("localhost:{port}"), format!("127.0.0.1:{port}"), format!("[::1]:{port}"), format!("LOCALHOST:{port}"), String::new()] {
        assert_eq!(http(a, "GET", "/api/v1/models", &[("Host", &host)], b"").0, 200, "{host:?}");
    }
    // another site's page (form or fetch): its Origin is refused, whatever the content type
    for origin in ["https://evil.example", "null", "http://localhost:1"] {
        for ct in ["application/x-www-form-urlencoded", "text/plain", "application/json"] {
            let (st, head, _) = http(a, "POST", "/api/v1/create", &[("Origin", origin), ("Content-Type", ct)], body.as_bytes());
            assert_eq!(st, 403, "{origin} {ct}");
            assert!(!head.to_ascii_lowercase().contains("access-control-allow-origin"), "{head}");
        }
        assert_eq!(http(a, "GET", "/api/v1/models", &[("Origin", origin)], b"").0, 403, "{origin}");
        assert_eq!(http(a, "POST", "/mcp", &[("Origin", origin), JSON[0]], ping).0, 403);
        assert_eq!(http(a, "PUT", "/api/v1/files/evil.ifc", &[("Origin", origin), ("Content-Type", "application/octet-stream")], b"x").0, 403);
    }
    // a form without an Origin header still cannot send a body a form can make
    // (forms cannot PUT: an upload takes any type, and must be an IFC file)
    for ct in ["application/x-www-form-urlencoded", "multipart/form-data; boundary=x", "text/plain", ""] {
        let (st, _, b) = http(a, "POST", "/api/v1/create", &[("Content-Type", ct)], body.as_bytes());
        assert_eq!(st, 415, "{ct:?}: {b}");
        assert_eq!(http(a, "POST", "/mcp", &[("Content-Type", ct)], ping).0, 415);
        assert_eq!(http(a, "PUT", "/api/v1/files/evil.ifc", &[("Content-Type", ct)], b"x").0, 400);
    }
    // writes never go through GET (an <img src> or a link)
    assert_eq!(http(a, "GET", "/api/v1/create?path=evil.ifc&ops=x", &[], b"").0, 405);
    assert_eq!(http(a, "GET", "/api/v1/edit?model=evil.ifc&ops=x", &[], b"").0, 405);
    assert!(!dir.join("evil.ifc").exists());
    // the server's own pages and the --cors app may call it; CORS names only that app
    let own = format!("http://localhost:{port}");
    let (st, head, b) = http(a, "POST", "/api/v1/create", &[("Origin", &own), JSON[0]], body.as_bytes());
    assert_eq!(st, 201, "{b}");
    assert!(!head.contains("access-control-allow-origin"), "{head}");
    let (st, head, _) = http(a, "GET", "/api/v1/models", &[("Origin", "https://app.example.com")], b"");
    assert_eq!(st, 200);
    assert!(head.contains("access-control-allow-origin: https://app.example.com"), "{head}");
    let (st, head, _) = http(a, "OPTIONS", "/api/v1/create", &[("Origin", "https://app.example.com"), ("Access-Control-Request-Method", "POST")], b"");
    assert_eq!(st, 204);
    assert!(head.contains("access-control-allow-origin: https://app.example.com") && head.contains("access-control-allow-methods"), "{head}");
    let (st, head, _) = http(a, "OPTIONS", "/api/v1/create", &[("Origin", "https://evil.example"), ("Access-Control-Request-Method", "POST")], b"");
    assert_eq!(st, 403);
    assert!(!head.contains("access-control-allow-origin"), "{head}");
    drop(s);
    // `--cors *` without a token would open the server to every page
    let out = common::ifcnext().args(["serve", "--cors", "*", "--bind", LOCAL, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN").output().unwrap();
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
        common::ifcnext()
            .args(["-v", "serve", "--root"])
            .arg(data_dir())
            .args(["--bind", LOCAL, "--token", "tok-SECRET-123", "--log-file"])
            .arg(&log)
            .env_remove("IFCNEXT_LOG"),
    );
    let auth = [("Authorization", "Bearer tok-SECRET-123")];
    let (st, _, _) = http(&s.addr, "GET", "/api/v1/count?model=wall_opening.ifc&where=name%3DQUERYSECRET", &auth, b"");
    assert_eq!(st, 200);
    let (st, _, _) = http(&s.addr, "GET", "/api/v1/info?model=missing.ifc", &auth, b"");
    assert_eq!(st, 404);
    let (st, _, body) = http(&s.addr, "GET", "/api/v1/elements?model=wall_opening.ifc&limit=2", &auth, b"");
    assert_eq!(st, 200);
    let (st, _, _) = http(&s.addr, "GET", "/api/v1/models", &[("Authorization", "Bearer wrong-token")], b"");
    assert_eq!(st, 401);
    // the lines are written as the requests end
    let t = Instant::now();
    let text = loop {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains("GET /api/v1/models 401") || t.elapsed() > Duration::from_secs(10) {
            break text;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(text.contains(" INFO  ifcnext::http GET /api/v1/count 200 "), "{text}");
    assert!(text.contains("GET /api/v1/info 404 "), "{text}");
    assert!(text.contains("GET /api/v1/elements 200 ") && text.contains(&format!(" {} bytes", body.len())), "{text}");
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
    for (method, path, extra) in [("GET", "/api/v1/models", ""), ("POST", "/health", ""), ("GET", "/nope", auth.as_str()), ("PUT", "/api/v1/files/x.ifc", auth.as_str()), ("POST", "/api/v1/count", auth.as_str())] {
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
    let mut big = format!("GET /api/v1/models HTTP/1.1\r\nHost: {a}\r\nX-Big: ").into_bytes();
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
        format!("GET health HTTP/1.1\r\nHost: {a}\r\nConnection: close\r\n\r\n"),
        format!("POST /health HTTP/1.1\r\nHost: {a}\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\n"),
        format!("POST /health HTTP/1.1\r\nHost: {a}\r\nContent-Length: -5\r\n\r\n"),
    ] {
        assert_eq!(status_of(&raw(a, bad.as_bytes()).expect("closed")), 400, "{bad:?}");
    }
    assert_eq!(status_of(&raw(a, b"GET / HTTP/2.0\r\n\r\n").expect("closed")), 400);
    // with both lengths the body is the chunked one and the connection ends
    // after it: what a proxy took for the rest of the body is never a request
    let inner = format!("GET /health HTTP/1.1\r\nHost: {a}\r\n\r\n");
    let both = format!("POST /health HTTP/1.1\r\nHost: {a}\r\nContent-Length: {}\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n{inner}", inner.len() + 5);
    let reply = raw(a, both.as_bytes()).expect("closed");
    assert_eq!(reply.matches("HTTP/1.1 ").count(), 1, "{reply}");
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
    slow.write_all(format!("POST /api/v1/count HTTP/1.1\r\nHost: {a}\r\nContent-Type: application/json\r\nContent-Length: 100000000000\r\n\r\n").as_bytes()).unwrap();
    for _ in 0..3 {
        let t = Instant::now();
        let reply = raw(a, format!("GET /health HTTP/1.1\r\nHost: {a}\r\n\r\n").as_bytes()).expect("closed");
        assert_eq!(status_of(&reply), 503, "{reply}");
        assert!(reply.contains("\"busy\"") && reply.to_ascii_lowercase().contains("retry-after"), "{reply}");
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
    let s = common::launch(common::ifcnext().args(["serve", "--allow-upload", "--bind", LOCAL, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN"));
    let a = &s.addr;
    // a chunked upload that waits for 100 Continue
    let ifc = std::fs::read(data_dir().join("wall_opening.ifc")).unwrap();
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    c.write_all(format!("PUT /api/v1/files/up.ifc HTTP/1.1\r\nHost: {a}\r\nContent-Type: application/octet-stream\r\nTransfer-Encoding: chunked\r\nExpect: 100-continue\r\n\r\n").as_bytes()).unwrap();
    let mut first = [0u8; 25];
    c.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"HTTP/1.1 100 Continue\r\n\r\n");
    for part in ifc.chunks(1000) {
        c.write_all(format!("{:x}\r\n", part.len()).as_bytes()).unwrap();
        c.write_all(part).unwrap();
        c.write_all(b"\r\n").unwrap();
    }
    c.write_all(b"0\r\n\r\n").unwrap();
    // a chunked body ends the connection (see `request_heads_are_bounded`)
    let stored = read_to_close(&mut c).unwrap();
    assert!(stored.starts_with("HTTP/1.1 201 ") && stored.contains("connection: close"), "{stored}");
    // two pipelined requests: a streamed reply and a last one
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    c.write_all(format!("GET /api/v1/elements?model=up.ifc&types=IfcWall&select=id HTTP/1.1\r\nHost: {a}\r\n\r\nGET /api/v1/count?model=up.ifc&types=IfcWall HTTP/1.1\r\nHost: {a}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let rest = read_to_close(&mut c).unwrap();
    let replies: Vec<&str> = rest.split("HTTP/1.1 ").filter(|r| !r.is_empty()).collect();
    assert_eq!(replies.len(), 2, "{rest}");
    assert!(replies[0].starts_with("200 ") && replies[0].contains("transfer-encoding: chunked") && replies[0].contains("{\"id\":100}\n") && replies[0].ends_with("0\r\n\r\n"), "{rest}");
    assert!(replies[1].starts_with("200 ") && replies[1].ends_with("{\"count\":1}"), "{rest}");
    // a broken chunked body is a 400 and closes the connection
    let bad = raw(a, format!("POST /api/v1/count HTTP/1.1\r\nHost: {a}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n").as_bytes()).unwrap();
    assert_eq!(status_of(&bad), 400, "{bad}");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--no-mcp` turns MCP off, and the documents do not name it.
#[test]
fn mcp_can_be_turned_off() {
    let s = start(&["--no-mcp"]);
    let (st, _, b) = http(&s.addr, "POST", "/mcp", &[JSON[0]], br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);
    assert!(st == 404 && b.contains("--no-mcp"), "{st} {b}");
    assert!(!get(&s.addr, "/health").1["endpoints"].to_string().contains("/mcp"));
    assert!(get(&s.addr, "/api/v1/openapi.json").1["paths"].get("/mcp").is_none());
}

/// The OpenAPI document names only what the server answers, and is read
/// without credentials.
#[test]
fn the_openapi_document_matches_the_routes() {
    let dir = tmp_root("openapi");
    let s = common::launch(common::ifcnext().args(["serve", "--allow-upload", "--allow-write", "--rate-limit", "0", "--token", STRONG, "--bind", LOCAL, "--root"]).arg(&dir));
    let a = &s.addr;
    let (st, doc) = get(a, "/api/v1/openapi.json");
    assert_eq!((st, doc["openapi"].as_str()), (200, Some("3.1.0")));
    let auth = format!("Bearer {STRONG}");
    let health = get(a, "/health").1["endpoints"].to_string();
    let mut ids = std::collections::BTreeSet::new();
    for (path, methods) in doc["paths"].as_object().unwrap() {
        assert!(health.contains(&format!(" {path}\"")), "{path} is not in /health");
        for (method, op) in methods.as_object().unwrap() {
            assert!(ids.insert(op["operationId"].as_str().unwrap().to_string()), "two operations are {}", op["operationId"]);
            let mut url = path.clone();
            assert!(op["parameters"].as_array().into_iter().flatten().all(|p| p["description"].is_string()), "{op}");
            for p in op["parameters"].as_array().into_iter().flatten().filter(|p| p["in"] == "path") {
                // a path inside {model} is sent with its slashes escaped
                let value = match p["name"].as_str().unwrap() {
                    "model" => "a%2Fb.ifc",
                    "op" => "count",
                    _ => "none",
                };
                url = url.replace(&format!("{{{}}}", p["name"].as_str().unwrap()), value);
            }
            assert!(!url.contains('{'), "{path}: a parameter is missing");
            let (st, head, b) = http(a, &method.to_uppercase(), &url, &[("Authorization", &auth), JSON[0]], b"{}");
            assert!(st != 405 && st != 500 && !b.contains("no route") && !b.contains("unknown op"), "{method} {path}: {st} {b}");
            assert!(!head.is_empty());
            if op["security"] == json!([]) {
                assert_ne!(http(a, &method.to_uppercase(), &url, &[JSON[0]], b"{}").0, 403, "{path}");
            } else {
                assert_eq!(http(a, &method.to_uppercase(), &url, &[JSON[0]], b"{}").0, 401, "{method} {path} needs credentials");
            }
        }
    }
    let (st, head, page) = http(a, "GET", "/api/v1/docs", &[], b"");
    assert!(st == 200 && head.contains("content-type: text/html") && page.contains("openapi.json"), "{head}");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Uploads that stall, more than there are workers, keep nobody from the
/// models; and a refused upload gets its answer although its body is not read.
#[test]
fn uploads_do_not_hold_up_other_requests() {
    let dir = tmp_root("stalled");
    std::fs::copy(data_dir().join("wall_opening.ifc"), dir.join("a.ifc")).unwrap();
    let serve = |extra: &[&str]| common::launch(common::ifcnext().args(["serve", "-j", "1", "--bind", LOCAL, "--root"]).arg(&dir).args(extra).env_remove("IFCNEXT_TOKEN"));
    let s = serve(&["--allow-upload"]);
    let a = &s.addr;
    let stalled: Vec<TcpStream> = (0..12)
        .map(|i| {
            let mut c = TcpStream::connect(a).unwrap();
            c.write_all(format!("PUT /api/v1/files/{i}.ifc HTTP/1.1\r\nHost: {a}\r\nContent-Length: 100000\r\n\r\nISO-10303-21;").as_bytes()).unwrap();
            c
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    assert_eq!(get(a, "/api/v1/count?model=a.ifc&types=IfcWall").1["count"], 1);
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    drop(stalled);
    drop(s);
    let s = serve(&[]);
    let a = &s.addr;
    let mut c = TcpStream::connect(a).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    c.write_all(format!("PUT /api/v1/files/b.ifc HTTP/1.1\r\nHost: {a}\r\nContent-Length: 4000000\r\n\r\n").as_bytes()).unwrap();
    let _ = c.write_all(&vec![b'x'; 4_000_000]);
    let reply = read_to_close(&mut c).expect("closed");
    assert_eq!(status_of(&reply), 403, "{reply}");
    assert!(!dir.join("b.ifc").exists());
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// M2: a non-local --bind refuses placeholder and short tokens (a local one
/// keeps any token).
#[test]
fn public_bind_refuses_weak_tokens() {
    let missing = std::env::temp_dir().join(format!("ifcnext_no_such_root_weak_{}", std::process::id()));
    let serve = |bind: &str, token: &str, env: bool| {
        let mut c = common::ifcnext();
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
    let s = common::launch(common::ifcnext().args(["serve", "--allow-write", "--bind", LOCAL, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN"));
    let edit = |model: &str, output: Option<&str>| {
        let mut body = json!({"model": model, "ops": [{"op": "set_attribute", "id": 100, "attribute": "Name", "value": "x"}]});
        if let Some(o) = output {
            body["output"] = json!(o);
        }
        post(&s.addr, "/api/v1/edit", body)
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
    let serve = |extra: &[&str]| common::launch(common::ifcnext().args(["serve", "--bind", LOCAL, "--root"]).arg(&dir).args(extra).env_remove("IFCNEXT_TOKEN"));
    let tool = |addr: &str, args: Value| rpc(addr, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "ifc_convert", "arguments": args}}));

    // read-only: downloads work, writes do not
    let s = serve(&[]);
    let (st, head, body) = http(&s.addr, "GET", "/api/v1/convert?model=wall_opening.ifc&format=csv&types=IfcWall&select=id,name", &[], b"");
    assert_eq!(st, 200, "{body}");
    let head = head.to_ascii_lowercase();
    assert!(head.contains("content-type: text/csv"), "{head}");
    assert!(head.contains("content-disposition: attachment; filename=\"wall_opening.csv\""), "{head}");
    assert_eq!(body, "id,name\r\n100,Wall 'A'\r\n");
    let (st, _, body) = http(&s.addr, "POST", "/api/v1/convert", JSON, json!({"model": "wall_opening.ifc", "format": "glb", "y_up": "false"}).to_string().as_bytes());
    assert_eq!(st, 200, "{body}");
    assert!(body.starts_with("glTF"));
    assert_eq!(get(&s.addr, "/api/v1/convert?model=wall_opening.ifc&format=obj").0, 400, "obj is two files: no download");
    assert_eq!(get(&s.addr, "/api/v1/convert?model=wall_opening.ifc").0, 400, "a download needs a format");
    assert_eq!(get(&s.addr, "/api/v1/convert?model=wall_opening.ifc&format=duckdb&duckdb=calc.exe").0, 403, "clients never choose a program");
    assert_eq!(get(&s.addr, "/api/v1/convert?model=../x.ifc&format=csv").0, 403);
    assert_eq!(post(&s.addr, "/api/v1/convert", json!({"model": "wall_opening.ifc", "output": "w.csv"})).0, 403);
    assert!(!dir.join("w.csv").exists());
    assert!(!rpc(&s.addr, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).to_string().contains("ifc_convert"));
    drop(s);

    let s = serve(&["--allow-write"]);
    let (st, v) = post(&s.addr, "/api/v1/convert", json!({"model": "wall_opening.ifc", "output": "out/w.sqlite"}));
    assert_eq!(st, 200, "{v}");
    assert_eq!(v["files"], json!(["out/w.sqlite"]));
    assert_eq!(v["model"], "wall_opening.ifc");
    assert_eq!(v["tables"].as_array().unwrap().len(), 4, "{v}");
    assert!(std::fs::read(dir.join("out/w.sqlite")).unwrap().starts_with(b"SQLite format 3\0"));
    let (st, e) = post(&s.addr, "/api/v1/convert", json!({"model": "wall_opening.ifc", "output": "out/w.sqlite"}));
    assert_eq!((st, e["error"]["code"].as_str()), (409, Some("exists")), "{e}");
    let msg = e["error"]["message"].as_str().unwrap();
    assert!(msg.starts_with("out/w.sqlite exists"), "{msg}");
    assert_eq!(post(&s.addr, "/api/v1/convert", json!({"model": "wall_opening.ifc", "output": "out/w.sqlite", "overwrite": true})).0, 200);
    assert_eq!(post(&s.addr, "/api/v1/convert", json!({"model": "wall_opening.ifc", "output": "../w.csv"})).0, 403);
    assert!(!dir.parent().unwrap().join("w.csv").exists());
    assert_eq!(post(&s.addr, "/api/v1/convert", json!({"model": "wall_opening.ifc", "output": "wall_opening.ifc", "format": "csv"})).0, 400, "never over a model");
    assert_eq!(get(&s.addr, "/api/v1/convert?model=wall_opening.ifc&output=w.csv").0, 405, "writes need POST");
    let (st, v) = post(&s.addr, "/api/v1/convert", json!({"model": "wall_opening.ifc", "output": "w.gltf"}));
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

/// A file is written through a link, but never through one out of the served folder.
#[cfg(unix)]
#[test]
fn convert_does_not_follow_links_out_of_the_folder() {
    use std::os::unix::fs::symlink;
    let (dir, outside) = (tmp_root("convert_links"), tmp_root("convert_links_outside"));
    std::fs::copy(data_dir().join("wall_opening.ifc"), dir.join("w.ifc")).unwrap();
    std::fs::write(outside.join("x.csv"), "theirs").unwrap();
    symlink(outside.join("x.csv"), dir.join("out.csv")).unwrap();
    symlink(outside.join("new.bin"), dir.join("shape.bin")).unwrap();
    symlink("inside.csv", dir.join("in.csv")).unwrap();
    let s = common::launch(common::ifcnext().args(["serve", "--bind", LOCAL, "--allow-write", "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN"));
    let convert = |output: &str| post(&s.addr, "/api/v1/convert", json!({"model": "w.ifc", "output": output, "overwrite": true}));
    for output in ["out.csv", "shape.gltf"] {
        let (status, v) = convert(output);
        assert_eq!((status, &v["error"]["code"]), (403, &json!("forbidden")), "{output}: {v}");
    }
    assert_eq!(std::fs::read_to_string(outside.join("x.csv")).unwrap(), "theirs");
    assert!(!outside.join("new.bin").exists());
    let (status, v) = convert("in.csv");
    assert_eq!(status, 200, "{v}");
    assert!(dir.join("inside.csv").is_file());
    drop(s);
    let _ = (std::fs::remove_dir_all(&dir), std::fs::remove_dir_all(&outside));
}

/// Uploads are files under an id: a path written again is a new version,
/// a model is opened by path (its latest version) or by id (that version),
/// and versions can be read back, listed and deleted.
#[test]
fn files_are_versions_under_an_id() {
    let dir = tmp_root("versions");
    let s = common::launch(common::ifcnext().args(["serve", "--allow-upload", "--allow-write", "--bind", LOCAL, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN"));
    let a = &s.addr;
    let ifc = std::fs::read(data_dir().join("wall_opening.ifc")).unwrap();
    let put = |path: &str, headers: &[(&str, &str)], body: &[u8]| {
        let (st, _, b) = http(a, "PUT", path, headers, body);
        (st, serde_json::from_str::<Value>(&b).unwrap_or_else(|e| panic!("{e}: {b}")))
    };
    // no Content-Type needed (a browser's fetch of a File sends none, or application/x-step)
    let (st, v1) = put("/api/v1/files/Hospital/Block%20A/ARC.ifc", &[], &ifc);
    assert_eq!(st, 201, "{v1}");
    let (st, v2) = put("/api/v1/files/hospital/block%20a/arc.IFC", &[("Content-Type", "application/x-step")], &ifc);
    assert_eq!(st, 201, "{v2}");
    assert_eq!((v1["version"].as_u64(), v2["version"].as_u64()), (Some(1), Some(2)), "the same path in any case");
    assert_eq!(v1["sha256"], v2["sha256"]);
    let (id1, id2) = (v1["id"].as_str().unwrap(), v2["id"].as_str().unwrap());
    assert!(id1.len() == 36 && id1 != id2, "{id1} {id2}");
    // If-None-Match: * refuses a path that is taken
    assert_eq!(put("/api/v1/files/Hospital/Block%20A/ARC.ifc", &[("If-None-Match", "*")], &ifc).0, 412, "a precondition, as HTTP has it");
    // anything that is not an IFC file is refused, and nothing is stored
    let (st, v) = put("/api/v1/files/junk.ifc", &[], &[0u8; 5000]);
    assert_eq!(st, 400, "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("ISO-10303-21"), "{v}");
    // the models: one per path, its latest version
    let models = get(a, "/api/v1/models").1["models"].clone();
    assert_eq!(models.as_array().unwrap().len(), 1, "{models}");
    assert_eq!((models[0]["id"].as_str(), models[0]["version"].as_u64()), (Some(id2), Some(2)));
    // queries by path and by id
    assert_eq!(get(a, "/api/v1/count?model=Hospital/Block%20A/ARC.ifc&types=IfcWall").1, json!({"count": 1}));
    assert_eq!(get(a, &format!("/api/v1/count?model={id1}&types=IfcWall")).1, json!({"count": 1}));
    // records and bytes
    let (st, info) = get(a, "/api/v1/files/Hospital/Block%20A/ARC.ifc");
    assert_eq!((st, info["versions"].as_array().unwrap().len()), (200, 2), "{info}");
    assert_eq!(get(a, &format!("/api/v1/files/{id1}")).1["version"], 1);
    let (st, head, body) = http(a, "GET", &format!("/api/v1/files/{id1}/content"), &[], b"");
    assert_eq!(st, 200);
    assert!(head.contains("filename=\"ARC.ifc\""), "{head}");
    assert_eq!(body.as_bytes(), &ifc[..]);
    // files in the folder: its models can be downloaded, nothing else
    std::fs::write(dir.join("plain.ifc"), &ifc).unwrap();
    std::fs::write(dir.join("secret.env"), "TOKEN=x").unwrap();
    assert_eq!(http(a, "GET", "/api/v1/files/plain.ifc/content", &[], b"").0, 200);
    assert_eq!(http(a, "GET", "/api/v1/files/secret.env/content", &[], b"").0, 404);
    assert_eq!(http(a, "GET", "/api/v1/files/.ifcnext/files/x.json/content", &[], b"").0, 404);
    std::fs::remove_file(dir.join("plain.ifc")).unwrap();
    std::fs::remove_file(dir.join("secret.env")).unwrap();
    // an edit of version 1 is version 3 of the path; version 1 stays
    let wall = get(a, &format!("/api/v1/elements?model={id1}&types=IfcWall&select=id")).1;
    let edit = json!({"model": id1, "ops": [{"op": "set_attribute", "id": wall["id"], "attribute": "Name", "value": "Edited"}]}).to_string();
    let (st, _, b) = http(a, "POST", "/api/v1/edit", JSON, edit.as_bytes());
    assert_eq!(st, 200, "{b}");
    let v3: Value = serde_json::from_str(&b).unwrap();
    assert_eq!((v3["version"].as_u64(), v3["path"].as_str()), (Some(3), Some("Hospital/Block A/ARC.ifc")), "{v3}");
    assert_eq!(get(a, "/api/v1/count?model=Hospital/Block%20A/ARC.ifc&types=IfcWall&where=name%3DEdited").1, json!({"count": 1}));
    assert_eq!(get(a, &format!("/api/v1/count?model={id1}&types=IfcWall&where=name%3DEdited")).1, json!({"count": 0}));
    // delete one version, then the path
    let v3id = v3["id"].as_str().unwrap();
    assert_eq!(http(a, "DELETE", &format!("/api/v1/files/{v3id}"), &[], b"").0, 200);
    assert_eq!(http(a, "DELETE", &format!("/api/v1/files/{id2}"), &[], b"").0, 200);
    assert_eq!(get(a, "/api/v1/models").1["models"][0]["id"].as_str(), Some(id1));
    assert_eq!(http(a, "DELETE", "/api/v1/files/Hospital/Block%20A/ARC.ifc", &[], b"").0, 200);
    assert_eq!(get(a, "/api/v1/models").1["models"], json!([]));
    assert_eq!(get(a, &format!("/api/v1/count?model={id1}&types=IfcWall")).0, 404);
    drop(s);
    assert_eq!(std::fs::read_dir(dir.join(".ifcnext/files")).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(dir.join(".ifcnext/tmp")).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// One `ifcnext.toml`, several environments: each on its own port, with its
/// own folder and token; `--env` serves some, `--check` tests them and exits.
#[test]
fn environments_from_a_config_file() {
    let dir = tmp_root("config");
    std::fs::create_dir_all(dir.join("dev")).unwrap();
    std::fs::create_dir_all(dir.join("prod")).unwrap();
    std::fs::copy(data_dir().join("wall_opening.ifc"), dir.join("prod/building.ifc")).unwrap();
    std::fs::write(dir.join("prod.token"), "prod-token-0123456789abcdef\n").unwrap();
    let config = dir.join("ifcnext.toml");
    let text = "[defaults]\nbind = \"127.0.0.1:0\"\nuploads = true\n\n[env.dev]\nstore = \"dev\"\ntoken = \"dev-token-0123456789abcdef\"\n\n[env.prod]\nstore = \"prod\"\nuploads = false\ntoken = { file = \"prod.token\" }\n";
    std::fs::write(&config, text).unwrap();
    let run = |extra: &[&str]| common::ifcnext().args(["serve", "--config"]).arg(&config).args(extra).env_remove("IFCNEXT_TOKEN").output().unwrap();
    let out = run(&["--check"]);
    let printed = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{printed}{}", String::from_utf8_lossy(&out.stderr));
    assert!(printed.contains("dev: ") && printed.contains("prod: ") && printed.contains("uploads: off"), "{printed}");
    let out = run(&["--env", "staging", "--check"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no [env.staging] (there are: dev, prod)"));

    // both environments in one process, each on the port the OS picked
    let mut child = common::ifcnext().args(["serve", "--config"]).arg(&config).env_remove("IFCNEXT_TOKEN").stderr(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let mut addr = std::collections::HashMap::new();
    while addr.len() < 2 {
        let line = lines.next().expect("the server stopped").unwrap();
        if let Some((head, rest)) = line.split_once(" on http://") {
            let env = if head.contains("[env.dev]") { "dev" } else { "prod" };
            addr.insert(env, rest.split_whitespace().next().unwrap().to_string());
        }
    }
    std::thread::spawn(move || lines.for_each(drop));
    let (dev, prod) = (&addr["dev"], &addr["prod"]);
    let ifc = std::fs::read(data_dir().join("wall_opening.ifc")).unwrap();
    // dev: uploads on, its own token
    let dev_auth = "Bearer dev-token-0123456789abcdef";
    assert_eq!(http(dev, "PUT", "/api/v1/files/x.ifc", &[("Authorization", dev_auth)], &ifc).0, 201);
    // prod: the dev token is not its token; uploads off; its folder only
    assert_eq!(http(prod, "GET", "/api/v1/models", &[("Authorization", dev_auth)], b"").0, 401);
    let prod_auth = "Bearer prod-token-0123456789abcdef";
    assert_eq!(http(prod, "PUT", "/api/v1/files/x.ifc", &[("Authorization", prod_auth)], &ifc).0, 403);
    let (_, _, models) = http(prod, "GET", "/api/v1/models", &[("Authorization", prod_auth)], b"");
    assert!(models.contains("building.ifc") && !models.contains("x.ifc"), "{models}");
    // behind a reverse proxy the Host is the public name
    let proxied = [("Authorization", prod_auth), ("Host", "bim.example.com"), ("Origin", "https://bim.example.com")];
    assert_eq!(http(prod, "GET", "/api/v1/models", &proxied, b"").0, 200);
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Platforms that pick the port (Render, Railway, Cloud Run, Heroku) say it in PORT.
#[test]
fn port_from_the_environment() {
    let out = common::ifcnext()
        .args(["serve", "--check", "--token", "a-random-token-of-32-characters!", "--root"])
        .arg(data_dir())
        .env("PORT", "18765")
        .env_remove("IFCNEXT_BIND")
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && printed.contains("0.0.0.0:18765"), "{printed}{}", String::from_utf8_lossy(&out.stderr));
}

/// A store that cannot be read stops the server at start-up, not at the first request.
#[test]
fn a_missing_bucket_fails_at_start_up() {
    let out = common::ifcnext().args(["serve", "--check", "--root", "s3://no-such-bucket/x"]).env("AWS_ENDPOINT_URL", "http://127.0.0.1:9").env_remove("IFCNEXT_TOKEN").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--root s3://no-such-bucket/x"), "{err}");
}

/// An environment behind a reverse proxy listens on 127.0.0.1 but is on the
/// internet: in ifcnext.toml every environment needs a token, or no_auth.
#[test]
fn config_environments_need_a_token() {
    let dir = tmp_root("config_token");
    let config = dir.join("ifcnext.toml");
    let check = |text: &str| {
        std::fs::write(&config, text).unwrap();
        let out = common::ifcnext().args(["serve", "--check", "--config"]).arg(&config).env_remove("IFCNEXT_TOKEN").output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let (code, err) = check("[env.prod]\nbind = \"127.0.0.1:0\"\nstore = \".\"\n");
    assert_eq!(code, Some(2));
    assert!(err.contains("[env.prod] refusing") && err.contains("no_auth = true"), "{err}");
    let (code, err) = check("[env.prod]\nbind = \"127.0.0.1:0\"\nstore = \".\"\ntoken = \"change-me\"\n");
    assert!(code == Some(2) && err.contains("placeholder"), "{err}");
    assert_eq!(check("[env.prod]\nbind = \"127.0.0.1:0\"\nstore = \".\"\nno_auth = true\n").0, Some(0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Projects, API keys with permissions over scopes (a project or a folder of
/// one), standard lists (limit, offset, search, sort_by, order, fields),
/// rate limits, and revoking a key.
#[test]
#[expect(clippy::too_many_lines, reason = "one story, step by step")]
fn projects_keys_and_rate_limits() {
    let dir = tmp_root("access");
    let token = "an-admin-token-of-32-characters-or-more";
    let s = common::launch(common::ifcnext().args(["serve", "--allow-upload", "--rate-limit", "1000", "--rate-limit-anonymous", "3", "--token", token, "--bind", LOCAL, "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN"));
    let a = &s.addr;
    let call = |key: &str, method: &str, path: &str, body: &[u8]| {
        let ct = if method == "PUT" { "application/octet-stream" } else { "application/json" };
        let (st, head, b) = http(a, method, path, &[("X-API-Key", key), ("Content-Type", ct)], body);
        (st, head, serde_json::from_str::<Value>(&b).unwrap_or(Value::Null))
    };
    let ifc = std::fs::read(data_dir().join("wall_opening.ifc")).unwrap();

    // projects: made by the admin (the server's token, here as X-API-Key)
    let (st, _, p) = call(token, "POST", "/api/v1/projects", br#"{"project_id":"hospital","project_name":"City hospital","description":"Phase 1"}"#);
    assert_eq!((st, p["project_name"].as_str(), p["model_count"].as_u64()), (201, Some("City hospital"), Some(0)), "{p}");
    assert!(p["created_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(call(token, "POST", "/api/v1/projects", br#"{"project_id":"hospital"}"#).0, 409);
    assert_eq!(call(token, "POST", "/api/v1/projects", br#"{"project_id":"Bad Id"}"#).0, 400);
    assert_eq!(call(token, "POST", "/api/v1/projects", br#"{"project_id":"school"}"#).0, 201);
    for (project, rest) in [("hospital", "Block%20A/ARC.ifc"), ("hospital", "Block%20A/STR.ifc"), ("hospital", "Block%20B/ARC.ifc"), ("school", "ARC.ifc")] {
        let (st, _, v) = call(token, "PUT", &format!("/api/v1/projects/{project}/models/{rest}"), &ifc);
        assert_eq!(st, 201, "{rest}: {v}");
    }
    assert_eq!(call(token, "PUT", "/api/v1/projects/nope/models/a.ifc", &ifc).0, 404, "a project must exist");
    let (_, _, v) = call(token, "GET", "/api/v1/projects/hospital", b"");
    assert_eq!(v["model_count"], 3, "{v}");
    let (_, _, v) = call(token, "GET", "/api/v1/projects?search=hosp&fields=project_id,model_count", b"");
    assert_eq!(v["data"], json!([{"project_id": "hospital", "model_count": 3}]), "{v}");

    // the standard list: limit, offset, search, sort_by, order, fields
    let (_, _, v) = call(token, "GET", "/api/v1/projects/hospital/models?under=Block%20A&sort_by=path&order=desc&limit=1", b"");
    assert_eq!(v["pagination"], json!({"total": 2, "limit": 1, "offset": 0, "returned": 1, "has_more": true, "next_offset": 1}), "{v}");
    assert_eq!(v["data"][0]["path"], "hospital/Block A/STR.ifc");
    assert_eq!(v["filters_applied"]["under"], "block a");
    let (_, _, v) = call(token, "GET", "/api/v1/projects/hospital/models?under=Block%20A&sort_by=path&order=desc&limit=1&offset=1", b"");
    assert_eq!((v["data"][0]["path"].as_str(), &v["pagination"]["has_more"], &v["pagination"]["next_offset"]), (Some("hospital/Block A/ARC.ifc"), &json!(false), &Value::Null));
    let (_, _, v) = call(token, "GET", "/api/v1/projects/hospital/models?search=arc&fields=path,name", b"");
    assert_eq!(v["data"], json!([{"name": "ARC.ifc", "path": "hospital/Block A/ARC.ifc"}, {"name": "ARC.ifc", "path": "hospital/Block B/ARC.ifc"}]), "{v}");
    let (_, _, v) = call(token, "GET", "/api/v1/projects/hospital/models/Block%20B", b"");
    assert_eq!(v["pagination"]["total"], 1, "a folder of the project: its models");
    let (_, _, v) = call(token, "GET", "/api/v1/projects/hospital/models?created_after=2000-01-01&created_before=2000-01-02", b"");
    assert_eq!(v["pagination"]["total"], 0);
    assert_eq!(call(token, "GET", "/api/v1/projects/hospital/models?sort_by=colour", b"").0, 400);
    let (st, _, v) = call(token, "PATCH", "/api/v1/projects/hospital", br#"{"project_name":"  "}"#);
    assert!(st == 400 && v["error"]["message"].as_str().unwrap().contains("is empty"), "{v}");
    assert_eq!(call(token, "GET", "/api/v1/projects/hospital/models?limit=5000", b"").0, 400);

    // a key that may read one folder of one project
    let (st, _, k) = call(token, "POST", "/api/v1/auth/api-keys", br#"{"name":"viewer","permissions":["read"],"scopes":["project:hospital/Block A"],"expires_in_days":30,"rate_limit":6}"#);
    assert_eq!(st, 201, "{k}");
    let viewer = k["api_key"].as_str().unwrap().to_string();
    assert!(viewer.starts_with("ifk_") && k.get("hash").is_none() && k["status"] == "active" && k["expires_at"].is_string(), "{k}");
    assert!(k["key_preview"].as_str().unwrap().ends_with(&viewer[viewer.len() - 4..]));
    let stored = std::fs::read_to_string(dir.join(format!(".ifcnext/keys/{}.json", k["key_id"].as_str().unwrap()))).unwrap();
    assert!(!stored.contains(viewer.rsplit('_').next().unwrap()), "only a hash is stored");
    let (st, head, me) = call(&viewer, "GET", "/api/v1/auth/status", b"");
    assert_eq!((st, me["auth_type"].as_str(), me["name"].as_str(), me["scopes"].clone()), (200, Some("api_key"), Some("viewer"), json!(["project:hospital/Block A"])));
    assert!(head.contains("ratelimit-limit: 6") && head.contains("ratelimit-remaining: 5"), "{head}");
    // Authorization: Bearer works too
    let (_, _, b) = http(a, "GET", "/api/v1/models", &[("Authorization", &format!("Bearer {viewer}"))], b"");
    let v: Value = serde_json::from_str(&b).unwrap();
    let seen: Vec<&str> = v["models"].as_array().unwrap().iter().map(|m| m["path"].as_str().unwrap()).collect();
    assert_eq!(seen, ["hospital/Block A/ARC.ifc", "hospital/Block A/STR.ifc"], "{v}");
    let (st, _, v) = call(&viewer, "GET", "/api/v1/projects", b"");
    assert_eq!((st, v["pagination"]["total"].as_u64()), (200, Some(1)), "only the projects it has a scope on");
    let (st, _, v) = call(&viewer, "GET", "/api/v1/projects/hospital/models/Block%20A/ARC.ifc/count?types=IfcWall", b"");
    assert_eq!((st, v), (200, json!({"count": 1})));
    let (st, _, v) = call(&viewer, "GET", "/api/v1/count?model=hospital/Block%20B/ARC.ifc&types=IfcWall", b"");
    assert_eq!((st, v["error"]["code"].as_str()), (403, Some("forbidden")), "another folder");
    assert_eq!(call(&viewer, "PUT", "/api/v1/projects/hospital/models/Block%20A/X.ifc", &ifc).0, 403, "read only");
    // the 7th request of the minute: over its own limit
    let (st, head, v) = call(&viewer, "GET", "/api/v1/auth/status", b"");
    assert_eq!((st, v["error"]["code"].as_str()), (429, Some("rate_limited")), "{head}");
    assert!(head.contains("retry-after: "), "{head}");

    // a key that may write a project, but not read another
    let (_, _, w) = call(token, "POST", "/api/v1/auth/api-keys", br#"{"name":"ci","permissions":"read,write","scopes":["project:hospital"]}"#);
    let writer = w["api_key"].as_str().unwrap().to_string();
    assert_eq!(call(&writer, "GET", "/api/v1/count?model=hospital/Block%20B/ARC.ifc&types=IfcWall", b"").0, 200);
    assert_eq!(call(&writer, "PUT", "/api/v1/projects/hospital/models/Block%20C/MEP.ifc", &ifc).0, 201);
    let (st, _, v) = call(&writer, "GET", "/api/v1/count?model=school/ARC.ifc&types=IfcWall", b"");
    assert_eq!((st, v["error"]["code"].as_str()), (403, Some("forbidden")), "{v}");
    assert_eq!(call(&writer, "PUT", "/api/v1/files/school/x.ifc", &ifc).0, 403, "uploads outside its scopes");
    assert_eq!(call(&writer, "GET", "/api/v1/projects/school", b"").0, 404, "a project it may not see");
    let school_id = call(token, "GET", "/api/v1/projects/school/models/ARC.ifc", b"").2["id"].as_str().unwrap().to_string();
    assert_eq!(call(&writer, "GET", &format!("/api/v1/files/{school_id}"), b"").0, 403, "by id too");
    assert_eq!(call(&writer, "GET", &format!("/api/v1/info?model={school_id}"), b"").0, 403, "by id too");
    assert_eq!(call(&writer, "POST", "/api/v1/projects", br#"{"project_id":"x"}"#).0, 403, "projects need admin");
    assert_eq!(call(&writer, "GET", "/api/v1/auth/api-keys", b"").0, 403, "keys need admin");
    // versions: newest first, version_from / version_to, a version's bytes
    call(&writer, "PUT", "/api/v1/projects/hospital/models/Block%20C/MEP.ifc", &ifc);
    call(&writer, "PUT", "/api/v1/projects/hospital/models/Block%20C/MEP.ifc", &ifc);
    let (_, _, v) = call(&writer, "GET", "/api/v1/projects/hospital/models/Block%20C/MEP.ifc", b"");
    assert_eq!((v["version"].as_u64(), v["version_count"].as_u64()), (Some(3), Some(3)), "{v}");
    let (_, _, v) = call(&writer, "GET", "/api/v1/projects/hospital/models/Block%20C/MEP.ifc/versions?version_from=2&fields=version", b"");
    assert_eq!((v["data"].clone(), v["latest_version"].as_u64()), (json!([{"version": 3}, {"version": 2}]), Some(3)), "{v}");
    let (st, _, _) = http(a, "GET", "/api/v1/projects/hospital/models/Block%20C/MEP.ifc/content?version=1", &[("X-API-Key", &writer)], b"");
    assert_eq!(st, 200);
    assert_eq!(call(&writer, "DELETE", "/api/v1/projects/hospital/models/Block%20C/MEP.ifc?version=1", b"").0, 200);
    // MCP sees what the key may see
    let (_, _, v) = http(a, "POST", "/mcp", &[("X-API-Key", &writer), ("Content-Type", "application/json")], json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ifc_count","arguments":{"model":"school/ARC.ifc","types":["IfcWall"]}}}).to_string().as_bytes());
    assert!(v.contains("may not read"), "{v}");

    // a project with models is deleted only with cascade
    assert_eq!(call(token, "DELETE", "/api/v1/projects/school", b"").0, 409);
    let (st, _, v) = call(token, "DELETE", "/api/v1/projects/school?cascade=true", b"");
    assert_eq!((st, v["models_deleted"].as_u64()), (200, Some(1)), "{v}");
    assert_eq!(call(token, "GET", "/api/v1/projects/school", b"").0, 404);
    // a revoked key stops working at once
    let (st, _, v) = call(token, "DELETE", &format!("/api/v1/auth/api-keys/{}", w["key_id"].as_str().unwrap()), b"");
    assert_eq!((st, v["status"].as_str()), (200, Some("success")));
    assert_eq!(call(&writer, "GET", "/api/v1/auth/status", b"").0, 401);
    let (_, _, keys) = call(token, "GET", "/api/v1/auth/api-keys", b"");
    assert_eq!((keys["pagination"]["total"].as_u64(), keys["data"][0]["name"].as_str()), (Some(1), Some("viewer")));
    // wrong keys are counted per address (here 3 a minute): guessing is slow
    let codes: Vec<u16> = (0..4).map(|_| call("ifk_0000000000000000_nope", "GET", "/api/v1/auth/status", b"").0).collect();
    assert_eq!(codes, [401, 401, 429, 429], "the revoked key above was the first of the 3");
    drop(s);

    // the command line manages the same store
    let out = common::ifcnext().args(["keys", "create", "--name", "cli", "--scope", "project:hospital", "--root"]).arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let made: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(made["api_key"].as_str().unwrap().starts_with("ifk_") && made["permissions"] == json!(["read"]));
    let out = common::ifcnext().args(["keys", "list", "--root"]).arg(&dir).output().unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap()["pagination"]["total"], 2);
    let out = common::ifcnext().args(["keys", "create", "--name", "x", "--scope", "project:nope", "--root"]).arg(&dir).output().unwrap();
    assert!(!out.status.success(), "a scope on a project that does not exist");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The admin logs in with the username and password of the configuration and
/// gets an access token: the server's rights for 12 hours, on every server of
/// the store and after a restart, until the password changes.
#[test]
fn admin_login() {
    let dir = tmp_root("login");
    std::fs::copy(data_dir().join("wall_opening.ifc"), dir.join("wall_opening.ifc")).unwrap();
    let serve = |password: &str| {
        common::launch(
            common::ifcnext()
                .args(["serve", "--bind", LOCAL, "--root"])
                .arg(&dir)
                .env_remove("IFCNEXT_TOKEN")
                .env("IFCNEXT_ADMIN_USER", "admin")
                .env("IFCNEXT_ADMIN_PASSWORD", password),
        )
    };
    let s = serve("a long admin password");
    let a = &s.addr;
    let login = |user: &str, password: &str| {
        let (st, head, b) = http(a, "POST", "/api/v1/auth/login", &[("Content-Type", "application/json")], json!({"username": user, "password": password}).to_string().as_bytes());
        (st, head, serde_json::from_str::<Value>(&b).unwrap_or(Value::Null))
    };
    let with = |token: &str, method: &str, path: &str, body: &[u8]| {
        let (st, _, b) = http(a, method, path, &[("X-API-Key", token), ("Content-Type", "application/json")], body);
        (st, serde_json::from_str::<Value>(&b).unwrap_or(Value::Null))
    };

    // a login makes the server ask for credentials, without a token too
    assert_eq!(get(a, "/api/v1/models").0, 401);
    assert_eq!(login("admin", "wrong password!").0, 401);
    assert_eq!(login("Admin", "a long admin password").0, 401, "the username is exact");
    let (st, head, v) = login("admin", "a long admin password");
    assert_eq!((st, v["token_type"].as_str(), v["expires_in"].as_u64(), v["username"].as_str()), (200, Some("bearer"), Some(43200), Some("admin")), "{v}");
    assert!(head.contains("ratelimit-limit: 10"), "login attempts are counted: {head}");
    let token = v["access_token"].as_str().unwrap().to_string();
    assert!(token.starts_with("ifa_"));

    // the token is the server's rights: status, projects, keys; X-API-Key or Bearer
    let (st, me) = with(&token, "GET", "/api/v1/auth/status", b"");
    assert_eq!((st, me["auth_type"].as_str(), me["username"].as_str(), me["auth_enabled"].as_bool()), (200, Some("admin_login"), Some("admin"), Some(true)), "{me}");
    let (_, _, b) = http(a, "GET", "/api/v1/count?model=wall_opening.ifc&types=IfcWall", &[("Authorization", &format!("Bearer {token}"))], b"");
    assert_eq!(serde_json::from_str::<Value>(&b).unwrap(), json!({"count": 1}));
    assert_eq!(with(&token, "POST", "/api/v1/projects", br#"{"project_id":"hospital"}"#).0, 201);
    let (st, k) = with(&token, "POST", "/api/v1/auth/api-keys", br#"{"name":"member","scopes":["project:hospital"]}"#);
    assert_eq!(st, 201, "the admin gives members API keys: {k}");
    let member = k["api_key"].as_str().unwrap().to_string();
    assert_eq!(with(&member, "GET", "/api/v1/count?model=wall_opening.ifc&types=IfcWall", b"").0, 403, "a member's key keeps to its scopes");
    // forged, cut or unknown tokens are refused
    let mut forged = token.clone();
    let last = forged.pop().unwrap();
    forged.push(if last == '0' { '1' } else { '0' });
    assert_eq!(with(&forged, "GET", "/api/v1/auth/status", b"").0, 401);
    assert_eq!(with(&token[..token.len() - 8], "GET", "/api/v1/auth/status", b"").0, 401);
    assert_eq!(with("ifa_99999999999_00_00", "GET", "/api/v1/auth/status", b"").0, 401);
    assert_eq!(http(a, "GET", "/api/v1/auth/login", &[], b"").0, 405);
    assert_eq!(http(a, "POST", "/api/v1/auth/login", &[("Content-Type", "text/plain")], b"admin").0, 415);
    // ten attempts a minute per address, right or wrong (4 made above): guessing is slow
    let codes: Vec<u16> = (0..7).map(|_| login("admin", "guess guess guess").0).collect();
    assert_eq!(codes, [401, 401, 401, 401, 401, 401, 429], "{codes:?}");
    drop(s);

    // after a restart the token still works (the signing secret is in the store) ...
    let s = serve("a long admin password");
    let (st, _, _) = http(&s.addr, "GET", "/api/v1/auth/status", &[("X-API-Key", &token)], b"");
    assert_eq!(st, 200, "the same store, the same password");
    drop(s);
    // ... and a new password ends it
    let s = serve("another long admin password");
    assert_eq!(http(&s.addr, "GET", "/api/v1/auth/status", &[("X-API-Key", &token)], b"").0, 401);
    drop(s);

    // a reachable server refuses a short password, and a half-configured login
    let run = |envs: &[(&str, &str)]| {
        let mut c = common::ifcnext();
        c.args(["serve", "--bind", "0.0.0.0:0", "--root"]).arg(&dir).env_remove("IFCNEXT_TOKEN").env_remove("IFCNEXT_ADMIN_USER").env_remove("IFCNEXT_ADMIN_PASSWORD");
        for (k, v) in envs {
            c.env(k, v);
        }
        let o = c.output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stderr).to_string())
    };
    let (ok, err) = run(&[("IFCNEXT_ADMIN_USER", "admin"), ("IFCNEXT_ADMIN_PASSWORD", "short")]);
    assert!(!ok && err.contains("shorter than 12"), "{err}");
    let (ok, err) = run(&[("IFCNEXT_ADMIN_USER", "admin")]);
    assert!(!ok && err.to_lowercase().contains("admin"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Clients behind a proxy have a limit each: one that guesses passwords does
/// not keep the admin out. (The connections of the test come from this machine,
/// as those of a proxy here; 10.0.0.9 is one in front of it.)
#[test]
fn login_attempts_are_counted_per_client_behind_a_proxy() {
    let dir = tmp_root("proxied_login");
    let s = common::launch(
        common::ifcnext()
            .args(["serve", "--bind", LOCAL, "--trusted-proxies", "10.0.0.0/24", "--root"])
            .arg(&dir)
            .env_remove("IFCNEXT_TOKEN")
            .env("IFCNEXT_ADMIN_USER", "admin")
            .env("IFCNEXT_ADMIN_PASSWORD", "a long admin password"),
    );
    let login = |forwarded: &str, password: &str| {
        let body = json!({"username": "admin", "password": password}).to_string();
        http(&s.addr, "POST", "/api/v1/auth/login", &[("Content-Type", "application/json"), ("X-Forwarded-For", forwarded)], body.as_bytes()).0
    };
    // the client is 203.0.113.7, whatever it writes in the header itself
    let codes: Vec<u16> = (0..11).map(|i| login(&format!("1.1.1.{i}, 203.0.113.7, 10.0.0.9"), "guess guess guess")).collect();
    assert_eq!(codes, [401, 401, 401, 401, 401, 401, 401, 401, 401, 401, 429]);
    assert_eq!(login("198.51.100.4, 10.0.0.9", "a long admin password"), 200);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The value of a response header (case-insensitive name).
fn head_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim()))
}

/// What a browser viewer needs from the server: files with their length,
/// tag and date, HEAD, byte ranges and 304; signed download links that need no
/// header; every property of an element and the fields to choose from; a
/// converted model that is not made again for the same version.
#[test]
#[expect(clippy::too_many_lines, reason = "one story, step by step")]
fn viewer_downloads() {
    let dir = tmp_root("viewer");
    std::fs::copy(data_dir().join("wall_opening.ifc"), dir.join("local.ifc")).unwrap();
    let bytes = std::fs::read(data_dir().join("wall_opening.ifc")).unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let len = bytes.len();
    let token = "viewer-token-0123456789";
    let s = common::launch(
        common::ifcnext().args(["serve", "--bind", LOCAL, "--allow-upload", "--cors", "http://app.test", "--root"]).arg(&dir).env("IFCNEXT_TOKEN", token).env_remove("IFCNEXT_ADMIN_USER"),
    );
    let a = &s.addr;
    let auth = format!("Bearer {token}");
    let with = |method: &str, path: &str, extra: &[(&str, &str)]| {
        let mut h = vec![("Authorization", auth.as_str())];
        h.extend_from_slice(extra);
        http(a, method, path, &h, b"")
    };
    let (st, _, b) = http(a, "POST", "/api/v1/projects", &[("Authorization", &auth), ("Content-Type", "application/json")], br#"{"project_id":"p"}"#);
    assert_eq!(st, 201, "{b}");
    let (st, _, b) = http(a, "PUT", "/api/v1/projects/p/models/a.ifc", &[("Authorization", &auth), ("Content-Type", "application/octet-stream")], &bytes);
    assert_eq!(st, 201, "{b}");
    let id = serde_json::from_str::<Value>(&b).unwrap()["id"].as_str().unwrap().to_string();
    let content = "/api/v1/projects/p/models/a.ifc/content";

    // the whole file: its length, a tag, a date; latest by path: ask again each time
    let (st, head, body) = with("GET", content, &[]);
    assert_eq!((st, body.len()), (200, len), "{head}");
    assert_eq!(head_value(&head, "Content-Length"), Some(len.to_string().as_str()), "{head}");
    assert_eq!(head_value(&head, "Accept-Ranges"), Some("bytes"));
    assert_eq!(head_value(&head, "Cache-Control"), Some("private, no-cache"));
    assert!(head_value(&head, "Last-Modified").is_some_and(|d| d.ends_with(" GMT")), "{head}");
    let etag = head_value(&head, "ETag").unwrap().to_string();
    assert!(etag.starts_with('"') && etag.len() > 10, "{etag}");
    // by id: one version, which never changes
    let (_, head, _) = with("GET", &format!("/api/v1/files/{id}/content"), &[]);
    assert_eq!(head_value(&head, "Cache-Control"), Some("private, max-age=31536000, immutable"));
    // HEAD: the same headers, no body
    let (st, head, body) = with("HEAD", content, &[]);
    assert_eq!((st, body.as_str(), head_value(&head, "ETag")), (200, "", Some(etag.as_str())), "{head}");
    assert_eq!(head_value(&head, "Content-Length"), Some(len.to_string().as_str()));
    // the client has it: 304, also when it has the gzip (the same version)
    assert_eq!(with("GET", content, &[("If-None-Match", &etag)]).0, 304);
    let (st, head, _) = with("GET", content, &[("Accept-Encoding", "gzip")]);
    let gz_tag = head_value(&head, "ETag").unwrap().to_string();
    assert_eq!((st, head_value(&head, "Content-Encoding")), (200, Some("gzip")), "{head}");
    assert!(gz_tag != etag && head_value(&head, "Content-Length").is_some_and(|n| n.parse::<usize>().unwrap() < len), "{head}");
    assert_eq!(with("GET", content, &[("If-None-Match", &gz_tag)]).0, 304);
    assert_eq!(with("GET", content, &[("If-None-Match", "\"other\"")]).0, 200);
    // byte ranges, of the IFC file (also when gzip is accepted)
    let (st, head, body) = with("GET", content, &[("Range", "bytes=0-9"), ("Accept-Encoding", "gzip")]);
    assert_eq!((st, body.as_str(), head_value(&head, "Content-Range")), (206, &text[..10], Some(format!("bytes 0-9/{len}").as_str())), "{head}");
    assert!(head_value(&head, "Content-Encoding").is_none());
    let (st, _, body) = with("GET", content, &[("Range", "bytes=-6")]);
    assert_eq!((st, body.as_str()), (206, &text[len - 6..]));
    let (st, _, body) = with("GET", content, &[("Range", &format!("bytes={}-", len - 3))]);
    assert_eq!((st, body.as_str()), (206, &text[len - 3..]));
    let (st, head, _) = with("GET", content, &[("Range", &format!("bytes={len}-"))]);
    assert_eq!((st, head_value(&head, "Content-Range")), (416, Some(format!("bytes */{len}").as_str())));
    assert_eq!(with("GET", content, &[("Range", "bytes=0-1,4-5")]).0, 200, "several ranges: the whole file");
    assert_eq!(with("GET", content, &[("Range", "bytes=0-9"), ("If-Range", "\"old\"")]).0, 200, "another version: the whole file");
    // a model of the folder (not uploaded): the same
    let (st, head, body) = with("GET", "/api/v1/files/local.ifc/content", &[("Range", "bytes=0-3")]);
    assert_eq!((st, body.as_str()), (206, &text[..4]), "{head}");
    let local_tag = with("GET", "/api/v1/files/local.ifc/content", &[]).1;
    let local_tag = head_value(&local_tag, "ETag").unwrap().to_string();
    assert_eq!(with("HEAD", "/api/v1/files/local.ifc/content", &[("If-None-Match", &local_tag)]).0, 304);
    // a browser may read these headers, and send Range
    let (_, head, _) = http(a, "OPTIONS", content, &[("Origin", "http://app.test"), ("Access-Control-Request-Method", "GET"), ("Access-Control-Request-Headers", "range,authorization")], b"");
    assert!(head_value(&head, "Access-Control-Allow-Headers").is_some_and(|v| v.contains("Range")), "{head}");
    assert!(head_value(&head, "Access-Control-Allow-Methods").is_some_and(|v| v.contains("HEAD")), "{head}");
    let (_, head, _) = with("GET", content, &[("Origin", "http://app.test")]);
    assert!(head_value(&head, "Access-Control-Expose-Headers").is_some_and(|v| v.contains("ETag") && v.contains("Content-Range") && v.contains("Content-Encoding")), "{head}");

    // a signed link: a URL that needs no header, for that version only
    let (st, _, b) = with("GET", "/api/v1/projects/p/models/a.ifc/link", &[]);
    let l: Value = serde_json::from_str(&b).unwrap();
    assert_eq!((st, l["expires_in"].as_u64()), (200, Some(900)), "{l}");
    let path = l["path"].as_str().unwrap().to_string();
    assert!(path.starts_with(&format!("/api/v1/files/{id}/content?expires=")) && l["url"].as_str().unwrap().ends_with(&path), "{l}");
    let (st, head, body) = http(a, "GET", &path, &[], b"");
    assert_eq!((st, body.len(), head_value(&head, "Cache-Control")), (200, len, Some("private, max-age=31536000, immutable")), "{head}");
    assert_eq!(http(a, "HEAD", &path, &[], b"").0, 200);
    assert_eq!(http(a, "GET", &path, &[("Range", "bytes=0-9")], b"").0, 206);
    let forged = format!("{}0", &path[..path.len() - 1]);
    let forged = if forged == path { format!("{}1", &path[..path.len() - 1]) } else { forged };
    assert_eq!(http(a, "GET", &forged, &[], b"").0, 401);
    let elsewhere = path.replace(&format!("/files/{id}/content"), "/files/local.ifc/content");
    assert_eq!(http(a, "GET", &elsewhere, &[], b"").0, 401, "a link is for its own path");
    let not_content = path.replace("/content?", "?");
    assert_eq!(http(a, "GET", &not_content, &[], b"").0, 401);
    assert_eq!(http(a, "DELETE", &path, &[], b"").0, 401);
    assert_eq!(http(a, "GET", &format!("/api/v1/files/{id}/content?expires=99999999999"), &[], b"").0, 401, "half a link");
    // a link for a short time ends
    let (_, _, b) = with("GET", "/api/v1/files/local.ifc/link?expires_in=1", &[]);
    let short = serde_json::from_str::<Value>(&b).unwrap()["path"].as_str().unwrap().to_string();
    assert!(short.starts_with("/api/v1/files/local.ifc/content?"), "{short}");
    assert_eq!(http(a, "GET", &short, &[], b"").0, 200);
    std::thread::sleep(std::time::Duration::from_millis(2100));
    assert_eq!(http(a, "GET", &short, &[], b"").0, 401, "expired");
    assert_eq!(with("GET", "/api/v1/files/local.ifc/link?expires_in=0", &[]).0, 400);
    assert_eq!(with("GET", "/api/v1/files/local.ifc/link?expires_in=86401", &[]).0, 400);
    assert_eq!(http(a, "GET", "/api/v1/files/local.ifc/link", &[], b"").0, 401, "a link needs credentials");
    // an API key may link only what it may read
    let (_, _, b) = http(a, "POST", "/api/v1/auth/api-keys", &[("Authorization", &auth), ("Content-Type", "application/json")], br#"{"name":"m","scopes":["project:p"],"permissions":["read"]}"#);
    let key = serde_json::from_str::<Value>(&b).unwrap()["api_key"].as_str().unwrap().to_string();
    assert_eq!(http(a, "GET", "/api/v1/projects/p/models/a.ifc/link", &[("X-API-Key", &key)], b"").0, 200);
    assert_eq!(http(a, "GET", "/api/v1/files/local.ifc/link", &[("X-API-Key", &key)], b"").0, 403);
    // a rules file is read only where the caller may read, and never from .ifcnext
    let rules = r#"{"rules": [{"id": "W1", "types": "IfcWall", "check": "[Name] is not null"}]}"#;
    std::fs::write(dir.join("rules.json"), rules).unwrap();
    std::fs::create_dir_all(dir.join("p")).unwrap();
    std::fs::write(dir.join("p/rules.json"), rules).unwrap();
    let validate = |key: &str, file: &str| {
        let body = json!({"model": "p/a.ifc", "rules_file": file}).to_string();
        let (st, _, b) = http(a, "POST", "/api/v1/validate", &[("X-API-Key", key), ("Content-Type", "application/json")], body.as_bytes());
        (st, b)
    };
    assert_eq!(validate(&key, "p/rules.json").0, 200, "in the key's scope");
    assert_eq!(validate(&key, "rules.json").0, 403, "out of the key's scope");
    for hidden in [".ifcnext/login/secret.json", "p/../.ifcnext/login/secret.json", ".IFCNEXT/login/secret.json"] {
        let (st, b) = validate(&key, hidden);
        assert_eq!(st, 403, "{hidden}: {b}");
        assert!(!b.contains("secret\""), "{b}");
    }
    assert_eq!(validate(token, ".ifcnext/login/secret.json").0, 403, "not even with the server's token");

    // every property of an element; the fields there are to choose from
    let (st, _, b) = with("GET", "/api/v1/projects/p/models/a.ifc/props?types=IfcWall", &[]);
    let p: Value = serde_json::from_str(&b).unwrap();
    assert_eq!((st, &p[0]["type"], p.as_array().map(Vec::len)), (200, &json!("IFCWALL"), Some(1)), "{p}");
    let wall = p[0]["id"].as_u64().unwrap();
    assert!(p[0]["properties"].as_object().is_some_and(|o| !o.is_empty()), "{p}");
    let (_, _, b) = with("GET", &format!("/api/v1/props?model=p/a.ifc&ids={wall},999999"), &[]);
    let by_id: Value = serde_json::from_str(&b).unwrap();
    assert_eq!((&by_id[0], &by_id[1]), (&p[0], &Value::Null));
    assert_eq!(with("GET", "/api/v1/props?model=p/a.ifc&limit=5000", &[]).0, 400);
    let (st, _, b) = with("GET", "/api/v1/projects/p/models/a.ifc/fields?types=IfcWall", &[]);
    let f: Value = serde_json::from_str(&b).unwrap();
    assert_eq!((st, &f["elements"]), (200, &json!(1)), "{f}");
    assert!(f["properties"].as_array().unwrap().iter().any(|x| x["field"] == "Qto_WallBaseQuantities.Length"), "{f}");
    assert_eq!(http(a, "GET", "/api/v1/props?model=local.ifc&types=IfcWall", &[("X-API-Key", &key)], b"").0, 403, "scopes apply");

    // a converted model is the same file for the same version and arguments
    let glb = "/api/v1/projects/p/models/a.ifc/convert?format=glb";
    let (st, head, _) = with("GET", glb, &[]);
    let gt = head_value(&head, "ETag").unwrap().to_string();
    assert_eq!(st, 200, "{head}");
    assert_eq!(with("GET", glb, &[("If-None-Match", &gt)]).0, 304);
    let (st, head, _) = with("GET", &format!("{glb}&types=IfcWall"), &[("If-None-Match", &gt)]);
    assert!(st == 200 && head_value(&head, "ETag") != Some(gt.as_str()), "other arguments, another file: {head}");
    // a new version, another file
    let (st, _, _) = http(a, "PUT", "/api/v1/projects/p/models/a.ifc", &[("Authorization", &auth), ("Content-Type", "application/octet-stream")], text.replace("'Slab'", "'Slab 2'").as_bytes());
    assert_eq!(st, 201);
    assert_eq!(with("GET", glb, &[("If-None-Match", &gt)]).0, 200);
    assert_eq!(with("GET", content, &[("If-None-Match", &etag)]).0, 200, "the path names the new version");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_and_mcp_validate() {
    // a served folder of its own, with a rule set next to the model
    let root = tmp_root("validate");
    std::fs::copy(data_dir().join("wall_opening.ifc"), root.join("m.ifc")).unwrap();
    std::fs::create_dir_all(root.join("rules")).unwrap();
    std::fs::write(root.join("rules/walls.json"), r#"{"name": "walls", "rules": [{"id": "W1", "types": "IfcWall", "check": "[Tag] is not null", "message": "{[Name]} has no tag"}]}"#).unwrap();
    let s = common::launch(common::ifcnext().args(["serve", "--root"]).arg(&root).args(["--bind", LOCAL]).env_remove("IFCNEXT_TOKEN"));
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
