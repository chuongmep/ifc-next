//! What a request says: its path, query string and body.

use super::limits::Held;
use crate::httpd::Request;
use ifcnext_ops::{args, ErrorCode, OpError};
use serde_json::{Map, Value as Json};
use std::io::Read;

/// The route of a request path: the API is under `/api/v1` (and, as in
/// 0.4 and before, under `/v1`), so a proxy on a domain may send it `/api/*` alone;
/// `/api/health` and `/api/mcp` are `/health` and `/mcp`. Routes are
/// matched on what follows: `/v1/...`, `/health`, `/mcp`.
pub(super) fn api_path(path: &str) -> String {
    match path.strip_prefix("/api") {
        Some(p) if p == "/health" || p == "/mcp" || p == "/v1" || p.starts_with("/v1/") => p.to_string(),
        _ => path.to_string(),
    }
}

/// `expires` and `sig` of a download link, from a query string.
pub(super) fn link_params(query: &str) -> Option<(&str, &str)> {
    let get = |k: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(n, _)| *n == k).map(|(_, v)| v));
    match (get("expires"), get("sig")) {
        (Some(e), Some(s)) => Some((e, s)),
        // half a link is still a link: refused, not taken for something else
        (Some(e), None) => Some((e, "")),
        (None, Some(s)) => Some(("", s)),
        (None, None) => None,
    }
}

/// Query string to arguments. List arguments ([`args::LIST_ARGS`]) take
/// comma-separated values and may repeat; `where` only repeats (filters may
/// contain commas).
pub(super) fn query_args(q: &str) -> Result<Map<String, Json>, OpError> {
    let mut m = Map::new();
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let (k, v) = (percent_decode(k, true), percent_decode(v, true));
        if k == args::FILTER_ARG || args::LIST_ARGS.contains(&k.as_str()) {
            let parts = args::split_list(&k, &v);
            let arr = m.entry(k.clone()).or_insert_with(|| Json::Array(Vec::new()));
            for p in parts {
                let item = if k == "ids" {
                    Json::from(p.parse::<u64>().map_err(|_| OpError::new(ErrorCode::BadRequest, format!("ids must be integers: {p:?}")))?)
                } else {
                    Json::String(p)
                };
                if let Json::Array(a) = arr {
                    a.push(item);
                }
            }
        } else if k == "limit" {
            let n = v.parse::<u64>().map_err(|_| OpError::new(ErrorCode::BadRequest, format!("limit must be an integer: {v:?}")))?;
            m.insert(k, Json::from(n));
        } else {
            m.insert(k, Json::String(v));
        }
    }
    Ok(m)
}

/// `%XX` escapes; `+` is a space only in query strings (form encoding), never in paths.
pub(super) fn percent_decode(s: &str, plus_as_space: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' if plus_as_space => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(x) => {
                        out.push(x);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A path segment, percent-encoded (unreserved characters as they are).
pub(super) fn percent_encode_segment(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The media type of the body must be one of `allowed` (parameters such as `charset` are ignored).
pub(super) fn check_content_type(req: &Request<'_>, allowed: &[&str]) -> Result<(), OpError> {
    let ct = req.header("Content-Type").unwrap_or("");
    let media = ct.split(';').next().unwrap_or("").trim();
    if allowed.iter().any(|a| media.eq_ignore_ascii_case(a)) {
        Ok(())
    } else {
        Err(OpError::new(ErrorCode::UnsupportedMediaType, format!("Content-Type must be {} (got {:?})", allowed.join(" or "), ct)))
    }
}

pub(super) fn read_body(req: &mut Request<'_>, limit: usize) -> Result<(Vec<u8>, Held), OpError> {
    // refused before a byte is read: the connection then closes instead of skipping it
    if let Some(n) = req.body_length().filter(|&n| n > limit as u64) {
        return Err(OpError::new(ErrorCode::TooLarge, format!("request body of {n} bytes is over {limit} bytes")));
    }
    // the bytes it will hold: its length, or (chunked) as many as it may send
    let want = req.body_length().map_or(limit, |n| n as usize);
    let held = Held::take(want)?;
    let mut body = Vec::new();
    req.as_reader().take(limit as u64 + 1).read_to_end(&mut body).map_err(|e| OpError::new(ErrorCode::BadRequest, format!("cannot read the request body: {e}")))?;
    if body.len() > limit {
        return Err(OpError::new(ErrorCode::TooLarge, format!("request body over {limit} bytes")));
    }
    Ok((body, held))
}

/// Largest body of a request that changes a project or a key.
pub(super) const SMALL_BODY_LIMIT: usize = 64 << 10;

/// The JSON object of a request body (none: an empty object).
pub(super) fn json_body(req: &mut Request<'_>, limit: usize) -> Result<(Map<String, Json>, Held), OpError> {
    check_content_type(req, &["application/json"])?;
    let (body, held) = read_body(req, limit)?;
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok((Map::new(), held));
    }
    match serde_json::from_slice::<Json>(&body) {
        Ok(Json::Object(m)) => Ok((m, held)),
        Ok(_) => Err(OpError::new(ErrorCode::BadRequest, "the body must be a JSON object")),
        Err(e) => Err(OpError::new(ErrorCode::BadRequest, format!("body is not JSON: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn query_strings() {
        let a = query_args("model=a%20b.ifc&types=IfcWall,IfcSlab&types=IfcDoor&where=name~a,b&where=storey%3DLevel+1&limit=5&ids=1,2").unwrap();
        assert_eq!(a["model"], "a b.ifc");
        assert_eq!(a["types"], json!(["IfcWall", "IfcSlab", "IfcDoor"]));
        assert_eq!(a["where"], json!(["name~a,b", "storey=Level 1"]));
        assert_eq!(a["limit"], 5);
        assert_eq!(a["ids"], json!([1, 2]));
        assert!(query_args("limit=x").is_err());
        assert_eq!(percent_decode("%41%zz%4", true), "A%zz%4");
        assert_eq!(percent_decode("/api/v1/files/a+b%20c.ifc", false), "/api/v1/files/a+b c.ifc");
        assert_eq!(percent_decode("a+b", true), "a b");
    }
}
