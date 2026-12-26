//! Models kept in object storage or on a web server: `https://` (and
//! `http://`), `s3://bucket/key` (AWS S3 and S3-compatible stores:
//! Cloudflare R2, MinIO, ...), `gs://bucket/key` (Google Cloud Storage,
//! through its S3-compatible XML API) and `az://account/container/blob`
//! (Azure Blob Storage). Objects are read, listed, written (`PUT`, one
//! request: up to 5 GB) and deleted.
//!
//! Credentials come from the usual variable names, read from the
//! environment ([`Remote::from_env`]) or from a table of an `ifcnext.toml`
//! ([`Remote::from_vars`]):
//!
//! | Store | Variables |
//! |---|---|
//! | S3 | `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `AWS_REGION` (or `AWS_DEFAULT_REGION`), `AWS_ENDPOINT_URL_S3` / `AWS_ENDPOINT_URL` (R2, MinIO, Ceph, any S3-compatible store), `AWS_S3_ADDRESSING_STYLE=virtual` (stores that want `bucket.host`) |
//! | GCS | `GCS_HMAC_ACCESS_ID`, `GCS_HMAC_SECRET` (an HMAC key of a service account) |
//! | Azure | `AZURE_STORAGE_SAS_TOKEN`, or `AZURE_STORAGE_KEY` (the account key); `AZURE_STORAGE_BLOB_ENDPOINT` (Azurite, sovereign clouds) |
//!
//! Without credentials the requests are anonymous (public buckets and
//! containers). Requests to S3 are signed with Signature Version 4, to Azure
//! with Shared Key; nothing secret goes into a message: errors name a location
//! by its redacted form (no query string) and never quote the client's own
//! error text unfiltered. Redirects of S3 and Azure requests are not followed
//! (they would carry signature headers to another host); a plain `https://`
//! location follows them (it sends no secret header).

use crate::hex;
use hmac::{Hmac, KeyInit, Mac};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use ifcnext_write::calendar::{days_from_civil, UtcTime};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Response = ureq::http::Response<ureq::Body>;

/// A model's location outside the local file system.
#[derive(Clone, PartialEq, Eq)]
pub enum Location {
    /// `http://` or `https://`, as given (a presigned or SAS URL included).
    Http(String),
    /// `s3://bucket/key`, or `gs://bucket/key` (`gcs`: Google Cloud Storage,
    /// spoken to as an S3 store at `storage.googleapis.com`).
    S3 { bucket: String, key: String, gcs: bool },
    /// `az://account/container/blob`.
    Azure { account: String, container: String, blob: String },
}

impl Location {
    /// The location `s` names, or `None` for a local path.
    pub fn parse(s: &str) -> Option<Location> {
        let (scheme, rest) = s.split_once("://")?;
        match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" => Some(Location::Http(s.to_string())),
            "s3" | "gs" => {
                let (bucket, key) = rest.split_once('/').unwrap_or((rest, ""));
                (!bucket.is_empty()).then(|| Location::S3 { bucket: bucket.into(), key: key.into(), gcs: scheme.eq_ignore_ascii_case("gs") })
            }
            "az" => {
                let mut parts = rest.splitn(3, '/');
                let (account, container) = (parts.next()?, parts.next().unwrap_or(""));
                (!account.is_empty() && !container.is_empty()).then(|| Location::Azure { account: account.into(), container: container.into(), blob: parts.next().unwrap_or("").into() })
            }
            _ => None,
        }
    }

    /// The location of `rel` (a `/`-separated relative path) under this one,
    /// taken as a folder. A path with an empty, `.` or `..` part (split at `/`
    /// or `\`) is refused: a URL or a path-style S3 request would resolve it
    /// to somewhere outside the folder (another path on the host, another
    /// bucket or container).
    pub fn join(&self, rel: &str) -> OpResult<Location> {
        if rel.split(['/', '\\']).any(|s| matches!(s, "" | "." | "..")) {
            return Err(OpError::new(ErrorCode::Forbidden, format!("{rel:?}: paths under {self} cannot have empty, '.' or '..' parts")));
        }
        let under = |base: &str| if base.is_empty() || base.ends_with('/') { format!("{base}{rel}") } else { format!("{base}/{rel}") };
        Ok(match self {
            Location::Http(url) => {
                let (path, query) = url.split_once('?').map_or((url.as_str(), None), |(p, q)| (p, Some(q)));
                let rel = rel.split('/').map(|s| encode(s, false)).collect::<Vec<_>>().join("/");
                let joined = if path.ends_with('/') { format!("{path}{rel}") } else { format!("{path}/{rel}") };
                Location::Http(match query {
                    Some(q) => format!("{joined}?{q}"),
                    None => joined,
                })
            }
            Location::S3 { bucket, key, gcs } => Location::S3 { bucket: bucket.clone(), key: under(key), gcs: *gcs },
            Location::Azure { account, container, blob } => Location::Azure { account: account.clone(), container: container.clone(), blob: under(blob) },
        })
    }

    /// The key, blob name or URL.
    fn key(&self) -> &str {
        match self {
            Location::Http(url) => url,
            Location::S3 { key, .. } => key,
            Location::Azure { blob, .. } => blob,
        }
    }
}

impl std::fmt::Display for Location {
    /// For messages: a URL's query (a signature, a SAS token) is left out.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Location::Http(url) => match url.split_once('?') {
                Some((path, _)) => write!(f, "{path}?..."),
                None => f.write_str(url),
            },
            Location::S3 { bucket, key, gcs } => write!(f, "{}://{bucket}/{key}", if *gcs { "gs" } else { "s3" }),
            Location::Azure { account, container, blob } => write!(f, "az://{account}/{container}/{blob}"),
        }
    }
}

impl std::fmt::Debug for Location {
    /// As [`Display`](std::fmt::Display): a URL's query is never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Location({self})")
    }
}

/// What a `HEAD` request tells about an object: its size and version tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectInfo {
    pub bytes: Option<u64>,
    /// `ETag` (or `Last-Modified` when there is none): changes when the object does.
    pub version: String,
}

/// An object found by [`Remote::list`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The path below the listed folder, `/`-separated.
    pub rel: String,
    pub bytes: u64,
}

/// Objects listed at most (a bucket holding more is cut there).
pub const LIST_MAX: usize = 100_000;

struct S3Credentials {
    key_id: String,
    secret: String,
    token: Option<String>,
}

struct AzureSettings {
    sas: Option<String>,
    key: Option<Vec<u8>>,
    endpoint: Option<String>,
}

/// An HTTP client for remote models, set up from the environment.
pub struct Remote {
    /// Follows no redirect by itself: [`request`](Self::request) does for
    /// `https://` locations (presigned and download URLs often redirect; no
    /// secret header is sent), never for S3 and Azure, which would forward the
    /// signature headers (`x-amz-security-token`, `x-ms-*`) to another host.
    agent: ureq::Agent,
    s3: Option<S3Credentials>,
    s3_region: String,
    s3_endpoint: Option<String>,
    /// Address a bucket at a custom endpoint as `bucket.host` instead of
    /// `host/bucket` (`AWS_S3_ADDRESSING_STYLE=virtual`: Alibaba OSS, Tencent COS).
    s3_virtual: bool,
    /// The HMAC key for `gs://` locations.
    gcs: Option<S3Credentials>,
    az: AzureSettings,
}

/// The body of a `PUT`: a file or bytes, with its length and SHA-256 (hex),
/// which an S3 signature covers.
pub enum Body<'a> {
    File { path: &'a Path, bytes: u64, sha256: &'a str },
    Bytes(&'a [u8]),
}

impl Body<'_> {
    fn len(&self) -> u64 {
        match self {
            Body::File { bytes, .. } => *bytes,
            Body::Bytes(b) => b.len() as u64,
        }
    }

    fn sha256(&self) -> String {
        match self {
            Body::File { sha256, .. } => sha256.to_string(),
            Body::Bytes(b) => hex::encode(&Sha256::digest(b)),
        }
    }
}

/// Where Google Cloud Storage takes S3-style requests.
const GCS_ENDPOINT: &str = "https://storage.googleapis.com";
/// The largest object one `PUT` may write (S3: 5 GiB; Azure: about 4.9 GiB).
pub const MAX_PUT: u64 = 5000 << 20;

/// Seconds to connect, and between two reads of a response.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(120);
/// Waits before a busy store is asked again (requests without a body only).
const BUSY_WAITS: [Duration; 2] = [Duration::from_millis(200), Duration::from_millis(600)];
/// Redirects of an `https://` location followed at most.
const MAX_REDIRECTS: usize = 4;
/// The longest listing page or error body read.
const MAX_TEXT: u64 = 10 << 20;

/// The HTTP client of a [`Remote`].
pub(crate) fn agent(proxy_from_env: bool) -> ureq::Agent {
    // a store that stops reading an upload fails it, instead of holding the request for ever
    // deprecated for having no post-quantum key exchange: only aws-lc-rs does, a slow C build
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(Arc::new(provider)).build();
    ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_read(Some(READ_TIMEOUT))
        .timeout_per_write(Some(READ_TIMEOUT))
        // the records of a bucket are read side by side: keep their connections
        .max_idle_connections_per_host(crate::records::READS_AT_ONCE)
        .proxy(if proxy_from_env { ureq::Proxy::try_from_env() } else { None })
        .tls_config(tls)
        // error statuses and redirects are responses here: their body and headers are read
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build()
        .new_agent()
}

/// The value of a response header.
fn header<'a>(r: &'a Response, name: &str) -> Option<&'a str> {
    r.headers().get(name).and_then(|v| v.to_str().ok())
}

/// A response's body as text: a listing or an error, never a model.
fn body_text(r: Response) -> std::io::Result<String> {
    let bytes = r.into_body().into_with_config().limit(MAX_TEXT).read_to_vec().map_err(ureq::Error::into_io)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// What went wrong with a request that got no answer. The variants that quote
/// a URL or a header are not shown whole.
fn failure_text(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Io(e) => format!("Network Error: {e}"),
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => "Bad URL or header".into(),
        ureq::Error::Protocol(_) => "Bad response: not valid HTTP".into(),
        e => e.to_string(),
    }
}

/// Whether the server closed the connection instead of answering.
fn is_closed_connection(e: &ureq::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
    matches!(e, ureq::Error::Io(e) if matches!(e.kind(), BrokenPipe | ConnectionAborted | ConnectionReset | UnexpectedEof))
}

impl Remote {
    /// A client with the credentials found in the environment.
    pub fn from_env() -> OpResult<Remote> {
        Remote::from_vars(|name| std::env::var(name).ok())
    }

    /// A client with the credentials `var` gives for the variable names of
    /// the module docs (`AWS_ACCESS_KEY_ID`, ...): an `ifcnext.toml` names
    /// them per environment, so two environments can use two accounts.
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> OpResult<Remote> {
        let env = |name: &str| var(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let region = env("AWS_REGION").or_else(|| env("AWS_DEFAULT_REGION")).unwrap_or_else(|| "us-east-1".into());
        let endpoint = env("AWS_ENDPOINT_URL_S3").or_else(|| env("AWS_ENDPOINT_URL")).map(|e| e.trim_end_matches('/').to_string());
        let s3 = match (env("AWS_ACCESS_KEY_ID"), env("AWS_SECRET_ACCESS_KEY")) {
            (Some(key_id), Some(secret)) => Some(S3Credentials { key_id, secret, token: env("AWS_SESSION_TOKEN") }),
            _ => None,
        };
        let gcs = match (env("GCS_HMAC_ACCESS_ID"), env("GCS_HMAC_SECRET")) {
            (Some(key_id), Some(secret)) => Some(S3Credentials { key_id, secret, token: None }),
            _ => None,
        };
        let key = match env("AZURE_STORAGE_KEY") {
            Some(k) => Some(base64_decode(&k).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "AZURE_STORAGE_KEY is not base64 (it is the account key, as the portal shows it)"))?),
            None => None,
        };
        let az = AzureSettings { sas: env("AZURE_STORAGE_SAS_TOKEN").map(|s| s.trim_start_matches('?').to_string()), key, endpoint: env("AZURE_STORAGE_BLOB_ENDPOINT").map(|e| e.trim_end_matches('/').to_string()) };
        let s3_virtual = match env("AWS_S3_ADDRESSING_STYLE").as_deref().map(str::to_ascii_lowercase).as_deref() {
            None | Some("path") | Some("auto") => false,
            Some("virtual") => true,
            Some(other) => return Err(OpError::new(ErrorCode::BadRequest, format!("AWS_S3_ADDRESSING_STYLE={other}: use path (the default) or virtual"))),
        };
        Ok(Remote { agent: agent(true), s3, s3_region: region, s3_endpoint: endpoint, s3_virtual, gcs, az })
    }

    /// Write `body` at `loc` (an S3, GCS or Azure location), replacing any
    /// object there. One request: at most [`MAX_PUT`] bytes.
    pub fn put(&self, loc: &Location, body: &Body) -> OpResult<()> {
        if matches!(loc, Location::Http(_)) {
            return Err(OpError::new(ErrorCode::Forbidden, format!("{loc}: a web server is read-only")));
        }
        let bytes = body.len();
        if bytes > MAX_PUT {
            return Err(OpError::new(ErrorCode::TooLarge, format!("{loc}: {bytes} bytes is more than one upload to object storage takes ({MAX_PUT} bytes)")));
        }
        self.request("PUT", loc, &[], Some(body)).map(drop)
    }

    /// Delete the object at `loc`; one that is not there is no error.
    pub fn delete(&self, loc: &Location) -> OpResult<()> {
        match self.send("DELETE", loc, &[]) {
            Err(e) if e.code == "not_found" => Ok(()),
            r => r.map(drop),
        }
    }

    /// The object's bytes, read as they arrive. A body that ends before its
    /// `Content-Length` is an error, not a shorter file.
    pub fn open(&self, loc: &Location) -> OpResult<Box<dyn Read + Send>> {
        let r = self.send("GET", loc, &[])?;
        // a body the server compressed on the way is unpacked by the client:
        // its length is no longer the one announced
        let expect = if header(&r, "content-encoding").is_some_and(|e| !e.eq_ignore_ascii_case("identity")) { None } else { header(&r, "content-length").and_then(|n| n.parse().ok()) };
        Ok(Box::new(Exact { inner: Box::new(r.into_body().into_reader()), got: 0, expect, secrets: self.secrets(loc) }))
    }

    /// Size and version of the object, without its bytes.
    pub fn head(&self, loc: &Location) -> OpResult<ObjectInfo> {
        let r = self.send("HEAD", loc, &[])?;
        let version = header(&r, "etag").or_else(|| header(&r, "last-modified")).unwrap_or("").to_string();
        Ok(ObjectInfo { bytes: header(&r, "content-length").and_then(|n| n.parse().ok()), version })
    }

    /// The objects under `dir` (a folder: `s3://bucket/prefix`,
    /// `az://account/container/prefix`), recursively. A web server cannot be
    /// listed.
    /// At most `LIST_MAX` objects, not counting those in the folder `skip`: a
    /// listing of models people browse. Also whether it was cut there.
    pub fn list(&self, dir: &Location, skip: &str) -> OpResult<(Vec<Listed>, bool)> {
        self.list_up_to(dir, skip, LIST_MAX)
    }

    /// Every object under `dir`: the files the server keeps, which must all be known.
    pub fn list_all(&self, dir: &Location) -> OpResult<Vec<Listed>> {
        Ok(self.list_up_to(dir, "", usize::MAX)?.0)
    }

    fn list_up_to(&self, dir: &Location, skip: &str, max: usize) -> OpResult<(Vec<Listed>, bool)> {
        let skipped = |rel: &String| !skip.is_empty() && rel.strip_prefix(skip).is_some_and(|r| r.starts_with('/'));
        let prefix = match dir.key() {
            k if k.is_empty() || k.ends_with('/') => k.to_string(),
            k => format!("{k}/"),
        };
        let mut out = Vec::new();
        let mut next: Option<String> = None;
        loop {
            // each page says where the next one starts, if there is one
            let after = match dir {
                Location::Http(_) => return Err(OpError::new(ErrorCode::BadRequest, format!("{dir} cannot be listed: a web server has no listing; use s3:// or az://, or open models by their path"))),
                Location::S3 { bucket, gcs, .. } => {
                    let mut q = vec![("list-type", "2".to_string()), ("prefix", prefix.clone())];
                    if let Some(t) = &next {
                        q.push(("continuation-token", t.clone()));
                    }
                    let xml = body_text(self.send("GET", &Location::S3 { bucket: bucket.clone(), key: String::new(), gcs: *gcs }, &q)?).map_err(|e| self.io(dir, e))?;
                    for c in xml_elements(&xml, "Contents") {
                        let key = unescape_xml(xml_elements(c, "Key").next().unwrap_or(""));
                        let bytes = xml_elements(c, "Size").next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
                        out.extend(path_below_prefix(&key, &prefix).filter(|rel| !skipped(rel)).map(|rel| Listed { rel, bytes }));
                    }
                    let more = xml_elements(&xml, "IsTruncated").next().is_some_and(|t| t.trim() == "true");
                    let token = xml_elements(&xml, "NextContinuationToken").next().map(unescape_xml).filter(|_| more);
                    token
                }
                Location::Azure { account, container, .. } => {
                    let mut q = vec![("restype", "container".to_string()), ("comp", "list".to_string()), ("prefix", prefix.clone())];
                    if let Some(m) = &next {
                        q.push(("marker", m.clone()));
                    }
                    let base = Location::Azure { account: account.clone(), container: container.clone(), blob: String::new() };
                    let xml = body_text(self.send("GET", &base, &q)?).map_err(|e| self.io(dir, e))?;
                    for b in xml_elements(&xml, "Blob") {
                        let name = unescape_xml(xml_elements(b, "Name").next().unwrap_or(""));
                        let bytes = xml_elements(b, "Content-Length").next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
                        out.extend(path_below_prefix(&name, &prefix).filter(|rel| !skipped(rel)).map(|rel| Listed { rel, bytes }));
                    }
                    let marker = xml_elements(&xml, "NextMarker").next().map(unescape_xml).filter(|m| !m.is_empty());
                    marker
                }
            };
            let cut = out.len() > max || (out.len() == max && after.is_some());
            if cut || after.is_none() {
                out.truncate(max);
                return Ok((out, cut));
            }
            next = after;
        }
    }

    /// Send a request for `loc`, signed for its store; an error status is an
    /// error, and so is a redirect from S3 or Azure (not followed).
    fn send(&self, method: &str, loc: &Location, query: &[(&str, String)]) -> OpResult<Response> {
        self.request(method, loc, query, None)
    }

    /// [`send`](Self::send) with a body.
    fn request(&self, method: &str, loc: &Location, query: &[(&str, String)], body: Option<&Body>) -> OpResult<Response> {
        let mut region = None;
        let mut retried = false;
        let mut waits = BUSY_WAITS.iter();
        let mut redirects: Vec<url::Url> = Vec::new();
        let store = !matches!(loc, Location::Http(_));
        loop {
            let (url, headers) = self.prepare(method, loc, query, region.as_deref(), body)?;
            let url = match redirects.last() {
                Some(to) => to.clone(),
                None => url::Url::parse(&url).map_err(|e| OpError::new(ErrorCode::Io, format!("{loc}: Bad URL: {e}")))?,
            };
            let mut req = ureq::http::Request::builder().method(method).uri(url.as_str());
            for (k, v) in &headers {
                req = req.header(k, v);
            }
            let sent = self.run(loc, req, body)?;
            let r = match sent {
                Ok(r) => r,
                // a kept connection the server was just closing: once more, on a new one
                Err(e) if body.is_none() && !retried && is_closed_connection(&e) => {
                    retried = true;
                    continue;
                }
                Err(e) => return Err(self.transport_error(loc, &e)),
            };
            let code = r.status().as_u16();
            if let (false, 301 | 302 | 303 | 307 | 308, Some(to)) = (store, code, r.headers().get("location")) {
                let to = url.join(&String::from_utf8_lossy(to.as_bytes())).map_err(|e| OpError::new(ErrorCode::Io, format!("{loc}: redirected to a bad URL: {e}")))?;
                if redirects.len() == MAX_REDIRECTS {
                    return Err(OpError::new(ErrorCode::Io, format!("{loc}: more than {MAX_REDIRECTS} redirects")));
                }
                redirects.push(to);
                continue;
            }
            if code < if store { 300 } else { 400 } {
                return Ok(r);
            }
            // a store that is busy for a moment (S3: 503 SlowDown) asks to be asked again
            if store && body.is_none() && matches!(code, 429 | 500 | 502 | 503 | 504) {
                if let Some(&wait) = waits.next() {
                    std::thread::sleep(wait);
                    continue;
                }
            }
            // S3 tells the bucket's region when it was asked in another one
            let moved = header(&r, "x-amz-bucket-region").map(str::to_string);
            if let (Location::S3 { gcs: false, .. }, Some(m), None) = (loc, moved, &region) {
                if self.s3_endpoint.is_none() && m != self.s3_region {
                    region = Some(m);
                    continue;
                }
            }
            let body = if method == "HEAD" { String::new() } else { body_text(r).unwrap_or_default() };
            let mut e = status_error(loc, code, &body);
            e.message = self.scrub(loc, &e.message);
            return Err(e);
        }
    }

    /// Send `req` with its body: the answer, or why there is none. An error
    /// when the file to upload cannot be read.
    fn run(&self, loc: &Location, req: ureq::http::request::Builder, body: Option<&Body>) -> OpResult<Result<Response, ureq::Error>> {
        let agent = &self.agent;
        Ok(match body {
            None => req.body(()).map_err(ureq::Error::from).and_then(|r| agent.run(r)),
            Some(Body::Bytes(b)) => req.body(*b).map_err(ureq::Error::from).and_then(|r| agent.run(r)),
            Some(Body::File { path, bytes, .. }) => {
                let mut file = std::fs::File::open(path).map_err(|e| self.io(loc, e))?;
                // the client would wait for ever for the rest of a shorter file
                let len = file.metadata().map_err(|e| self.io(loc, e))?.len();
                if len != *bytes {
                    return Err(OpError::new(ErrorCode::Io, format!("{loc}: the file to upload has {len} bytes, not {bytes}")));
                }
                // a length, not chunks: S3 and Azure want to know the size up front
                let req = req.header("content-length", *bytes).body(ureq::SendBody::from_reader(&mut file));
                req.map_err(ureq::Error::from).and_then(|r| agent.run(r))
            }
        })
    }

    /// A request that got no answer, as an error naming the location (its
    /// redacted form), the kind of failure and its cause: never the URL.
    fn transport_error(&self, loc: &Location, e: &ureq::Error) -> OpError {
        OpError::new(ErrorCode::Io, self.scrub(loc, &format!("{loc}: {}", failure_text(e))))
    }

    fn io(&self, loc: &Location, e: std::io::Error) -> OpError {
        OpError::new(ErrorCode::Io, self.scrub(loc, &format!("{loc}: {e}")))
    }

    /// The secret values a message about `loc` must not show: the SAS token
    /// and its values, the session token, the query values of an `https://` URL.
    fn secrets(&self, loc: &Location) -> Vec<String> {
        let mut out = Vec::new();
        let mut query = |q: &str| {
            out.push(q.to_string());
            out.extend(q.split('&').filter_map(|kv| kv.split_once('=')).map(|(_, v)| v.to_string()));
        };
        if let Location::Http(url) = loc {
            if let Some((_, q)) = url.split_once('?') {
                query(q);
            }
        }
        if let Some(sas) = &self.az.sas {
            query(sas);
        }
        for c in [&self.s3, &self.gcs].into_iter().flatten() {
            out.extend(c.token.iter().cloned());
            out.push(c.secret.clone());
        }
        // short values ("1", "r", a version) are not secrets and would garble the message
        out.retain(|s| s.len() >= MIN_SECRET);
        out.sort_by_key(|s| std::cmp::Reverse(s.len()));
        out
    }

    /// `msg` with URL queries cut and every secret of `loc` masked.
    fn scrub(&self, loc: &Location, msg: &str) -> String {
        mask(&redact_queries(msg), &self.secrets(loc))
    }

    /// URL and headers (signature included) of a request.
    fn prepare(&self, method: &str, loc: &Location, query: &[(&str, String)], region: Option<&str>, body: Option<&Body>) -> OpResult<(String, Vec<(String, String)>)> {
        match loc {
            Location::Http(url) => Ok((url.clone(), Vec::new())),
            Location::S3 { bucket, key, gcs } => {
                let address = self.s3_address(bucket, key, *gcs, region);
                let credentials = if *gcs { &self.gcs } else { &self.s3 };
                Ok(prepare_s3(method, address, query, body, credentials.as_ref()))
            }
            Location::Azure { account, container, blob } => {
                let path = if blob.is_empty() { format!("/{}", encode(container, false)) } else { format!("/{}/{}", encode(container, false), encode(blob, true)) };
                Ok(self.prepare_azure(method, account, &path, query, body))
            }
        }
    }

    /// Where a bucket's object (or the bucket itself: an empty `key`) is
    /// asked for: `bucket.host`, except for custom endpoints and bucket names
    /// with dots (they break the TLS name check).
    fn s3_address(&self, bucket: &str, key: &str, gcs: bool, region: Option<&str>) -> S3Address {
        let (endpoint, region) = if gcs { (Some(GCS_ENDPOINT), "auto") } else { (self.s3_endpoint.as_deref(), region.unwrap_or(&self.s3_region)) };
        let region = region.to_string();
        let path_key = format!("/{}", encode(key, true));
        // path-style: /bucket for the bucket itself (a listing), as SDKs send it
        let in_bucket = |b: &str| if key.is_empty() { format!("/{b}") } else { format!("/{b}{path_key}") };
        let Some(endpoint) = endpoint else {
            // the regions in China have a domain of their own
            let domain = if region.starts_with("cn-") { "amazonaws.com.cn" } else { "amazonaws.com" };
            if bucket.contains('.') {
                let host = format!("s3.{region}.{domain}");
                return S3Address { base: format!("https://{host}"), host, path: in_bucket(bucket), region };
            }
            let host = format!("{bucket}.s3.{region}.{domain}");
            return S3Address { base: format!("https://{host}"), host, path: path_key, region };
        };
        let (scheme, host, folder) = endpoint_parts(endpoint);
        if self.s3_virtual && !gcs {
            let host = format!("{bucket}.{host}");
            return S3Address { base: format!("{scheme}://{host}"), host, path: format!("{folder}{path_key}"), region };
        }
        S3Address { base: format!("{scheme}://{host}"), host, path: format!("{folder}{}", in_bucket(&encode(bucket, false))), region }
    }

    /// `path`: the container and the blob, encoded.
    fn prepare_azure(&self, method: &str, account: &str, path: &str, query: &[(&str, String)], body: Option<&Body>) -> (String, Vec<(String, String)>) {
        let base = self.az.endpoint.clone().unwrap_or_else(|| format!("https://{account}.blob.core.windows.net"));
        let mut q: Vec<(String, String)> = query.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        q.sort();
        let mut qs = q.iter().map(|(k, v)| format!("{}={}", encode(k, false), encode(v, false))).collect::<Vec<_>>().join("&");
        let mut headers = Vec::new();
        if body.is_some() {
            headers.push(("x-ms-blob-type".to_string(), "BlockBlob".to_string()));
        }
        if let Some(sas) = &self.az.sas {
            qs = if qs.is_empty() { sas.clone() } else { format!("{qs}&{sas}") };
            if body.is_some() {
                headers.push(("x-ms-version".to_string(), AZURE_VERSION.to_string()));
            }
        } else if let Some(key) = &self.az.key {
            headers.push(("x-ms-date".to_string(), Stamp::now().http()));
            headers.push(("x-ms-version".to_string(), AZURE_VERSION.to_string()));
            // the endpoint's own path (Azurite: /account) is part of the resource
            let ep_path = base.split_once("://").map_or("", |x| x.1).split_once('/').map_or(String::new(), |x| format!("/{}", x.1));
            let resource = format!("/{account}{ep_path}{path}");
            let signature = shared_key(&AzureRequest { method, length: body.map(Body::len), headers: &headers, resource: &resource, query: &q }, key);
            headers.push(("authorization".to_string(), format!("SharedKey {account}:{signature}")));
        }
        (with_query(&format!("{base}{path}"), &qs), headers)
    }
}

/// Scheme, host and path of a custom endpoint, as a client sends them: the
/// host in lower case and without the scheme's own port (`:443`), the path
/// (Supabase: `/storage/v1/s3`) without a `/` at its end.
fn endpoint_parts(endpoint: &str) -> (String, String, String) {
    let whole = if endpoint.contains("://") { endpoint.to_string() } else { format!("https://{endpoint}") };
    match url::Url::parse(&whole) {
        Ok(u) if u.has_host() => {
            let host = u.host_str().unwrap_or_default();
            let host = u.port().map_or_else(|| host.to_string(), |p| format!("{host}:{p}"));
            (u.scheme().to_string(), host, u.path().trim_end_matches('/').to_string())
        }
        // refused as a bad URL when the request is made
        _ => {
            let (scheme, host) = whole.split_once("://").unwrap_or(("https", &whole));
            (scheme.to_string(), host.to_string(), String::new())
        }
    }
}

/// Where an S3 request goes (see [`Remote::s3_address`]).
struct S3Address {
    /// Scheme and host.
    base: String,
    /// As the client sends it (`Host`): it is signed.
    host: String,
    /// The path of a custom endpoint, the bucket (unless the host names it) and
    /// the key, encoded: signed whole.
    path: String,
    region: String,
}

/// URL and headers of an S3 request, signed when there are `credentials`.
fn prepare_s3(method: &str, at: S3Address, query: &[(&str, String)], body: Option<&Body>, credentials: Option<&S3Credentials>) -> (String, Vec<(String, String)>) {
    let mut q: Vec<(String, String)> = query.iter().map(|(k, v)| (encode(k, false), encode(v, false))).collect();
    q.sort();
    let qs = q.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let url = with_query(&format!("{}{}", at.base, at.path), &qs);
    let Some(credentials) = credentials else { return (url, Vec::new()) };
    let signer = S3Signer { credentials, region: &at.region, now: Stamp::now() };
    let body_sha256 = body.map_or_else(|| EMPTY_SHA256.to_string(), Body::sha256);
    let mut headers = vec![("host".to_string(), at.host), ("x-amz-content-sha256".to_string(), body_sha256.clone()), ("x-amz-date".to_string(), signer.now.amz())];
    if let Some(t) = &credentials.token {
        headers.push(("x-amz-security-token".to_string(), t.clone()));
    }
    let authorization = signer.authorization(&S3Request { method, path: &at.path, query: &qs, headers: &headers, body_sha256: &body_sha256 });
    headers.retain(|(k, _)| k != "host"); // the client sets it
    headers.push(("authorization".to_string(), authorization));
    (url, headers)
}

fn with_query(url: &str, query: &str) -> String {
    if query.is_empty() {
        url.to_string()
    } else {
        format!("{url}?{query}")
    }
}

/// Secret values shorter than this are not masked (see [`Remote::secrets`]).
const MIN_SECRET: usize = 8;

/// The path of a listed `key` below `prefix`; `None` for a key outside it
/// (a store that answers with other keys) and for the folder itself.
fn path_below_prefix(key: &str, prefix: &str) -> Option<String> {
    key.strip_prefix(prefix).filter(|rel| !rel.is_empty()).map(str::to_string)
}

/// `s` with the query of every URL in it replaced by `?...`.
fn redact_queries(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("://") {
        let end = rest[i..].find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')')).map_or(rest.len(), |e| i + e);
        let url = &rest[..end];
        match url[i..].find('?') {
            // already redacted (a location's own form, as in `loc: ...`)
            Some(q) if matches!(&url[i + q..], "?..." | "?...:") => out.push_str(url),
            Some(q) => {
                out.push_str(&url[..i + q]);
                out.push_str("?...");
            }
            None => out.push_str(url),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// `s` with each of `secrets` (longest first) replaced by `***`.
fn mask(s: &str, secrets: &[String]) -> String {
    secrets.iter().fold(s.to_string(), |s, x| if s.contains(x.as_str()) { s.replace(x.as_str(), "***") } else { s })
}

/// An error status as an error: the store's own code and message when it sent one.
fn status_error(loc: &Location, code: u16, body: &str) -> OpError {
    let said = [("Code", "Message"), ("Code", "AuthenticationErrorDetail")]
        .iter()
        .find_map(|(c, m)| Some((unescape_xml(xml_elements(body, c).next()?), unescape_xml(xml_elements(body, m).next()?))))
        .map(|(c, m)| format!(": {c}: {m}"))
        .unwrap_or_default();
    let kind = match code {
        404 => ErrorCode::NotFound,
        401 | 403 => ErrorCode::Forbidden,
        400 => ErrorCode::BadRequest,
        _ => ErrorCode::Io,
    };
    let hint = match code {
        401 | 403 => " (check the credentials: AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY, AZURE_STORAGE_SAS_TOKEN / AZURE_STORAGE_KEY)",
        _ => "",
    };
    OpError::new(kind, format!("{loc}: HTTP {code}{said}{hint}"))
}

/// A body that must be exactly `expect` bytes long. Its read errors are
/// scrubbed of URL queries and `secrets`, like the request's own errors.
struct Exact {
    inner: Box<dyn Read + Send + Sync>,
    got: u64,
    expect: Option<u64>,
    secrets: Vec<String>,
}

impl Read for Exact {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf).map_err(|e| std::io::Error::new(e.kind(), mask(&redact_queries(&e.to_string()), &self.secrets)))?;
        self.got += n as u64;
        match self.expect {
            Some(e) if n == 0 && self.got < e => Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, format!("the connection ended after {} of {e} bytes", self.got))),
            _ => Ok(n),
        }
    }
}

// ------------------------------------------------------------------ signing

const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const AZURE_VERSION: &str = "2021-08-06";
/// The service S3 requests are signed for, whatever the store.
const S3_SERVICE: &str = "s3";

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    m.update(data);
    m.finalize().into_bytes().to_vec()
}

/// Percent-encoding as S3 and Azure sign it: everything but `A-Z a-z 0-9 - _ . ~`
/// (and `/` when `keep_slash`).
fn encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') || (keep_slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The parts of an S3 request that its signature covers.
struct S3Request<'a> {
    method: &'a str,
    /// Encoded.
    path: &'a str,
    /// Canonical already (encoded, sorted).
    query: &'a str,
    /// Lower case, `host` included.
    headers: &'a [(String, String)],
    /// The SHA-256 of the body, in hexadecimal.
    body_sha256: &'a str,
}

/// Signs S3 requests with Signature Version 4.
struct S3Signer<'a> {
    credentials: &'a S3Credentials,
    region: &'a str,
    now: Stamp,
}

impl S3Signer<'_> {
    /// The `Authorization` header of `request`.
    fn authorization(&self, request: &S3Request) -> String {
        let mut headers: Vec<(String, String)> = request.headers.iter().map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string())).collect();
        headers.sort();
        let canonical_headers: String = headers.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
        let signed = headers.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
        let canonical = format!("{}\n{}\n{}\n{canonical_headers}\n{signed}\n{}", request.method, request.path, request.query, request.body_sha256);
        let scope = format!("{}/{}/{S3_SERVICE}/aws4_request", self.now.date(), self.region);
        let to_sign = format!("AWS4-HMAC-SHA256\n{}\n{scope}\n{}", self.now.amz(), hex::encode(&Sha256::digest(canonical.as_bytes())));
        let signature = hex::encode(&hmac(&self.key(), to_sign.as_bytes()));
        format!("AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={signature}", self.credentials.key_id)
    }

    /// The key of the day, the region and the service, made from the secret.
    fn key(&self) -> Vec<u8> {
        let mut key = hmac(format!("AWS4{}", self.credentials.secret).as_bytes(), self.now.date().as_bytes());
        for part in [self.region, S3_SERVICE, "aws4_request"] {
            key = hmac(&key, part.as_bytes());
        }
        key
    }
}

/// The parts of an Azure Storage request that its signature covers.
struct AzureRequest<'a> {
    method: &'a str,
    /// The length of its body (none, or 0: empty).
    length: Option<u64>,
    headers: &'a [(String, String)],
    /// `/account/container/blob`.
    resource: &'a str,
    /// Not encoded, sorted.
    query: &'a [(String, String)],
}

/// The Shared Key signature of `request`.
fn shared_key(request: &AzureRequest, key: &[u8]) -> String {
    let AzureRequest { method, length, headers, resource, query } = *request;
    let mut ms: Vec<(String, String)> = headers.iter().filter(|(k, _)| k.starts_with("x-ms-")).map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string())).collect();
    ms.sort();
    let canonical_headers: String = ms.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let mut canonical_resource = resource.to_string();
    for (k, v) in query {
        canonical_resource.push_str(&format!("\n{}:{v}", k.to_ascii_lowercase()));
    }
    // VERB, Content-Encoding, Content-Language, Content-Length (empty for 0),
    // then Content-MD5 .. Range (all empty here), the headers and the resource
    let length = length.filter(|&n| n > 0).map(|n| n.to_string()).unwrap_or_default();
    let to_sign = format!("{method}\n\n\n{length}\n\n\n\n\n\n\n\n\n{canonical_headers}{canonical_resource}");
    base64_encode(&hmac(key, to_sign.as_bytes()))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace()) {
        if c == b'=' {
            break;
        }
        acc = acc << 6 | B64.iter().position(|&x| x == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Now, in UTC: `2026-12-13T10:00:00Z`.
pub fn utc_now() -> String {
    utc_after(0)
}

/// `secs` from now, in UTC, as [`utc_now`].
pub fn utc_after(secs: u64) -> String {
    let at = Stamp { secs: Stamp::now().secs.saturating_add(secs) };
    format!("{}Z", at.utc().date_time())
}

/// Unix seconds as an HTTP date: `Fri, 24 May 2013 00:00:00 GMT`.
pub fn http_date(secs: u64) -> String {
    Stamp { secs }.http()
}

/// Unix seconds of `2026-12-13T10:00:00Z`, as [`utc_now`] writes it.
pub fn parse_utc(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let days = days_from_civil(y, m, d);
    u64::try_from(days * 86_400 + hh * 3600 + mm * 60 + ss).ok()
}

/// A moment in UTC, as the signatures write it.
struct Stamp {
    secs: u64,
}

impl Stamp {
    fn now() -> Stamp {
        Stamp { secs: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }
    }
    fn utc(&self) -> UtcTime {
        UtcTime::from_unix(i64::try_from(self.secs).unwrap_or(i64::MAX))
    }
    /// `20130524`
    fn date(&self) -> String {
        self.utc().date().replace('-', "")
    }
    /// `20130524T000000Z`
    fn amz(&self) -> String {
        format!("{}Z", self.utc().date_time().replace(['-', ':'], ""))
    }
    /// `Fri, 24 May 2013 00:00:00 GMT`
    fn http(&self) -> String {
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let UtcTime { year, month, day, hour, minute, second } = self.utc();
        // 1970-01-01 was a Thursday
        let weekday = (self.secs / 86_400 + 4) % 7;
        format!("{}, {day:02} {} {year:04} {hour:02}:{minute:02}:{second:02} GMT", DAYS[weekday as usize], MONTHS[month as usize - 1])
    }
}

// ------------------------------------------------------------------ XML

/// The contents of each `<name>...</name>` element in `xml` (not nested in itself).
fn xml_elements<'a>(xml: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let mut at = 0;
    std::iter::from_fn(move || {
        let s = at + xml[at..].find(&open)? + open.len();
        let e = s + xml[s..].find(&close)?;
        at = e + close.len();
        Some(&xml[s..e])
    })
}

/// Bytes an entity takes at most, `&` and `;` included (`&#x10FFFF;`).
const ENTITY_MAX: usize = 10;

/// XML text with its entities replaced, in one pass (a `;` is looked for only
/// in the few bytes an entity can take).
fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let window = &rest.as_bytes()[..rest.len().min(ENTITY_MAX)];
        let Some(semi) = window.iter().position(|&b| b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let c = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent.strip_prefix("#x").map_or_else(|| ent.strip_prefix('#').and_then(|n| n.parse().ok()), |h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32),
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A bucket on this machine for unit tests: `answer(method, url)` gives the
/// status and body of each request, several at once. Returns the credentials to use it.
#[cfg(test)]
pub(crate) fn test_bucket(answer: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> std::collections::HashMap<String, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    // One thread for each connection. tiny_http shares its threads, and now and
    // then leaves a connection waiting for one that a kept connection holds.
    fn serve(stream: TcpStream, answer: impl Fn(&str, &str) -> (u16, String)) -> std::io::Result<()> {
        let mut reader = BufReader::new(stream);
        loop {
            let mut first = String::new();
            if reader.read_line(&mut first)? == 0 {
                return Ok(()); // closed by the client
            }
            let mut words = first.split_whitespace();
            let (method, url) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some((_, v)) = line.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("content-length")) {
                    length = v.trim().parse().expect("a length");
                }
            }
            std::io::copy(&mut (&mut reader).take(length), &mut std::io::sink())?;
            let (status, body) = answer(method, url);
            let mut out = format!("HTTP/1.1 {status} -\r\ncontent-length: {}\r\n\r\n", body.len());
            if method != "HEAD" {
                out.push_str(&body);
            }
            reader.get_mut().write_all(out.as_bytes())?;
        }
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let answer = answer.clone();
            std::thread::spawn(move || serve(stream, &*answer));
        }
    });
    [("AWS_ACCESS_KEY_ID", "id"), ("AWS_SECRET_ACCESS_KEY", "secret"), ("AWS_ENDPOINT_URL_S3", address.as_str())].map(|(k, v)| (k.to_string(), v.to_string())).into()
}

/// The listing page of a [`test_bucket`] with the objects `keys`.
#[cfg(test)]
pub(crate) fn test_listing(keys: &[String]) -> String {
    let objects: String = keys.iter().map(|k| format!("<Contents><Key>{k}</Key><Size>1</Size></Contents>")).collect();
    format!("<ListBucketResult><IsTruncated>false</IsTruncated>{objects}</ListBucketResult>")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store that answers 503 for a moment is asked again; one that keeps
    /// doing so, or says no (403), is an error.
    #[test]
    fn a_busy_store_is_asked_again() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let seen = Arc::new(AtomicUsize::new(0));
        let count = seen.clone();
        let vars = test_bucket(move |_, url| {
            let n = count.fetch_add(1, SeqCst);
            match url {
                u if u.contains("busy") && n < 2 => (503, String::new()),
                u if u.contains("down") => (503, String::new()),
                u if u.contains("closed") => (403, String::new()),
                _ => (200, "x".into()),
            }
        });
        let client = Remote::from_vars(|k| vars.get(k).cloned()).unwrap();
        for (key, answers, requests) in [("busy", true, 3), ("down", false, 3), ("closed", false, 1)] {
            seen.store(0, SeqCst);
            let r = client.open(&Location::parse(&format!("s3://bkt/{key}")).unwrap());
            assert_eq!((r.is_ok(), seen.load(SeqCst)), (answers, requests), "{key}");
        }
    }

    #[test]
    fn locations() {
        assert_eq!(Location::parse("model.ifc"), None);
        assert_eq!(Location::parse("C:\\models\\a.ifc"), None);
        assert_eq!(Location::parse("s3://b/dir/a.ifc.gz"), Some(Location::S3 { bucket: "b".into(), key: "dir/a.ifc.gz".into(), gcs: false }));
        assert_eq!(Location::parse("s3://b"), Some(Location::S3 { bucket: "b".into(), key: String::new(), gcs: false }));
        assert_eq!(Location::parse("az://acc/models/x/y.ifc"), Some(Location::Azure { account: "acc".into(), container: "models".into(), blob: "x/y.ifc".into() }));
        assert_eq!(Location::parse("az://acc"), None);
        assert_eq!(Location::parse("ftp://x/y"), None);
        let root = Location::parse("https://h/m?sv=1&sig=SECRET").unwrap();
        assert_eq!(root.join("a b/c.ifc").unwrap(), Location::Http("https://h/m/a%20b/c.ifc?sv=1&sig=SECRET".into()));
        assert_eq!(root.to_string(), "https://h/m?...");
        assert_eq!(Location::parse("s3://b/p").unwrap().join("x.ifc").unwrap().to_string(), "s3://b/p/x.ifc");
        assert_eq!(Location::parse("s3://b/").unwrap().join("x.ifc").unwrap().to_string(), "s3://b/x.ifc");
        assert_eq!(format!("{root:?}"), "Location(https://h/m?...)");
    }

    /// `..`, `.` and empty parts would leave the folder once the URL (or a
    /// path-style S3 request) is resolved: another path on the host, another
    /// bucket or container.
    #[test]
    fn joined_paths_stay_under_the_folder() {
        for root in ["https://h/m/?sig=SECRET", "s3://b/p", "az://acc/models/x"] {
            let root = Location::parse(root).unwrap();
            assert!(root.join("sub/a.ifc").is_ok());
            for bad in ["../x.ifc", "sub/../../x.ifc", "..\\..\\x.ifc", "./a.ifc", "sub//a.ifc", "/a.ifc", "", "sub/.", "a\\..\\..\\b.ifc"] {
                let e = root.join(bad).unwrap_err();
                assert_eq!(e.code, "forbidden", "{bad}");
                assert!(!e.message.contains("SECRET"), "{}", e.message);
            }
        }
    }

    #[test]
    fn messages_hide_queries_and_secrets() {
        assert_eq!(redact_queries("https://h/a.ifc?sig=X&se=1: Connection Failed"), "https://h/a.ifc?... Connection Failed");
        assert_eq!(redact_queries("x (redirected from http://h/b?t=1) and s3://b/k"), "x (redirected from http://h/b?...) and s3://b/k");
        assert_eq!(redact_queries("https://h/m?...: HTTP 403"), "https://h/m?...: HTTP 403");
        assert_eq!(mask("token LONGSECRETVALUE here", &["LONGSECRETVALUE".into()]), "token *** here");
    }

    /// A key outside the listed prefix (a hostile or broken store) is skipped,
    /// never sliced: no panic on a multi-byte name.
    #[test]
    fn listed_keys_outside_the_prefix_are_skipped() {
        assert_eq!(path_below_prefix("p/a.ifc", "p/"), Some("a.ifc".into()));
        assert_eq!(path_below_prefix("p/", "p/"), None);
        assert_eq!(path_below_prefix("q/a.ifc", "p/"), None);
        assert_eq!(path_below_prefix("é", "p/"), None);
        assert_eq!(path_below_prefix("pé/x.ifc", "pé/"), Some("x.ifc".into()));
        assert_eq!(path_below_prefix("x", "longer/prefix/"), None);
    }

    /// Entities are replaced in one pass: a long run of `&` with a `;` at
    /// the end is not rescanned for each `&`.
    #[test]
    fn entity_unescape_is_linear() {
        let hostile = format!("{};", "&".repeat(2_000_000));
        let t = std::time::Instant::now();
        assert_eq!(unescape_xml(&hostile), hostile);
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        assert_eq!(unescape_xml("a&amp;b&#x1F600;&#128512;&"), "a&b\u{1F600}\u{1F600}&");
        assert_eq!(unescape_xml("&é;&amp;"), "&é;&");
    }

    /// The examples of the S3 documentation ("Signature Calculations for the
    /// Authorization Header: Transferring Payload in a Single Chunk").
    #[test]
    fn s3_signatures_match_the_documented_examples() {
        let now = Stamp { secs: 1_369_353_600 }; // 2013-05-24T00:00:00Z
        assert_eq!(now.amz(), "20130524T000000Z");
        assert_eq!(now.http(), "Fri, 24 May 2013 00:00:00 GMT");
        let credentials = S3Credentials { key_id: "AKIAIOSFODNN7EXAMPLE".into(), secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(), token: None };
        let signer = S3Signer { credentials: &credentials, region: "us-east-1", now };
        let sign = |path: &str, query: &str, headers: &[(String, String)]| signer.authorization(&S3Request { method: "GET", path, query, headers, body_sha256: EMPTY_SHA256 });
        let h = |extra: &[(&str, &str)]| -> Vec<(String, String)> {
            let mut v: Vec<(String, String)> = vec![("host".into(), "examplebucket.s3.amazonaws.com".into()), ("x-amz-content-sha256".into(), EMPTY_SHA256.into()), ("x-amz-date".into(), "20130524T000000Z".into())];
            v.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
            v
        };
        let get = sign("/test.txt", "", &h(&[("range", "bytes=0-9")]));
        assert!(get.ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"), "{get}");
        assert!(get.contains("SignedHeaders=host;range;x-amz-content-sha256;x-amz-date"), "{get}");
        let list = sign("/", "max-keys=2&prefix=J", &h(&[]));
        assert!(list.ends_with("Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"), "{list}");
        let lifecycle = sign("/", "lifecycle=", &h(&[]));
        assert!(lifecycle.ends_with("Signature=fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543"), "{lifecycle}");
    }

    #[test]
    fn dates_and_base64() {
        for (secs, amz, http) in [(0, "19700101T000000Z", "Thu, 01 Jan 1970 00:00:00 GMT"), (951_782_400, "20000229T000000Z", "Tue, 29 Feb 2000 00:00:00 GMT"), (1_796_996_999, "20261211T134959Z", "Fri, 11 Dec 2026 13:49:59 GMT")] {
            let s = Stamp { secs };
            assert_eq!((s.amz(), s.http()), (amz.to_string(), http.to_string()));
        }
        for raw in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", &[0, 255, 128, 7]] {
            assert_eq!(base64_decode(&base64_encode(raw)).unwrap(), raw);
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert!(base64_decode("not*base64").is_none());
    }

    #[test]
    fn azure_shared_key_string() {
        // the string signed for a GET with x-ms-date and x-ms-version, as the
        // Azure Storage documentation lays it out
        let headers = vec![("x-ms-date".to_string(), "Fri, 24 May 2013 00:00:00 GMT".to_string()), ("x-ms-version".to_string(), AZURE_VERSION.to_string())];
        let key = b"key";
        let q = vec![("comp".to_string(), "list".to_string()), ("restype".to_string(), "container".to_string())];
        let want = "GET\n\n\n\n\n\n\n\n\n\n\n\nx-ms-date:Fri, 24 May 2013 00:00:00 GMT\nx-ms-version:2021-08-06\n/acc/models\ncomp:list\nrestype:container";
        assert_eq!(shared_key(&AzureRequest { method: "GET", length: None, headers: &headers, resource: "/acc/models", query: &q }, key), base64_encode(&hmac(key, want.as_bytes())));
        // a PUT signs its length (the fourth line) and the blob type
        let headers = vec![("x-ms-blob-type".to_string(), "BlockBlob".to_string()), ("x-ms-date".to_string(), "Fri, 24 May 2013 00:00:00 GMT".to_string())];
        let want = "PUT\n\n\n5\n\n\n\n\n\n\n\n\nx-ms-blob-type:BlockBlob\nx-ms-date:Fri, 24 May 2013 00:00:00 GMT\n/acc/models/a.ifc";
        assert_eq!(shared_key(&AzureRequest { method: "PUT", length: Some(5), headers: &headers, resource: "/acc/models/a.ifc", query: &[] }, key), base64_encode(&hmac(key, want.as_bytes())));
        assert_eq!(shared_key(&AzureRequest { method: "PUT", length: Some(0), headers: &headers, resource: "/r", query: &[] }, key), shared_key(&AzureRequest { method: "PUT", length: None, headers: &headers, resource: "/r", query: &[] }, key), "an empty body signs an empty length");
    }

    /// Any S3-compatible store is one variable away: R2, MinIO, Ceph, Garage,
    /// Backblaze, Wasabi (`host/bucket`), Alibaba OSS, Tencent COS (`bucket.host`).
    #[test]
    fn s3_compatible_stores() {
        let at = |vars: &[(&str, &str)], loc: &str| {
            let vars: std::collections::HashMap<&str, &str> = vars.iter().copied().chain([("AWS_ACCESS_KEY_ID", "k"), ("AWS_SECRET_ACCESS_KEY", "s")]).collect();
            let r = Remote::from_vars(|k| vars.get(k).map(|v| v.to_string())).unwrap();
            r.prepare("GET", &Location::parse(loc).unwrap(), &[], None, None).unwrap().0
        };
        assert_eq!(at(&[("AWS_ENDPOINT_URL", "https://acc.r2.cloudflarestorage.com"), ("AWS_REGION", "auto")], "s3://bkt/p/a.ifc"), "https://acc.r2.cloudflarestorage.com/bkt/p/a.ifc");
        assert_eq!(at(&[("AWS_ENDPOINT_URL", "http://10.0.0.5:9000/")], "s3://bkt/a.ifc"), "http://10.0.0.5:9000/bkt/a.ifc");
        let oss = [("AWS_ENDPOINT_URL", "https://oss-cn-hangzhou.aliyuncs.com"), ("AWS_S3_ADDRESSING_STYLE", "virtual")];
        assert_eq!(at(&oss, "s3://bkt/a.ifc"), "https://bkt.oss-cn-hangzhou.aliyuncs.com/a.ifc");
        assert!(at(&oss, "s3://bkt/").starts_with("https://bkt.oss-cn-hangzhou.aliyuncs.com/"));
        let supabase = [("AWS_ENDPOINT_URL", "https://ref.storage.supabase.co/storage/v1/s3/")];
        assert_eq!(at(&supabase, "s3://bkt/p/a.ifc"), "https://ref.storage.supabase.co/storage/v1/s3/bkt/p/a.ifc");
        assert_eq!(at(&[("AWS_ENDPOINT_URL", "minio.example.com")], "s3://bkt/a.ifc"), "https://minio.example.com/bkt/a.ifc");
        assert_eq!(at(&[("AWS_REGION", "cn-north-1")], "s3://bkt/a.ifc"), "https://bkt.s3.cn-north-1.amazonaws.com.cn/a.ifc");
        let bad: std::collections::HashMap<&str, &str> = [("AWS_S3_ADDRESSING_STYLE", "vhost")].into();
        assert!(Remote::from_vars(|k| bad.get(k).map(|v| v.to_string())).is_err());
    }

    /// The signature covers what is sent: the whole path (that of the endpoint
    /// too) and the host as the client writes it. Such a store answered 403.
    #[test]
    fn the_signed_host_and_path_are_those_sent() {
        for (endpoint, host, path) in [
            ("https://ref.storage.supabase.co/storage/v1/s3", "ref.storage.supabase.co", "/storage/v1/s3/bkt/a%20b.ifc"),
            ("https://minio.example.com:443", "minio.example.com", "/bkt/a%20b.ifc"),
            ("http://MinIO.example.com:80/", "minio.example.com", "/bkt/a%20b.ifc"),
            ("http://127.0.0.1:9000", "127.0.0.1:9000", "/bkt/a%20b.ifc"),
            ("http://[::1]:9000", "[::1]:9000", "/bkt/a%20b.ifc"),
        ] {
            let r = Remote::from_vars(|k| (k == "AWS_ENDPOINT_URL").then(|| endpoint.to_string())).unwrap();
            let a = r.s3_address("bkt", "a b.ifc", false, None);
            assert_eq!((a.host.as_str(), a.path.as_str()), (host, path), "{endpoint}");
            let sent = url::Url::parse(&format!("{}{}", a.base, a.path)).unwrap();
            let port = sent.port().map(|p| format!(":{p}")).unwrap_or_default();
            assert_eq!((format!("{}{port}", sent.host_str().unwrap()), sent.path()), (a.host, a.path.as_str()), "{endpoint}");
        }
    }

    #[test]
    fn gcs_locations_go_to_google_signed_with_the_hmac_key() {
        let loc = Location::parse("gs://bkt/ifc/a.ifc").unwrap();
        assert_eq!(loc.to_string(), "gs://bkt/ifc/a.ifc");
        let vars: std::collections::HashMap<&str, &str> = [("GCS_HMAC_ACCESS_ID", "GOOG1E"), ("GCS_HMAC_SECRET", "gcs-secret-value"), ("AWS_ACCESS_KEY_ID", "AKID"), ("AWS_SECRET_ACCESS_KEY", "aws")].into();
        let r = Remote::from_vars(|k| vars.get(k).map(|v| v.to_string())).unwrap();
        let (url, headers) = r.prepare("GET", &loc, &[], None, None).unwrap();
        assert_eq!(url, "https://storage.googleapis.com/bkt/ifc/a.ifc");
        let auth = &headers.iter().find(|(k, _)| k == "authorization").unwrap().1;
        assert!(auth.contains("Credential=GOOG1E/") && auth.contains("/auto/s3/aws4_request"), "{auth}");
        // and s3:// still goes to AWS with the AWS key
        let (url, headers) = r.prepare("GET", &Location::parse("s3://bkt/a.ifc").unwrap(), &[], None, None).unwrap();
        assert!(url.starts_with("https://bkt.s3.us-east-1.amazonaws.com/"), "{url}");
        assert!(headers.iter().any(|(k, v)| k == "authorization" && v.contains("Credential=AKID/")));
        // the GCS secret is masked like the others
        assert!(r.secrets(&loc).contains(&"gcs-secret-value".to_string()));
    }

    #[test]
    fn listings_and_errors() {
        let s3 = "<ListBucketResult><IsTruncated>true</IsTruncated><Contents><Key>p/a&amp;b.ifc</Key><Size>12</Size></Contents><Contents><Key>p/x/y.ifc.gz</Key><Size>3</Size></Contents><NextContinuationToken>tok</NextContinuationToken></ListBucketResult>";
        let keys: Vec<String> = xml_elements(s3, "Contents").map(|c| unescape_xml(xml_elements(c, "Key").next().unwrap())).collect();
        assert_eq!(keys, ["p/a&b.ifc", "p/x/y.ifc.gz"]);
        assert_eq!(xml_elements(s3, "NextContinuationToken").next(), Some("tok"));
        assert_eq!(unescape_xml("&lt;&#65;&#x42;&bogus; &"), "<AB&bogus; &");
        let e = status_error(&Location::parse("s3://b/k").unwrap(), 403, "<Error><Code>AccessDenied</Code><Message>Access Denied</Message></Error>");
        assert_eq!(e.code, "forbidden");
        assert!(e.message.starts_with("s3://b/k: HTTP 403: AccessDenied: Access Denied"), "{}", e.message);
        assert_eq!(status_error(&Location::parse("az://a/c/b").unwrap(), 404, "").code, "not_found");
    }
}

/// Remote reads against a small server that answers as S3 and Azure do.
#[cfg(test)]
mod served {
    use super::*;
    use std::sync::Mutex;

    const MODEL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");

    /// A server on a free port: each request is recorded as `METHOD url
    /// authorization` and answered by `answer(method, url)` with a status,
    /// headers and a body.
    fn serve(answer: impl Fn(&str, &str) -> (u16, Vec<(&'static str, String)>, Vec<u8>) + Send + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", server.server_addr().to_ip().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let auth = req.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.to_string()).unwrap_or_default();
                let (method, url) = (req.method().to_string(), req.url().to_string());
                log.lock().unwrap().push(format!("{method} {url} {auth}"));
                let (code, headers, body) = answer(&method, &url);
                let mut r = tiny_http::Response::from_data(body).with_status_code(code);
                for (k, v) in headers {
                    r.add_header(tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap());
                }
                let _ = req.respond(r);
            }
        });
        (addr, seen)
    }

    fn client(s3_endpoint: Option<String>, az: AzureSettings) -> Remote {
        Remote {
            agent: agent(false),
            s3: Some(S3Credentials { key_id: "AKID".into(), secret: "SECRET".into(), token: Some("TOKEN".into()) }),
            s3_region: "eu-west-1".into(),
            s3_endpoint,
            s3_virtual: false,
            gcs: None,
            az,
        }
    }

    #[test]
    fn s3_list_head_and_read() {
        let model = std::fs::read(MODEL).unwrap();
        let (addr, seen) = serve(move |method, url| match (method, url) {
            ("GET", u) if u.starts_with("/bkt?") && !u.contains("continuation-token") => {
                (200, vec![], b"<ListBucketResult><IsTruncated>true</IsTruncated><Contents><Key>p/a.ifc</Key><Size>10</Size></Contents><NextContinuationToken>n/2+</NextContinuationToken></ListBucketResult>".to_vec())
            }
            ("GET", u) if u.starts_with("/bkt?") => (200, vec![], b"<ListBucketResult><IsTruncated>false</IsTruncated><Contents><Key>p/sub/b.ifc.gz</Key><Size>7</Size></Contents></ListBucketResult>".to_vec()),
            ("HEAD", "/bkt/p/a.ifc") => (200, vec![("ETag", "\"v1\"".into())], vec![]),
            ("GET", "/bkt/p/a.ifc") => (200, vec![], model.clone()),
            _ => (404, vec![], b"<Error><Code>NoSuchKey</Code><Message>The specified key does not exist.</Message></Error>".to_vec()),
        });
        let r = client(Some(addr), AzureSettings { sas: None, key: None, endpoint: None });
        let dir = Location::parse("s3://bkt/p").unwrap();
        let listed = r.list(&dir, "").unwrap();
        assert_eq!(listed, (vec![Listed { rel: "a.ifc".into(), bytes: 10 }, Listed { rel: "sub/b.ifc.gz".into(), bytes: 7 }], false));
        assert_eq!(r.head(&dir.join("a.ifc").unwrap()).unwrap().version, "\"v1\"");
        let m = ifcnext_ops::ops::model::read_model(r.open(&dir.join("a.ifc").unwrap()).unwrap()).unwrap();
        assert!(m.len() > 10);
        let e = r.open(&dir.join("missing.ifc").unwrap()).err().unwrap();
        assert_eq!(e.code, "not_found");
        assert!(e.message.contains("NoSuchKey"), "{}", e.message);
        let seen = seen.lock().unwrap();
        // path-style on a custom endpoint, query sorted and encoded, every request signed
        assert!(seen[0].starts_with("GET /bkt?list-type=2&prefix=p%2F AWS4-HMAC-SHA256 Credential=AKID/"), "{}", seen[0]);
        assert!(seen[0].contains("/eu-west-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token, Signature="), "{}", seen[0]);
        assert!(seen[1].starts_with("GET /bkt?continuation-token=n%2F2%2B&list-type=2&prefix=p%2F AWS4"), "{}", seen[1]);
        assert!(seen.iter().all(|s| s.contains("Signature=")));
    }

    #[test]
    fn azure_list_with_key_and_read_with_sas() {
        let model = std::fs::read(MODEL).unwrap();
        let (addr, seen) = serve(move |method, url| match (method, url.split('?').next().unwrap()) {
            ("GET", "/acc/models") if !url.contains("marker=") => (200, vec![], b"<EnumerationResults><Blobs><Blob><Name>x/a.ifc</Name><Properties><Content-Length>5</Content-Length></Properties></Blob></Blobs><NextMarker>m1</NextMarker></EnumerationResults>".to_vec()),
            ("GET", "/acc/models") => (200, vec![], b"<EnumerationResults><Blobs><Blob><Name>x/b&amp;c.ifc</Name><Properties><Content-Length>6</Content-Length></Properties></Blob></Blobs><NextMarker/></EnumerationResults>".to_vec()),
            ("GET", "/acc/models/x/a.ifc") => (200, vec![], model.clone()),
            _ => (403, vec![], b"<Error><Code>AuthenticationFailed</Code><AuthenticationErrorDetail>bad</AuthenticationErrorDetail></Error>".to_vec()),
        });
        let dir = Location::parse("az://acc/models/x").unwrap();
        let keyed = client(None, AzureSettings { sas: None, key: Some(b"k".to_vec()), endpoint: Some(format!("{addr}/acc")) });
        let listed = keyed.list(&dir, "").unwrap().0;
        assert_eq!(listed, [Listed { rel: "a.ifc".into(), bytes: 5 }, Listed { rel: "b&c.ifc".into(), bytes: 6 }]);
        let sas = client(None, AzureSettings { sas: Some("sv=2022&sig=S%2B".into()), key: None, endpoint: Some(format!("{addr}/acc")) });
        assert!(ifcnext_ops::ops::model::read_model(sas.open(&dir.join("a.ifc").unwrap()).unwrap()).unwrap().len() > 10);
        let e = sas.open(&dir.join("other.ifc").unwrap()).err().unwrap();
        assert_eq!(e.code, "forbidden");
        assert!(e.message.contains("AuthenticationFailed: bad") && !e.message.contains("sig="), "{}", e.message);
        let seen = seen.lock().unwrap();
        assert!(seen[0].starts_with("GET /acc/models?comp=list&prefix=x%2F&restype=container SharedKey acc:"), "{}", seen[0]);
        assert!(seen[1].contains("marker=m1"), "{}", seen[1]);
        assert_eq!(seen[2], "GET /acc/models/x/a.ifc?sv=2022&sig=S%2B ");
    }

    #[test]
    fn a_body_cut_short_is_an_error() {
        let mut r = Exact { inner: Box::new(&b"abc"[..]), got: 0, expect: Some(5), secrets: Vec::new() };
        let mut v = Vec::new();
        let e = r.read_to_end(&mut v).unwrap_err();
        assert!(e.to_string().contains("after 3 of 5 bytes"), "{e}");
        let mut whole = Exact { inner: Box::new(&b"abc"[..]), got: 0, expect: Some(3), secrets: Vec::new() };
        assert_eq!(whole.read_to_end(&mut v).unwrap(), 3);
    }

    /// A port where nothing listens: connecting fails at once.
    fn closed_port() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        drop(l);
        format!("http://{addr}")
    }

    /// A request that gets no answer names its location, never the URL with
    /// its query: ureq's own message may show a presigned signature or the
    /// SAS token.
    #[test]
    fn transport_errors_do_not_show_tokens() {
        let addr = closed_port();
        let r = client(None, AzureSettings { sas: Some("sv=2022-11-02&ss=b&sig=SASSIGNATUREVALUE%3D".into()), key: None, endpoint: Some(format!("{addr}/acc")) });
        let e = r.open(&Location::parse("az://acc/models/a.ifc").unwrap()).err().unwrap();
        assert_eq!(e.code, "io");
        assert!(e.message.starts_with("az://acc/models/a.ifc: "), "{}", e.message);
        assert!(!e.message.contains("SASSIGNATURE") && !e.message.contains("sig=") && !e.message.contains("sv="), "{}", e.message);
        let presigned = Location::parse(&format!("{addr}/m/a.ifc?X-Amz-Signature=PRESIGNEDSIG&X-Amz-Security-Token=SESSIONTOKEN1")).unwrap();
        for e in [r.open(&presigned).err().unwrap(), r.head(&presigned).err().unwrap()] {
            assert!(!e.message.contains("PRESIGNEDSIG") && !e.message.contains("SESSIONTOKEN1") && !e.message.contains("X-Amz"), "{}", e.message);
            assert!(e.message.contains("/m/a.ifc?..."), "{}", e.message);
        }
    }

    /// A redirect from S3 or Azure is not followed: it would take the
    /// signature headers (x-amz-security-token, x-ms-*) to another host. A
    /// web server's redirect is followed (presigned downloads redirect).
    #[test]
    fn store_redirects_are_not_followed() {
        let model = std::fs::read(MODEL).unwrap();
        let (elsewhere, stolen) = serve(|_, _| (200, vec![], b"ISO-10303-21;".to_vec()));
        let target = format!("{elsewhere}/loot");
        let (addr, seen) = serve(move |_, url| match url.split('?').next().unwrap() {
            "/web/a.ifc" => (302, vec![("Location", "/web/b.ifc".to_string())], vec![]),
            "/web/b.ifc" => (200, vec![], model.clone()),
            _ => (307, vec![("Location", target.clone())], vec![]),
        });
        let s3 = client(Some(addr.clone()), AzureSettings { sas: None, key: None, endpoint: None });
        let e = s3.open(&Location::parse("s3://bkt/p/a.ifc").unwrap()).err().unwrap();
        assert!(e.message.contains("HTTP 307"), "{}", e.message);
        assert!(s3.head(&Location::parse("s3://bkt/p/a.ifc").unwrap()).is_err());
        let az = client(None, AzureSettings { sas: None, key: Some(b"k".to_vec()), endpoint: Some(format!("{addr}/acc")) });
        assert!(az.open(&Location::parse("az://acc/models/a.ifc").unwrap()).is_err());
        let sas = client(None, AzureSettings { sas: Some("sv=2022&sig=S".into()), key: None, endpoint: Some(format!("{addr}/acc")) });
        assert!(sas.list(&Location::parse("az://acc/models").unwrap(), "").is_err());
        assert!(stolen.lock().unwrap().is_empty(), "{:?}", stolen.lock().unwrap());
        // a plain web location follows its redirect
        let web = s3.open(&Location::parse(&format!("{addr}/web/a.ifc")).unwrap()).unwrap();
        assert!(ifcnext_ops::ops::model::read_model(web).unwrap().len() > 10);
        assert!(seen.lock().unwrap().iter().any(|s| s.starts_with("GET /web/b.ifc")));
    }

    /// What a raw server saw of one request: its head (lower case) and body.
    type Seen = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

    /// A server that answers with bytes as given: `answer(n, head)` for the
    /// n-th request; `None` closes the connection without an answer.
    fn raw(answer: impl Fn(usize, &str) -> Option<Vec<u8>> + Send + Sync + 'static) -> (String, Seen) {
        use std::io::{BufRead, BufReader, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", l.local_addr().unwrap());
        let seen: Seen = Arc::default();
        let (log, answer) = (seen.clone(), Arc::new(answer));
        std::thread::spawn(move || {
            for c in l.incoming() {
                let (c, log, answer) = (c.unwrap(), log.clone(), answer.clone());
                std::thread::spawn(move || {
                    let mut r = BufReader::new(c.try_clone().unwrap());
                    loop {
                        let mut head = String::new();
                        while !head.ends_with("\r\n\r\n") {
                            if r.read_line(&mut head).unwrap_or(0) == 0 {
                                return;
                            }
                        }
                        let lower = head.to_ascii_lowercase();
                        let len = lower.split_once("content-length: ").map_or(0, |x| x.1.lines().next().unwrap().parse().unwrap());
                        let mut body = vec![0; len];
                        r.read_exact(&mut body).unwrap();
                        let n = {
                            let mut log = log.lock().unwrap();
                            log.push((lower, body));
                            log.len() - 1
                        };
                        match answer(n, &head) {
                            Some(b) => (&c).write_all(&b).unwrap(),
                            None => return,
                        }
                    }
                });
            }
        });
        (addr, seen)
    }

    fn ok(body: &str) -> Option<Vec<u8>> {
        Some(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes())
    }

    fn read(r: &Remote, url: &str) -> OpResult<String> {
        let mut s = String::new();
        r.open(&Location::parse(url).unwrap())?.read_to_string(&mut s).map_err(|e| OpError::new(ErrorCode::Io, e.to_string()))?;
        Ok(s)
    }

    /// S3 and Azure take an upload with its length, not in chunks; a refused
    /// one says why, and a redirected one is not sent on.
    #[test]
    fn uploads_have_a_length() {
        let (addr, seen) = raw(|_, head| {
            let status = if head.contains("denied") { "403 Forbidden" } else if head.contains("moved") { "307 Temporary Redirect\r\nLocation: /elsewhere" } else { return ok("") };
            let body = "<Error><Code>AccessDenied</Code><Message>No PUT</Message></Error>";
            Some(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes())
        });
        let r = client(Some(addr), AzureSettings { sas: None, key: None, endpoint: None });
        let at = |k: &str| Location::parse(&format!("s3://bkt/{k}")).unwrap();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        let path = std::env::temp_dir().join(format!("ifcnext-upload-{}", std::process::id()));
        std::fs::write(&path, &big).unwrap();
        let sha256 = hex::encode(&Sha256::digest(&big));
        r.put(&at("file"), &Body::File { path: &path, bytes: big.len() as u64, sha256: &sha256 }).unwrap();
        std::fs::remove_file(&path).unwrap();
        r.put(&at("bytes"), &Body::Bytes(b"abc")).unwrap();
        r.put(&at("empty"), &Body::Bytes(b"")).unwrap();
        let e = r.put(&at("denied"), &Body::Bytes(b"abc")).unwrap_err();
        assert!(e.code == "forbidden" && e.message.contains("HTTP 403: AccessDenied: No PUT"), "{}", e.message);
        let e = r.put(&at("moved"), &Body::Bytes(b"abc")).unwrap_err();
        assert!(e.message.contains("HTTP 307"), "{}", e.message);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 5);
        for ((head, body), want) in seen.iter().zip([&big[..], b"abc", b"", b"abc", b"abc"]) {
            assert!(body == want && head.contains(&format!("\r\ncontent-length: {}\r\n", want.len())) && !head.contains("transfer-encoding"), "{head}");
            assert!(head.contains(&format!("\r\nx-amz-content-sha256: {}\r\n", hex::encode(&Sha256::digest(want)))) && head.contains("\r\nauthorization: aws4-hmac-sha256 "), "{head}");
        }
    }

    /// A URL as a person writes it (spaces, accents) is encoded; redirects are
    /// followed a few times, and the password of a URL is not sent to another
    /// host; a redirect to a bad place does not show where.
    #[test]
    fn web_urls_and_redirects() {
        let (other, other_seen) = raw(|_, head| ok(head.split(' ').nth(1).unwrap()));
        let target = other.clone();
        let (addr, seen) = raw(move |_, head| {
            let path = head.split(' ').nth(1).unwrap();
            let to = match path.strip_prefix("/hop") {
                Some("0") => "/end".to_string(),
                Some(n) => format!("/hop{}", n.parse::<u32>().unwrap() - 1),
                None if path == "/other" => format!("{target}/x y?sig=1"),
                None if path == "/bad" => "http://[?sig=TARGETSECRET".into(),
                None => return ok(path),
            };
            Some(format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n").into_bytes())
        });
        let r = client(None, AzureSettings { sas: None, key: None, endpoint: None });
        assert_eq!(read(&r, &format!("{addr}/a b/é.ifc?x=1 2#part")).unwrap(), "/a%20b/%C3%A9.ifc?x=1%202");
        assert_eq!(read(&r, &format!("{}/hop3", addr.replace("://", "://user:pass@"))).unwrap(), "/end");
        assert!(read(&r, &format!("{addr}/hop4")).is_err(), "five redirects");
        let e = read(&r, &format!("{addr}/bad")).unwrap_err();
        assert!(!e.message.contains("TARGETSECRET"), "{}", e.message);
        assert_eq!(read(&r, &format!("{}/other", addr.replace("://", "://user:pass@"))).unwrap(), "/x%20y?sig=1");
        assert!(seen.lock().unwrap().last().unwrap().0.contains("\r\nauthorization: basic "));
        assert!(!other_seen.lock().unwrap()[0].0.contains("authorization"));
    }

    /// A kept connection that the server closes on the next request is not an
    /// error: the request goes out again on a new one.
    #[test]
    fn a_stale_connection_is_retried() {
        let (addr, seen) = raw(|n, _| if n == 1 { None } else { ok("model") });
        let r = client(None, AzureSettings { sas: None, key: None, endpoint: None });
        assert_eq!(read(&r, &format!("{addr}/1")).unwrap(), "model");
        assert_eq!(read(&r, &format!("{addr}/2")).unwrap(), "model");
        assert_eq!(seen.lock().unwrap().len(), 3);
    }

    /// A body compressed on the way is unpacked.
    #[test]
    fn compressed_bodies_are_unpacked() {
        use std::io::Write;
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&b"ISO-10303-21;".repeat(100)).unwrap();
        let z = z.finish().unwrap();
        let (addr, _) = raw(move |_, _| {
            let mut b = format!("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", z.len()).into_bytes();
            b.extend(&z);
            Some(b)
        });
        let r = client(None, AzureSettings { sas: None, key: None, endpoint: None });
        assert_eq!(read(&r, &format!("{addr}/z")).unwrap().len(), 1300);
    }
}
