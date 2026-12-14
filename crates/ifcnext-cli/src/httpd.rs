//! The HTTP/1.1 server under `ifcnext serve`: small, blocking, and written for
//! clients that may be hostile, since everything here runs before the token is
//! checked.
//!
//! - **Bounded connections.** One thread per connection, at most
//!   `max_connections` at a time. Past that, a canned `503` is handed to a
//!   single helper thread (through a bounded queue), so the accept loop never
//!   writes to or reads from a client and a slow one cannot stall it.
//! - **Bounded request heads.** A line (request line or header) is at most
//!   [`MAX_LINE`] bytes, a request has at most [`MAX_HEADERS`] headers and
//!   [`MAX_HEAD`] bytes of them, and the whole head must arrive within
//!   [`HEAD_TIMEOUT`]. Too much is `431`, too slow is `408`; both close.
//! - **Socket timeouts.** Every read and write on a connection gives up after
//!   [`READ_TIMEOUT`] / [`WRITE_TIMEOUT`]; an idle keep-alive connection is
//!   closed after [`READ_TIMEOUT`].
//! - **Bounded body drain.** A body the handler did not read is skipped with a
//!   fixed buffer when at most [`MAX_DRAIN`] bytes remain; otherwise the reply
//!   says `Connection: close` and the connection is closed. The size a client
//!   announces never decides an allocation.
//! - **Strict framing.** `Content-Length` must be digits (repeats must agree);
//!   `Transfer-Encoding` must be exactly `chunked` and may not come with a
//!   `Content-Length` (request smuggling); chunk-size lines are bounded.
//!
//! Replies with a known length carry `Content-Length`; streamed replies use
//! chunked encoding (HTTP/1.1) or end with the connection (HTTP/1.0).
//! HTTP/1.0 connections serve one request. Pipelined requests are answered in
//! order, one at a time.

use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Longest request line or header line, CRLF included.
pub const MAX_LINE: usize = 8 << 10;
/// Most headers in one request.
pub const MAX_HEADERS: usize = 100;
/// Most bytes in a request head (request line and headers).
pub const MAX_HEAD: usize = 64 << 10;
/// The whole head must arrive within this time of its first byte.
pub const HEAD_TIMEOUT: Duration = Duration::from_secs(30);
/// One read from a client (also: how long an idle connection is kept).
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// One write to a client.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(60);
/// Most unread body bytes skipped to keep a connection open.
pub const MAX_DRAIN: u64 = 64 << 10;
/// Longest chunk-size line of a chunked body.
const MAX_CHUNK_LINE: usize = 1 << 10;
/// How long a closing connection skips what the client still sends.
pub const LINGER: Duration = Duration::from_secs(2);
/// Refused connections waiting for their 503 (more are dropped unanswered).
const REFUSE_QUEUE: usize = 64;
/// How long a refused connection is given to take its 503.
const REFUSE_LINGER: Duration = Duration::from_millis(250);
/// Buffer sizes for a connection and for one chunk of a streamed reply.
const IO_BUFFER: usize = 16 << 10;
const STREAM_CHUNK: usize = 64 << 10;

/// A request or reply header.
#[derive(Clone, Debug)]
pub struct Header {
    pub name: String,
    pub value: String,
}

impl Header {
    pub fn new(name: &str, value: &str) -> Header {
        // a reply header never breaks the head: CR and LF cannot be sent
        let clean = |s: &str| s.chars().filter(|c| *c != '\r' && *c != '\n').collect::<String>();
        Header { name: clean(name), value: clean(value) }
    }
    /// Whether this header is `name` (case-insensitive).
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }
}

/// A reply: status, headers and a body.
pub struct Response<'a> {
    status: u16,
    headers: Vec<Header>,
    body: Payload<'a>,
}

enum Payload<'a> {
    Bytes(Vec<u8>),
    Stream(Box<dyn Read + 'a>),
    /// Read as it is sent, of a known length (sent with `Content-Length`).
    Sized(Box<dyn Read + 'a>, u64),
}

impl<'a> Response<'a> {
    /// A reply whose body is `body` (sent with `Content-Length`).
    pub fn bytes(status: u16, body: Vec<u8>) -> Response<'a> {
        Response { status, headers: Vec::new(), body: Payload::Bytes(body) }
    }
    /// A reply without a body.
    pub fn empty(status: u16) -> Response<'a> {
        Response::bytes(status, Vec::new())
    }
    /// A reply whose body is read from `body` as it is sent (chunked).
    pub fn stream(status: u16, body: impl Read + 'a) -> Response<'a> {
        Response { status, headers: Vec::new(), body: Payload::Stream(Box::new(body)) }
    }
    /// A reply whose `len` bytes are read from `body` as they are sent, with
    /// `Content-Length`; a body that ends early cuts the connection.
    pub fn sized(status: u16, body: impl Read + 'a, len: u64) -> Response<'a> {
        Response { status, headers: Vec::new(), body: Payload::Sized(Box::new(body), len) }
    }
    pub fn with_header(mut self, h: Header) -> Response<'a> {
        self.headers.push(h);
        self
    }
}

/// How the body of a request is framed, and how much of it is left.
#[derive(Debug)]
enum Framing {
    /// `Content-Length`: bytes left.
    Length(u64),
    Chunked(Chunk),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Chunk {
    /// Next: a chunk-size line.
    Size,
    /// Inside a chunk: bytes left.
    Data(u64),
    /// Next: the CRLF after a chunk.
    DataEnd,
    /// The body has been read (trailers included).
    Done,
}

impl Framing {
    fn finished(&self) -> bool {
        matches!(self, Framing::Length(0) | Framing::Chunked(Chunk::Done))
    }
}

/// What the connection loop and the request share.
struct State {
    framing: Framing,
    /// A `100 Continue` is owed before the first read of the body.
    expect_continue: bool,
    /// The connection ends after this request.
    close: bool,
    responded: bool,
}

type Reader = BufReader<TcpStream>;
type Writer = BufWriter<TcpStream>;

/// One request on a connection: its head, its body (read with
/// [`Request::as_reader`]) and the way to answer it ([`Request::respond`]).
/// A request dropped without an answer gets `500` and the connection closes.
pub struct Request<'c> {
    method: String,
    url: String,
    http11: bool,
    headers: Vec<Header>,
    body_length: Option<u64>,
    /// The address of the client (of the proxy, behind one).
    peer: Option<std::net::IpAddr>,
    r: &'c mut Reader,
    w: &'c mut Writer,
    st: &'c mut State,
}

impl Request<'_> {
    /// The address the connection comes from (behind a proxy: the proxy's).
    pub fn peer_ip(&self) -> Option<std::net::IpAddr> {
        self.peer
    }
    pub fn method(&self) -> &str {
        &self.method
    }
    /// The request target as sent (path and query string).
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn headers(&self) -> &[Header] {
        &self.headers
    }
    /// The value of the first header `name`, if any.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.is(name)).map(|h| h.value.as_str())
    }
    /// `Content-Length`, when the body has one (not chunked).
    pub fn body_length(&self) -> Option<u64> {
        self.body_length
    }
    /// The body. A read error (a timeout, a broken chunk) ends the connection
    /// after the reply.
    pub fn as_reader(&mut self) -> BodyReader<'_> {
        BodyReader { r: self.r, w: self.w, st: self.st }
    }

    /// Send `res`. Errors mean the client went away; the connection closes.
    pub fn respond(self, res: Response<'_>) -> io::Result<()> {
        let st = self.st;
        st.responded = true;
        // a body we would have to skip in full (or cannot measure, or was never
        // asked for with 100-continue) ends the connection instead
        let unread = match st.framing {
            Framing::Length(n) => n,
            Framing::Chunked(Chunk::Done) => 0,
            Framing::Chunked(_) => u64::MAX,
        };
        if unread > MAX_DRAIN || (unread > 0 && st.expect_continue) {
            st.close = true;
        }
        let stream = matches!(res.body, Payload::Stream(_));
        if stream && !self.http11 {
            st.close = true; // HTTP/1.0: the end of the connection ends the body
        }
        let head_only = self.method.eq_ignore_ascii_case("HEAD");
        let no_body = head_only || res.status == 204 || res.status == 304 || (100..200).contains(&res.status);
        let r = write_reply(self.w, res, self.http11, st.close, no_body);
        if r.is_err() {
            st.close = true;
        }
        r
    }
}

fn write_reply(w: &mut Writer, res: Response<'_>, http11: bool, close: bool, no_body: bool) -> io::Result<()> {
    write!(w, "HTTP/1.1 {} {}\r\n", res.status, reason(res.status))?;
    for h in &res.headers {
        write!(w, "{}: {}\r\n", h.name, h.value)?;
    }
    if close {
        w.write_all(b"Connection: close\r\n")?;
    }
    match res.body {
        Payload::Bytes(b) => {
            if res.status != 204 && !(100..200).contains(&res.status) {
                write!(w, "Content-Length: {}\r\n", b.len())?;
            }
            w.write_all(b"\r\n")?;
            if !no_body {
                w.write_all(&b)?;
            }
        }
        Payload::Sized(body, len) => {
            write!(w, "Content-Length: {len}\r\n\r\n")?;
            if !no_body {
                let sent = io::copy(&mut body.take(len), w)?;
                if sent < len {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, format!("the body ended after {sent} of {len} bytes")));
                }
            }
        }
        Payload::Stream(mut body) => {
            let chunked = http11 && !no_body;
            if chunked {
                w.write_all(b"Transfer-Encoding: chunked\r\n")?;
            }
            w.write_all(b"\r\n")?;
            if !no_body {
                let mut buf = vec![0u8; STREAM_CHUNK];
                loop {
                    let n = match body.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e), // the reply is cut short: the client sees no final chunk
                    };
                    if chunked {
                        write!(w, "{n:x}\r\n")?;
                        w.write_all(&buf[..n])?;
                        w.write_all(b"\r\n")?;
                    } else {
                        w.write_all(&buf[..n])?;
                    }
                }
                if chunked {
                    w.write_all(b"0\r\n\r\n")?;
                }
            }
        }
    }
    w.flush()
}

/// The body of a request.
pub struct BodyReader<'a> {
    r: &'a mut Reader,
    w: &'a mut Writer,
    st: &'a mut State,
}

impl Read for BodyReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.st.framing.finished() {
            return Ok(0);
        }
        if self.st.expect_continue {
            self.st.expect_continue = false;
            self.w.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").and_then(|_| self.w.flush())?;
        }
        let r = read_body(self.r, &mut self.st.framing, buf);
        if !r.as_ref().is_ok_and(|&n| n > 0 || self.st.framing.finished()) {
            self.st.close = true;
        }
        r
    }
}

fn eof() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "the connection closed inside the request body")
}

fn bad_chunk(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("bad chunked body: {why}"))
}

fn read_body(r: &mut Reader, framing: &mut Framing, buf: &mut [u8]) -> io::Result<usize> {
    match framing {
        Framing::Length(left) => {
            let want = (*left).min(buf.len() as u64) as usize;
            // a body cut short ends early (the reader sees fewer bytes than announced)
            let n = r.read(&mut buf[..want])?;
            *left -= n as u64;
            Ok(n)
        }
        Framing::Chunked(c) => loop {
            match *c {
                Chunk::Done => return Ok(0),
                Chunk::Size => {
                    let line = read_line(r, MAX_CHUNK_LINE, None).map_err(|e| e.into_io("chunk size"))?.ok_or_else(eof)?;
                    let size = std::str::from_utf8(&line).ok().map(|l| l.split(';').next().unwrap_or("").trim()).unwrap_or("");
                    if size.is_empty() || size.len() > 16 || !size.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(bad_chunk("chunk size is not a hex number"));
                    }
                    let n = u64::from_str_radix(size, 16).map_err(|_| bad_chunk("chunk size"))?;
                    if n == 0 {
                        // trailers, up to the empty line; their content is ignored
                        for _ in 0..=MAX_HEADERS {
                            let t = read_line(r, MAX_LINE, None).map_err(|e| e.into_io("trailer"))?.ok_or_else(eof)?;
                            if t.is_empty() {
                                *c = Chunk::Done;
                                return Ok(0);
                            }
                        }
                        return Err(bad_chunk("too many trailers"));
                    }
                    *c = Chunk::Data(n);
                }
                Chunk::Data(left) => {
                    let want = left.min(buf.len() as u64) as usize;
                    let n = r.read(&mut buf[..want])?;
                    if n == 0 {
                        return Err(eof());
                    }
                    *c = if left == n as u64 { Chunk::DataEnd } else { Chunk::Data(left - n as u64) };
                    return Ok(n);
                }
                Chunk::DataEnd => {
                    let line = read_line(r, 2, None).map_err(|e| e.into_io("chunk end"))?.ok_or_else(eof)?;
                    if !line.is_empty() {
                        return Err(bad_chunk("no CRLF after a chunk"));
                    }
                    *c = Chunk::Size;
                }
            }
        },
    }
}

/// Why a request head was refused: the status to answer with (the
/// connection then closes), or `None` to close without a word.
struct HeadError(Option<(u16, &'static str)>);

impl HeadError {
    fn into_io(self, what: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, format!("{what}: {}", self.0.map_or("connection error", |(_, m)| m)))
    }
}

const TOO_LONG: HeadError = HeadError(Some((431, "request header line too long")));

/// One line without its CRLF (a bare LF also ends it), at most `max` bytes;
/// `Ok(None)` at a clean end of the stream before any byte.
fn read_line(r: &mut Reader, max: usize, deadline: Option<Instant>) -> Result<Option<Vec<u8>>, HeadError> {
    let mut line = Vec::new();
    loop {
        if deadline.is_some_and(|d| Instant::now() > d) {
            return Err(HeadError(Some((408, "request head took too long"))));
        }
        let avail = match r.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) && !line.is_empty() => {
                return Err(HeadError(Some((408, "request head took too long"))))
            }
            Err(_) => return Err(HeadError(None)),
        };
        if avail.is_empty() {
            return if line.is_empty() { Ok(None) } else { Err(HeadError(None)) };
        }
        let (take, done) = match avail.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (avail.len(), false),
        };
        if line.len() + take > max {
            return Err(TOO_LONG);
        }
        line.extend_from_slice(&avail[..take]);
        r.consume(take);
        if done {
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(Some(line));
        }
    }
}

/// A parsed request head.
struct Head {
    method: String,
    url: String,
    http11: bool,
    headers: Vec<Header>,
}

fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

const BAD: HeadError = HeadError(Some((400, "malformed request")));

/// The request line and headers; `Ok(None)` when the client closed (or went
/// idle) before starting a request.
fn read_head(r: &mut Reader) -> Result<Option<Head>, HeadError> {
    // the first byte starts the clock; waiting for it is the idle timeout
    match r.fill_buf() {
        Ok([]) | Err(_) => return Ok(None),
        Ok(_) => {}
    }
    let deadline = Some(Instant::now() + HEAD_TIMEOUT);
    let mut total = 0;
    // RFC 9112 2.2: empty lines before a request line are ignored (a few)
    let mut line = Vec::new();
    for _ in 0..4 {
        match read_line(r, MAX_LINE, deadline)? {
            None => return Ok(None),
            Some(l) if l.is_empty() => continue,
            Some(l) => {
                line = l;
                break;
            }
        }
    }
    total += line.len();
    let text = std::str::from_utf8(&line).map_err(|_| BAD)?;
    let mut parts = text.split(' ');
    let (Some(method), Some(url), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return Err(BAD) };
    if method.is_empty() || !method.bytes().all(is_tchar) || url.is_empty() || !url.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(BAD);
    }
    let http11 = match version {
        "HTTP/1.1" => true,
        "HTTP/1.0" => false,
        v if v.starts_with("HTTP/") => return Err(HeadError(Some((505, "only HTTP/1.0 and HTTP/1.1 are served")))),
        _ => return Err(BAD),
    };
    let mut headers = Vec::new();
    loop {
        let l = read_line(r, MAX_LINE, deadline)?.ok_or(HeadError(None))?;
        if l.is_empty() {
            break;
        }
        total += l.len();
        if headers.len() == MAX_HEADERS || total > MAX_HEAD {
            return Err(HeadError(Some((431, "too many request headers"))));
        }
        // obsolete line folding (a line starting with whitespace) is refused (RFC 9112 5.2)
        let colon = l.iter().position(|&b| b == b':').ok_or(BAD)?;
        let (name, value) = (&l[..colon], &l[colon + 1..]);
        if name.is_empty() || !name.iter().all(|&b| is_tchar(b)) || value.iter().any(|&b| (b < 0x20 && b != b'\t') || b == 0x7f) {
            return Err(BAD);
        }
        let value = std::str::from_utf8(value).map_err(|_| BAD)?.trim_matches([' ', '\t']);
        headers.push(Header { name: String::from_utf8_lossy(name).into_owned(), value: value.to_string() });
    }
    Ok(Some(Head { method: method.to_string(), url: url.to_string(), http11, headers }))
}

/// The framing, `Expect` and keep-alive of a request.
fn framing_of(head: &Head) -> Result<(Framing, Option<u64>, bool, bool), HeadError> {
    let mut length: Option<u64> = None;
    for h in head.headers.iter().filter(|h| h.is("Content-Length")) {
        let v = h.value.as_str();
        if v.is_empty() || v.len() > 19 || !v.bytes().all(|b| b.is_ascii_digit()) {
            return Err(HeadError(Some((400, "bad Content-Length"))));
        }
        let n: u64 = v.parse().map_err(|_| HeadError(Some((400, "bad Content-Length"))))?;
        if length.is_some_and(|l| l != n) {
            return Err(HeadError(Some((400, "conflicting Content-Length headers"))));
        }
        length = Some(n);
    }
    let te: Vec<&Header> = head.headers.iter().filter(|h| h.is("Transfer-Encoding")).collect();
    let framing = if te.is_empty() {
        Framing::Length(length.unwrap_or(0))
    } else {
        if length.is_some() || !head.http11 {
            return Err(HeadError(Some((400, "Transfer-Encoding with Content-Length (or on HTTP/1.0)"))));
        }
        if te.len() != 1 || !te[0].value.eq_ignore_ascii_case("chunked") {
            return Err(HeadError(Some((501, "only Transfer-Encoding: chunked is supported"))));
        }
        Framing::Chunked(Chunk::Size)
    };
    let expect = match head.headers.iter().find(|h| h.is("Expect")) {
        None => false,
        Some(h) if h.value.eq_ignore_ascii_case("100-continue") => head.http11,
        Some(_) => return Err(HeadError(Some((417, "unsupported Expect")))),
    };
    let close_token = head.headers.iter().filter(|h| h.is("Connection")).any(|h| h.value.split(',').any(|t| t.trim().eq_ignore_ascii_case("close")));
    let close = !head.http11 || close_token;
    let body_length = if matches!(framing, Framing::Length(_)) { length } else { None };
    Ok((framing, body_length, expect, close))
}

/// A short reply sent when a request is refused before the handler sees it.
fn write_error(w: &mut Writer, status: u16, message: &str) {
    let body = format!("{{\"error\":{{\"code\":\"{}\",\"message\":\"{}\"}}}}", code_of(status), message);
    let _ = write!(w, "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", reason(status), body.len());
    let _ = w.flush();
}

fn code_of(status: u16) -> &'static str {
    match status {
        408 => "timeout",
        413 | 431 => "too_large",
        500 => "internal",
        503 => "busy",
        _ => "bad_request",
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        417 => "Expectation Failed",
        422 => "Unprocessable Content",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "",
    }
}

/// Serve the requests of one connection, one after the other.
fn connection(stream: TcpStream, handler: &(dyn Fn(Request<'_>) + Sync)) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let Ok(out) = stream.try_clone() else { return };
    let peer = stream.peer_addr().ok().map(|a| a.ip());
    let mut r = BufReader::with_capacity(IO_BUFFER, stream);
    let mut w = BufWriter::with_capacity(IO_BUFFER, out);
    loop {
        let head = match read_head(&mut r) {
            Ok(Some(h)) => h,
            Ok(None) | Err(HeadError(None)) => break,
            Err(HeadError(Some((status, message)))) => {
                write_error(&mut w, status, message);
                break;
            }
        };
        let (framing, body_length, expect_continue, close) = match framing_of(&head) {
            Ok(f) => f,
            Err(HeadError(Some((status, message)))) => {
                write_error(&mut w, status, message);
                break;
            }
            Err(HeadError(None)) => break,
        };
        let mut st = State { framing, expect_continue, close, responded: false };
        let req = Request { method: head.method, url: head.url, http11: head.http11, headers: head.headers, body_length, peer, r: &mut r, w: &mut w, st: &mut st };
        // a panic in one request must not take the server down
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handler(req))).is_err();
        if !st.responded {
            write_error(&mut w, 500, "the request was not answered");
            break;
        }
        // after a panic a reply may have been cut short: the stream is no longer in step
        if st.close || panicked {
            break;
        }
        // skip what is left of a small unread body (at most MAX_DRAIN bytes)
        let mut sink = [0u8; 8 << 10];
        let mut body = BodyReader { r: &mut r, w: &mut w, st: &mut st };
        let drained = loop {
            match body.read(&mut sink) {
                Ok(0) => break true,
                Ok(_) => {}
                Err(_) => break false,
            }
        };
        if !drained || st.close {
            break;
        }
    }
    let _ = w.flush();
    linger(r.get_mut());
}

/// Close a connection gently: stop writing, then skip what the client still
/// sends for a moment (at most [`MAX_DRAIN`] bytes, at most [`LINGER`]), so
/// that unread request bytes do not make the system reset the connection
/// before the client has read the reply.
fn linger(s: &mut TcpStream) {
    let _ = s.shutdown(Shutdown::Write);
    let until = Instant::now() + LINGER;
    let mut sink = [0u8; 4 << 10];
    let mut skipped = 0u64;
    while skipped < MAX_DRAIN {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || s.set_read_timeout(Some(left)).is_err() {
            break;
        }
        match s.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => skipped += n as u64,
        }
    }
}

/// Counts an open connection until dropped.
struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The canned reply to a connection over the limit.
fn busy_reply() -> Vec<u8> {
    let body = r#"{"error":{"code":"busy","message":"too many connections open; retry later"}}"#;
    format!("HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nRetry-After: 1\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

/// The helper thread that answers refused connections: a 503, a short wait
/// for the client to take it (so that unread request bytes do not reset the
/// connection first), then close. Never reads more than a few KiB.
fn refuser() -> io::Result<SyncSender<TcpStream>> {
    let (tx, rx) = mpsc::sync_channel::<TcpStream>(REFUSE_QUEUE);
    let busy = busy_reply();
    std::thread::Builder::new().name("ifcnext-busy".into()).spawn(move || {
        for mut s in rx {
            let _ = s.set_write_timeout(Some(REFUSE_LINGER));
            let _ = s.write_all(&busy);
            let _ = s.shutdown(Shutdown::Write);
            let _ = s.set_read_timeout(Some(REFUSE_LINGER));
            let until = Instant::now() + REFUSE_LINGER;
            let mut sink = [0u8; 4 << 10];
            let mut read = 0;
            while Instant::now() < until && read < 4 * sink.len() {
                match s.read(&mut sink) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => read += n,
                }
            }
        }
    })?;
    Ok(tx)
}

/// A listening server.
pub struct Server {
    listener: TcpListener,
    max_connections: usize,
}

impl Server {
    pub fn bind(addr: &str, max_connections: usize) -> io::Result<Server> {
        Ok(Server { listener: TcpListener::bind(addr)?, max_connections: max_connections.max(1) })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Accept connections forever; `handler` answers each request (on the
    /// connection's thread) with [`Request::respond`].
    pub fn run<H>(self, handler: H) -> io::Result<()>
    where
        H: Fn(Request<'_>) + Send + Sync + 'static,
    {
        let handler = Arc::new(handler);
        let open = Arc::new(AtomicUsize::new(0));
        let refuse = refuser()?;
        for conn in self.listener.incoming() {
            let stream = match conn {
                Ok(s) => s,
                Err(_) => {
                    // out of file descriptors and the like: do not spin
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
            };
            if open.load(Ordering::Acquire) >= self.max_connections {
                ifcnext_ops::log::record(log::Level::Warn, "ifcnext::http", format_args!("{} connections open: a new one is refused (503)", self.max_connections));
                // full queue: the connection is dropped without an answer
                if let Err(TrySendError::Disconnected(_)) = refuse.try_send(stream) {
                    return Err(io::Error::other("the 503 thread stopped"));
                }
                continue;
            }
            open.fetch_add(1, Ordering::AcqRel);
            let (guard, handler) = (Open(open.clone()), handler.clone());
            let spawned = std::thread::Builder::new().name("ifcnext-conn".into()).spawn(move || {
                let _guard = guard;
                connection(stream, &*handler);
            });
            if spawned.is_err() {
                eprintln!("ifcnext: cannot start a connection thread");
                ifcnext_ops::log::record(log::Level::Error, "ifcnext::http", format_args!("cannot start a connection thread"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A connected pair: what the client sends is read by the server side.
    fn pair(input: &[u8]) -> (Reader, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s, _) = l.accept().unwrap();
        c.write_all(input).unwrap();
        c.shutdown(Shutdown::Write).unwrap();
        (BufReader::new(s), c)
    }

    fn head(input: &str) -> Result<Option<Head>, Option<u16>> {
        let (mut r, _c) = pair(input.as_bytes());
        read_head(&mut r).map_err(|e| e.0.map(|x| x.0))
    }

    #[test]
    fn heads() {
        let h = head("\r\nGET /v1/x?a=b HTTP/1.1\r\nHost: h\r\nX-A:  v \r\n\r\n").unwrap().unwrap();
        assert_eq!((h.method.as_str(), h.url.as_str(), h.http11), ("GET", "/v1/x?a=b", true));
        assert_eq!((h.headers[1].name.as_str(), h.headers[1].value.as_str()), ("X-A", "v"));
        assert!(head("").unwrap().is_none());
        assert_eq!(head("GET / HTTP/2.0\r\n\r\n").err(), Some(Some(505)));
        assert_eq!(head("GET /\r\n\r\n").err(), Some(Some(400)));
        assert_eq!(head("GET / HTTP/1.1\r\n folded\r\n\r\n").err(), Some(Some(400)));
        assert_eq!(head("GET / HTTP/1.1\r\nBad Name: x\r\n\r\n").err(), Some(Some(400)));
        let long = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_LINE));
        assert_eq!(head(&long).err(), Some(Some(431)));
        let many = format!("GET / HTTP/1.1\r\n{}\r\n", "X: y\r\n".repeat(MAX_HEADERS + 1));
        assert_eq!(head(&many).err(), Some(Some(431)));
        let ok = format!("GET / HTTP/1.1\r\n{}\r\n", "X: y\r\n".repeat(MAX_HEADERS));
        assert!(head(&ok).unwrap().is_some());
    }

    #[test]
    fn framing() {
        let f = |s: &str| framing_of(&head(s).unwrap().unwrap()).map(|(f, l, e, c)| (format!("{f:?}"), l, e, c)).map_err(|e| e.0.map(|x| x.0));
        assert_eq!(f("POST / HTTP/1.1\r\nContent-Length: 100000000000000\r\n\r\n").unwrap(), ("Length(100000000000000)".into(), Some(100000000000000), false, false));
        assert_eq!(f("POST / HTTP/1.1\r\nContent-Length: 99999999999999999999\r\n\r\n").err(), Some(Some(400)));
        assert_eq!(f("POST / HTTP/1.1\r\nContent-Length: -1\r\n\r\n").err(), Some(Some(400)));
        assert_eq!(f("POST / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n").err(), Some(Some(400)));
        assert_eq!(f("POST / HTTP/1.1\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n").err(), Some(Some(400)));
        assert_eq!(f("POST / HTTP/1.1\r\nTransfer-Encoding: gzip\r\n\r\n").err(), Some(Some(501)));
        assert_eq!(f("POST / HTTP/1.1\r\nExpect: nope\r\n\r\n").err(), Some(Some(417)));
        assert_eq!(f("POST / HTTP/1.1\r\nTransfer-Encoding: Chunked\r\nExpect: 100-continue\r\nConnection: keep-alive, close\r\n\r\n").unwrap(), ("Chunked(Size)".into(), None, true, true));
        assert!(f("GET / HTTP/1.0\r\n\r\n").unwrap().3, "HTTP/1.0 closes");
    }

    #[test]
    fn chunked_bodies() {
        let read = |s: &str| -> io::Result<Vec<u8>> {
            let (mut r, _c) = pair(s.as_bytes());
            let mut f = Framing::Chunked(Chunk::Size);
            let mut out = Vec::new();
            let mut buf = [0u8; 3];
            loop {
                match read_body(&mut r, &mut f, &mut buf)? {
                    0 => return Ok(out),
                    n => out.extend_from_slice(&buf[..n]),
                }
            }
        };
        assert_eq!(read("5;ext=1\r\nhello\r\n1\r\n!\r\n0\r\nTrailer: x\r\n\r\n").unwrap(), b"hello!");
        assert!(read("zz\r\n").is_err());
        assert!(read("fffffffffffffffff\r\n").is_err());
        assert!(read("5\r\nhelloXX0\r\n\r\n").is_err());
        assert!(read("5\r\nhel").is_err());
        assert!(read(&format!("{}1\r\n", "0".repeat(MAX_CHUNK_LINE))).is_err());
    }
}
