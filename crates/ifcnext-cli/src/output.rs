//! Standard output in the formats of `--format`.

use crate::cli::Format;
use serde_json::Value as Json;
use std::io::{BufWriter, Write};

/// Buffered standard output.
const STDOUT_BUFFER: usize = 1 << 20;

pub struct Out {
    pub w: BufWriter<std::io::StdoutLock<'static>>,
    pub fmt: Format,
}

impl Out {
    pub fn new(fmt: Format) -> Out {
        Out { w: BufWriter::with_capacity(STDOUT_BUFFER, std::io::stdout().lock()), fmt }
    }
    pub fn machine(&self) -> bool {
        self.fmt != Format::Text
    }
    pub fn line(&mut self, s: &str) -> std::io::Result<()> {
        self.w.write_all(s.as_bytes())?;
        self.w.write_all(b"\n")
    }
    /// A single JSON document (pretty in `json`, one line in `ndjson`).
    pub fn doc(&mut self, v: &Json) -> std::io::Result<()> {
        let s = if self.fmt == Format::Json { serde_json::to_string_pretty(v) } else { serde_json::to_string(v) }.unwrap_or_default();
        self.line(&s)
    }
}

pub fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Streams records as a JSON array, NDJSON lines, CSV rows or text lines.
pub struct RecordSink<'a> {
    out: &'a mut Out,
    n: usize,
}

impl<'a> RecordSink<'a> {
    pub fn new(out: &'a mut Out, cols: Vec<String>) -> std::io::Result<Self> {
        match out.fmt {
            Format::Json => out.w.write_all(b"[")?,
            Format::Csv => {
                let h: Vec<String> = cols.iter().map(|c| csv_cell(c)).collect();
                out.line(&h.join(","))?;
            }
            _ => {}
        }
        Ok(RecordSink { out, n: 0 })
    }
    /// `json` renders the record; `cells` gives CSV/text cells.
    pub fn push(&mut self, json: &str, cells: impl FnOnce() -> Vec<String>) -> std::io::Result<()> {
        match self.out.fmt {
            Format::Json => {
                if self.n > 0 {
                    self.out.w.write_all(b",")?;
                }
                self.out.w.write_all(b"\n")?;
                self.out.w.write_all(json.as_bytes())?;
            }
            Format::Ndjson => self.out.line(json)?,
            Format::Csv => self.out.line(&cells().iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","))?,
            Format::Text => self.out.line(&cells().join("\t"))?,
        }
        self.n += 1;
        Ok(())
    }
    /// A record printed as one text line, whatever the format.
    pub fn push_text(&mut self, line: &str) -> std::io::Result<()> {
        self.out.line(line)?;
        self.n += 1;
        Ok(())
    }
    pub fn finish(self) -> std::io::Result<usize> {
        if self.out.fmt == Format::Json {
            self.out.w.write_all(if self.n > 0 { b"\n]\n" } else { b"]\n" })?;
        }
        self.out.w.flush()?;
        Ok(self.n)
    }
}
