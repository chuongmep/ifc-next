//! A small HTTP and MCP client for the tests that talk to a running `ifcnext serve`.
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpStream;

/// One HTTP/1.0 request; returns (status, headers, body). HTTP/1.0 keeps the
/// test client trivial: the server closes the connection after the body.
pub fn http(addr: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String, String) {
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

pub const JSON: &[(&str, &str)] = &[("Content-Type", "application/json")];

/// A GET whose reply is JSON; returns (status, body).
pub fn get(addr: &str, path: &str) -> (u16, Value) {
    let (st, _, body) = http(addr, "GET", path, &[], b"");
    (st, serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}")))
}

/// One JSON-RPC message to the MCP endpoint; returns the reply.
pub fn rpc(addr: &str, msg: Value) -> Value {
    let (st, _, body) = http(addr, "POST", "/mcp", &[("Content-Type", "application/json")], msg.to_string().as_bytes());
    assert_eq!(st, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}
