//! The overlay of edits on the mapped file: reading entities as they are
//! after the edits, changing them, and running an operation atomically.

use crate::{bail, Editor, Error, Result, Stmt, Txn};
use ifcnext::Value;

impl Editor {
    /// Run `f` as one operation: when it fails, every change it made is
    /// undone (all or nothing). `writer`: `f` runs writer operations, whose
    /// session ends after a failure. Nested calls join the outer operation.
    pub(crate) fn atomic<T>(&mut self, writer: bool, f: impl FnOnce(&mut Editor) -> Result<T>) -> Result<T> {
        self.usable()?;
        if self.txn.is_some() {
            return f(self);
        }
        if !writer {
            // relationships of earlier writer operations are merged for good first
            self.flush()?;
        }
        let start = self.next;
        self.txn = Some(Txn { undo: vec![], next: start, warnings: self.warnings.len() });
        let res = f(self);
        let t = self.txn.take().expect("begun");
        if res.is_err() {
            self.rollback(t);
            if writer {
                // what the session recorded for this operation is gone; earlier
                // operations keep their relationships
                if let Err(e) = self.end_session(Some(start)) {
                    self.warnings.push(format!("ending the writer session after an error: {}", e.0));
                }
            }
        }
        res
    }

    pub(crate) fn rollback(&mut self, t: Txn) {
        for (id, prev, was_deleted) in t.undo.into_iter().rev() {
            match prev {
                Some(s) => {
                    self.over.insert(id, s);
                }
                None => {
                    self.over.remove(&id);
                }
            }
            if was_deleted {
                self.deleted.insert(id);
            } else {
                self.deleted.remove(&id);
            }
        }
        self.next = t.next;
        self.warnings.truncate(t.warnings);
        // rebuilt on next use
        self.defined_by = None;
        self.members = None;
        self.set_users = None;
    }

    /// Remember the state of `#id` before the running operation changes it.
    pub(crate) fn record(&mut self, id: u64) {
        if let Some(t) = self.txn.as_mut() {
            t.undo.push((id, self.over.get(&id).cloned(), self.deleted.contains(&id)));
        }
    }

    /// Whether `#id` exists after the edits.
    pub fn contains(&self, id: u64) -> bool {
        self.over.contains_key(&id) || (!self.deleted.contains(&id) && self.model.contains(id))
    }

    /// Upper-case type of `#id` after the edits.
    pub fn type_of(&self, id: u64) -> Option<&str> {
        match self.over.get(&id) {
            Some(s) => Some(&s.ty),
            None if self.deleted.contains(&id) => None,
            None => self.model.type_of(id),
        }
    }

    /// Type and raw arguments (with parentheses) of `#id`.
    pub fn raw(&self, id: u64) -> Option<(&str, &[u8])> {
        match self.over.get(&id) {
            Some(s) => Some((&s.ty, s.args.as_bytes())),
            None if self.deleted.contains(&id) => None,
            None => self.model.get(id).map(|e| (e.type_name(), e.raw_args())),
        }
    }

    /// Decoded arguments of `#id` after the edits.
    pub fn args(&self, id: u64) -> Result<Vec<Value<'_>>> {
        let Some((_, raw)) = self.raw(id) else { bail!("#{id} does not exist") };
        ifcnext::parse_args(raw).map_err(|e| Error(format!("#{id}: {}", e.0)))
    }

    /// Ids of exactly this type (upper or mixed case, no subtypes) after the edits.
    pub fn ids_of(&self, ty: &str) -> Vec<u64> {
        let u = ty.to_ascii_uppercase();
        let mut v: Vec<u64> = self.model.by_type(&u).map(|e| e.id()).filter(|id| !self.deleted.contains(id)).collect();
        let mut added: Vec<u64> = self.over.iter().filter(|(k, s)| **k >= self.first_new && s.ty == u).map(|(k, _)| *k).collect();
        added.sort_unstable();
        v.extend(added);
        v
    }

    /// Type names present after the edits.
    pub(crate) fn type_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.model.type_names().to_vec();
        for s in self.over.values() {
            if !names.contains(&s.ty) {
                names.push(s.ty.clone());
            }
        }
        names
    }

    /// `{"id","type","args"}` of `#id` (as the model `get` operation); for
    /// arguments that do not parse, `{"id","type","args":null,"error":{"code":"ifc","message"}}`.
    pub fn entity_json(&self, id: u64) -> Option<String> {
        let (ty, _) = self.raw(id)?;
        Some(match self.args(id) {
            Ok(a) => ifcnext::common::entity_json(id, ty, &a),
            Err(e) => serde_json::json!({"id": id, "type": ty, "args": null, "error": {"code": "ifc", "message": e.0}}).to_string(),
        })
    }

    /// Decoded string argument.
    pub(crate) fn str_arg(&self, id: u64, i: usize) -> Option<String> {
        self.args(id).ok()?.get(i).and_then(|v| v.as_str()).map(|s| s.into_owned())
    }

    /// Replace (or add) `#id`.
    pub(crate) fn put(&mut self, id: u64, ty: &str, args: String) {
        self.record(id);
        self.index(id, -1);
        self.over.insert(id, Stmt { ty: ty.to_ascii_uppercase(), args });
        self.deleted.remove(&id);
        self.index(id, 1);
    }

    /// Replace the arguments of `#id`, keeping its type.
    pub(crate) fn put_args(&mut self, id: u64, args: String) -> Result<()> {
        let ty = self.type_of(id).ok_or_else(|| Error(format!("#{id} does not exist")))?.to_string();
        self.put(id, &ty, args);
        Ok(())
    }

    /// A new entity; returns its id.
    pub(crate) fn add(&mut self, ty: &str, args: String) -> u64 {
        let id = self.next;
        self.next += 1;
        self.put(id, ty, args);
        id
    }

    /// Delete `#id` (no clean-up).
    pub(crate) fn remove(&mut self, id: u64) {
        self.record(id);
        self.index(id, -1);
        self.over.remove(&id);
        if id < self.first_new && self.model.contains(id) {
            self.deleted.insert(id);
        }
    }
}
