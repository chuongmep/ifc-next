//! One entity instance and its arguments, decoded on demand.

use super::table::unpack;
use super::Model;
use crate::step::{self, parse_args, Value};
use crate::Result;

/// Borrowed handle to one entity instance.
#[derive(Clone, Copy)]
pub struct Entity<'a> {
    pub(super) m: &'a Model,
    pub(super) id: u64,
    pub(super) packed: u64,
}

impl<'a> Entity<'a> {
    /// STEP id (`#id`).
    pub fn id(&self) -> u64 {
        self.id
    }
    /// Upper-case type name, e.g. `IFCWALL`.
    pub fn type_name(&self) -> &'a str {
        &self.m.type_names[unpack(self.packed).1 as usize]
    }
    /// Whether the type name equals `upper` (an upper-case name such as `IFCWALL`).
    pub fn is(&self, upper: &str) -> bool {
        self.type_name() == upper
    }
    /// Byte offset of the statement (its `#`) in the file.
    pub fn offset(&self) -> usize {
        unpack(self.packed).0
    }
    /// Raw argument bytes, including the outer parentheses.
    pub fn raw_args(&self) -> &'a [u8] {
        let buf: &'a [u8] = &self.m.buf;
        match step::args_at(buf, self.offset()) {
            Some((a0, a1)) => &buf[a0..a1],
            None => b"",
        }
    }
    /// The file from the `(` of the arguments on, for a scan that finds
    /// their end itself: looking for it first reads the statement twice.
    /// Empty when the statement has no arguments.
    pub(crate) fn args_text(&self) -> &'a [u8] {
        let buf: &'a [u8] = &self.m.buf;
        step::args_start(buf, self.offset()).map_or(b"", |a0| &buf[a0..])
    }
    /// Decode all arguments.
    pub fn args(&self) -> Result<Vec<Value<'a>>> {
        parse_args(self.raw_args()).map_err(|e| {
            crate::trace::parse_failure(self.id, self.type_name(), self.offset(), &e.0);
            crate::Error(format!("#{}: {}", self.id, e.0))
        })
    }
    /// Byte range of the whole statement (`#id=...;`, the `;` included).
    pub fn span(&self) -> std::ops::Range<usize> {
        let buf: &'a [u8] = &self.m.buf;
        let start = self.offset();
        match step::args_at(buf, start) {
            Some((_, ae)) => start..step::stmt_end(buf, ae, buf.len()).map(|p| p + 1).unwrap_or(buf.len()),
            None => start..start,
        }
    }
    /// The entity as a STEP statement.
    pub fn to_step(&self) -> String {
        format!("#{}={}{};", self.id, self.type_name(), String::from_utf8_lossy(self.raw_args()))
    }
}

impl std::fmt::Debug for Entity<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_step())
    }
}
