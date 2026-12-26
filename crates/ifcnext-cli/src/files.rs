//! The models the API writes (uploads, `create`, `edit`): kept flat, each
//! under its own id, never replaced.
//!
//! ```text
//! <store>/.ifcnext/files/<id>.ifc.gz  the bytes, compressed (gzip)
//! <store>/.ifcnext/files/<id>.json    {"id", "path", "version", "bytes", "sha256", "created",
//!                                      "encoding": "gzip", "stored_bytes"}
//! ```
//!
//! A file is stored compressed (an IFC file packs to a fifth or less: the
//! store costs that much less), whether it was sent plain or as gzip;
//! `bytes` and `sha256` are those of the IFC file itself. To be opened, it is
//! unpacked once to the cache folder and mapped from there, so a model takes
//! no more memory than a plain file would. A download is sent compressed
//! (`Content-Encoding: gzip`) to a client that accepts it. Files of an older
//! server, `<id>.ifc` without an `encoding`, are read as they are.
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

use crate::hex;
use crate::records::{trusted_for, wait_between_misses, IfExists, RecordFolder};
use crate::remote::{Body, Location, Remote};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Where the files live, below the store's root.
pub const DIR: &str = ".ifcnext/files";
/// What the files are. (Their bytes are beside them, in the same folder.)
const RECORDS: RecordFolder = RecordFolder { dir: DIR, is_id, private: false };
/// Uploads being received in a local store (bytes of a file not yet added).
pub(crate) const TMP: &str = ".ifcnext/tmp";
/// Temporary files older than this are left over from an earlier run (or
/// another server sharing the folder is still writing the younger ones).
const STALE_TMP: Duration = Duration::from_secs(3600);
/// Bytes read from an upload at a time.
const BUFFER: usize = 1 << 20;
/// How hard files are compressed (gzip 1 to 9): 6 packs an IFC file to
/// about a fifth at some 50 MB/s; 9 gains little more and is far slower.
const LEVEL: u32 = 6;
/// Where files of a local store are unpacked when no cache folder is set.
const UNPACKED: &str = ".ifcnext/cache";
/// The first bytes of a gzip file.
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];
/// Bytes kept from the start of an upload to check that it starts like an IFC file.
const HEAD: usize = 64;
/// Bytes kept from the end of an upload to check that it ends like an IFC file.
const TAIL: usize = 256;

/// The bytes of a file to send: gzip as stored, or the IFC file itself (a
/// file on disk, so a byte range of it can be sent).
pub enum Sent {
    Packed(Box<dyn Read + Send>),
    Plain(fs::File),
}

impl Read for Sent {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Sent::Packed(r) => r.read(buf),
            Sent::Plain(f) => f.read(buf),
        }
    }
}

/// What a file is (its `.json`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRecord {
    pub id: String,
    pub path: String,
    pub version: u64,
    pub bytes: u64,
    pub sha256: String,
    /// When it was added: `2026-12-13T10:00:00Z`.
    pub created: String,
    /// The bytes it takes in the store, compressed (`None`: stored as it
    /// is, by an older server).
    pub stored: Option<u64>,
}

impl FileRecord {
    pub fn to_json(&self) -> Json {
        let mut v = json!({"id": self.id, "path": self.path, "version": self.version, "bytes": self.bytes, "sha256": self.sha256, "created": self.created});
        if let Some(n) = self.stored {
            v["encoding"] = json!("gzip");
            v["stored_bytes"] = json!(n);
        }
        v
    }

    fn from_json(v: &Json) -> Option<FileRecord> {
        let s = |k: &str| v.get(k).and_then(Json::as_str).map(str::to_string);
        let n = |k: &str| v.get(k).and_then(Json::as_u64);
        let stored = match v.get("encoding") {
            None => None,
            Some(e) if e == "gzip" => Some(n("stored_bytes")?),
            // stored some other way by a newer server: not this one's to read
            Some(_) => return None,
        };
        let m = FileRecord { id: s("id")?, path: s("path")?, version: n("version")?, bytes: n("bytes")?, sha256: s("sha256")?, created: s("created")?, stored };
        is_id(&m.id).then_some(m)
    }

    /// Where its bytes are, below the store's root.
    fn stored_path(&self) -> String {
        stored_path(&self.id, self.stored.is_some())
    }
}

fn stored_path(id: &str, packed: bool) -> String {
    format!("{DIR}/{id}.ifc{}", if packed { ".gz" } else { "" })
}

/// The store files are kept in: a local folder, or a bucket / container prefix.
#[derive(Clone, Copy)]
pub enum Store<'a> {
    Local(&'a Path),
    Remote(&'a Location, &'a Remote),
}

impl Store<'_> {
    pub(crate) fn location_of(&self, rel: &str) -> OpResult<Location> {
        match self {
            Store::Remote(base, _) => base.join(rel),
            Store::Local(_) => Err(OpError::new(ErrorCode::Internal, "a local store has no locations")),
        }
    }
}

/// An uploaded body written, compressed, to a temporary file, checked and hashed.
#[derive(Debug)]
pub struct Received {
    pub tmp: PathBuf,
    /// The size and hash of the IFC file.
    pub bytes: u64,
    pub sha256: String,
    /// The size and hash of `tmp`, what is stored.
    stored: u64,
    stored_sha256: String,
}

/// A reader that counts what is read through it.
struct Counted<'c, R> {
    inner: R,
    n: &'c Cell<u64>,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let k = self.inner.read(buf)?;
        self.n.set(self.n.get() + k as u64);
        Ok(k)
    }
}

/// A writer that hashes what is written through it.
struct Hashed<W> {
    inner: W,
    hash: Sha256,
    n: u64,
}

impl<W: Write> Write for Hashed<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let k = self.inner.write(buf)?;
        self.hash.update(&buf[..k]);
        self.n += k as u64;
        Ok(k)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// The files of one store: an index of their `.json`, read again now and then.
pub struct Files {
    index: Mutex<Index>,
    /// Where files of a remote store are copied before they are opened, and
    /// uploads to it are received.
    cache: Option<PathBuf>,
    /// The most bytes the cache holds (0: no limit).
    cache_max: u64,
    /// Held while a file gets its version and its `.json` (its bytes are
    /// stored before), so two uploads to one path get two versions. (Servers
    /// sharing a store can still number two files alike: their ids, which
    /// sort by time, then order them.)
    adding: Mutex<()>,
    /// The paths (see [`path_key`]) being edited, and what tells that one is free again.
    editing: (Mutex<HashSet<String>>, Condvar),
}

/// What has to hold of the versions of a path for another one to be added.
#[derive(Clone, Copy)]
pub enum Expect<'a> {
    /// Nothing: it is the next version, whatever is there.
    Any,
    /// There is none yet.
    New,
    /// The latest is still the file with this id (`None`: there is still none).
    Latest(Option<&'a str>),
}

/// The right to edit a path, until dropped (see [`Files::start_edit`]).
pub struct Editing<'a> {
    files: &'a Files,
    key: String,
}

impl Drop for Editing<'_> {
    fn drop(&mut self) {
        let (paths, freed) = &self.files.editing;
        paths.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
        freed.notify_all();
    }
}

#[derive(Default)]
struct Index {
    by_id: HashMap<String, FileRecord>,
    read: Option<Instant>,
    /// When an unknown id last made the listing be read.
    missed: Option<Instant>,
}

impl Files {
    pub fn new(cache: Option<PathBuf>, cache_max: u64) -> Files {
        Files { index: Mutex::new(Index::default()), cache, cache_max, adding: Mutex::new(()), editing: Default::default() }
    }

    /// Wait until no other request of this server edits `path`, and keep the
    /// others waiting until the result is dropped: each edit then starts from
    /// the version the one before it wrote.
    pub fn start_edit(&self, path: &str) -> Editing<'_> {
        let key = path_key(path);
        let (paths, freed) = &self.editing;
        let mut paths = paths.lock().unwrap_or_else(|e| e.into_inner());
        while paths.contains(&key) {
            paths = freed.wait(paths).unwrap_or_else(|e| e.into_inner());
        }
        paths.insert(key.clone());
        Editing { files: self, key }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Index> {
        self.index.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Read the store's listing again when it is older than its TTL (or now,
    /// with `force`). Files added here while it is read are kept. An error when
    /// a bucket does not give every record: some files would be missing.
    pub fn refresh(&self, st: Store, force: bool) -> OpResult<()> {
        let known: HashSet<String> = {
            let ix = self.lock();
            if !force && ix.read.is_some_and(|t| t.elapsed() < trusted_for(st)) {
                return Ok(());
            }
            ix.by_id.keys().cloned().collect()
        };
        let listed: HashSet<String> = RECORDS.ids(st)?.into_iter().collect();
        let mut new = Vec::new();
        let mut failed = None;
        let unknown: Vec<String> = listed.difference(&known).cloned().collect();
        for (id, record) in RECORDS.read_all(st, &unknown) {
            // a .json that is damaged or being written is skipped
            match (record, st) {
                (Ok(v), _) => new.extend(file_record(&id, v)),
                (Err(e), Store::Local(_)) => log::warn!(target: "ifcnext::http", "the record of file {id} cannot be read, the file is not listed: {}", e.message),
                // the bucket has it but does not answer now: without it a file
                // would be missing and the next version of its path numbered 1
                (Err(e), Store::Remote(..)) => failed = Some(e),
            }
        }
        let mut ix = self.lock();
        ix.by_id.retain(|id, _| !known.contains(id) || listed.contains(id));
        for m in new {
            ix.by_id.insert(m.id.clone(), m);
        }
        // what was read is kept: the next request goes on from there
        if let Some(e) = failed {
            return Err(e);
        }
        ix.read = Some(Instant::now());
        Ok(())
    }

    /// The file `model` names: an id (that version), or a path (its latest
    /// version). `None`: no file of this store has that id or path.
    pub fn find(&self, st: Store, model: &str) -> OpResult<Option<FileRecord>> {
        self.refresh(st, false)?;
        if is_id(model) {
            {
                let mut ix = self.lock();
                if let Some(m) = ix.by_id.get(model) {
                    return Ok(Some(m.clone()));
                }
                if ix.missed.is_some_and(|t| t.elapsed() < wait_between_misses(st)) {
                    return Ok(None);
                }
                ix.missed = Some(Instant::now());
            }
            // added by another server since the last listing?
            self.refresh(st, true)?;
            return Ok(self.lock().by_id.get(model).cloned());
        }
        Ok(self.versions(model).pop())
    }

    /// Every version of `path`, oldest first.
    pub fn versions(&self, path: &str) -> Vec<FileRecord> {
        let key = path_key(path);
        let mut v: Vec<FileRecord> = self.lock().by_id.values().filter(|m| path_key(&m.path) == key).cloned().collect();
        v.sort_by(|a, b| (a.version, &a.id).cmp(&(b.version, &b.id)));
        v
    }

    /// The latest version of every path, sorted by path.
    pub fn latest(&self, st: Store) -> OpResult<Vec<FileRecord>> {
        self.refresh(st, false)?;
        let mut by_path: HashMap<String, FileRecord> = HashMap::new();
        for m in self.lock().by_id.values() {
            let e = by_path.entry(path_key(&m.path)).or_insert_with(|| m.clone());
            if (m.version, &m.id) > (e.version, &e.id) {
                *e = m.clone();
            }
        }
        let mut v: Vec<FileRecord> = by_path.into_values().collect();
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

    /// Receive an upload into a temporary file, compressed: an IFC file, plain
    /// or gzip, of at most `max` bytes either way (0: no limit), of exactly
    /// `expected` bytes as sent when the length was given, starting like an
    /// IFC file (`ISO-10303-21;`), and, without a length, ending like one.
    pub fn receive(&self, st: Store, body: &mut dyn Read, max: u64, expected: Option<u64>) -> OpResult<Received> {
        if let Some(len) = expected.filter(|&l| max > 0 && l > max) {
            return Err(OpError::new(ErrorCode::TooLarge, format!("upload of {len} bytes is larger than {max} bytes")));
        }
        let tmp = self.temp(st)?.with_extension("ifc.gz");
        pack_upload(body, &tmp, max, expected).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }

    /// Take a file written here (by `create`, `edit`) as a [`Received`]:
    /// compressed, and the plain file deleted.
    pub fn receive_written_file(&self, st: Store, tmp: PathBuf) -> OpResult<Received> {
        let r = fs::File::open(&tmp).map_err(|e| OpError::io(e.to_string(), &e)).and_then(|mut f| self.receive(st, &mut f, 0, None));
        let _ = fs::remove_file(&tmp);
        r
    }

    /// Add `r` as the next version of `path` (refused when
    /// `expect` does not hold). The bytes go first, then the `.json`: once
    /// that is there, the file is; when it cannot be written, the bytes go.
    pub fn add(&self, st: Store, path: &str, r: Received, expect: Expect) -> OpResult<FileRecord> {
        let res = self.add_inner(st, path, &r, expect);
        let _ = fs::remove_file(&r.tmp);
        res
    }

    fn add_inner(&self, st: Store, path: &str, r: &Received, expect: Expect) -> OpResult<FileRecord> {
        let id = new_id();
        let bytes_at = stored_path(&id, true);
        // the bytes, under their id: a large upload to a bucket takes a
        // while, and other files are added meanwhile
        match st {
            Store::Local(root) => {
                fs::create_dir_all(root.join(DIR)).map_err(|e| OpError::io(e.to_string(), &e))?;
                fs::rename(&r.tmp, root.join(&bytes_at)).map_err(|e| OpError::io(e.to_string(), &e))?;
            }
            Store::Remote(_, client) => client.put(&st.location_of(&bytes_at)?, &Body::File { path: &r.tmp, bytes: r.stored, sha256: &r.stored_sha256 })?,
        }
        let recorded = self.record_version(st, path, &id, r, expect);
        match (&recorded, st) {
            // no .json: the bytes would be kept, unlisted, for ever
            (Err(_), Store::Local(root)) => {
                let _ = fs::remove_file(root.join(&bytes_at));
            }
            (Err(_), Store::Remote(_, client)) => {
                let _ = st.location_of(&bytes_at).and_then(|l| client.delete(&l));
            }
            // unpacked when it is first opened
            (Ok(_), _) => {}
        }
        recorded
    }

    /// Write the `.json` of the file `id`, whose bytes are stored, as the next version of `path`.
    fn record_version(&self, st: Store, path: &str, id: &str, r: &Received, expect: Expect) -> OpResult<FileRecord> {
        let _adding = self.adding.lock().unwrap_or_else(|e| e.into_inner());
        // another server may have added the version that must not be there
        self.refresh(st, matches!(expect, Expect::Latest(_)))?;
        let versions = self.versions(path);
        match expect {
            Expect::New if !versions.is_empty() => return Err(OpError::new(ErrorCode::Exists, format!("{path} exists (written by another request just now)"))),
            Expect::Latest(id) if versions.last().map(|m| m.id.as_str()) != id => {
                return Err(OpError::new(ErrorCode::Conflict, format!("{path} got a new version while it was edited; nothing was saved, send the edit again")));
            }
            _ => {}
        }
        let version = versions.last().map_or(1, |m| m.version + 1);
        let record = FileRecord { id: id.to_string(), path: path.to_string(), version, bytes: r.bytes, sha256: r.sha256.clone(), created: crate::remote::utc_now(), stored: Some(r.stored) };
        RECORDS.write(st, id, &record.to_json(), IfExists::Replace)?;
        self.lock().by_id.insert(id.to_string(), record.clone());
        Ok(record)
    }

    /// Delete a file: its `.json` first (then it is gone), then its bytes.
    pub fn delete(&self, st: Store, m: &FileRecord) -> OpResult<()> {
        match st {
            Store::Local(root) => {
                RECORDS.remove(st, &m.id).map_err(crate::workspace::explain_write_error)?;
                remove(&root.join(m.stored_path()))?;
            }
            Store::Remote(_, client) => {
                RECORDS.remove(st, &m.id)?;
                client.delete(&st.location_of(&m.stored_path())?)?;
            }
        }
        if let Ok(dir) = self.unpacked_dir(st) {
            let _ = fs::remove_file(dir.join(format!("{}.ifc", m.id)));
        }
        self.lock().by_id.remove(&m.id);
        Ok(())
    }

    /// The stored bytes of `m`, to send: compressed when it is stored so and
    /// `gzip` (the client accepts it), else the IFC file. Says which.
    pub fn content(&self, st: Store, m: &FileRecord, gzip: bool) -> OpResult<(Sent, bool)> {
        if gzip && m.stored.is_some() {
            let r: Box<dyn Read + Send> = match st {
                Store::Local(root) => Box::new(fs::File::open(root.join(m.stored_path())).map_err(|e| OpError::io(format!("{}: {e}", m.path), &e))?),
                Store::Remote(_, client) => client.open(&st.location_of(&m.stored_path())?)?,
            };
            return Ok((Sent::Packed(r), true));
        }
        let path = self.unpacked_file(st, m)?;
        Ok((Sent::Plain(fs::File::open(&path).map_err(|e| OpError::io(format!("{}: {e}", m.path), &e))?), false))
    }

    /// A local file with the IFC file `m`, to open (map): a plain file of a
    /// local store itself, else a copy in the cache folder, fetched and
    /// unpacked when missing (and checked against its `sha256`).
    pub fn unpacked_file(&self, st: Store, m: &FileRecord) -> OpResult<PathBuf> {
        if let (Store::Local(root), None) = (st, m.stored) {
            return Ok(root.join(m.stored_path()));
        }
        let path = self.unpacked_dir(st)?.join(format!("{}.ifc", m.id));
        if path.is_file() {
            // recently used: kept longest when the cache is trimmed
            let _ = fs::File::options().append(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
            return Ok(path);
        }
        // on the filesystem of `path`: a cache folder may be another disk or volume than the store
        let tmp = self.unpack_temp(st)?;
        if let Err(e) = unpack(st, m, &tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        self.trim_cache(st, &path);
        Ok(path)
    }

    /// A temporary file next to the unpacked copies, so it can be renamed to
    /// one: in the cache folder when there is one (`--cache-dir` for a local
    /// folder too, often another volume: a rename across them fails).
    fn unpack_temp(&self, st: Store) -> OpResult<PathBuf> {
        if self.cache.is_none() {
            return self.temp(st);
        }
        let dir = self.cache_dir()?.join("tmp");
        fs::create_dir_all(&dir).map_err(|e| OpError::io(e.to_string(), &e))?;
        Ok(dir.join(format!("{}.ifc", new_id())))
    }

    /// Where files are unpacked to be opened: the cache folder, or, for a
    /// local store without one, a folder of the store.
    fn unpacked_dir(&self, st: Store) -> OpResult<PathBuf> {
        match (st, &self.cache) {
            (Store::Local(root), None) => {
                let dir = root.join(UNPACKED);
                fs::create_dir_all(&dir).map_err(|e| OpError::io(e.to_string(), &e))?;
                Ok(dir)
            }
            _ => self.cache_dir(),
        }
    }

    /// Delete what earlier runs left behind: temporary files of uploads that
    /// did not finish, older than an hour (another server, or another
    /// environment, may share the folder or the cache and be writing the others).
    pub fn clean(&self, st: Store) {
        let mut dirs = Vec::new();
        if let Store::Local(root) = st {
            dirs.push(root.join(TMP));
        }
        if let (Some(_), Ok(d)) = (&self.cache, self.cache_dir()) {
            dirs.push(d.join("tmp"));
        }
        for dir in &dirs {
            remove_stale(dir);
        }
    }

    /// `e` without the path of the cache folder, for clients.
    pub fn hide_cache(&self, mut e: OpError) -> OpError {
        let Some(dir) = self.cache.as_ref().filter(|d| d.is_absolute()) else { return e };
        let dir = dir.to_string_lossy();
        let dir = dir.trim_end_matches(['/', '\\']);
        for shown in [format!(r"\\?\{dir}"), dir.to_string()] {
            for separator in ["\\", "/"] {
                e.message = e.message.replace(&format!("{shown}{separator}"), "");
            }
            e.message = e.message.replace(&shown, "the server's cache folder");
        }
        e
    }

    fn cache_dir(&self) -> OpResult<PathBuf> {
        let dir = self.cache.clone().ok_or_else(|| OpError::new(ErrorCode::Internal, "no cache folder for files in object storage"))?;
        fs::create_dir_all(&dir).map_err(|e| OpError::io(format!("{}: {e}", dir.display()), &e))?;
        Ok(dir)
    }

    /// Delete what is over `cache_max` bytes, or what the disk needs back, the
    /// least recently used first (a file still open on Windows stays, and is
    /// tried again next time). `added`, the newest, always stays.
    fn trim_cache(&self, st: Store, added: &Path) {
        let Ok(dir) = self.unpacked_dir(st) else { return };
        let size = fs::metadata(added).map(|m| m.len()).unwrap_or(0);
        let most = if self.cache_max == 0 { u64::MAX } else { self.cache_max };
        ifcnext::cache::Cache::at(dir, Some(most)).make_room(size, added);
    }
}

/// Write an upload, checked and hashed, compressed to `tmp` (see [`Files::receive`]).
fn pack_upload(body: &mut dyn Read, tmp: &Path, max: u64, expected: Option<u64>) -> OpResult<Received> {
    let io = |e: std::io::Error| OpError::io(e.to_string(), &e);
    let sent = Cell::new(0u64);
    let mut wire = std::io::BufReader::with_capacity(BUFFER, Counted { inner: body, n: &sent });
    let packed = wire.fill_buf().map_err(|e| OpError::new(ErrorCode::BadRequest, format!("upload interrupted ({e}); nothing was stored")))?.starts_with(&GZIP_MAGIC);
    let mut src: Box<dyn Read + '_> = if packed { Box::new(flate2::read::MultiGzDecoder::new(wire)) } else { Box::new(wire) };
    let file = fs::File::create(tmp).map_err(io)?;
    let mut packer = flate2::write::GzEncoder::new(Hashed { inner: std::io::BufWriter::with_capacity(BUFFER, file), hash: Sha256::new(), n: 0 }, flate2::Compression::new(LEVEL));
    let mut buf = vec![0u8; BUFFER];
    let (mut bytes, mut hash, mut ends) = (0u64, Sha256::new(), Ends::default());
    loop {
        let k = src.read(&mut buf).map_err(|e| {
            let what = if packed { "upload interrupted or not gzip" } else { "upload interrupted" };
            OpError::new(ErrorCode::BadRequest, format!("{what} ({e}); nothing was stored"))
        })?;
        if k == 0 {
            break;
        }
        bytes += k as u64;
        if max > 0 && (bytes > max || sent.get() > max) {
            return Err(OpError::new(ErrorCode::TooLarge, format!("upload larger than {max} bytes{}", if packed { " once unpacked" } else { "" })));
        }
        ends.add(&buf[..k])?;
        hash.update(&buf[..k]);
        packer.write_all(&buf[..k]).map_err(io)?;
    }
    drop(src);
    ends.check(sent.get(), expected)?;
    let mut w = packer.finish().map_err(io)?;
    w.flush().map_err(io)?;
    Ok(Received { tmp: tmp.to_path_buf(), bytes, sha256: hex::encode(&hash.finalize()), stored: w.n, stored_sha256: hex::encode(&w.hash.finalize()) })
}

/// The first and last bytes of an upload, which tell a whole IFC file.
#[derive(Default)]
struct Ends {
    head: Vec<u8>,
    tail: Vec<u8>,
}

impl Ends {
    /// The next bytes: refused as soon as the upload does not start like an IFC file.
    fn add(&mut self, bytes: &[u8]) -> OpResult<()> {
        if self.head.len() < HEAD {
            self.head.extend_from_slice(&bytes[..bytes.len().min(HEAD)]);
            if self.head.len() >= HEAD && !is_step(&self.head) {
                return Err(not_ifc());
            }
        }
        self.tail.extend_from_slice(bytes);
        if self.tail.len() > TAIL {
            self.tail.drain(..self.tail.len() - TAIL);
        }
        Ok(())
    }

    /// Whether the upload is whole: an IFC file, of the `expected` bytes as
    /// sent (it sent `sent`), or without a length, ending like one.
    fn check(&self, sent: u64, expected: Option<u64>) -> OpResult<()> {
        if !is_step(&self.head) {
            return Err(not_ifc());
        }
        match expected {
            Some(len) if sent != len => Err(OpError::new(ErrorCode::BadRequest, format!("upload incomplete: received {sent} of {len} bytes; nothing was stored"))),
            None if !ends_like_step(&self.tail) => {
                Err(OpError::new(ErrorCode::BadRequest, "upload incomplete: without a Content-Length (chunked) the body must end with END-ISO-10303-21; nothing was stored"))
            }
            _ => Ok(()),
        }
    }
}

/// Fetch and unpack the bytes of `m` into `tmp`, check them, and rename it to `path`.
fn unpack(st: Store, m: &FileRecord, tmp: &Path, path: &Path) -> OpResult<()> {
    let io = |e: std::io::Error| OpError::new(ErrorCode::Io, format!("{}: {e}", m.path));
    let raw: Box<dyn Read> = match st {
        Store::Local(root) => Box::new(fs::File::open(root.join(m.stored_path())).map_err(io)?),
        Store::Remote(_, client) => client.open(&st.location_of(&m.stored_path())?)?,
    };
    let mut body: Box<dyn Read> = if m.stored.is_some() { Box::new(flate2::read::MultiGzDecoder::new(std::io::BufReader::with_capacity(BUFFER, raw))) } else { raw };
    let mut f = Hashed { inner: std::io::BufWriter::with_capacity(BUFFER, fs::File::create(tmp).map_err(io)?), hash: Sha256::new(), n: 0 };
    std::io::copy(&mut body, &mut f).map_err(io)?;
    f.flush().map_err(io)?;
    drop(f.inner);
    if f.n != m.bytes || hex::encode(&f.hash.finalize()) != m.sha256 {
        return Err(OpError::new(ErrorCode::Io, format!("{}: the stored bytes do not match its sha256 (damaged in the store?)", m.path)));
    }
    match fs::rename(tmp, path) {
        // another request fetched it first (on Windows its copy may be open)
        Err(_) if path.is_file() => {
            let _ = fs::remove_file(tmp);
            Ok(())
        }
        r => r.map_err(|e| OpError::io(e.to_string(), &e)),
    }
}

/// The record `v` of the file `id`; `None` when there is none, or it is not one this server reads.
fn file_record(id: &str, v: Option<Json>) -> Option<FileRecord> {
    v.as_ref().and_then(FileRecord::from_json).filter(|m| m.id == id)
}

/// Delete the files of `dir` older than [`STALE_TMP`].
pub(crate) fn remove_stale(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= STALE_TMP);
        if old {
            let _ = fs::remove_file(e.path());
        }
    }
}

fn remove(p: &Path) -> OpResult<()> {
    match fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(crate::workspace::explain_write_error(OpError::io(e.to_string(), &e))),
        _ => Ok(()),
    }
}

/// How paths are compared: without case, `\` read as `/`.
fn path_key(p: &str) -> String {
    p.replace('\\', "/").to_lowercase()
}

/// Whether `a` and `b` name one model.
pub fn same_path(a: &str, b: &str) -> bool {
    path_key(a) == path_key(b)
}

/// Whether `s` is a file id: a UUID, written in lower case.
pub fn is_id(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) })
}

/// A new UUIDv7: 48 bits of milliseconds since 1970, then random bits.
pub fn new_id() -> String {
    let mut b = [0u8; 16];
    b[6..].copy_from_slice(&crate::secrets::random_bytes::<10>());
    let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    b[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    b[6] = 0x70 | (b[6] & 0x0f);
    b[8] = 0x80 | (b[8] & 0x3f);
    let h = hex::encode(&b);
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// Whether `head` (the first bytes of a body) starts like a STEP file: an
/// optional UTF-8 byte order mark and white space, then `ISO-10303-21;`.
fn is_step(head: &[u8]) -> bool {
    let h = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head).trim_ascii_start();
    // the keywords of STEP are read in capitals or not
    let sig = b"ISO-10303-21";
    h.get(..sig.len()).is_some_and(|w| w.eq_ignore_ascii_case(sig)) && h[sig.len()..].trim_ascii_start().starts_with(b";")
}

/// Whether `tail` (the last bytes of a body) ends with `END-ISO-10303-21;`.
fn ends_like_step(tail: &[u8]) -> bool {
    let end = b"END-ISO-10303-21";
    let Some(t) = tail.trim_ascii_end().strip_suffix(b";").map(<[u8]>::trim_ascii_end) else { return false };
    t.len().checked_sub(end.len()).is_some_and(|at| t[at..].eq_ignore_ascii_case(end))
}

fn not_ifc() -> OpError {
    OpError::new(ErrorCode::BadRequest, "not an IFC file: the body must start with ISO-10303-21; (a STEP file); nothing was stored")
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
        assert!(is_step(b"iso-10303-21;\nheader;") && is_step(b"ISO-10303-21 ;"));
        assert!(!is_step(b"ISO-10303-210;"));
        assert!(ends_like_step(b"ENDSEC;\nEND-ISO-10303-21;\n") && ends_like_step(b"endsec;\nend-iso-10303-21 ;"));
        assert!(!ends_like_step(b"ENDSEC;\nEND-ISO-10303-21") && !ends_like_step(b"ISO-10303-21;") && !ends_like_step(b""));
    }

    /// A bucket that answers a record with an error is not a bucket without it:
    /// the file was missing from the list, and an upload to its path became
    /// version 1, hidden behind the older file later.
    #[test]
    fn a_record_the_bucket_does_not_give_is_an_error() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        use std::sync::Arc;
        let ids = ["01a2a915-9a2d-71d0-93d4-9d89f95b61eb", "01a2a915-9a3b-7365-9a1f-1c823d9a2cf6", "01a2a915-9a4a-72d1-b05d-f2cece9c33ba"];
        let (down, reads) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicUsize::new(0)));
        let (is_down, count) = (down.clone(), reads.clone());
        let vars = crate::remote::test_bucket(move |method, url| {
            let Some(i) = ids.iter().position(|id| url.contains(&format!("{id}.json"))) else {
                return if method == "GET" { (200, crate::remote::test_listing(&ids.map(|id| format!("p/{DIR}/{id}.json")))) } else { (200, String::new()) };
            };
            count.fetch_add(1, SeqCst);
            if i == 1 && is_down.load(SeqCst) {
                count.fetch_sub(1, SeqCst);
                return (503, "<Error><Code>SlowDown</Code><Message>Please reduce your request rate.</Message></Error>".into());
            }
            let record = FileRecord { id: ids[i].into(), path: "hall/a.ifc".into(), version: i as u64 + 1, bytes: 1, sha256: String::new(), created: String::new(), stored: Some(1) };
            (200, record.to_json().to_string())
        });
        let base = Location::parse("s3://bkt/p").unwrap();
        let client = Remote::from_vars(|k| vars.get(k).cloned()).unwrap();
        let st = Store::Remote(&base, &client);
        let files = Files::new(None, 0);
        for _ in 0..2 {
            let e = files.latest(st).unwrap_err();
            assert!(e.message.contains("SlowDown"), "{}", e.message);
        }
        assert!(files.find(st, "hall/a.ifc").is_err());
        down.store(false, SeqCst);
        assert_eq!(files.find(st, "hall/a.ifc").unwrap().unwrap().version, 3);
        // the records read before are not read again
        assert_eq!(reads.load(SeqCst), 3);
    }

    /// `only_new` is decided when the version is given, so of two requests
    /// that both found the path free, one is refused; it leaves no bytes behind.
    #[test]
    fn only_new_is_checked_when_the_version_is_given() {
        let root = std::env::temp_dir().join(format!("ifcnext_files_new_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let st = Store::Local(&root);
        let files = Files::new(None, 0);
        let a = files.receive(st, &mut &IFC[..], 0, None).unwrap();
        let b = files.receive(st, &mut &IFC[..], 0, None).unwrap();
        files.add(st, "x.ifc", a, Expect::New).unwrap();
        assert_eq!(files.add(st, "X.ifc", b, Expect::New).unwrap_err().code, "exists");
        assert_eq!(fs::read_dir(root.join(DIR)).unwrap().count(), 2, "one .ifc and its .json");
        assert_eq!(fs::read_dir(root.join(TMP)).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&root);
    }

    /// A version made from another one is refused when that is no longer the
    /// latest, also when another server sharing the store added the newer one.
    #[test]
    fn an_edit_of_an_older_version_is_a_conflict() {
        let root = std::env::temp_dir().join(format!("ifcnext_files_latest_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let st = Store::Local(&root);
        let (files, other) = (Files::new(None, 0), Files::new(None, 0));
        let new = |f: &Files, expect: Expect| f.add(st, "x.ifc", f.receive(st, &mut &IFC[..], 0, None).unwrap(), expect);
        let v1 = new(&files, Expect::Latest(None)).unwrap();
        assert_eq!(new(&files, Expect::Latest(None)).unwrap_err().code, "conflict");
        let v2 = new(&files, Expect::Latest(Some(&v1.id))).unwrap();
        let v3 = new(&other, Expect::Any).unwrap();
        assert_eq!((v2.version, v3.version), (2, 3));
        assert_eq!(new(&files, Expect::Latest(Some(&v2.id))).unwrap_err().code, "conflict");
        assert_eq!(new(&files, Expect::Latest(Some(&v3.id))).unwrap().version, 4);
        assert_eq!(fs::read_dir(root.join(DIR)).unwrap().count(), 8, "four .ifc and their .json");
        let _ = fs::remove_dir_all(&root);
    }

    /// An unknown id reads the listing again (another server may have just
    /// added it), but not on every request: made-up ids would list the store
    /// each time.
    #[test]
    fn unknown_ids_read_the_listing_at_most_now_and_then() {
        let root = std::env::temp_dir().join(format!("ifcnext_files_miss_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let st = Store::Local(&root);
        let (here, other) = (Files::new(None, 0), Files::new(None, 0));
        assert!(here.find(st, &new_id()).unwrap().is_none());
        // another server adds a file: found by id once the wait is over
        let r = other.receive(st, &mut &IFC[..], 0, None).unwrap();
        let m = other.add(st, "a.ifc", r, Expect::Any).unwrap();
        assert!(here.find(st, &m.id).unwrap().is_none(), "listed again too soon");
        std::thread::sleep(wait_between_misses(st) + Duration::from_millis(50));
        assert_eq!(here.find(st, &m.id).unwrap().map(|f| f.id), Some(m.id));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn versions_by_path_and_id() {
        let root = std::env::temp_dir().join(format!("ifcnext_files_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let st = Store::Local(&root);
        let files = Files::new(None, 0);
        let r = files.receive(st, &mut &IFC[..], 0, Some(IFC.len() as u64)).unwrap();
        let v1 = files.add(st, "P/A/ARC.ifc", r, Expect::Any).unwrap();
        let r = files.receive(st, &mut &IFC[..], 0, None).unwrap();
        let v2 = files.add(st, "p/a/arc.IFC", r, Expect::Any).unwrap();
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
                        if sha != hex::encode(&Sha256::digest(&body)) {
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

    fn gunzip(b: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        flate2::read::MultiGzDecoder::new(b).read_to_end(&mut out).unwrap();
        out
    }

    fn pack(b: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(b).unwrap();
        gz.finish().unwrap()
    }

    /// Files are stored compressed, sent plain or as gzip; they are unpacked
    /// to be opened, checked against their hash, and sent packed to clients
    /// that take it. Files of an older server (plain `.ifc`) still read.
    /// A compressed file added to `st`.
    fn packed_ok(files: &Files, st: Store, body: &[u8]) -> FileRecord {
        files.add(st, "c.ifc", files.receive(st, &mut &body[..], 0, None).unwrap(), Expect::Any).unwrap()
    }

    #[test]
    fn files_are_stored_compressed() {
        let root = std::env::temp_dir().join(format!("ifcnext_files_gz_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let st = Store::Local(&root);
        let files = Files::new(None, 0);
        let big: Vec<u8> = [&IFC[..41], &b"#1=IFCWALL('x',$,$,$,$,$,$,$,$);\n".repeat(2000), &IFC[41..]].concat();
        let plain = files.add(st, "a.ifc", files.receive(st, &mut &big[..], 0, None).unwrap(), Expect::Any).unwrap();
        let sent_packed = pack(&big);
        let r = files.receive(st, &mut &sent_packed[..], 0, Some(sent_packed.len() as u64)).unwrap();
        let packed = files.add(st, "b.ifc", r, Expect::Any).unwrap();
        for m in [&plain, &packed] {
            assert_eq!((m.bytes, m.sha256.as_str()), (big.len() as u64, plain.sha256.as_str()), "the IFC file's size and hash");
            assert!(m.stored.unwrap() * 10 < m.bytes, "compressed: {:?} of {}", m.stored, m.bytes);
            assert_eq!(gunzip(&fs::read(root.join(m.stored_path())).unwrap()), big);
            let local = files.unpacked_file(st, m).unwrap();
            assert!(local.starts_with(root.join(UNPACKED)), "{}", local.display());
            assert_eq!(fs::read(&local).unwrap(), big);
            let (mut r, gz) = files.content(st, m, true).unwrap();
            let mut b = Vec::new();
            r.read_to_end(&mut b).unwrap();
            assert!(gz && gunzip(&b) == big);
            let (mut r, gz) = files.content(st, m, false).unwrap();
            b.clear();
            r.read_to_end(&mut b).unwrap();
            assert!(!gz && b == big);
        }
        // a gzip body is limited once unpacked too, and must be gzip throughout
        assert_eq!(files.receive(st, &mut &sent_packed[..], 1000, None).unwrap_err().code, "too_large");
        let cut = &sent_packed[..sent_packed.len() / 2];
        assert_eq!(files.receive(st, &mut &cut[..], 0, None).unwrap_err().code, "bad_request");
        // damaged in the store: found when unpacked, not opened
        fs::remove_file(files.unpacked_file(st, &packed).unwrap()).unwrap();
        fs::write(root.join(packed.stored_path()), pack(b"ISO-10303-21;\nsomething else\nEND-ISO-10303-21;\n")).unwrap();
        assert!(files.unpacked_file(st, &packed).unwrap_err().message.contains("sha256"));
        // a file of an older server: `<id>.ifc`, no encoding
        let id = new_id();
        fs::write(root.join(DIR).join(format!("{id}.ifc")), IFC).unwrap();
        let old = json!({"id": id, "path": "old.ifc", "version": 1, "bytes": IFC.len(), "sha256": hex::encode(&Sha256::digest(IFC)), "created": "2026-01-01T00:00:00Z"});
        fs::write(root.join(DIR).join(format!("{id}.json")), old.to_string()).unwrap();
        files.refresh(st, true).unwrap();
        let m = files.find(st, "old.ifc").unwrap().unwrap();
        assert_eq!((m.stored, files.unpacked_file(st, &m).unwrap()), (None, root.join(DIR).join(format!("{id}.ifc"))));
        assert!(!files.content(st, &m, true).unwrap().1, "sent as it is stored");
        files.delete(st, &plain).unwrap();
        assert!(!root.join(plain.stored_path()).exists() && !root.join(UNPACKED).join(format!("{}.ifc", plain.id)).exists());
        // with a cache folder (Docker: /cache, another volume than /data), unpacked there
        // through a temporary file there: a rename from the store's folder would fail
        let cache = root.join("cache");
        let cached = Files::new(Some(cache.clone()), 0);
        let local = cached.unpacked_file(st, &packed_ok(&cached, st, &big)).unwrap();
        assert!(local.starts_with(&cache) && fs::read(&local).unwrap() == big, "{}", local.display());
        assert!(cached.unpack_temp(st).unwrap().starts_with(cache.join("tmp")));
        let _ = fs::remove_dir_all(&root);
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
        let v1 = files.add(st, "A/ARC.ifc", r, Expect::Any).unwrap();
        let r = files.receive(st, &mut &IFC[..], 0, None).unwrap();
        let v2 = files.add(st, "A/ARC.ifc", r, Expect::Any).unwrap();
        {
            let objects = objects.lock().unwrap();
            assert_eq!(objects.len(), 4, "two .ifc.gz, two .json: {:?}", objects.keys().collect::<Vec<_>>());
            assert_eq!(gunzip(&objects[&format!("bkt/team/{DIR}/{}.ifc.gz", v1.id)]), IFC);
            let meta: Json = serde_json::from_slice(&objects[&format!("bkt/team/{DIR}/{}.json", v2.id)]).unwrap();
            assert_eq!((meta["path"].as_str(), meta["version"].as_u64(), meta["encoding"].as_str()), (Some("A/ARC.ifc"), Some(2), Some("gzip")));
        }
        // another server fetches it, unpacked to its cache
        let other_cache = cache.with_extension("other");
        let other = Files::new(Some(other_cache.clone()), 0);
        let found = other.find(st, "a/arc.ifc").unwrap().unwrap();
        assert_eq!(found.id, v2.id);
        let local = other.unpacked_file(st, &found).unwrap();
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
        let names = ["01a27012-4cc8-71c9-8924-00000000000a.ifc", "01a27012-4cc8-71c9-8924-00000000000b.ifc", "01a27012-4cc8-71c9-8924-00000000000c.ifc"];
        for (i, name) in names.iter().enumerate() {
            let p = dir.join(name);
            fs::write(&p, [0u8; 100]).unwrap();
            let t = SystemTime::now() - Duration::from_secs(1000 - i as u64);
            fs::File::options().append(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        Files::new(Some(dir.clone()), 150).trim_cache(Store::Local(&dir), &dir.join(names[2]));
        let left: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, [names[2]], "the least recently used go first");
        let _ = fs::remove_dir_all(&dir);
    }
}
