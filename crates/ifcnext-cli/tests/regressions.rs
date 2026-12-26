//! Regression tests for bugs found in the CLI, the HTTP API and the MCP server.
//! Every server binds 127.0.0.1 on an ephemeral port and is killed on drop.
mod common;

use common::{Server, LOCAL};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ifcnext-core/tests/data").join(name)
}

fn tmp_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ifcnext_reg_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `convert` ended with 0, as if all were well, when no element could be built.
#[test]
fn a_3d_file_in_which_every_element_failed_is_no_success() {
    let dir = tmp_root("all_failed");
    let text = std::fs::read_to_string(data("wall_opening.ifc")).unwrap();
    let broken = dir.join("broken.ifc");
    // the solids lose their profiles
    std::fs::write(&broken, text.replace("IFCEXTRUDEDAREASOLID(#", "IFCEXTRUDEDAREASOLID(#99")).unwrap();
    let run = |input: &Path| common::ifcnext().args(["convert".as_ref(), input.as_os_str(), dir.join("x.glb").as_os_str()]).output().unwrap();
    let o = run(&broken);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(err.contains("elements could be built: the file is empty"), "{err}");
    assert_eq!(run(&data("wall_opening.ifc")).status.code(), Some(0));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// IFClite issue 4244: `-t nan` and `-t inf` were replaced by the default, in silence.
#[test]
fn a_clash_tolerance_is_a_number() {
    let run = |t: &str| common::ifcnext().args(["clash".as_ref(), data("clash.ifc").as_os_str(), "-k".as_ref(), "clearance".as_ref(), "-t".as_ref(), t.as_ref()]).output().unwrap();
    for t in ["nan", "inf", "1e999", "infinity"] {
        let o = run(t);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.code() == Some(2) && err.contains("tolerance must be a number of metres"), "{t}: {err}");
    }
    assert_eq!(run("0.05").status.code(), Some(0));
}

fn start(root: &Path, extra: &[&str]) -> Server {
    let mut args: Vec<&str> = Vec::new();
    // global options (-j, --no-index) go before the subcommand
    let (global, local): (Vec<&str>, Vec<&str>) = {
        let mut g = vec![];
        let mut l = vec![];
        let mut it = extra.iter();
        while let Some(a) = it.next() {
            match *a {
                "-j" => {
                    g.push(*a);
                    g.push(it.next().unwrap());
                }
                "--no-index" => g.push(*a),
                _ => l.push(*a),
            }
        }
        (g, l)
    };
    args.extend(global);
    args.extend(["serve", "--bind", LOCAL]);
    args.extend(local);
    common::launch(common::ifcnext().args(&args).arg("--root").arg(root).env_remove("IFCNEXT_TOKEN").env_remove("IFCNEXT_MAX_UPLOAD_MB"))
}

/// Send `head` + `body` (no Content-Length added), optionally close the
/// writing side, and read the reply: (status, body).
fn raw(addr: &str, head: &str, body: &[u8], close: bool) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    if close {
        s.shutdown(Shutdown::Write).unwrap();
    }
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let out = String::from_utf8_lossy(&out).into_owned();
    let (h, b) = out.split_once("\r\n\r\n").unwrap_or_else(|| panic!("no reply: {out:?}"));
    (h.split(' ').nth(1).unwrap().parse().unwrap(), b.to_string())
}

fn http(addr: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String) {
    let mut head = format!("{method} {path} HTTP/1.0\r\nHost: {addr}\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        head += &format!("{k}: {v}\r\n");
    }
    head += "\r\n";
    raw(addr, &head, body, false)
}

fn put(addr: &str, path: &str, body: &[u8]) -> (u16, Value) {
    let (st, b) = http(addr, "PUT", path, &[("Content-Type", "application/octet-stream")], body);
    (st, serde_json::from_str(&b).unwrap_or(Value::Null))
}

fn get(addr: &str, path: &str) -> (u16, Value) {
    let (st, b) = http(addr, "GET", path, &[], b"");
    (st, serde_json::from_str(&b).unwrap_or_else(|e| panic!("{e}: {b}")))
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

// 1. a PUT whose body ends before its Content-Length must not replace the file
#[test]
fn truncated_upload_keeps_the_file() {
    let dir = tmp_root("truncated");
    let ifc = std::fs::read(data("wall_opening.ifc")).unwrap();
    std::fs::write(dir.join("a.ifc"), &ifc).unwrap();
    let s = start(&dir, &["--allow-upload"]);
    let a = &s.addr;
    for sent in [22usize, 3000] {
        let head = format!("PUT /api/v1/files/a.ifc HTTP/1.1\r\nHost: {a}\r\nContent-Type: application/octet-stream\r\nContent-Length: 100000\r\nConnection: close\r\n\r\n");
        let (st, body) = raw(a, &head, &ifc[..sent], true);
        assert_eq!(st, 400, "{body}");
        assert!(body.contains("nothing was stored"), "{body}");
        assert_eq!(std::fs::read(dir.join("a.ifc")).unwrap(), ifc, "the original file is kept");
    }
    // chunked: cut inside a chunk, and a decoding error
    for cut in ["400\r\nISO-10303-21;\r\nHEADER;", "zz\r\nabc\r\n0\r\n\r\n"] {
        let head = format!("PUT /api/v1/files/a.ifc HTTP/1.1\r\nHost: {a}\r\nContent-Type: application/octet-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
        let (st, body) = raw(a, &head, cut.as_bytes(), true);
        assert_eq!(st, 400, "{body}");
        assert_eq!(std::fs::read(dir.join("a.ifc")).unwrap(), ifc);
    }
    // a complete chunked upload works
    let mut chunked = format!("{:x}\r\n", ifc.len()).into_bytes();
    chunked.extend_from_slice(&ifc);
    chunked.extend_from_slice(b"\r\n0\r\n\r\n");
    let head = format!("PUT /api/v1/files/b.ifc HTTP/1.1\r\nHost: {a}\r\nContent-Type: application/octet-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
    assert_eq!(raw(a, &head, &chunked, false).0, 201);
    assert_eq!(get(a, "/api/v1/count?model=b.ifc&types=IfcWall").1, json!({"count": 1}));
    // a declared length over the limit is refused before reading
    let s2 = start(&dir, &["--allow-upload", "--max-upload-mb", "1"]);
    let head = format!("PUT /api/v1/files/c.ifc HTTP/1.1\r\nHost: {}\r\nContent-Type: application/octet-stream\r\nContent-Length: 5000000\r\nConnection: close\r\n\r\n", s2.addr);
    assert_eq!(raw(&s2.addr, &head, b"", true).0, 413);
    // without --max-upload-mb uploads are still limited (1024 MB)
    let s3 = start(&dir, &["--allow-upload"]);
    let head = format!("PUT /api/v1/files/d.ifc HTTP/1.1\r\nHost: {}\r\nContent-Type: application/octet-stream\r\nContent-Length: 2000000000\r\nConnection: close\r\n\r\n", s3.addr);
    assert_eq!(raw(&s3.addr, &head, b"", true).0, 413);
    drop((s, s2, s3));
    // uploads are kept as files under an id: the one that finished, nothing else
    assert_eq!(names(&dir), [".ifcnext", "a.ifc"]);
    assert!(names(&dir.join(".ifcnext/tmp")).is_empty(), "no temp files left");
    assert_eq!(names(&dir.join(".ifcnext/files")).len(), 2, "one .ifc and its .json");
    let _ = std::fs::remove_dir_all(&dir);
}

// 2. stalled clients must not take every worker: /health and queries still answer
#[test]
fn stalled_clients_do_not_block_the_server() {
    let dir = tmp_root("stalled");
    std::fs::copy(data("wall_opening.ifc"), dir.join("a.ifc")).unwrap();
    let s = start(&dir, &["-j", "2", "--allow-upload"]);
    let a = &s.addr;
    // four connections that promise a body and never send it
    let stalled: Vec<TcpStream> = [("POST", "/api/v1/count", "application/json"), ("POST", "/mcp", "application/json"), ("PUT", "/api/v1/files/x.ifc", "application/octet-stream"), ("POST", "/api/v1/info", "application/json")]
        .iter()
        .map(|(m, p, ct)| {
            let mut c = TcpStream::connect(a).unwrap();
            write!(c, "{m} {p} HTTP/1.1\r\nHost: {a}\r\nContent-Type: {ct}\r\nContent-Length: 100000\r\n\r\n{{").unwrap();
            c
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    assert_eq!(get(a, "/health").0, 200);
    assert_eq!(get(a, "/api/v1/count?model=a.ifc&types=IfcWall").1, json!({"count": 1}));
    assert!(t.elapsed() < Duration::from_secs(10), "answers took {:?}", t.elapsed());
    drop(stalled);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

// 3. folders are not created outside the root through a link
#[test]
fn no_folders_created_outside_the_root() {
    let base = tmp_root("junction");
    let (root, outside) = (base.join("root"), base.join("outside"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    #[cfg(windows)]
    let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(root.join("j")).arg(&outside).stdout(Stdio::null()).status().unwrap().success();
    #[cfg(unix)]
    let ok = std::os::unix::fs::symlink(&outside, root.join("j")).is_ok();
    if !ok {
        eprintln!("cannot create a link; skipped");
        return;
    }
    let s = start(&root, &["--allow-upload", "--allow-write"]);
    let ifc = std::fs::read(data("wall_opening.ifc")).unwrap();
    // an uploaded or created model's path is a name: no folder is made for it
    assert_eq!(put(&s.addr, "/api/v1/files/j/newdir/x.ifc", &ifc).0, 201);
    let (st, _) = http(&s.addr, "POST", "/api/v1/create", &[("Content-Type", "application/json")], br#"{"path":"j/newdir2/x.ifc","ops":[]}"#);
    assert_eq!(st, 201);
    // convert writes into the folder: not through the link
    let (st, _) = http(&s.addr, "POST", "/api/v1/convert", &[("Content-Type", "application/json")], br#"{"model":"j/newdir/x.ifc","output":"j/newdir3/x.csv"}"#);
    assert_eq!(st, 403);
    assert!(names(&outside).is_empty(), "created outside the root: {:?}", names(&outside));
    assert_eq!(names(&root), [".ifcnext", "j"]);
    drop(s);
    let _ = std::fs::remove_dir_all(&base);
}

// 4. '+' in a path is a plus; ADS, device names and trailing dots/spaces are refused
#[test]
fn upload_path_names() {
    let dir = tmp_root("names");
    let s = start(&dir, &["--allow-upload"]);
    let a = &s.addr;
    let ifc = std::fs::read(data("wall_opening.ifc")).unwrap();
    let (st, v) = put(a, "/api/v1/files/a+b.ifc", &ifc);
    assert_eq!((st, v["path"].as_str()), (201, Some("a+b.ifc")));
    assert_eq!(get(a, "/api/v1/count?model=a%2Bb.ifc&types=IfcWall").1, json!({"count": 1}));
    for bad in ["a.ifc:evil.ifc", "x.ifc%3Aevil.ifc", "CON.ifc", "nul.ifc", "aux.tar.ifc", "sub/COM1.ifc", "lpt9.IFC", "prn/x.ifc", "dir./x.ifc", "dir%20/x.ifc", "x.ifc.", "x.ifc%20", "a%3Fb.ifc"] {
        let (st, v) = put(a, &format!("/api/v1/files/{bad}"), b"x");
        assert_eq!(st, 400, "{bad}: {v}");
    }
    drop(s);
    assert_eq!(names(&dir), [".ifcnext"]);
    assert_eq!(names(&dir.join(".ifcnext/files")).len(), 2, "no stray files: one .ifc and its .json");
    let _ = std::fs::remove_dir_all(&dir);
}

fn run(args: &[&str]) -> Output {
    common::ifcnext().args(args).output().unwrap()
}

// 5. props --id: valid JSON when an id is missing, exit 1 when none found, -f honoured
#[test]
fn props_by_id() {
    let f = data("wall_opening.ifc");
    let f = f.to_str().unwrap();
    for fmt in ["text", "json"] {
        let o = run(&["-f", fmt, "props", f, "--id", "100,99999"]);
        assert_eq!(o.status.code(), Some(0));
        let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&o.stdout)));
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["id"], 100);
        let o = run(&["-f", fmt, "props", f, "--id", "99999"]);
        assert_eq!(o.status.code(), Some(1), "nothing found");
        assert_eq!(serde_json::from_slice::<Value>(&o.stdout).unwrap(), json!([]));
    }
    let o = run(&["-f", "ndjson", "props", f, "--id", "99999,100"]);
    assert_eq!(o.status.code(), Some(0));
    let lines: Vec<Value> = String::from_utf8_lossy(&o.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 1);
    let o = run(&["-f", "csv", "props", f, "--id", "100"]);
    let csv = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(csv.starts_with("id,type,guid,name,properties\n100,IFCWALL,0aS3BCk291UvhgP2a6eflL,Wall 'A',"), "{csv}");
    assert!(csv.contains("REI60"), "{csv}");
}

fn mcp_stdio(root: &Path, global: &[&str], msgs: &[&str]) -> Vec<Value> {
    let mut child = common::ifcnext().args(global).args(["mcp", "--root"]).arg(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for m in msgs {
        writeln!(stdin, "{m}").unwrap();
    }
    drop(stdin);
    let out: Vec<Value> = BufReader::new(child.stdout.take().unwrap()).lines().map(|l| serde_json::from_str(&l.unwrap()).unwrap()).collect();
    assert!(child.wait().unwrap().success());
    out
}

// 6. invalid JSON-RPC messages get -32600; client responses get nothing
#[test]
fn mcp_invalid_requests() {
    let msgs = [
        "5",
        r#""x""#,
        "[]",
        "[1,2]",
        r#"{"jsonrpc":"2.0","id":2,"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":3,"error":{"code":1,"message":"m"}}"#,
        r#"{"jsonrpc":"2.0","id":{"a":1},"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":[1],"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":9,"method":5}"#,
        r#"{"jsonrpc":"2.0","id":10,"method":"ping"}"#,
    ];
    let r = mcp_stdio(&data(""), &[], &msgs);
    assert_eq!(r.len(), 8, "{r:?}");
    for (i, x) in [0, 1, 2, 4, 5].iter().map(|&i| (i, &r[i])) {
        assert_eq!(x["error"]["code"], -32600, "{i}: {x}");
        assert_eq!(x["id"], Value::Null, "{i}: {x}");
    }
    let batch = r[3].as_array().unwrap_or_else(|| panic!("{}", r[3]));
    assert_eq!(batch.len(), 2);
    assert!(batch.iter().all(|x| x["error"]["code"] == -32600));
    assert_eq!((r[6]["id"].clone(), r[6]["error"]["code"].clone()), (json!(9), json!(-32600)));
    assert_eq!(r[7], json!({"jsonrpc": "2.0", "id": 10, "result": {}}));

    // over HTTP: [] is an error (not 202), a client response gets 202 and no body
    let dir = tmp_root("mcp_http");
    let s = start(&dir, &[]);
    let post = |b: &str| http(&s.addr, "POST", "/mcp", &[("Content-Type", "application/json")], b.as_bytes());
    let (st, body) = post("[]");
    assert_eq!(st, 200);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["error"]["code"], -32600);
    let (st, body) = post("[1,2]");
    assert_eq!((st, serde_json::from_str::<Value>(&body).unwrap().as_array().map(Vec::len)), (200, Some(2)));
    assert_eq!(post(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#), (202, String::new()));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A large copy of wall_opening.ifc with a second IfcWall placed in a region
/// the index fingerprint does not sample, a saved index, then that wall
/// renamed in place (same size, same modification time) so the stale index
/// still matches: the index says two IfcWall, the file now has one.
fn stale_index_root(name: &str) -> PathBuf {
    let dir = tmp_root(name);
    let f = dir.join("a.ifc");
    let src = std::fs::read_to_string(data("wall_opening.ifc")).unwrap();
    let end = src.rfind("ENDSEC;").unwrap();
    let (head, tail) = src.split_at(end);
    // ~4 MiB of padding: the fingerprint samples 64 blocks of 4 KiB at a
    // stride of len/64, so the middle of a stride is never hashed.
    let mut body = String::from(head);
    let mut id = 100_000u64;
    while body.len() < 4 << 20 {
        body.push_str(&format!("#{id}=IFCCARTESIANPOINT((0.,0.,0.));\n"));
        id += 1;
    }
    let total = body.len() + tail.len() + 100;
    let stride = total / 64;
    let at = 32 * stride + stride / 2;
    let line_start = body[..at].rfind('\n').unwrap() + 1;
    body.insert_str(line_start, "#99999=IFCWALL('3nSq$dqxH7EwZtpkYmQ6Mb',$,$,$,$,$,$,$,$);\n");
    body.push_str(tail);
    std::fs::write(&f, &body).unwrap();
    // next to the file, as an index that came with it: only size, time and contents tell
    let o = run(&["index", f.to_str().unwrap(), "-o", dir.join("a.ifc.ifcx").to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let mtime = std::fs::metadata(&f).unwrap().modified().unwrap();
    let text = body.replace("#99999=IFCWALL(", "#99999=IFCSLAB(");
    std::fs::write(&f, text).unwrap();
    std::fs::File::options().write(true).open(&f).unwrap().set_modified(mtime).unwrap();
    dir
}

// 7. serve/mcp --no-index ignore saved indexes
#[test]
fn no_index_is_honoured() {
    let dir = stale_index_root("noindex");
    let with = start(&dir, &[]);
    assert_eq!(get(&with.addr, "/api/v1/count?model=a.ifc&types=IfcWall").1, json!({"count": 2}), "the stale index is used by default");
    drop(with);
    let without = start(&dir, &["--no-index"]);
    assert_eq!(get(&without.addr, "/api/v1/count?model=a.ifc&types=IfcWall").1, json!({"count": 1}));
    drop(without);
    let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ifc_count","arguments":{"model":"a.ifc","types":["IfcWall"]}}}"#;
    assert_eq!(mcp_stdio(&dir, &[], &[call])[0]["result"]["structuredContent"]["count"], 2);
    assert_eq!(mcp_stdio(&dir, &["--no-index"], &[call])[0]["result"]["structuredContent"]["count"], 1);
    let _ = std::fs::remove_dir_all(&dir);
}

// 8. the Bearer scheme is case-insensitive
#[test]
fn bearer_scheme_is_case_insensitive() {
    let dir = tmp_root("bearer");
    let s = start(&dir, &["--token", "s3cret"]);
    for (h, want) in [("Bearer s3cret", 200), ("bearer s3cret", 200), ("BEARER s3cret", 200), ("bearer s3cre", 401), ("bearer s3cret2", 401), ("Basic s3cret", 401), ("s3cret", 401)] {
        assert_eq!(http(&s.addr, "GET", "/api/v1/models", &[("Authorization", h)], b"").0, want, "{h}");
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

// 9. query: an entity whose arguments do not parse is an error, not "args":[]
#[test]
fn query_reports_unparsable_arguments() {
    let dir = tmp_root("badargs");
    let f = dir.join("bad.ifc");
    let text = std::fs::read_to_string(data("wall_opening.ifc")).unwrap().replacen("DATA;", "DATA;\n#999=IFCX(.5E1);", 1);
    std::fs::write(&f, text).unwrap();
    let o = run(&["-f", "json", "query", f.to_str().unwrap(), "#999"]);
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stdout));
    let err: Value = serde_json::from_slice(&o.stderr).unwrap();
    assert_eq!(err["error"]["code"], "ifc");
    assert!(err["error"]["message"].as_str().unwrap().contains("#999"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

// 10. replacing a model that a request is streaming: 201, or 409 conflict where
// the system cannot replace an open file (Windows); never a bare 500
#[test]
fn replacing_a_streamed_model() {
    let dir = tmp_root("busy");
    // wall_opening.ifc plus many points, so that its stream outgrows the socket buffers
    let mut points = String::from("DATA;\n");
    for i in 1_000_000..1_200_000 {
        points += &format!("#{i}=IFCCARTESIANPOINT((0.,0.,0.));\n");
    }
    let big = std::fs::read_to_string(data("wall_opening.ifc")).unwrap().replacen("DATA;\n", &points, 1);
    std::fs::write(dir.join("big.ifc"), &big).unwrap();
    let s = start(&dir, &["--allow-upload", "--allow-write"]);
    let a = &s.addr;
    // a client that starts a large stream and stops reading
    let mut slow = TcpStream::connect(a).unwrap();
    write!(slow, "GET /api/v1/entities?model=big.ifc HTTP/1.1\r\nHost: {a}\r\n\r\n").unwrap();
    let mut first = [0u8; 64];
    slow.read_exact(&mut first).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    // an edit and an upload of the streamed model: new versions, the file
    // being streamed is not touched, so neither waits for the stream
    let edit = br#"{"model":"big.ifc","ops":[{"op":"set_attribute","id":100,"attribute":"Name","value":"x"}]}"#;
    let (st, body) = http(a, "POST", "/api/v1/edit", &[("Content-Type", "application/json")], edit);
    assert_eq!(st, 200, "{body}");
    let small = std::fs::read(data("wall_opening.ifc")).unwrap();
    let (st, v) = put(a, "/api/v1/files/big.ifc", &small);
    assert_eq!(st, 201, "{v}");
    assert_eq!(v["version"], 2, "{v}");
    drop(slow);
    drop(s);
    assert_eq!(std::fs::read_to_string(dir.join("big.ifc")).unwrap(), big, "the file in the folder is kept");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server on `root` that writes, with an admin token.
fn writable_server(root: &Path, extra: &[&str]) -> Server {
    let mut args = vec!["--allow-write", "--allow-upload", "--token", ADMIN];
    args.extend(extra);
    start(root, &args)
}

const ADMIN: &str = "an-admin-token-of-32-characters-or-more";

fn send(addr: &str, key: &str, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
    let kind = if method == "PUT" { "application/octet-stream" } else { "application/json" };
    let (status, body) = http(addr, method, path, &[("X-API-Key", key), ("Content-Type", kind)], body);
    (status, serde_json::from_str(&body).unwrap_or(Value::Null))
}

/// `convert` writes nothing into the server's own folder (it could replace
/// the API keys), however the folder is spelled; and no model is read there.
#[test]
fn the_servers_own_folder_is_out_of_reach() {
    let dir = tmp_root("own_folder");
    std::fs::copy(data("wall_opening.ifc"), dir.join("w.ifc")).unwrap();
    let s = writable_server(&dir, &[]);
    let a = &s.addr;
    let (status, key) = send(a, ADMIN, "POST", "/api/v1/auth/api-keys", br#"{"name":"tool","permissions":["read","write"],"scopes":["full_access"]}"#);
    assert_eq!(status, 201, "{key}");
    let (id, key) = (key["key_id"].as_str().unwrap(), key["api_key"].as_str().unwrap());
    let record = dir.join(format!(".ifcnext/keys/{id}.json"));
    let before = std::fs::read(&record).unwrap();
    let (status, stored) = send(a, key, "PUT", "/api/v1/files/p/a.ifc", &std::fs::read(data("wall_opening.ifc")).unwrap());
    assert_eq!(status, 201, "{stored}");

    let mut folders = vec![".ifcnext".to_string(), ".IFCNEXT".into(), ".ifcnext.".into(), ".ifcnext ".into()];
    // the 8.3 name Windows may give the folder
    if cfg!(windows) && dir.join("IFCNEX~1").is_dir() {
        folders.push("IFCNEX~1".into());
    }
    for folder in &folders {
        let convert = json!({"model": "w.ifc", "output": format!("{folder}/keys/{id}.json"), "overwrite": true});
        let (status, v) = send(a, key, "POST", "/api/v1/convert", convert.to_string().as_bytes());
        assert!(status == 403 || status == 400, "{folder}: {status} {v}");
        let model = format!("{folder}/files/{}.ifc.gz", stored["id"].as_str().unwrap()).replace(' ', "%20");
        let (status, v) = send(a, key, "GET", &format!("/api/v1/info?model={model}"), b"");
        assert!(status == 404 || status == 400, "{folder}: {status} {v}");
    }
    assert_eq!(std::fs::read(&record).unwrap(), before);
    assert_eq!(send(a, key, "GET", "/api/v1/auth/status", b"").0, 200, "the key still works");
    // any other folder is fine
    let (status, v) = send(a, key, "POST", "/api/v1/convert", br#"{"model":"w.ifc","output":"out/w.json"}"#);
    assert_eq!(status, 200, "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Errors name a model as the client does, never by the server's folders.
#[test]
fn errors_show_no_server_folder() {
    let dir = tmp_root("no_folder");
    std::fs::copy(data("wall_opening.ifc"), dir.join("w.ifc")).unwrap();
    std::fs::write(dir.join("bad.ifc.gz"), [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3, 1, 2]).unwrap();
    let name = dir.file_name().unwrap().to_str().unwrap().to_string();
    let s = writable_server(&dir, &[]);
    for (method, path, body) in [("GET", "/api/v1/info?model=bad.ifc.gz", ""), ("GET", "/api/v1/convert?model=bad.ifc.gz&format=csv", ""), ("POST", "/api/v1/convert", r#"{"model":"bad.ifc.gz","output":"x.csv"}"#), ("GET", "/api/v1/elements?model=bad.ifc.gz", "")] {
        let (status, v) = send(&s.addr, ADMIN, method, path, body.as_bytes());
        assert!(status >= 400, "{path}: {v}");
        assert!(v.to_string().contains("bad.ifc.gz") && !v.to_string().contains(&name), "{path}: {v}");
    }
    drop(s);

    // a cache folder that cannot be made: its parent is a file
    let blocked = dir.join("w.ifc").join("cache-of-the-server");
    let s = writable_server(&dir, &["--cache-dir", blocked.to_str().unwrap()]);
    let (status, v) = send(&s.addr, ADMIN, "PUT", "/api/v1/files/p/a.ifc", &std::fs::read(data("wall_opening.ifc")).unwrap());
    assert_eq!(status, 201, "{v}");
    for model in ["p/a.ifc", "bad.ifc.gz"] {
        let (status, v) = send(&s.addr, ADMIN, "GET", &format!("/api/v1/info?model={model}"), b"");
        assert_eq!(status, 500, "{model}: {v}");
        assert!(!v.to_string().contains("cache-of-the-server") && !v.to_string().contains(&name), "{model}: {v}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A key learns nothing about models out of its scope: `edit` says the same
/// whether the output exists or not.
#[test]
fn edit_checks_the_key_before_the_output() {
    let dir = tmp_root("edit_scope");
    let s = writable_server(&dir, &[]);
    let a = &s.addr;
    let ifc = std::fs::read(data("wall_opening.ifc")).unwrap();
    for path in ["a/m.ifc", "b/secret.ifc"] {
        assert_eq!(send(a, ADMIN, "PUT", &format!("/api/v1/files/{path}"), &ifc).0, 201);
    }
    for project in ["a", "b"] {
        assert_eq!(send(a, ADMIN, "POST", "/api/v1/projects", json!({"project_id": project}).to_string().as_bytes()).0, 201);
    }
    let (status, key) = send(a, ADMIN, "POST", "/api/v1/auth/api-keys", br#"{"name":"a","permissions":["read","write"],"scopes":["project:a"]}"#);
    assert_eq!(status, 201, "{key}");
    let key = key["api_key"].as_str().unwrap();
    let edit = |output: &str| send(a, key, "POST", "/api/v1/edit", json!({"model": "a/m.ifc", "output": output, "ops": []}).to_string().as_bytes());
    let (there, missing) = (edit("b/secret.ifc"), edit("b/missing.ifc"));
    assert_eq!((there.0, missing.0), (403, 403), "{there:?} {missing:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A rules file of the served folder is read as `ifcnext validate` reads it:
/// also an Excel workbook, as the MCP tool says.
#[test]
fn rules_files_may_be_workbooks() {
    let dir = tmp_root("rules_xlsx");
    std::fs::copy(data("wall_opening.ifc"), dir.join("w.ifc")).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/validate/checks.xlsx"), dir.join("checks.xlsx")).unwrap();
    std::fs::write(dir.join("bad.csv"), b"").unwrap();
    let s = writable_server(&dir, &[]);
    let (status, v) = send(&s.addr, ADMIN, "POST", "/api/v1/validate", br#"{"model":"w.ifc","rules_file":"checks.xlsx"}"#);
    assert_eq!(status, 200, "{v}");
    assert!(!v["rules"].as_array().unwrap().is_empty(), "{v}");
    for file in ["bad.csv", "missing.csv"] {
        let (status, v) = send(&s.addr, ADMIN, "POST", "/api/v1/validate", json!({"model": "w.ifc", "rules_file": file}).to_string().as_bytes());
        assert!(status == 400 || status == 404, "{file}: {status} {v}");
        assert!(!v.to_string().contains(dir.file_name().unwrap().to_str().unwrap()), "{v}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// glTF nodes that share children are refused: each level doubled the work.
#[test]
fn gltf_nodes_form_a_tree() {
    let dir = tmp_root("gltf_tree");
    let mut nodes: Vec<Value> = (1..=40).map(|next| json!({"children": [next, next]})).collect();
    nodes.push(json!({}));
    let file = dir.join("shared.gltf");
    std::fs::write(&file, json!({"asset": {"version": "2.0"}, "scenes": [{"nodes": [0]}], "nodes": nodes}).to_string()).unwrap();
    let mut child = common::ifcnext().arg("write").arg(&file).arg(dir.join("out.ifc")).stderr(Stdio::piped()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            panic!("still reading the nodes after 20 s");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut err = String::new();
    child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
    assert_eq!(status.code(), Some(2), "{err}");
    assert!(err.contains("more than one parent"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A line that is not UTF-8 is answered with a parse error; the server goes on.
#[test]
fn mcp_stdio_survives_a_line_that_is_not_utf8() {
    let dir = tmp_root("mcp_utf8");
    let mut child = common::ifcnext().args(["mcp", "--root"]).arg(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"\xff\xfe\n\r\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n").unwrap();
    let out = child.wait_with_output().unwrap();
    let replies: Vec<Value> = String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(replies.len(), 2, "{replies:?}");
    assert_eq!((&replies[0]["error"]["code"], &replies[1]["id"]), (&json!(-32700), &json!(2)));
    assert!(out.status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

/// IFClite issue 13652: `props in.ifc -o in.ifc` emptied the model it was
/// reading. `index -o` deleted it and `--log-file` wrote lines into it.
#[test]
fn an_output_never_replaces_the_input() {
    let dir = tmp_root("own_input");
    let model = dir.join("in.ifc");
    std::fs::copy(data("wall_opening.ifc"), &model).unwrap();
    let before = std::fs::read(&model).unwrap();
    let outputs = vec![model.clone(), dir.join(".").join("in.ifc")];
    #[cfg(unix)]
    let outputs = {
        std::os::unix::fs::symlink(&model, dir.join("soft.ifc")).unwrap();
        std::fs::hard_link(&model, dir.join("hard.ifc")).unwrap();
        [outputs, vec![dir.join("soft.ifc"), dir.join("hard.ifc")]].concat()
    };
    for out in &outputs {
        for command in ["props", "index"] {
            let o = common::ifcnext().args([command.as_ref(), model.as_os_str(), "-o".as_ref(), out.as_os_str()]).output().unwrap();
            let err = String::from_utf8_lossy(&o.stderr);
            assert_eq!(o.status.code(), Some(2), "{command} -o {}: {err}", out.display());
            assert!(err.contains("is the input"), "{command}: {err}");
        }
        let o = common::ifcnext().args(["--log-file".as_ref(), out.as_os_str(), "info".as_ref(), model.as_os_str()]).output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
        assert!(std::fs::read(&model).unwrap() == before, "{} changed the model", out.display());
    }
    // a model that begins in lower case is one too; a device is not
    let low = dir.join("low.ifc");
    std::fs::write(&low, String::from_utf8(before.clone()).unwrap().replace("ISO-10303-21", "iso-10303-21")).unwrap();
    let log_to = |p: &std::path::Path| common::ifcnext().args(["--log-file".as_ref(), p.as_os_str(), "info".as_ref(), model.as_os_str()]).output().unwrap().status.code();
    assert_eq!(log_to(&low), Some(2));
    #[cfg(unix)]
    assert_eq!(log_to("/dev/null".as_ref()), Some(0));
    // another file, also one that is there, is written as before
    let other = dir.join("props.json");
    for _ in 0..2 {
        let o = common::ifcnext().args(["props".as_ref(), model.as_os_str(), "-o".as_ref(), other.as_os_str()]).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice::<Value>(&std::fs::read(&other).unwrap()).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}
