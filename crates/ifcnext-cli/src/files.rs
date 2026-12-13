//! The models the API writes (uploads, `create`, `edit`): kept flat, each
//! under its own id, never replaced.
//!
//! ```text
//! <store>/.ifcnext/files/<id>.ifc    the bytes
//! <store>/.ifcnext/files/<id>.json   {"id", "path", "version", "bytes", "sha256", "created"}
//! ```
//!
//! The store is the served folder or bucket prefix. The id is a UUIDv7
//! (time-ordered, random: unique across servers without asking anyone), and
//! the `.json` beside the bytes says what the file is, so the store alone is
//! enough: no database to keep, back up or lose. `path` (`Project/A/ARC.ifc`)
//! is a name for people: writing it again adds a version, and a model is
//! opened by id (that version) or by path (its latest version). Paths are
//! compared without case, so a name means the same model on every system.
//!
//! The `.json` is written last: bytes without one are an upload that did not
//! finish, and are not listed. Files in an object store are copied to a local
//! cache folder before they are opened (mapped, as a local file is): a file
//! never changes, so a cached copy is never stale.

use crate::remote::{Body, Location, Remote};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// Where the files live, below the store's root.
pub const DIR: &str = ".ifcnext/files";
/// Uploads being received in a local store (bytes of a file not yet added).
const TMP: &str = ".ifcnext/tmp";
/// How long a listing of a local / remote store is trusted before it is read again
/// (another server may have added or deleted files).
const LOCAL_TTL: Duration = Duration::from_secs(2);
const REMOTE_TTL: Duration = Duration::from_secs(30);
/// Bytes read from an upload at a time.
const BUFFER: usize = 1 << 20;
/// Bytes kept from the end of an upload to check that it ends like an IFC file.
const TAIL: usize = 256;

/// What a file is (its `.json`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub id: String,
    pub path: String,
    pub version: u64,
    pub bytes: u64,
    pub sha256: String,
    /// When it was added: `2026-12-13T10:00:00Z`.
    pub created: String,
}

impl Meta {
    pub fn to_json(&self) -> Json {
        json!({"id": self.id, "path": self.path, "version": self.version, "bytes": self.bytes, "sha256": self.sha256, "created": self.created})
    }

    fn from_json(v: &Json) -> Option<Meta> {
        let s = |k: &str| v.get(k).and_then(Json::as_str).map(str::to_string);
        let n = |k: &str| v.get(k).and_then(Json::as_u64);
        let m = Meta { id: s("id")?, path: s("path")?, version: n("version")?, bytes: n("bytes")?, sha256: s("sha256")?, created: s("created")? };
        is_id(&m.id).then_some(m)
    }
}

/// The store files are kept in: a local folder, or a bucket / container prefix.
#[derive(Clone, Copy)]
pub enum Store<'a> {
    Local(&'a Path),
    Remote(&'a Location, &'a Remote),
}

impl Store<'_> {
    fn loc(&self, rel: &str) -> OpResult<Location> {
        match self {
            Store::Remote(base, _) => base.join(rel),
            Store::Local(_) => Err(OpError::new(ErrorCode::Internal, "a local store has no locations")),
        }
    }
}

/// An uploaded body written to a temporary file, checked and hashed.
#[derive(Debug)]
pub struct Received {
    pub tmp: PathBuf,
    pub bytes: u64,
    pub sha256: String,
}

/// The files of one store: an index of their `.json`, read again now and then.
pub struct Files {
    index: Mutex<Index>,
    /// Where files of a remote store are copied before they are opened, and
    /// uploads to it are received.
    cache: Option<PathBuf>,
    /// The most bytes the cache holds (0: no limit).
    cache_max: u64,
    /// Held while a file is added, so two uploads to one path get two
    /// versions. (Servers sharing a store can still number two files alike:
    /// their ids, which sort by time, then order them.)
    adding: Mutex<()>,
}

#[derive(Default)]
struct Index {
    by_id: HashMap<String, Meta>,
    read: Option<Instant>,
}

impl Files {
    pub fn new(cache: Option<PathBuf>, cache_max: u64) -> Files {
        Files { index: Mutex::new(Index::default()), cache, cache_max, adding: Mutex::new(()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Index> {
        self.index.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Read the store's listing again when it is older than its TTL (or now,
    /// with `force`). Files added here while it is read are kept.
    pub fn refresh(&self, st: Store, force: bool) -> OpResult<()> {
        let ttl = if matches!(st, Store::Local(_)) { LOCAL_TTL } else { REMOTE_TTL };
        let known: HashSet<String> = {
            let ix = self.lock();
            if !force && ix.read.is_some_and(|t| t.elapsed() < ttl) {
                return Ok(());
            }
            ix.by_id.keys().cloned().collect()
        };
        let listed = list_ids(st)?;
        let mut new = Vec::new();
        for id in listed.iter().filter(|id| !known.contains(*id)) {
            // a .json that cannot be read (being written, or damaged) is skipped
            if let Some(m) = read_meta(st, id).ok().flatten() {
                new.push(m);
            }
        }
        let mut ix = self.lock();
        ix.by_id.retain(|id, _| !known.contains(id) || listed.contains(id));
        for m in new {
            ix.by_id.insert(m.id.clone(), m);
        }
        ix.read = Some(Instant::now());
        Ok(())
    }

    /// The file `model` names: an id (that version), or a path (its latest
    /// version). `None`: no file of this store has that id or path.
    pub fn find(&self, st: Store, model: &str) -> OpResult<Option<Meta>> {
        self.refresh(st, false)?;
        if is_id(model) {
            if let Some(m) = self.lock().by_id.get(model) {
                return Ok(Some(m.clone()));
            }
            // added by another server since the last listing?
            self.refresh(st, true)?;
            return Ok(self.lock().by_id.get(model).cloned());
        }
        Ok(self.versions(model).pop())
    }

    /// Every version of `path`, oldest first.
    pub fn versions(&self, path: &str) -> Vec<Meta> {
        let key = path_key(path);
        let mut v: Vec<Meta> = self.lock().by_id.values().filter(|m| path_key(&m.path) == key).cloned().collect();
        v.sort_by(|a, b| (a.version, &a.id).cmp(&(b.version, &b.id)));
        v
    }

    /// The latest version of every path, sorted by path.
    pub fn latest(&self, st: Store) -> OpResult<Vec<Meta>> {
        self.refresh(st, false)?;
        let mut by_path: HashMap<String, Meta> = HashMap::new();
        for m in self.lock().by_id.values() {
            let e = by_path.entry(path_key(&m.path)).or_insert_with(|| m.clone());
            if (m.version, &m.id) > (e.version, &e.id) {
                *e = m.clone();
            }
        }
        let mut v: Vec<Meta> = by_path.into_values().collect();
        v.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(v)
    }

    /// A temporary file for a new file's bytes (a body being received, or the
    /// output of `create` / `edit`), on the same disk as where it goes next.
    pub fn temp(&self, st: Store) -> OpResult<PathBuf> {
        let dir = match st {
            Store::Local(root) => root.join(TMP),
            Store::Remote(..) => self.cache_dir()?.join("tmp"),
        };
        fs::create_dir_all(&dir).map_err(|e| OpError::io(e.to_string(), &e))?;
        Ok(dir.join(format!("{}.ifc", new_id())))
    }

    /// Receive an upload into a temporary file: at most `max` bytes (0: no
    /// limit), exactly `expected` when the length was given, starting like an
    /// IFC file (`ISO-10303-21;`), and, without a length, ending like one.
    pub fn receive(&self, st: Store, body: &mut dyn Read, max: u64, expected: Option<u64>) -> OpResult<Received> {
        if let Some(len) = expected.filter(|&l| max > 0 && l > max) {
            return Err(OpError::new(ErrorCode::TooLarge, format!("upload of {len} bytes is larger than {max} bytes")));
        }
        let tmp = self.temp(st)?;
        let res = (|| -> OpResult<(u64, String)> {
            let mut f = fs::File::create(&tmp).map_err(|e| OpError::io(e.to_string(), &e))?;
            let mut buf = vec![0u8; BUFFER];
            let (mut n, mut hash, mut head, mut tail) = (0u64, Sha256::new(), Vec::new(), Vec::new());
            loop {
                let k = body.read(&mut buf).map_err(|e| OpError::new(ErrorCode::BadRequest, format!("upload interrupted ({e}); nothing was stored")))?;
                if k == 0 {
                    break;
                }
                n += k as u64;
                if max > 0 && n > max {
                    return Err(OpError::new(ErrorCode::TooLarge, format!("upload larger than {max} bytes")));
                }
                if head.len() < 64 {
                    head.extend_from_slice(&buf[..k.min(64)]);
                    if head.len() >= 64 && !is_step(&head) {
                        return Err(not_ifc());
                    }
                }
                hash.update(&buf[..k]);
                f.write_all(&buf[..k]).map_err(|e| OpError::io(e.to_string(), &e))?;
                tail.extend_from_slice(&buf[..k]);
                if tail.len() > TAIL {
                    tail.drain(..tail.len() - TAIL);
                }
            }
            if !is_step(&head) {
                return Err(not_ifc());
            }
            match expected {
                Some(len) if n != len => Err(OpError::new(ErrorCode::BadRequest, format!("upload incomplete: received {n} of {len} bytes; nothing was stored"))),
                None if !tail.trim_ascii_end().ends_with(b"END-ISO-10303-21;") => {
                    Err(OpError::new(ErrorCode::BadRequest, "upload incomplete: without a Content-Length (chunked) the body must end with END-ISO-10303-21; nothing was stored"))
                }
                _ => Ok((n, hex(&hash.finalize()))),
            }
        })();
        match res {
            Ok((bytes, sha256)) => Ok(Received { tmp, bytes, sha256 }),
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    /// Hash a file written here (by `create`, `edit`) into a [`Received`].
    pub fn received(&self, tmp: PathBuf) -> OpResult<Received> {
        let mut f = fs::File::open(&tmp).map_err(|e| OpError::io(e.to_string(), &e))?;
        let mut hash = Sha256::new();
        let bytes = std::io::copy(&mut f, &mut hash).map_err(|e| OpError::io(e.to_string(), &e))?;
        Ok(Received { tmp, bytes, sha256: hex(&hash.finalize()) })
    }

    /// Add `r` as the next version of `path`. The bytes go first, then the
    /// `.json`: once that is there, the file is.
    pub fn add(&self, st: Store, path: &str, r: Received) -> OpResult<Meta> {
        let res = self.add_inner(st, path, &r);
        let _ = fs::remove_file(&r.tmp);
        res
    }

    fn add_inner(&self, st: Store, path: &str, r: &Received) -> OpResult<Meta> {
        let _adding = self.adding.lock().unwrap_or_else(|e| e.into_inner());
        self.refresh(st, false)?;
        let version = self.versions(path).last().map_or(1, |m| m.version + 1);
        let meta = Meta { id: new_id(), path: path.to_string(), version, bytes: r.bytes, sha256: r.sha256.clone(), created: crate::remote::utc_now() };
        let json = serde_json::to_vec_pretty(&meta.to_json()).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
        match st {
            Store::Local(root) => {
                let dir = root.join(DIR);
                fs::create_dir_all(&dir).map_err(|e| OpError::io(e.to_string(), &e))?;
                fs::rename(&r.tmp, dir.join(format!("{}.ifc", meta.id))).map_err(|e| OpError::io(e.to_string(), &e))?;
                let tmp = root.join(TMP).join(format!("{}.json", meta.id));
                fs::write(&tmp, &json).and_then(|_| fs::rename(&tmp, dir.join(format!("{}.json", meta.id)))).map_err(|e| OpError::io(e.to_string(), &e))?;
            }
            Store::Remote(_, client) => {
                client.put(&st.loc(&format!("{DIR}/{}.ifc", meta.id))?, &Body::File { path: &r.tmp, bytes: r.bytes, sha256: &r.sha256 })?;
                client.put(&st.loc(&format!("{DIR}/{}.json", meta.id))?, &Body::Bytes(&json))?;
                // the bytes are on this disk already: keep them as the cached copy
                let _ = fs::rename(&r.tmp, self.cache_dir()?.join(format!("{}.ifc", meta.id)));
                self.trim_cache();
            }
        }
        self.lock().by_id.insert(meta.id.clone(), meta.clone());
        Ok(meta)
    }

    /// Delete a file: its `.json` first (then it is gone), then its bytes.
    pub fn delete(&self, st: Store, m: &Meta) -> OpResult<()> {
        match st {
            Store::Local(root) => {
                let dir = root.join(DIR);
                remove(&dir.join(format!("{}.json", m.id)))?;
                remove(&dir.join(format!("{}.ifc", m.id)))?;
            }
            Store::Remote(_, client) => {
                client.delete(&st.loc(&format!("{DIR}/{}.json", m.id))?)?;
                client.delete(&st.loc(&format!("{DIR}/{}.ifc", m.id))?)?;
                if let Ok(dir) = self.cache_dir() {
                    let _ = fs::remove_file(dir.join(format!("{}.ifc", m.id)));
                }
            }
        }
        self.lock().by_id.remove(&m.id);
        Ok(())
    }

    /// A local file with the bytes of `m`, to open (map): in a local store
    /// the file itself, else the cached copy (fetched when missing).
    pub fn local(&self, st: Store, m: &Meta) -> OpResult<PathBuf> {
        match st {
            Store::Local(root) => Ok(root.join(DIR).join(format!("{}.ifc", m.id))),
            Store::Remote(_, client) => {
                let path = self.cache_dir()?.join(format!("{}.ifc", m.id));
                if path.is_file() {
                    // recently used: kept longest when the cache is trimmed
                    let _ = fs::File::options().append(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
                    return Ok(path);
                }
                let tmp = self.temp(st)?;
                let copied = (|| -> OpResult<()> {
                    let mut body = client.open(&st.loc(&format!("{DIR}/{}.ifc", m.id))?)?;
                    let mut f = fs::File::create(&tmp).map_err(|e| OpError::io(e.to_string(), &e))?;
                    std::io::copy(&mut body, &mut f).map_err(|e| OpError::new(ErrorCode::Io, format!("{}: {e}", m.path)))?;
                    fs::rename(&tmp, &path).map_err(|e| OpError::io(e.to_string(), &e))
                })();
                if let Err(e) = copied {
                    let _ = fs::remove_file(&tmp);
                    return Err(e);
                }
                self.trim_cache();
                Ok(path)
            }
        }
    }

    /// Delete what earlier runs left behind: temporary files of uploads that
    /// did not finish (older than an hour in a local store, which another
    /// server may share; all of them in this server's cache).
    pub fn clean(&self, st: Store) {
        let (dir, age) = match st {
            Store::Local(root) => (root.join(TMP), Duration::from_secs(3600)),
            Store::Remote(..) => match self.cache_dir() {
                Ok(d) => (d.join("tmp"), Duration::ZERO),
                Err(_) => return,
            },
        };
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a >= age);
            if old {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    fn cache_dir(&self) -> OpResult<PathBuf> {
        let dir = self.cache.clone().ok_or_else(|| OpError::new(ErrorCode::Internal, "no cache folder for files in object storage"))?;
        fs::create_dir_all(&dir).map_err(|e| OpError::io(format!("cache folder {}: {e}", dir.display()), &e))?;
        Ok(dir)
    }

    /// Delete the least recently used cached files past `cache_max` bytes (a
    /// file still open on Windows stays, and is tried again next time).
    fn trim_cache(&self) {
        let Ok(dir) = self.cache_dir() else { return };
        if self.cache_max == 0 {
            return;
        }
        let mut files: Vec<(SystemTime, u64, PathBuf)> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let m = e.metadata().ok().filter(|m| m.is_file())?;
                Some((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), e.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        files.sort();
        // the newest file (the one just added or fetched) always stays
        files.pop();
        for (_, len, path) in files {
            if total <= self.cache_max {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
    }
}

/// The ids of the files in a store (those with a `.json`).
fn list_ids(st: Store) -> OpResult<HashSet<String>> {
    let names: Vec<String> = match st {
        Store::Local(root) => match fs::read_dir(root.join(DIR)) {
            Ok(rd) => rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(OpError::io(e.to_string(), &e)),
        },
        Store::Remote(_, client) => client.list(&st.loc(DIR)?)?.into_iter().map(|l| l.rel).collect(),
    };
    Ok(names.iter().filter_map(|n| n.strip_suffix(".json")).filter(|id| is_id(id)).map(str::to_string).collect())
}

fn read_meta(st: Store, id: &str) -> OpResult<Option<Meta>> {
    let bytes = match st {
        Store::Local(root) => fs::read(root.join(DIR).join(format!("{id}.json"))).map_err(|e| OpError::io(e.to_string(), &e))?,
        Store::Remote(_, client) => {
            let mut b = Vec::new();
            client.open(&st.loc(&format!("{DIR}/{id}.json"))?)?.take(1 << 20).read_to_end(&mut b).map_err(|e| OpError::new(ErrorCode::Io, e.to_string()))?;
            b
        }
    };
    Ok(serde_json::from_slice(&bytes).ok().as_ref().and_then(Meta::from_json).filter(|m| m.id == id))
}

fn remove(p: &Path) -> OpResult<()> {
    match fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(crate::workspace::in_use(OpError::io(e.to_string(), &e))),
        _ => Ok(()),
    }
}

/// How paths are compared: without case, `\` read as `/`.
fn path_key(p: &str) -> String {
    p.replace('\\', "/").to_lowercase()
}

/// Whether `s` is a file id: a UUID, written in lower case.
pub fn is_id(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) })
}

/// A new UUIDv7: 48 bits of milliseconds since 1970, then random bits.
pub fn new_id() -> String {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b[6..]).expect("the system's random source");
    let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    b[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    b[6] = 0x70 | (b[6] & 0x0f);
    b[8] = 0x80 | (b[8] & 0x3f);
    let h = hex(&b);
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// Whether `head` (the first bytes of a body) starts like a STEP file: an
/// optional UTF-8 byte order mark and white space, then `ISO-10303-21;`.
fn is_step(head: &[u8]) -> bool {
    let h = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head).trim_ascii_start();
    let sig = b"ISO-10303-21;";
    if h.len() < sig.len() {
        // a body this short is not a model either
        return false;
    }
    h.starts_with(sig)
}

fn not_ifc() -> OpError {
    OpError::new(ErrorCode::BadRequest, "not an IFC file: the body must start with ISO-10303-21; (a STEP file); nothing was stored")
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const IFC: &[u8] = b"ISO-10303-21;\nHEADER;ENDSEC;DATA;ENDSEC;\nEND-ISO-10303-21;\n";

    #[test]
    fn ids_are_uuid_v7_and_ordered() {
        let a = new_id();
        std::thread::sleep(Duration::from_millis(2));
        let b = new_id();
        assert!(is_id(&a) && is_id(&b), "{a} {b}");
        assert_eq!(&a[14..15], "7");
        assert!(a < b);
        assert!(!is_id("A.ifc") && !is_id(&a.to_uppercase()) && !is_id(&a[1..]));
    }

    #[test]
    fn step_signature() {
        assert!(is_step(b"ISO-10303-21;\nHEADER;"));
        assert!(is_step(b"\xEF\xBB\xBF  \r\nISO-10303-21;"));
        assert!(!is_step(b"PK\x03\x04 a zip"));
        assert!(!is_step(b"ISO-10303"));
    }

    #[test]
    fn versions_by_path_and_id() {
        let root = std::env::temp_dir().join(format!("ifcnext_files_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let st = Store::Local(&root);
        let files = Files::new(None, 0);
        let r = files.receive(st, &mut &IFC[..], 0, Some(IFC.len() as u64)).unwrap();
        let v1 = files.add(st, "P/A/ARC.ifc", r).unwrap();
        let r = files.receive(st, &mut &IFC[..], 0, None).unwrap();
        let v2 = files.add(st, "p/a/arc.IFC", r).unwrap();
        assert_eq!((v1.version, v2.version), (1, 2));
        assert_eq!(v1.sha256, v2.sha256);
        // by path (any case): the latest; by id: that version
        assert_eq!(files.find(st, "P/A/ARC.ifc").unwrap().unwrap().id, v2.id);
        assert_eq!(files.find(st, &v1.id).unwrap().unwrap().version, 1);
        assert_eq!(files.latest(st).unwrap().len(), 1);
        // another server reads the same store
        let other = Files::new(None, 0);
        assert_eq!(other.versions("P/A/ARC.ifc").len(), 0);
        other.refresh(st, true).unwrap();
        assert_eq!(other.versions("P/A/ARC.ifc").len(), 2);
        // refused bodies store nothing
        assert_eq!(files.receive(st, &mut &b"not a model at all, no signature here, just text......................"[..], 0, None).unwrap_err().code, "bad_request");
        assert_eq!(files.receive(st, &mut &IFC[..], 10, None).unwrap_err().code, "too_large");
        assert_eq!(files.receive(st, &mut &IFC[..], 0, Some(999)).unwrap_err().code, "bad_request");
        assert_eq!(fs::read_dir(root.join(TMP)).unwrap().count(), 0);
        files.delete(st, &v2).unwrap();
        assert_eq!(files.find(st, "P/A/ARC.ifc").unwrap().unwrap().id, v1.id);
        other.refresh(st, true).unwrap();
        assert_eq!(other.versions("P/A/ARC.ifc").len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    type Objects = std::sync::Arc<Mutex<HashMap<String, Vec<u8>>>>;

    /// An S3 bucket in memory: PUT, GET, HEAD, DELETE and ListObjectsV2.
    /// Each PUT's `x-amz-content-sha256` must be the SHA-256 of its body.
    fn fake_s3() -> (String, Objects) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", server.server_addr().to_ip().unwrap());
        let objects = std::sync::Arc::new(Mutex::new(HashMap::<String, Vec<u8>>::new()));
        let store = objects.clone();
        std::thread::spawn(move || {
            for mut req in server.incoming_requests() {
                let url = req.url().to_string();
                let (path, query) = url.split_once('?').unwrap_or((&url, ""));
                let key = path.trim_start_matches('/').to_string();
                let mut body = Vec::new();
                let _ = req.as_reader().read_to_end(&mut body);
                let mut objects = store.lock().unwrap();
                let (code, out) = match req.method().as_str() {
                    "PUT" => {
                        let sha = req.headers().iter().find(|h| h.field.equiv("x-amz-content-sha256")).map(|h| h.value.to_string()).unwrap_or_default();
                        if sha != hex(&Sha256::digest(&body)) {
                            (400, b"<Error><Code>XAmzContentSHA256Mismatch</Code></Error>".to_vec())
                        } else {
                            objects.insert(key, body);
                            (200, Vec::new())
                        }
                    }
                    "DELETE" => {
                        objects.remove(&key);
                        (204, Vec::new())
                    }
                    "GET" if query.contains("list-type=2") => {
                        let prefix = query.split('&').find_map(|kv| kv.strip_prefix("prefix=")).unwrap_or("").replace("%2F", "/");
                        let bucket = key.clone();
                        let mut xml = String::from("<ListBucketResult><IsTruncated>false</IsTruncated>");
                        for (k, v) in objects.iter() {
                            if let Some(k) = k.strip_prefix(&format!("{bucket}/")).filter(|k| k.starts_with(&prefix)) {
                                xml += &format!("<Contents><Key>{k}</Key><Size>{}</Size></Contents>", v.len());
                            }
                        }
                        (200, (xml + "</ListBucketResult>").into_bytes())
                    }
                    _ => match objects.get(&key) {
                        Some(v) => (200, v.clone()),
                        None => (404, b"<Error><Code>NoSuchKey</Code><Message>no</Message></Error>".to_vec()),
                    },
                };
                drop(objects);
                let _ = req.respond(tiny_http::Response::from_data(out).with_status_code(code));
            }
        });
        (addr, objects)
    }

    #[test]
    fn files_in_object_storage() {
        let (endpoint, objects) = fake_s3();
        let vars: HashMap<&str, String> = [("AWS_ACCESS_KEY_ID", "AKID".to_string()), ("AWS_SECRET_ACCESS_KEY", "SECRET".into()), ("AWS_ENDPOINT_URL", endpoint)].into();
        let client = Remote::from_vars(|k| vars.get(k).cloned()).unwrap();
        let base = Location::parse("s3://bkt/team").unwrap();
        let st = Store::Remote(&base, &client);
        let cache = std::env::temp_dir().join(format!("ifcnext_files_cache_{}", std::process::id()));
        let _ = fs::remove_dir_all(&cache);
        let files = Files::new(Some(cache.clone()), 0);
        let r = files.receive(st, &mut &IFC[..], 0, None).unwrap();
        let v1 = files.add(st, "A/ARC.ifc", r).unwrap();
        let r = files.receive(st, &mut &IFC[..], 0, None).unwrap();
        let v2 = files.add(st, "A/ARC.ifc", r).unwrap();
        {
            let objects = objects.lock().unwrap();
            assert_eq!(objects.len(), 4, "two .ifc, two .json: {:?}", objects.keys().collect::<Vec<_>>());
            assert_eq!(objects[&format!("bkt/team/{DIR}/{}.ifc", v1.id)], IFC);
            let meta: Json = serde_json::from_slice(&objects[&format!("bkt/team/{DIR}/{}.json", v2.id)]).unwrap();
            assert_eq!((meta["path"].as_str(), meta["version"].as_u64()), (Some("A/ARC.ifc"), Some(2)));
        }
        // the uploader keeps its copy as the cached one; another server fetches it
        assert!(cache.join(format!("{}.ifc", v2.id)).is_file());
        let other_cache = cache.with_extension("other");
        let other = Files::new(Some(other_cache.clone()), 0);
        let found = other.find(st, "a/arc.ifc").unwrap().unwrap();
        assert_eq!(found.id, v2.id);
        let local = other.local(st, &found).unwrap();
        assert_eq!(fs::read(&local).unwrap(), IFC);
        assert!(local.starts_with(&other_cache));
        // deleting removes the object and its record
        other.delete(st, &found).unwrap();
        files.refresh(st, true).unwrap();
        assert_eq!(files.find(st, "A/ARC.ifc").unwrap().unwrap().id, v1.id);
        assert_eq!(objects.lock().unwrap().len(), 2);
        assert_eq!(fs::read_dir(cache.join("tmp")).unwrap().count(), 0, "no temp files left");
        let _ = fs::remove_dir_all(&cache);
        let _ = fs::remove_dir_all(&other_cache);
    }

    #[test]
    fn the_cache_keeps_its_size() {
        let dir = std::env::temp_dir().join(format!("ifcnext_files_trim_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for (i, name) in ["a.ifc", "b.ifc", "c.ifc"].iter().enumerate() {
            let p = dir.join(name);
            fs::write(&p, [0u8; 100]).unwrap();
            let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + i as u64);
            fs::File::options().append(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        Files::new(Some(dir.clone()), 150).trim_cache();
        let mut left: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["c.ifc"], "the least recently used go first");
        let _ = fs::remove_dir_all(&dir);
    }
}
