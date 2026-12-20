//! The open models: cached, opened once, and closed to keep their memory under the limit.

use ifcnext_ops::{Object, OpResult};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

struct Cached {
    /// What changes when the file does: modified time and size, or ETag.
    stamp: String,
    /// The memory it takes, about (see [`super::load`]).
    weight: u64,
    used: Instant,
    /// When the stamp was last compared with the file's.
    checked: Instant,
    obj: Arc<dyn Object>,
}

pub(super) struct ModelCache {
    max_models: usize,
    models: Mutex<HashMap<PathBuf, Cached>>,
    /// A lock per model being opened: requests for a model that is not open
    /// yet wait for the first one to open it, instead of each reading it into
    /// memory (8 requests for one gzip model held 8 copies).
    opening: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    /// The memory the open models may take together, in bytes (`None`: no
    /// limit); the least recently used close to make room.
    memory: Option<u64>,
}

impl ModelCache {
    pub(super) fn new(max_models: usize) -> ModelCache {
        ModelCache { max_models: max_models.max(1), models: Mutex::default(), opening: Mutex::default(), memory: None }
    }

    /// See [`super::Workspace::with_memory`].
    pub(super) fn set_memory(&mut self, bytes: u64) {
        self.memory = Some(bytes).filter(|&b| b > 0);
    }

    /// The memory the open models may take, in bytes (`None`: no limit).
    pub(super) fn memory(&self) -> Option<u64> {
        self.memory
    }

    /// The memory the open models take now, about, in bytes.
    pub(super) fn memory_used(&self) -> u64 {
        self.lock().values().map(|c| c.weight).sum()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, Cached>> {
        self.models.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The model cached as `key`, when its stamp was compared with the file's
    /// less than `within` ago.
    pub(super) fn checked_within(&self, key: &Path, within: Duration) -> Option<Arc<dyn Object>> {
        let mut models = self.lock();
        let c = models.get_mut(key).filter(|c| c.checked.elapsed() < within)?;
        c.used = Instant::now();
        Some(c.obj.clone())
    }

    /// Close the model cached as `key`, if any.
    pub(super) fn remove(&self, key: &Path) {
        self.lock().remove(key);
    }

    /// The model cached as `key` when its stamp is `stamp`; else `open` it,
    /// once: requests that ask for it meanwhile wait, then get the same model.
    pub(super) fn open_once(&self, key: &Path, stamp: &str, open: impl FnOnce() -> OpResult<(Arc<dyn Object>, u64)>) -> OpResult<Arc<dyn Object>> {
        let cached = || {
            let mut models = self.lock();
            let c = models.get_mut(key).filter(|c| c.stamp == stamp)?;
            c.used = Instant::now();
            c.checked = c.used;
            Some(c.obj.clone())
        };
        if let Some(obj) = cached() {
            return Ok(obj);
        }
        let gate = self.opening.lock().unwrap_or_else(|e| e.into_inner()).entry(key.to_path_buf()).or_default().clone();
        let res = {
            let _one = gate.lock().unwrap_or_else(|e| e.into_inner());
            match cached() {
                Some(obj) => Ok(obj),
                None => open().map(|(obj, weight)| {
                    self.keep(key.to_path_buf(), stamp.to_string(), obj.clone(), weight);
                    obj
                }),
            }
        };
        // the last request out removes the lock
        let mut opening = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        if Arc::strong_count(&gate) == 2 {
            opening.remove(key);
        }
        res
    }

    /// Cache an open model, closing the least recently used ones beyond
    /// `max_models`, or to keep the memory they take under the limit.
    fn keep(&self, key: PathBuf, stamp: String, obj: Arc<dyn Object>, weight: u64) {
        let mut models = self.lock();
        // a model opened again (its file changed) takes its own place
        models.remove(&key);
        let over = |models: &HashMap<PathBuf, Cached>| models.len() >= self.max_models || self.memory.is_some_and(|m| models.values().map(|c| c.weight).sum::<u64>() + weight > m);
        while !models.is_empty() && over(&models) {
            let oldest = models.iter().min_by_key(|(_, c)| c.used).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => models.remove(&k),
                None => break,
            };
        }
        let now = Instant::now();
        models.insert(key, Cached { stamp, weight, used: now, checked: now, obj });
    }
}

#[cfg(test)]
mod tests {
    use super::super::Workspace;
    use super::*;
    use ifcnext_ops::ErrorCode;
    use std::fs;

    /// The open models stay under `memory`: the least recently used close to
    /// make room, and a model read into memory may take half of it.
    #[test]
    fn open_models_stay_under_the_memory_limit() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("ifcnext_ws_mem_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut body = b"ISO-10303-21;\nHEADER;ENDSEC;\nDATA;\n".to_vec();
        for i in 1..20_000 {
            body.extend_from_slice(format!("#{i}=IFCCARTESIANPOINT(({i}.,0.,0.));\n").as_bytes());
        }
        body.extend_from_slice(b"ENDSEC;\nEND-ISO-10303-21;\n");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&body).unwrap();
        let packed = gz.finish().unwrap();
        for n in ["a", "b", "c"] {
            fs::write(dir.join(format!("{n}.ifc.gz")), &packed).unwrap();
        }
        let one = {
            let ws = Workspace::new(&dir, 8).unwrap().local();
            ws.model("a.ifc.gz").unwrap();
            ws.memory_used()
        };
        assert!(one > body.len() as u64, "bytes and index: {one}");
        // room for two
        let ws = Workspace::new(&dir, 8).unwrap().with_memory(one * 5 / 2).local();
        for n in ["a", "b", "c"] {
            ws.model(&format!("{n}.ifc.gz")).unwrap();
            assert!(ws.memory_used() <= ws.memory().unwrap(), "{} > {:?}", ws.memory_used(), ws.memory());
        }
        assert_eq!(ws.cache.models.lock().unwrap().len(), 2);
        assert!(!ws.cache.models.lock().unwrap().contains_key(&dir.canonicalize().unwrap().join("a.ifc.gz")), "the least recently used closed");
        // a model larger than half the memory is refused, not read
        let small = Workspace::new(&dir, 8).unwrap().with_memory(body.len() as u64).local();
        assert_eq!(small.max_model_bytes(), Some(body.len() as u64 / 2));
        assert_eq!(small.model("a.ifc.gz").err().map(|e| e.code), Some(ErrorCode::TooLarge));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Requests that ask at once for a model not open yet share one copy:
    /// each used to read its own into memory (8 of a gzip model: 8 copies).
    #[test]
    fn a_model_is_opened_once_for_requests_at_once() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("ifcnext_ws_once_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut body = b"ISO-10303-21;\nHEADER;ENDSEC;\nDATA;\n".to_vec();
        for i in 1..20_000 {
            body.extend_from_slice(format!("#{i}=IFCCARTESIANPOINT(({i}.,0.,0.));\n").as_bytes());
        }
        body.extend_from_slice(b"ENDSEC;\nEND-ISO-10303-21;\n");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&body).unwrap();
        fs::write(dir.join("m.ifc.gz"), gz.finish().unwrap()).unwrap();
        let ws = Workspace::new(&dir, 4).unwrap().local();
        let models: Vec<_> = std::thread::scope(|s| (0..8).map(|_| s.spawn(|| ws.model("m.ifc.gz").unwrap())).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
        assert!(models.iter().all(|m| Arc::ptr_eq(m, &models[0])), "one copy for all");
        assert!(ws.cache.opening.lock().unwrap().is_empty(), "no lock left behind");
        let _ = fs::remove_dir_all(&dir);
    }
}
