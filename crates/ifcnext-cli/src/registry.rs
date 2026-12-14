//! Small records kept in the store, one JSON file each: the projects and the
//! API keys of a server (see [`crate::access`]).
//!
//! ```text
//! <store>/.ifcnext/projects/<id>.json
//! <store>/.ifcnext/keys/<id>.json
//! ```
//!
//! As with the files (see [`crate::files`]), the store alone is enough: no
//! database. Each server keeps the records in memory and reads them again
//! now and then (every 2 s from a folder, 30 s from a bucket), so a record
//! another server added or removed is seen within that time; one this server
//! changes is seen at once.

use crate::files::{Store, TMP};
use crate::remote::Body;
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const LOCAL_TTL: Duration = Duration::from_secs(2);
const REMOTE_TTL: Duration = Duration::from_secs(30);
/// An id not known yet makes the records be read again at most this often
/// (a made-up key must not make every request list the store).
const LOCAL_MISS: Duration = Duration::from_millis(500);
const REMOTE_MISS: Duration = Duration::from_secs(5);
/// Largest record read.
const MAX_RECORD: u64 = 1 << 20;

pub struct Registry {
    /// Below the store's root: `.ifcnext/projects`.
    dir: &'static str,
    cache: Mutex<Cache>,
}

#[derive(Default)]
struct Cache {
    items: BTreeMap<String, Json>,
    read: Option<Instant>,
    missed: Option<Instant>,
}

impl Registry {
    pub fn new(dir: &'static str) -> Registry {
        Registry { dir, cache: Mutex::default() }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every record, by id, read again when the copy in memory is old.
    pub fn all(&self, st: Store) -> OpResult<BTreeMap<String, Json>> {
        self.refresh(st, false)?;
        Ok(self.lock().items.clone())
    }

    /// The record `id`: when it is not known, the records are read again
    /// (at most now and then).
    pub fn get(&self, st: Store, id: &str) -> OpResult<Option<Json>> {
        self.refresh(st, false)?;
        if let Some(v) = self.lock().items.get(id) {
            return Ok(Some(v.clone()));
        }
        let wait = if matches!(st, Store::Local(_)) { LOCAL_MISS } else { REMOTE_MISS };
        let again = {
            let mut c = self.lock();
            let due = c.missed.is_none_or(|t| t.elapsed() >= wait);
            if due {
                c.missed = Some(Instant::now());
            }
            due
        };
        if again {
            self.refresh(st, true)?;
        }
        Ok(self.lock().items.get(id).cloned())
    }

    fn refresh(&self, st: Store, force: bool) -> OpResult<()> {
        let ttl = if matches!(st, Store::Local(_)) { LOCAL_TTL } else { REMOTE_TTL };
        if !force && self.lock().read.is_some_and(|t| t.elapsed() < ttl) {
            return Ok(());
        }
        let mut items = BTreeMap::new();
        for id in self.ids(st)? {
            if let Some(v) = self.read(st, &id)? {
                items.insert(id, v);
            }
        }
        let mut c = self.lock();
        c.items = items;
        c.read = Some(Instant::now());
        Ok(())
    }

    fn ids(&self, st: Store) -> OpResult<Vec<String>> {
        let names: Vec<String> = match st {
            Store::Local(root) => match fs::read_dir(root.join(self.dir)) {
                Ok(rd) => rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(OpError::io(e.to_string(), &e)),
            },
            Store::Remote(_, client) => client.list_all(&st.loc(self.dir)?)?.into_iter().map(|l| l.rel).collect(),
        };
        Ok(names.iter().filter_map(|n| n.strip_suffix(".json")).filter(|id| is_record_id(id)).map(str::to_string).collect())
    }

    fn read(&self, st: Store, id: &str) -> OpResult<Option<Json>> {
        let rel = format!("{}/{id}.json", self.dir);
        let mut bytes = Vec::new();
        match st {
            Store::Local(root) => match fs::File::open(root.join(&rel)) {
                Ok(f) => {
                    f.take(MAX_RECORD).read_to_end(&mut bytes).map_err(|e| OpError::io(e.to_string(), &e))?;
                }
                // removed since it was listed
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(OpError::io(e.to_string(), &e)),
            },
            Store::Remote(_, client) => match client.open(&st.loc(&rel)?) {
                Ok(r) => {
                    r.take(MAX_RECORD).read_to_end(&mut bytes).map_err(|e| OpError::new(ErrorCode::Io, e.to_string()))?;
                }
                Err(e) if e.code == ErrorCode::NotFound => return Ok(None),
                Err(e) => return Err(e),
            },
        }
        // a record that is not JSON (written by hand, cut short) is left out
        Ok(serde_json::from_slice(&bytes).ok())
    }

    /// Write the record `id` (replacing it).
    pub fn put(&self, st: Store, id: &str, v: &Json) -> OpResult<()> {
        if !is_record_id(id) {
            return Err(OpError::new(ErrorCode::Internal, format!("bad record id {id:?}")));
        }
        let rel = format!("{}/{id}.json", self.dir);
        let json = serde_json::to_vec_pretty(v).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
        match st {
            Store::Local(root) => {
                let io = |e: std::io::Error| OpError::io(e.to_string(), &e);
                fs::create_dir_all(root.join(self.dir)).map_err(io)?;
                fs::create_dir_all(root.join(TMP)).map_err(io)?;
                let tmp = root.join(TMP).join(format!("{}.json", crate::files::new_id()));
                write_private(&tmp, &json).and_then(|_| fs::rename(&tmp, root.join(&rel))).map_err(|e| {
                    let _ = fs::remove_file(&tmp);
                    io(e)
                })?;
            }
            Store::Remote(_, client) => client.put(&st.loc(&rel)?, &Body::Bytes(&json))?,
        }
        self.lock().items.insert(id.to_string(), v.clone());
        Ok(())
    }

    /// Delete the record `id`; whether there was one.
    pub fn remove(&self, st: Store, id: &str) -> OpResult<bool> {
        if !is_record_id(id) || self.get(st, id)?.is_none() {
            return Ok(false);
        }
        let rel = format!("{}/{id}.json", self.dir);
        match st {
            Store::Local(root) => match fs::remove_file(root.join(&rel)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(OpError::io(e.to_string(), &e)),
                _ => {}
            },
            Store::Remote(_, client) => client.delete(&st.loc(&rel)?)?,
        }
        self.lock().items.remove(id);
        Ok(true)
    }
}

/// An id a record may have: a project id or a key id (lower case letters,
/// digits, `-` and `_`, starting with a letter or digit, at most 64).
pub fn is_record_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().enumerate().all(|(i, b)| b.is_ascii_lowercase() || b.is_ascii_digit() || (i > 0 && matches!(b, b'-' | b'_')))
}

/// Write a new file only its owner can read (0600 on Unix): the records hold
/// the store's secret, which signs access tokens and download links.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn records_are_kept_in_the_store() {
        let root = std::env::temp_dir().join(format!("ifcnext_registry_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let st = Store::Local(&root);
        let a = Registry::new(".ifcnext/projects");
        a.put(st, "hospital", &json!({"id": "hospital", "name": "Hospital"})).unwrap();
        assert!(root.join(".ifcnext/projects/hospital.json").is_file());
        // another server sees it (an unknown id reads the store again)
        let b = Registry::new(".ifcnext/projects");
        assert_eq!(b.get(st, "hospital").unwrap().unwrap()["name"], "Hospital");
        assert_eq!(b.all(st).unwrap().len(), 1);
        assert!(a.remove(st, "hospital").unwrap());
        assert!(!a.remove(st, "hospital").unwrap());
        assert!(a.get(st, "hospital").unwrap().is_none());
        assert!(!is_record_id("Hospital") && !is_record_id("-a") && !is_record_id("a/b") && !is_record_id("") && is_record_id("block-a_2"));
        let _ = fs::remove_dir_all(&root);
    }
}
