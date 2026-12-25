//! The overlay of edits on the mapped file: reading entities as they are
//! after the edits, changing them, and running an operation atomically.

use crate::indexes::Change;
use crate::statements::Stmt;
use crate::{Editor, Error, Result, Transaction, UndoStep};
use ifcnext::Value;
use serde_json::{json, Number, Value as Json};

/// A STEP value as JSON, as [`ifcnext::meta::value_json`] writes it once
/// parsed: typed values unwrapped, references as `"#id"`, logicals as
/// booleans, non-finite reals as null, and an integral real as the integer
/// the JSON text of its shortest form reads as.
fn value_json(v: &Value) -> Json {
    match v {
        Value::Null | Value::Derived => Json::Null,
        Value::Int(i) => json!(i),
        Value::Real(r) => real_json(*r),
        Value::Str(_) => json!(v.as_str().unwrap_or_default()),
        Value::Enum(_) => match v.as_bool() {
            Some(b) => json!(b),
            // an unknown logical
            None if v.as_enum() == Some("U") => json!("UNKNOWN"),
            None => json!(v.as_enum().unwrap_or("")),
        },
        Value::Binary(b) => json!(String::from_utf8_lossy(b)),
        Value::Ref(r) => json!(format!("#{r}")),
        Value::List(l) => Json::Array(l.iter().map(value_json).collect()),
        Value::Typed(_, inner) => value_json(inner),
    }
}

/// `r` as JSON reads `format!("{r}")`: integral values in the u64 / i64
/// range are integers (but -0, which reads as a float), others floats.
fn real_json(r: f64) -> Json {
    const U64_END: f64 = 18_446_744_073_709_551_616.0; // 2^64
    const I64_MIN: f64 = -9_223_372_036_854_775_808.0; // -2^63
    if !r.is_finite() {
        return Json::Null;
    }
    if r.fract() == 0.0 && !(r == 0.0 && r.is_sign_negative()) {
        if (0.0..U64_END).contains(&r) {
            return json!(r as u64);
        }
        if (I64_MIN..0.0).contains(&r) {
            return json!(r as i64);
        }
    }
    Number::from_f64(r).map_or(Json::Null, Json::Number)
}

/// What [`Editor::atomic`] runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    /// An edit of the file's entities.
    Edit,
    /// A writer operation; the writer session ends when it fails.
    Writer,
}

impl Editor {
    /// Run `f` as one operation: when it fails, every change it made is
    /// undone (all or nothing). Nested calls join the outer operation.
    pub(crate) fn atomic<T>(&mut self, operation: Operation, f: impl FnOnce(&mut Editor) -> Result<T>) -> Result<T> {
        self.usable()?;
        if self.transaction.is_some() {
            return f(self);
        }
        if operation == Operation::Edit {
            // relationships of earlier writer operations are merged for good first
            self.flush()?;
        }
        let start = self.next;
        self.transaction = Some(Transaction { undo: vec![], next: start, warnings: self.warnings.len() });
        let res = f(self);
        let transaction = self.transaction.take().expect("begun");
        if res.is_err() {
            self.rollback(transaction);
            if operation == Operation::Writer {
                // what the session recorded for this operation is gone; earlier
                // operations keep their relationships
                if let Err(e) = self.end_session(Some(start)) {
                    self.warnings.push(format!("ending the writer session after an error: {e}"));
                }
            }
        }
        res
    }

    fn rollback(&mut self, transaction: Transaction) {
        for step in transaction.undo.into_iter().rev() {
            self.update_indexes(step.id, Change::Remove);
            match step.statement {
                Some(statement) => self.overlay.insert(step.id, statement),
                None => self.overlay.remove(step.id),
            }
            if step.deleted {
                self.deleted.insert(step.id);
            } else {
                self.deleted.remove(&step.id);
            }
            self.update_indexes(step.id, Change::Add);
        }
        self.next = transaction.next;
        self.warnings.truncate(transaction.warnings);
    }

    /// Remember the state of `#id` before the running operation changes it.
    pub(crate) fn record(&mut self, id: u64) {
        if let Some(transaction) = self.transaction.as_mut() {
            transaction.undo.push(UndoStep { id, statement: self.overlay.get(&id).cloned(), deleted: self.deleted.contains(&id) });
        }
    }

    /// Whether `#id` exists after the edits.
    pub fn contains(&self, id: u64) -> bool {
        self.overlay.contains_key(&id) || (!self.deleted.contains(&id) && self.model.contains(id))
    }

    /// Upper-case type of `#id` after the edits.
    pub fn type_of(&self, id: u64) -> Option<&str> {
        match self.overlay.get(&id) {
            Some(s) => Some(&s.ty),
            None if self.deleted.contains(&id) => None,
            None => self.model.type_of(id),
        }
    }

    /// Type and raw arguments (with parentheses) of `#id`.
    pub fn type_and_args(&self, id: u64) -> Option<(&str, &[u8])> {
        match self.overlay.get(&id) {
            Some(s) => Some((&s.ty, &s.args)),
            None if self.deleted.contains(&id) => None,
            None => self.model.get(id).map(|e| (e.type_name(), e.raw_args())),
        }
    }

    /// Decoded arguments of `#id` after the edits.
    pub fn args(&self, id: u64) -> Result<Vec<Value<'_>>> {
        let Some((_, raw)) = self.type_and_args(id) else { return Err(Error::not_found(format!("#{id} does not exist"))) };
        ifcnext::parse_args(raw).map_err(|e| Error::refused(format!("#{id}: {}", e.0)))
    }

    /// Ids of exactly this type (upper or mixed case, no subtypes) after the edits.
    pub fn ids_of(&self, ty: &str) -> Vec<u64> {
        let u = ty.to_ascii_uppercase();
        let mut v: Vec<u64> = self.model.by_type(&u).map(|e| e.id()).filter(|id| !self.deleted.contains(id)).collect();
        v.extend(self.overlay.of_type(&u, self.first_new));
        v
    }

    /// The first of [`Editor::ids_of`] the upper-case type `ty`.
    pub(crate) fn first_of(&self, ty: &str) -> Option<u64> {
        let original = self.model.by_type(ty).map(|e| e.id()).find(|id| !self.deleted.contains(id));
        original.or_else(|| self.overlay.of_type(ty, self.first_new).next())
    }

    /// Type names present after the edits.
    pub(crate) fn type_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.model.type_names().to_vec();
        for ty in self.overlay.types() {
            if !names.contains(ty) {
                names.push(ty.clone());
            }
        }
        names
    }

    /// `{"id","type","args"}` of `#id` (as the model `get` operation); for
    /// arguments that do not parse, `{"id","type","args":null,"error":{"code":"ifc","message"}}`.
    pub fn entity_json(&self, id: u64) -> Option<String> {
        let (ty, _) = self.type_and_args(id)?;
        Some(match self.args(id) {
            Ok(a) => ifcnext::common::entity_json(id, ty, &a),
            Err(e) => json!({"id": id, "type": ty, "args": null, "error": {"code": "ifc", "message": e.message}}).to_string(),
        })
    }

    /// [`Editor::entity_json`] as a JSON value (built directly, not parsed back).
    pub(crate) fn entity_value(&self, id: u64) -> Option<Json> {
        let (ty, _) = self.type_and_args(id)?;
        Some(match self.args(id) {
            Ok(a) => json!({"id": id, "type": ty, "args": a.iter().map(value_json).collect::<Vec<_>>()}),
            Err(e) => json!({"id": id, "type": ty, "args": null, "error": {"code": "ifc", "message": e.message}}),
        })
    }

    /// Decoded string argument.
    pub(crate) fn str_arg(&self, id: u64, i: usize) -> Option<String> {
        self.args(id).ok()?.get(i).and_then(|v| v.as_str()).map(|s| s.into_owned())
    }

    /// Replace (or add) `#id`.
    pub(crate) fn put(&mut self, id: u64, ty: &str, args: impl Into<Vec<u8>>) {
        self.record(id);
        self.update_indexes(id, Change::Remove);
        let new = Stmt { ty: ty.to_ascii_uppercase(), args: args.into() };
        self.note_references(id, &new);
        self.overlay.insert(id, new);
        self.deleted.remove(&id);
        self.update_indexes(id, Change::Add);
    }

    /// Replace the arguments of `#id`, keeping its type.
    pub(crate) fn put_args(&mut self, id: u64, args: Vec<u8>) -> Result<()> {
        let ty = self.type_of(id).ok_or_else(|| Error::not_found(format!("#{id} does not exist")))?.to_string();
        self.put(id, &ty, args);
        Ok(())
    }

    /// A new entity; returns its id.
    pub(crate) fn add(&mut self, ty: &str, args: impl Into<Vec<u8>>) -> u64 {
        let id = self.next;
        self.next += 1;
        self.put(id, ty, args);
        id
    }

    /// Delete `#id` (no clean-up).
    pub(crate) fn remove(&mut self, id: u64) {
        self.record(id);
        self.update_indexes(id, Change::Remove);
        self.overlay.remove(id);
        if id < self.first_new && self.model.contains(id) {
            self.deleted.insert(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Editor;

    #[test]
    fn entity_value_reads_as_entity_json() {
        let ifc = "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n\
#1=IFCDUMMY(200.,-0.,0.,0.1,1.E-7,-2.5,1.E21,1.E19,-9.E18,2.5E300,5,-3,0);\n\
#2=IFCDUMMY('a''b','\\X2\\00E9\\X0\\','',.T.,.F.,.U.,.ELEMENT.,\"0FF\",#1,$,*);\n\
#3=IFCDUMMY(((1.,2.),(3.5,#1)),IFCLABEL('x'),IFCLENGTHMEASURE(2.),(IFCREAL(1.5),IFCINTEGER(2)));\n\
ENDSEC;\nEND-ISO-10303-21;\n";
        let ed = Editor::from_bytes(std::env::temp_dir().join("entity_value.ifc"), ifc.as_bytes().to_vec()).unwrap();
        for id in 1..=3 {
            let parsed: serde_json::Value = serde_json::from_str(&ed.entity_json(id).unwrap()).unwrap();
            assert_eq!(ed.entity_value(id).unwrap(), parsed, "#{id}");
        }
        assert!(ed.entity_value(4).is_none());
    }
}
