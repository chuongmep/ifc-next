//! Who may ask: `Host` and `Origin`, CORS, and the caller's credentials.

use super::request::header;
use super::Config;
use crate::access::{self, Caller};
use crate::workspace::Workspace;
use axum::http::{header as names, HeaderMap, HeaderValue};
use ifcnext_ops::{ErrorCode, OpError};
use std::net::IpAddr;

/// `Host` and `Origin` checks (see the module documentation).
pub(super) fn check_host_and_origin(headers: &HeaderMap, cfg: &Config) -> Result<(), OpError> {
    let host = header(headers, "Host").map(str::trim);
    if cfg.local {
        // clients without a Host header (HTTP/1.0 tools) are not browsers
        if let Some(h) = host {
            if !local_host_ok(h, cfg.port) {
                return Err(OpError::new(ErrorCode::Forbidden, format!("Host {h:?} is not this server: use http://localhost:{0}, http://127.0.0.1:{0} or http://[::1]:{0}", cfg.port)));
            }
        }
    }
    let Some(origin) = header(headers, "Origin") else { return Ok(()) };
    let origin = origin.trim();
    let own = |o: &str| -> bool {
        if cfg.local {
            ["localhost", "127.0.0.1", "[::1]"].iter().any(|n| o.eq_ignore_ascii_case(&format!("http://{n}:{}", cfg.port)) || (cfg.port == 80 && o.eq_ignore_ascii_case(&format!("http://{n}"))))
        } else {
            host.is_some_and(|h| o.eq_ignore_ascii_case(&format!("http://{h}")) || o.eq_ignore_ascii_case(&format!("https://{h}")))
        }
    };
    if own(origin) || cfg.cors.iter().any(|c| c == "*" || c.eq_ignore_ascii_case(origin)) {
        Ok(())
    } else {
        Err(OpError::new(ErrorCode::Forbidden, format!("requests from origin {origin:?} are not allowed (start the server with --cors {origin}, or IFCNEXT_CORS, to allow a browser app)")))
    }
}

/// `localhost:PORT`, `127.0.0.1:PORT` or `[::1]:PORT` (the port may be left out for 80).
fn local_host_ok(h: &str, port: u16) -> bool {
    let (name, p) = match h.rsplit_once(':') {
        Some((n, p)) if !p.contains(']') => (n, Some(p)),
        _ => (h, None),
    };
    let port_ok = match p {
        Some(p) => p.parse::<u16>() == Ok(port),
        None => port == 80,
    };
    port_ok && (name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1" || name == "[::1]")
}

/// CORS headers for a request from an origin given with `--cors` (none otherwise:
/// the browser then keeps the reply from the page).
pub(super) fn cors_headers(headers: &HeaderMap, cfg: &Config) -> HeaderMap {
    let mut out = HeaderMap::new();
    let Some(origin) = headers.get(names::ORIGIN) else { return out };
    let allow = if cfg.cors.iter().any(|c| c == "*") {
        HeaderValue::from_static("*")
    } else if cfg.cors.iter().any(|c| origin.as_bytes().eq_ignore_ascii_case(c.as_bytes())) {
        origin.clone()
    } else {
        return out;
    };
    out.insert(names::ACCESS_CONTROL_ALLOW_ORIGIN, allow);
    out.insert(names::VARY, HeaderValue::from_static("Origin"));
    out
}

/// Who sends the request, and what its requests are counted as (a bucket
/// and its limit a minute; `None`: not counted, the server's token).
pub(super) type Identity = (Caller, Option<(String, u32)>);

/// The credentials of a request: `X-API-Key` or `Authorization: Bearer`
/// (either holds an API key, an access token or the server's token).
pub(super) fn credentials(headers: &HeaderMap) -> Option<&str> {
    let key = header(headers, "X-API-Key").map(str::trim).filter(|v| !v.is_empty());
    key.or_else(|| headers.get_all(names::AUTHORIZATION).iter().find_map(|v| bearer(std::str::from_utf8(v.as_bytes()).ok()?)))
}

/// Who `given` (see [`credentials`]) is; `unauthorized` for a wrong token or
/// key. An API key is looked up in the store: that may block.
pub(super) fn caller_of(ws: &Workspace, cfg: &Config, given: Option<&str>, ip: &str) -> Result<Identity, OpError> {
    let anonymous = || {
        // this machine's own clients (a viewer, scripts) are not counted
        let local = ip.parse::<IpAddr>().is_ok_and(|a| a.is_loopback());
        (Caller::Anonymous, (!local).then(|| (format!("ip:{ip}"), cfg.rate_limit_anonymous)))
    };
    let Some(given) = given else {
        if !cfg.auth_enabled() {
            // a server without a token (local, or behind an auth proxy): everyone is its admin
            return Ok(anonymous());
        }
        return Err(OpError::new(ErrorCode::Unauthorized, "missing credentials: send X-API-Key: <API key> or Authorization: Bearer <token, access token or API key>"));
    };
    if given.starts_with(crate::login::TOKEN_PREFIX) {
        // the admin's access token (POST /api/v1/auth/login): not counted, as the server's token
        return match cfg.admin.as_ref().and_then(|a| a.verify(given).map(|exp| (a, exp))) {
            Some((a, expires)) => Ok((Caller::Login { user: a.user.clone(), expires }, None)),
            None => Err(OpError::new(ErrorCode::Unauthorized, "expired or unknown access token: log in again (POST /api/v1/auth/login)")),
        };
    }
    if access::is_api_key(given) {
        return match access::authenticate(ws, given)? {
            Some(c) => {
                let bucket = match &c {
                    Caller::Key(k) => format!("key:{}", k.id),
                    _ => String::new(),
                };
                let limit = c.rate_limit().unwrap_or(cfg.rate_limit);
                Ok((c, Some((bucket, limit))))
            }
            None => Err(OpError::new(ErrorCode::Unauthorized, "unknown, revoked or expired API key")),
        };
    }
    match &cfg.token {
        Some(token) if ct_eq(given.as_bytes(), token.as_bytes()) => Ok((Caller::Token, None)),
        // a server without a token or login ignores other credentials, as it always did
        _ if !cfg.auth_enabled() => Ok(anonymous()),
        _ => Err(OpError::new(ErrorCode::Unauthorized, "wrong token or API key")),
    }
}

/// The credentials of `Authorization: Bearer <token>`; the scheme is case-insensitive (RFC 7235).
fn bearer(value: &str) -> Option<&str> {
    let (scheme, given) = value.trim().split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| given.trim())
}

/// The client's address: behind a proxy on this machine, the one it adds
/// last to `X-Forwarded-For` (the address it took the request from).
pub(super) fn client_ip(headers: &HeaderMap, peer: IpAddr) -> String {
    let forwarded = || headers.get_all("X-Forwarded-For").iter().next_back()?.to_str().ok()?.rsplit(',').next()?.trim().parse::<IpAddr>().ok();
    peer.is_loopback().then(forwarded).flatten().unwrap_or(peer).to_string()
}

/// Constant-time comparison: the time depends only on the length of `given`
/// (sent by the client), never on the secret's bytes or length.
fn ct_eq(given: &[u8], secret: &[u8]) -> bool {
    if secret.is_empty() {
        return false;
    }
    let mut diff = u8::from(given.len() != secret.len());
    for (i, g) in given.iter().enumerate() {
        diff |= g ^ secret[i % secret.len()];
    }
    std::hint::black_box(diff) == 0
}

pub(super) fn uploads_allowed(cfg: &Config) -> Result<(), OpError> {
    if cfg.allow_upload {
        Ok(())
    } else {
        Err(OpError::new(ErrorCode::Forbidden, "uploads are disabled (start the server with --allow-upload, or IFCNEXT_ALLOW_UPLOAD=true)"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{is_loopback, parse_cors};

    #[test]
    fn host_and_bind_checks() {
        assert!(local_host_ok("localhost:8080", 8080));
        assert!(local_host_ok("127.0.0.1:8080", 8080));
        assert!(local_host_ok("[::1]:8080", 8080));
        assert!(local_host_ok("localhost", 80));
        assert!(!local_host_ok("localhost", 8080));
        assert!(!local_host_ok("localhost:8081", 8080));
        assert!(!local_host_ok("evil.example:8080", 8080));
        assert!(!local_host_ok("localhost.evil.example:8080", 8080));
        assert!(!local_host_ok("[::1]", 8080));
        assert!(is_loopback("127.0.0.1") && is_loopback("localhost") && is_loopback("[::1]") && is_loopback("127.0.0.2"));
        assert!(!is_loopback("0.0.0.0") && !is_loopback("192.168.1.2") && !is_loopback("[::]"));
        assert_eq!(parse_cors(Some("https://a.example/, http://b.example:3000")), ["https://a.example", "http://b.example:3000"]);
        assert!(parse_cors(None).is_empty());
    }

    #[test]
    fn token_compare() {
        assert!(ct_eq(b"Bearer abc", b"Bearer abc"));
        assert!(!ct_eq(b"Bearer abd", b"Bearer abc"));
        assert!(!ct_eq(b"Bearer ab", b"Bearer abc"));
        assert!(!ct_eq(b"Bearer abcabc", b"Bearer abc"));
        assert!(!ct_eq(b"", b"abc") && !ct_eq(b"x", b""));
        assert!(bearer("Bearer abc") == Some("abc") && bearer("bearer abc") == Some("abc") && bearer("BEARER  abc ") == Some("abc"));
        assert!(bearer("Basic abc").is_none() && bearer("Bearerabc").is_none());
    }
}
