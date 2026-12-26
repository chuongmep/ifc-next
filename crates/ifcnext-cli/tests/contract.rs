//! Every front end gives the answer of the shared operation (`ifcnext_ops`): HTTP, MCP and
//! the CLI are compared with it, operation by operation. The browser module has the same
//! test in `ifcnext-wasm`.
//!
//! A new model operation fails here until it has a row in [`cases`], and is reachable from
//! MCP or listed in [`NOT_IN_MCP`].
#[path = "common/client.rs"]
mod client;
mod common;

use client::{get, http, rpc, JSON};
use common::{Server, LOCAL};
use ifcnext_ops::{ops, Object};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MODEL: &str = "wall_opening.ifc";

/// Model operations with no MCP tool of their own. Remove an entry when its tool is added.
const NOT_IN_MCP: &[&str] = &["props", "units", "materials", "entities"];

/// One request per model operation, as its arguments without `op` and `model`.
fn cases() -> Vec<(&'static str, Value)> {
    vec![
        ("info", json!({"top": 3})),
        ("get", json!({"ids": [100, 99999]})),
        ("count", json!({"types": ["IfcWall"], "where": ["storey=Level 1"]})),
        ("group", json!({"types": ["IfcWall", "IfcSlab"], "by": ["storey"]})),
        ("tree", json!({})),
        ("props", json!({"ids": [100, 300, 99999]})),
        ("fields", json!({"types": ["IfcWall"]})),
        ("units", json!({"fields": ["Qto_WallBaseQuantities.Length"]})),
        ("materials", json!({"types": ["IfcWall"]})),
        // with a limit: MCP lists fewer clashes than the operation when none is given
        ("clash", json!({"tests": [{"name": "all", "kind": "hard", "limit": 10}]})),
        ("convert", json!({"format": "csv"})),
        ("validate", json!({"rules": [{"id": "R", "types": "IfcWall", "check": "[Tag] is not null"}]})),
        ("evaluate", json!({"types": ["IfcWall"], "formula": "[Name]"})),
        ("entities", json!({"type": "IFCWALL"})),
        ("elements", json!({"types": ["IfcWall", "IfcSlab"], "select": ["id", "name", "storey"]})),
    ]
}

/// The name of an entry of `model_ops`, and whether it streams records (`"elements (stream)"`).
fn op_name(listed: &str) -> (&str, bool) {
    match listed.strip_suffix(" (stream)") {
        Some(name) => (name, true),
        None => (listed, false),
    }
}

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../ifcnext-core/tests/data")
}

fn serve() -> Server {
    common::launch(common::ifcnext().args(["serve", "--root"]).arg(data_dir()).args(["--bind", LOCAL]).env_remove("IFCNEXT_TOKEN"))
}

fn open(path: &Path) -> Arc<dyn Object> {
    ops::new_object("open", &json!({"path": path.to_str().unwrap()})).unwrap()
}

/// The answer of the shared operation: the reply, or the list of records of a stream.
fn expected(model: &Arc<dyn Object>, op: &str, streams: bool, args: &Value) -> Value {
    let parse = |out: ifcnext_ops::Out| serde_json::from_slice::<Value>(&out.json).unwrap();
    if streams {
        model.clone().stream(op, args, &[]).unwrap().map(|r| parse(r.unwrap())).collect()
    } else {
        parse(model.call(op, args, &[]).unwrap())
    }
}

fn with(args: &Value, key: &str, value: Value) -> Value {
    let mut args = args.clone();
    args[key] = value;
    args
}

/// `v` without the run times (`ms`, `mesh_ms`), which differ from run to run.
fn timeless(mut v: Value) -> Value {
    match &mut v {
        Value::Object(o) => {
            o.retain(|k, _| k != "ms" && k != "mesh_ms");
            o.values_mut().for_each(|x| *x = timeless(x.take()));
        }
        Value::Array(a) => a.iter_mut().for_each(|x| *x = timeless(x.take())),
        _ => {}
    }
    v
}

fn records(ndjson: &str) -> Value {
    ndjson.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect()
}

/// JSON output of the CLI.
fn cli_json(args: &[&str]) -> Value {
    let o = common::ifcnext().args(["-f", "json"]).args(args).output().unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&o.stdout)))
}

#[test]
fn every_model_operation_has_a_case() {
    let version = ops::version();
    let mut listed: Vec<&str> = version["model_ops"].as_array().unwrap().iter().map(|o| op_name(o.as_str().unwrap()).0).collect();
    let mut tested: Vec<&str> = cases().iter().map(|c| c.0).collect();
    listed.sort_unstable();
    tested.sort_unstable();
    assert_eq!(tested, listed);
}

#[test]
fn http_answers_as_the_operations() {
    let server = serve();
    let model = open(&data_dir().join(MODEL));
    let (status, version) = get(&server.addr, "/api/v1/version");
    assert_eq!((status, &version["model_ops"]), (200, &ops::version()["model_ops"]));
    for (op, args) in cases() {
        let streams = version["model_ops"].as_array().unwrap().iter().any(|o| op_name(o.as_str().unwrap()) == (op, true));
        let body = with(&args, "model", json!(MODEL)).to_string();
        let (status, _, reply) = http(&server.addr, "POST", &format!("/api/v1/{op}"), JSON, body.as_bytes());
        assert_eq!(status, 200, "{op}: {reply}");
        if op == "convert" {
            // without `output`, the reply is the converted file itself
            assert_eq!(reply.as_bytes(), model.call(op, &args, &[]).unwrap().bin, "{op}");
            continue;
        }
        let got = if streams { records(&reply) } else { serde_json::from_str(&reply).unwrap() };
        assert_eq!(timeless(got), timeless(expected(&model, op, streams, &args)), "{op}");
    }
}

#[test]
fn mcp_answers_as_the_operations() {
    let server = serve();
    let model = open(&data_dir().join(MODEL));
    let tools = rpc(&server.addr, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    let tools: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    for (op, args) in cases() {
        let tool = format!("ifc_{op}");
        if op == "convert" {
            // it writes a file, so a read-only server does not list it (tested in serve.rs)
            assert!(!tools.contains(&tool.as_str()));
            continue;
        }
        assert_eq!(tools.contains(&tool.as_str()), !NOT_IN_MCP.contains(&op), "{op}: add its tool, or update NOT_IN_MCP");
        if NOT_IN_MCP.contains(&op) {
            continue;
        }
        let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": with(&args, "model", json!(MODEL))}});
        let reply = rpc(&server.addr, call);
        assert_eq!(reply["result"]["isError"], false, "{op}: {reply}");
        let mut got = reply["result"]["structuredContent"].clone();
        if op == "group" {
            // what the tool adds, as it may leave groups out
            let added = got.as_object_mut().unwrap();
            assert_eq!((added.remove("groups"), added.remove("truncated")), (Some(json!(1)), Some(json!(false))));
        }
        if op == "info" {
            let added = got.as_object_mut().unwrap();
            assert_eq!((added.remove("project"), added.remove("units").unwrap()["LENGTHUNIT"].is_string()), (Some(json!("Demo École")), true));
        }
        if op == "fields" {
            let added = got.as_object_mut().unwrap();
            added.remove("truncated");
            let total = added.remove("total").unwrap();
            let list = added["properties"].as_array_mut().unwrap();
            assert_eq!(total, list.len());
            let units: Vec<Value> = list.iter_mut().filter_map(|p| p.as_object_mut().unwrap().remove("unit")).collect();
            assert!(!units.is_empty());
        }
        if op == "tree" {
            // an outline: the elements are counted, not listed (tested in serve.rs)
            assert_eq!(got["tree"][0]["id"], expected(&model, op, false, &args)[0]["id"]);
            continue;
        }
        // lists come wrapped in an object: MCP results are objects
        let got = match op {
            "get" => got["entities"].clone(),
            "elements" => got["records"].clone(),
            _ => got,
        };
        assert_eq!(timeless(got), timeless(expected(&model, op, op == "elements", &args)), "{op}");
    }
}

#[test]
fn cli_answers_as_the_operations() {
    let path = data_dir().join(MODEL);
    let (model, file) = (open(&path), path.to_str().unwrap());
    let op = |name: &str, args: Value| expected(&model, name, name == "elements", &args);

    assert_eq!(cli_json(&["tree", file]), op("tree", json!({})));
    assert_eq!(cli_json(&["fields", file, "-t", "IfcWall"]), op("fields", json!({"types": ["IfcWall"]})));
    assert_eq!(cli_json(&["props", file, "--id", "100,300"]), op("props", json!({"ids": [100, 300]})));
    let elements = cli_json(&["elements", file, "--type", "IfcWall", "--select", "id,name,storey"]);
    assert_eq!(elements, op("elements", json!({"types": ["IfcWall"], "select": ["id", "name", "storey"]})));
    // `info` adds what only the CLI knows to the operation's reply
    let info = cli_json(&["info", file, "--top", "3"]);
    for (key, value) in op("info", json!({"top": 3})).as_object().unwrap() {
        assert_eq!(&info[key], value, "info {key}");
    }
}

/// The one known difference: for an object without a GlobalId or a name, `ifcnext props`
/// writes `""` where the operation answers `null`.
#[test]
fn props_of_an_object_without_a_name() {
    let path = std::env::temp_dir().join(format!("ifcnext-contract-{}.ifc", std::process::id()));
    let text = std::fs::read_to_string(data_dir().join(MODEL)).unwrap();
    let unnamed = text.replace("$,'Wall ''A'''", "$,$");
    assert_ne!(text, unnamed);
    std::fs::write(&path, unnamed).unwrap();
    let model = open(&path);
    let from_op = expected(&model, "props", false, &json!({"ids": [100]}));
    let from_cli = cli_json(&["props", path.to_str().unwrap(), "--id", "100"]);
    drop(model); // unmaps the file, so that Windows can delete it
    let _ = std::fs::remove_file(&path);
    assert_eq!(from_op[0]["name"], Value::Null);
    assert_eq!(from_cli[0]["name"], "");
    assert_eq!(from_op[0]["properties"], from_cli[0]["properties"]);
}
