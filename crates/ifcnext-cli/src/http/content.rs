//! Bodies sent in parts: records as NDJSON, and files with their tags, ranges and gzip.

use super::request::header;
use super::{blocking, App};
use crate::files::Sent;
use crate::workspace::Content;
use axum::body::{Body, Bytes};
use axum::http::{header as names, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::stream::try_unfold;
use ifcnext_ops::{ErrorCode, OpError, Records};
use std::io::{self, Read, Seek, SeekFrom};

/// NDJSON bytes produced per batch (under one permit).
const NDJSON_CHUNK: usize = 64 << 10;
/// Bytes of a file read at once.
const FILE_CHUNK: u64 = 256 << 10;

/// Records as NDJSON; an error after the first record becomes the last line.
/// Records are made in batches, each under a permit: a client that reads
/// slowly holds none while a batch is sent.
pub(super) fn ndjson(recs: Records, app: App) -> Body {
    Body::from_stream(try_unfold(Some(recs), move |recs| {
        let app = app.clone();
        async move {
            let Some(recs) = recs else { return Ok(None) };
            let (chunk, rest) = app.work(move || Ok(batch(recs))).await.map_err(|e| io::Error::other(e.message))?;
            Ok::<_, io::Error>((!chunk.is_empty()).then(|| (Bytes::from(chunk), rest)))
        }
    }))
}

/// The next records (about [`NDJSON_CHUNK`] bytes), and the rest if there may be more.
fn batch(mut recs: Records) -> (Vec<u8>, Option<Records>) {
    let mut out = Vec::new();
    while out.len() < NDJSON_CHUNK {
        match recs.next() {
            Some(Ok(o)) => out.extend_from_slice(&o.json),
            Some(Err(e)) => {
                out.extend_from_slice(e.to_json().to_string().as_bytes());
                out.push(b'\n');
                return (out, None);
            }
            None => return (out, None),
        }
        out.push(b'\n');
    }
    (out, Some(recs))
}

/// `len` bytes of `body`, read as they are sent; a body that ends early cuts
/// the connection.
fn file_body(body: Sent, len: u64) -> Body {
    Body::from_stream(try_unfold((body, len), |(mut body, left)| async move {
        if left == 0 {
            return Ok(None);
        }
        let read = move || {
            let mut chunk = Vec::new();
            body.by_ref().take(left.min(FILE_CHUNK)).read_to_end(&mut chunk).map_err(|e| OpError::io(e.to_string(), &e))?;
            if chunk.is_empty() {
                return Err(OpError::new(ErrorCode::Io, format!("the file ended {left} bytes early")));
            }
            let left = left - chunk.len() as u64;
            Ok((Bytes::from(chunk), (body, left)))
        };
        blocking(read).await.map(Some).map_err(|e| io::Error::other(e.message))
    }))
}

/// Headers a browser script may read on a file or download.
// Content-Encoding too: Content-Length is that of the gzip, and a script that reads
// the length (the web viewer, for its progress) must know the body is unpacked
pub(super) const EXPOSED: &str = "Content-Disposition, Content-Encoding, ETag, Last-Modified, Content-Range, Accept-Ranges, Content-Length";

/// A file: 304 when the client has this version, 206 for a byte range (of
/// the IFC file), else 200; always with its length, tag and date.
pub(super) fn file(c: Content, request: &HeaderMap) -> Result<Response, OpError> {
    let tag = format!("\"{}\"", c.etag);
    let mut headers = HeaderMap::new();
    let mut set = |name: names::HeaderName, value: &str| headers.insert(name, header_value(value));
    set(names::ETAG, &tag);
    set(names::CACHE_CONTROL, if c.immutable { "private, max-age=31536000, immutable" } else { "private, no-cache" });
    set(names::VARY, "Accept-Encoding");
    set(names::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED);
    if let Some(t) = c.modified {
        set(names::LAST_MODIFIED, &crate::remote::http_date(t));
    }
    if header(request, "If-None-Match").is_some_and(|v| tag_matches(v, &c.etag)) {
        return Ok((StatusCode::NOT_MODIFIED, headers).into_response());
    }
    let range = match (&c.body, header(request, "Range")) {
        // If-Range: the range only of the version the client has
        (Sent::Plain(_), Some(v)) if header(request, "If-Range").is_none_or(|ir| ir.trim() == tag) => byte_range(v, c.len),
        _ => None,
    };
    let mut body = c.body;
    let (status, n) = match range {
        Some(Err(())) => {
            set(names::CONTENT_RANGE, &format!("bytes */{}", c.len));
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, headers).into_response());
        }
        Some(Ok((first, last))) => {
            if let Sent::Plain(f) = &mut body {
                f.seek(SeekFrom::Start(first)).map_err(|_| OpError::new(ErrorCode::Io, "cannot read the file"))?;
            }
            set(names::CONTENT_RANGE, &format!("bytes {first}-{last}/{}", c.len));
            (StatusCode::PARTIAL_CONTENT, last - first + 1)
        }
        None => (StatusCode::OK, c.len),
    };
    let name = header_file_name(c.name.rsplit('/').next().unwrap_or(&c.name), "model.ifc");
    set(names::CONTENT_TYPE, "application/octet-stream");
    set(names::CONTENT_DISPOSITION, &format!("attachment; filename=\"{name}\""));
    set(names::CONTENT_LENGTH, &n.to_string());
    if c.gzip {
        set(names::CONTENT_ENCODING, "gzip");
    } else {
        set(names::ACCEPT_RANGES, "bytes");
    }
    Ok((status, headers, file_body(body, n)).into_response())
}

/// `v` as a header value; empty when a header cannot hold it.
pub(super) fn header_value(v: &str) -> HeaderValue {
    HeaderValue::from_str(v).unwrap_or(HeaderValue::from_static(""))
}

/// Whether `If-None-Match` names `tag` (the same version in either encoding, or `*`).
pub(super) fn tag_matches(inm: &str, tag: &str) -> bool {
    let base = |t: &str| t.trim().trim_start_matches("W/").trim_matches('"').trim_end_matches(".gz").to_string();
    inm.split(',').any(|t| t.trim() == "*" || base(t) == base(tag))
}

/// A single byte range of `len` bytes: `Some(Ok((first, last)))`, `Some(Err)`
/// when it cannot be met (416), `None` for no range or one not served (the
/// whole file: several ranges, other units, nonsense).
fn byte_range(v: &str, len: u64) -> Option<Result<(u64, u64), ()>> {
    let spec = v.trim().strip_prefix("bytes=")?.trim();
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        return Some(if n == 0 || len == 0 { Err(()) } else { Ok((len.saturating_sub(n), len - 1)) });
    }
    let first: u64 = a.parse().ok()?;
    let last = if b.is_empty() { u64::MAX } else { b.parse().ok()? };
    Some(if first >= len || last < first { Err(()) } else { Ok((first, last.min(len - 1))) })
}

/// Send the stored gzip as it is: the client takes gzip and asks for no range
/// (a range is of the IFC file itself).
pub(super) fn wants_gzip(headers: &HeaderMap) -> bool {
    accepts_gzip(headers) && !headers.contains_key(names::RANGE)
}

/// Whether the client takes a gzip body (`Accept-Encoding: gzip`, not `gzip;q=0`).
fn accepts_gzip(headers: &HeaderMap) -> bool {
    header(headers, "Accept-Encoding").is_some_and(|v| {
        v.split(',').any(|c| {
            let mut parts = c.split(';').map(str::trim);
            let name = parts.next().unwrap_or_default();
            let q0 = parts.any(|p| p.strip_prefix("q=").is_some_and(|q| q.trim().parse::<f32>().is_ok_and(|q| q == 0.0)));
            (name.eq_ignore_ascii_case("gzip") || name.eq_ignore_ascii_case("x-gzip")) && !q0
        })
    })
}

/// `name` as a `Content-Disposition` file name holds it (printable ASCII);
/// `fallback` when nothing is left of it.
pub(super) fn header_file_name(name: &str, fallback: &str) -> String {
    let name: String = name.chars().map(|c| if c == ' ' || (c.is_ascii_graphic() && !matches!(c, '"' | '\\' | ';')) { c } else { '_' }).collect();
    if name.trim_matches(['.', ' ', '_']).is_empty() { fallback.to_string() } else { name }
}
