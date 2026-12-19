//! Bodies sent in parts: records as NDJSON, and files with their tags, ranges and gzip.

use super::limits::Permits;
use super::reply::{header, send_err, with_cors};
use super::Config;
use crate::files::Sent;
use crate::httpd::{Request, Response};
use crate::workspace::Content;
use ifcnext_ops::{ErrorCode, OpError, Records};
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicUsize, Ordering};

/// NDJSON bytes produced per batch (under one permit).
const NDJSON_CHUNK: usize = 64 << 10;

/// Records as NDJSON; an error after the first record becomes the last line.
/// Records are made in batches, each under a permit: a client that reads
/// slowly holds none while a batch is sent.
pub(super) struct Ndjson<'a> {
    recs: Records,
    permits: &'a Permits,
    buf: Vec<u8>,
    pos: usize,
    done: bool,
    /// Bytes handed out so far (for the request log).
    sent: &'a AtomicUsize,
}

impl<'a> Ndjson<'a> {
    pub(super) fn new(recs: Records, permits: &'a Permits, sent: &'a AtomicUsize) -> Ndjson<'a> {
        Ndjson { recs, permits, buf: Vec::new(), pos: 0, done: false, sent }
    }

    /// Replace `buf` with the next records (about [`NDJSON_CHUNK`] bytes).
    fn refill(&mut self) {
        let _p = self.permits.acquire();
        self.buf.clear();
        self.pos = 0;
        while !self.done && self.buf.len() < NDJSON_CHUNK {
            match self.recs.next() {
                Some(Ok(o)) => self.buf.extend_from_slice(&o.json),
                Some(Err(e)) => {
                    self.buf.extend_from_slice(e.to_json().to_string().as_bytes());
                    self.done = true;
                }
                None => {
                    self.done = true;
                    break;
                }
            }
            self.buf.push(b'\n');
        }
    }
}

impl Read for Ndjson<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos == self.buf.len() {
            if self.done {
                return Ok(0);
            }
            self.refill();
            if self.buf.is_empty() {
                return Ok(0);
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        self.sent.fetch_add(n, Ordering::Relaxed);
        Ok(n)
    }
}

/// Headers a browser script may read on a file or download.
// Content-Encoding too: Content-Length is that of the gzip, and a script that reads
// the length (the web viewer, for its progress) must know the body is unpacked
pub(super) const EXPOSED: &str = "Content-Disposition, Content-Encoding, ETag, Last-Modified, Content-Range, Accept-Ranges, Content-Length";

/// Send a file: 304 when the client has this version, 206 for a byte range
/// (of the IFC file), else 200; always with its length, tag and date.
pub(super) fn send_content(req: Request<'_>, cfg: &Config, c: Content) -> (u16, usize) {
    let tag = format!("\"{}\"", c.etag);
    let cache = if c.immutable { "private, max-age=31536000, immutable" } else { "private, no-cache" };
    let mut common = vec![header("ETag", &tag), header("Cache-Control", cache), header("Vary", "Accept-Encoding"), header("Access-Control-Expose-Headers", EXPOSED)];
    if let Some(t) = c.modified {
        common.push(header("Last-Modified", &crate::remote::http_date(t)));
    }
    let finish = |r: Response<'_>, req: Request<'_>, status: u16, sent: usize| {
        let mut r = r;
        for h in &common {
            r = r.with_header(h.clone());
        }
        let r = with_cors(r, &req, cfg);
        let _ = req.respond(r);
        (status, sent)
    };
    if req.header("If-None-Match").is_some_and(|v| tag_matches(v, &c.etag)) {
        return finish(Response::empty(304), req, 304, 0);
    }
    let range = match (&c.body, req.header("Range")) {
        // If-Range: the range only of the version the client has
        (Sent::Plain(_), Some(v)) if req.header("If-Range").is_none_or(|ir| ir.trim() == tag) => byte_range(v, c.len),
        _ => None,
    };
    let name = header_file_name(c.name.rsplit('/').next().unwrap_or(&c.name), "model.ifc");
    let mut body = c.body;
    let (status, first, n) = match range {
        Some(Err(())) => {
            let r = Response::empty(416).with_header(header("Content-Range", &format!("bytes */{}", c.len)));
            return finish(r, req, 416, 0);
        }
        Some(Ok((a, b))) => {
            if let Sent::Plain(f) = &mut body {
                if f.seek(SeekFrom::Start(a)).is_err() {
                    return (500, send_err(req, cfg, &OpError::new(ErrorCode::Io, "cannot read the file")));
                }
            }
            (206, a, b - a + 1)
        }
        None => (200, 0, c.len),
    };
    let sent = AtomicUsize::new(0);
    let mut r = Response::sized(status, CountRead { inner: Box::new(body), sent: &sent }, n)
        .with_header(header("Content-Type", "application/octet-stream"))
        .with_header(header("Content-Disposition", &format!("attachment; filename=\"{name}\"")));
    if c.gzip {
        r = r.with_header(header("Content-Encoding", "gzip"));
    } else {
        r = r.with_header(header("Accept-Ranges", "bytes"));
    }
    if status == 206 {
        r = r.with_header(header("Content-Range", &format!("bytes {first}-{}/{}", first + n - 1, c.len)));
    }
    let (st, _) = finish(r, req, status, 0);
    (st, sent.load(Ordering::Relaxed))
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
pub(super) fn wants_gzip(req: &Request<'_>) -> bool {
    accepts_gzip(req) && req.header("Range").is_none()
}

/// Whether the client takes a gzip body (`Accept-Encoding: gzip`, not `gzip;q=0`).
fn accepts_gzip(req: &Request<'_>) -> bool {
    req.header("Accept-Encoding").is_some_and(|v| {
        v.split(',').any(|c| {
            let mut parts = c.split(';').map(str::trim);
            let name = parts.next().unwrap_or_default();
            let q0 = parts.any(|p| p.strip_prefix("q=").is_some_and(|q| q.trim().parse::<f32>().is_ok_and(|q| q == 0.0)));
            (name.eq_ignore_ascii_case("gzip") || name.eq_ignore_ascii_case("x-gzip")) && !q0
        })
    })
}

/// A body that counts the bytes sent (for the log).
struct CountRead<'a> {
    inner: Box<dyn Read + Send>,
    sent: &'a AtomicUsize,
}

impl Read for CountRead<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let k = self.inner.read(buf)?;
        self.sent.fetch_add(k, Ordering::Relaxed);
        Ok(k)
    }
}

/// `name` as a `Content-Disposition` file name holds it (printable ASCII);
/// `fallback` when nothing is left of it.
pub(super) fn header_file_name(name: &str, fallback: &str) -> String {
    let name: String = name.chars().map(|c| if c == ' ' || (c.is_ascii_graphic() && !matches!(c, '"' | '\\' | ';')) { c } else { '_' }).collect();
    if name.trim_matches(['.', ' ', '_']).is_empty() { fallback.to_string() } else { name }
}
