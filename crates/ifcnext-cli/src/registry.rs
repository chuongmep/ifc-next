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

use crate::files::Store;
use crate::records::{trusted_for, wait_between_misses, IfExists, RecordFolder};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

pub struct Registry {
    records: RecordFolder,
    cache: Mutex<Cache>,
    /// Held while the store's records are read into memory, and while one is
    /// changed: else a reading that began before a change would undo it in
    /// memory (a revoked key worked again).
    changing: Mutex<()>,
}

#[derive(Default)]
struct Cache {
    items: BTreeMap<String, Json>,
    read: Option<Instant>,
    missed: Option<Instant>,
}

impl Registry {
    /// `dir`: below the store's root (`.ifcnext/projects`).
    pub fn new(dir: &'static str) -> Registry {
        Registry { records: RecordFolder { dir, is_id: is_record_id, private: true }, cache: Mutex::default(), changing: Mutex::default() }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_changes(&self) -> std::sync::MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(|e| e.into_inner())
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
        let again = {
            let mut c = self.lock();
            let due = c.missed.is_none_or(|t| t.elapsed() >= wait_between_misses(st));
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
        let fresh = || !force && self.lock().read.is_some_and(|t| t.elapsed() < trusted_for(st));
        if fresh() {
            return Ok(());
        }
        let _changing = self.lock_changes();
        // another request may have read them meanwhile
        if fresh() {
            return Ok(());
        }
        let mut items = BTreeMap::new();
        for (id, record) in self.records.read_all(st, &self.records.ids(st)?) {
            if let Some(v) = record? {
                items.insert(id, v);
            }
        }
        let mut c = self.lock();
        c.items = items;
        c.read = Some(Instant::now());
        Ok(())
    }

    /// Write the record `id` (replacing it).
    pub fn put(&self, st: Store, id: &str, v: &Json) -> OpResult<()> {
        self.write(st, id, v, IfExists::Replace)
    }

    /// Write the new record `id`: `exists` when a folder has it already. A
    /// bucket has no such check that every store knows, and replaces it.
    pub fn put_new(&self, st: Store, id: &str, v: &Json) -> OpResult<()> {
        self.write(st, id, v, IfExists::Refuse)
    }

    fn write(&self, st: Store, id: &str, v: &Json, if_exists: IfExists) -> OpResult<()> {
        if !is_record_id(id) {
            return Err(OpError::new(ErrorCode::Internal, format!("bad record id {id:?}")));
        }
        let _changing = self.lock_changes();
        self.records.write(st, id, v, if_exists)?;
        self.lock().items.insert(id.to_string(), v.clone());
        Ok(())
    }

    /// Delete the record `id`; whether there was one.
    pub fn remove(&self, st: Store, id: &str) -> OpResult<bool> {
        if !is_record_id(id) || self.get(st, id)?.is_none() {
            return Ok(false);
        }
        let _changing = self.lock_changes();
        self.records.remove(st, id)?;
        self.lock().items.remove(id);
        Ok(true)
    }
}

/// An id a record may have: a project id or a key id (lower case letters,
/// digits, `-` and `_`, starting with a letter or digit, at most 64).
pub fn is_record_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().enumerate().all(|(i, b)| b.is_ascii_lowercase() || b.is_ascii_digit() || (i > 0 && matches!(b, b'-' | b'_')))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::time::Duration;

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

    /// A record removed while the store is being read does not come back (a
    /// revoked key worked again until the next reading).
    #[test]
    fn a_record_removed_during_a_refresh_stays_removed() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        use std::sync::Arc;
        #[derive(Default)]
        struct State {
            slow: AtomicBool,
            reading: AtomicBool,
            deleted: AtomicBool,
        }
        let state = Arc::new(State::default());
        let bucket = state.clone();
        let vars = crate::remote::test_bucket(move |method, url| match (method, url.contains("list-type")) {
            ("DELETE", _) => {
                bucket.deleted.store(true, SeqCst);
                (204, String::new())
            }
            (_, true) if bucket.deleted.load(SeqCst) => (200, crate::remote::test_listing(&[])),
            (_, true) => (200, crate::remote::test_listing(&["p/.ifcnext/keys/k.json".into()])),
            _ => {
                // a slow read: time for the record to be deleted meanwhile
                if bucket.slow.load(SeqCst) {
                    bucket.reading.store(true, SeqCst);
                    let start = Instant::now();
                    while !bucket.deleted.load(SeqCst) && start.elapsed() < Duration::from_millis(500) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                (200, "{}".into())
            }
        });
        let base = crate::remote::Location::parse("s3://bkt/p").unwrap();
        let client = crate::remote::Remote::from_vars(|k| vars.get(k).cloned()).unwrap();
        let st = Store::Remote(&base, &client);
        let keys = Registry::new(".ifcnext/keys");
        assert!(keys.get(st, "k").unwrap().is_some());
        state.slow.store(true, SeqCst);
        std::thread::scope(|s| {
            let refresh = s.spawn(|| keys.refresh(st, true).unwrap());
            while !state.reading.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(keys.remove(st, "k").unwrap());
            refresh.join().unwrap();
        });
        assert!(keys.get(st, "k").unwrap().is_none());
    }
}
