//! JSON records in the store, one small file each, below the server's own
//! folder: what a stored model is ([`crate::files`]), the projects, the API
//! keys and the signing secret ([`crate::registry`]). Here a record is read,
//! listed, written and deleted; the copies kept in memory are the callers'.

use crate::files::{new_id, Store, TMP};
use crate::remote::Body;
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::Value as Json;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// Largest record read.
const MAX_RECORD: u64 = 1 << 20;

/// Records of a bucket read at the same time: each is a request that mostly
/// waits, so thousands of them read in turn would hold up the server's start.
pub const READS_AT_ONCE: usize = 32;

/// How long the records read from `st` are trusted before they are read
/// again: another server of the store may have added or deleted some.
pub fn trusted_for(st: Store) -> Duration {
    match st {
        Store::Local(_) => Duration::from_secs(2),
        Store::Remote(..) => Duration::from_secs(30),
    }
}

/// An id that is not known makes the records be read again (another server
/// may have just added it), at most this often: else every request with a
/// made-up id or key would list the whole store (a bucket: many requests).
pub fn wait_between_misses(st: Store) -> Duration {
    match st {
        Store::Local(_) => Duration::from_millis(500),
        Store::Remote(..) => Duration::from_secs(5),
    }
}

/// What to do when the record to write exists.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IfExists {
    Replace,
    /// `exists`, in a folder. A bucket has no such check that every store
    /// knows: the record is replaced there.
    Refuse,
}

/// The records `<dir>/<id>.json` of a store.
pub struct RecordFolder {
    /// Below the store's root: `.ifcnext/projects`.
    pub dir: &'static str,
    /// Which names are ids: other files of the folder are not records.
    pub is_id: fn(&str) -> bool,
    /// Only the server's user may read them (0600 on Unix): the records hold
    /// the store's secret, which signs access tokens and download links.
    pub private: bool,
}

impl RecordFolder {
    fn path_of(&self, id: &str) -> String {
        format!("{}/{id}.json", self.dir)
    }

    /// The ids of the records in `st`.
    pub fn ids(&self, st: Store) -> OpResult<Vec<String>> {
        let names: Vec<String> = match st {
            Store::Local(root) => match fs::read_dir(root.join(self.dir)) {
                Ok(rd) => rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(io_error(e)),
            },
            // every one: a listing cut short would hide the newest files (their ids sort by time)
            Store::Remote(_, client) => client.list_all(&st.location_of(self.dir)?)?.into_iter().map(|l| l.rel).collect(),
        };
        Ok(names.iter().filter_map(|n| n.strip_suffix(".json")).filter(|id| (self.is_id)(id)).map(str::to_string).collect())
    }

    /// The record `id`; `None` when there is none (it may have been deleted
    /// since it was listed), or when it is not JSON (written by hand, cut short).
    pub fn read(&self, st: Store, id: &str) -> OpResult<Option<Json>> {
        let rel = self.path_of(id);
        let mut bytes = Vec::new();
        match st {
            Store::Local(root) => match fs::File::open(root.join(&rel)) {
                Ok(f) => f.take(MAX_RECORD).read_to_end(&mut bytes).map_err(io_error)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(io_error(e)),
            },
            Store::Remote(_, client) => match client.open(&st.location_of(&rel)?) {
                Ok(r) => r.take(MAX_RECORD).read_to_end(&mut bytes).map_err(|e| OpError::new(ErrorCode::Io, e.to_string()))?,
                Err(e) if e.code == ErrorCode::NotFound => return Ok(None),
                Err(e) => return Err(e),
            },
        };
        Ok(serde_json::from_slice(&bytes).ok())
    }

    /// The records `ids` (see [`RecordFolder::read`]), in any order. In a bucket
    /// several are read at once, and none more after the first error: the
    /// bucket does not answer, and the caller gives up.
    pub fn read_all(&self, st: Store, ids: &[String]) -> Vec<(String, OpResult<Option<Json>>)> {
        if matches!(st, Store::Local(_)) {
            return ids.iter().map(|id| (id.clone(), self.read(st, id))).collect();
        }
        let (next, failed) = (AtomicUsize::new(0), AtomicBool::new(false));
        let read_some = || {
            let mut out = Vec::new();
            while !failed.load(Ordering::Relaxed) {
                let Some(id) = ids.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                let record = self.read(st, id);
                if record.is_err() {
                    failed.store(true, Ordering::Relaxed);
                }
                out.push((id.clone(), record));
            }
            out
        };
        std::thread::scope(|s| {
            let readers: Vec<_> = (0..READS_AT_ONCE.min(ids.len())).map(|_| s.spawn(read_some)).collect();
            readers.into_iter().flat_map(|r| r.join().expect("reading a record does not panic")).collect()
        })
    }

    /// Write the record `id`: in a folder, under another name first, so it is never seen half written.
    pub fn write(&self, st: Store, id: &str, v: &Json, if_exists: IfExists) -> OpResult<()> {
        let rel = self.path_of(id);
        let json = serde_json::to_vec_pretty(v).map_err(|e| OpError::new(ErrorCode::Internal, e.to_string()))?;
        let root = match st {
            Store::Local(root) => root,
            Store::Remote(_, client) => return client.put(&st.location_of(&rel)?, &Body::Bytes(&json)),
        };
        fs::create_dir_all(root.join(self.dir)).map_err(io_error)?;
        fs::create_dir_all(root.join(TMP)).map_err(io_error)?;
        let tmp = root.join(TMP).join(format!("{}.json", new_id()));
        let to = root.join(&rel);
        let written = self.write_file(&tmp, &json).and_then(|()| match if_exists {
            IfExists::Replace => fs::rename(&tmp, &to),
            IfExists::Refuse => ifcnext_write::atomic::commit_new(&tmp, &to),
        });
        written.map_err(|e| {
            let _ = fs::remove_file(&tmp);
            if if_exists == IfExists::Refuse && e.kind() == std::io::ErrorKind::AlreadyExists {
                return OpError::new(ErrorCode::Exists, format!("{id} exists"));
            }
            io_error(e)
        })
    }

    /// Write a new file, readable as `private` says.
    fn write_file(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, if self.private { 0o600 } else { 0o666 });
        #[cfg(not(unix))]
        let _ = self.private; // Windows: the permissions of the folder
        options.open(path)?.write_all(bytes)
    }

    /// Delete the record `id`; one that is not there is no error.
    pub fn remove(&self, st: Store, id: &str) -> OpResult<()> {
        let rel = self.path_of(id);
        match st {
            Store::Local(root) => match fs::remove_file(root.join(&rel)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io_error(e)),
                _ => Ok(()),
            },
            Store::Remote(_, client) => client.delete(&st.location_of(&rel)?),
        }
    }
}

fn io_error(e: std::io::Error) -> OpError {
    OpError::io(e.to_string(), &e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A bucket's records are read side by side, and an error stops the rest.
    #[test]
    fn a_bucket_reads_many_records_at_once() {
        use crate::remote::{test_bucket, Location, Remote};
        use std::sync::{Arc, Condvar, Mutex};
        let ids: Vec<String> = (0..200).map(|i| format!("r{i}")).collect();
        // (requests now open, all requests): the first four are held until all four are there
        let seen = Arc::new((Mutex::new(0usize), Condvar::new()));
        let count = seen.clone();
        let vars = test_bucket(move |_, url| {
            let (n, more) = &*count;
            let mut n = n.lock().unwrap();
            *n += 1;
            more.notify_all();
            let (_n, late) = more.wait_timeout_while(n, Duration::from_secs(20), |n| *n < 4).unwrap();
            match url {
                _ if late.timed_out() => (404, String::new()),
                u if u.starts_with("/closed") => (403, String::new()),
                u if u.contains("r7.json") => (404, String::new()),
                u => (200, json!({"url": u}).to_string()),
            }
        });
        let client = Remote::from_vars(|k| vars.get(k).cloned()).unwrap();
        let records = RecordFolder { dir: ".ifcnext/projects", is_id: |_| true, private: false };

        let root = Location::parse("s3://bkt/p").unwrap();
        let read = records.read_all(Store::Remote(&root, &client), &ids);
        assert_eq!(read.len(), ids.len());
        for (id, record) in read {
            let url = record.unwrap().map(|r| r["url"].as_str().unwrap().to_string());
            assert_eq!(url.is_some(), id != "r7");
            assert!(url.is_none_or(|u| u.contains(&format!("/{id}.json"))));
        }

        *seen.0.lock().unwrap() = 0;
        let root = Location::parse("s3://closed/p").unwrap();
        let read = records.read_all(Store::Remote(&root, &client), &ids);
        assert!(read.iter().any(|(_, r)| r.is_err()) && read.len() <= READS_AT_ONCE);
    }

    #[test]
    fn records_are_written_read_and_removed() {
        let root = std::env::temp_dir().join(format!("ifcnext_records_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let st = Store::Local(&root);
        for private in [true, false] {
            let records = RecordFolder { dir: if private { ".ifcnext/private" } else { ".ifcnext/shared" }, is_id: |id| id != "other", private };
            assert!(records.ids(st).unwrap().is_empty(), "no folder yet");
            records.write(st, "a", &json!({"n": 1}), IfExists::Refuse).unwrap();
            assert_eq!(records.write(st, "a", &json!({"n": 2}), IfExists::Refuse).unwrap_err().code, ErrorCode::Exists);
            assert_eq!(records.read(st, "a").unwrap().unwrap()["n"], 1);
            records.write(st, "a", &json!({"n": 3}), IfExists::Replace).unwrap();
            assert_eq!(records.read(st, "a").unwrap().unwrap()["n"], 3);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(root.join(records.path_of("a"))).unwrap().permissions().mode();
                assert_eq!(mode & 0o777 == 0o600, private, "{mode:o}");
            }
            records.write(st, "other", &json!({}), IfExists::Replace).unwrap();
            fs::write(root.join(records.path_of("cut")), "{").unwrap();
            let mut ids = records.ids(st).unwrap();
            ids.sort();
            assert_eq!(ids, ["a", "cut"]);
            assert!(records.read(st, "cut").unwrap().is_none() && records.read(st, "none").unwrap().is_none());
            records.remove(st, "a").unwrap();
            records.remove(st, "a").unwrap();
            assert!(records.read(st, "a").unwrap().is_none());
        }
        assert_eq!(fs::read_dir(root.join(TMP)).unwrap().count(), 0, "no temporary file left");
        let _ = fs::remove_dir_all(&root);
    }
}
