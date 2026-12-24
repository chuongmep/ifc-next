//! Standard output in the formats of `--format`.

use crate::cli::Format;
use ifcnext::common::csv_cell;
use rayon::prelude::*;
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

/// Add a record to `text` in the format `fmt`; only what the format shows is made.
fn render(fmt: Format, is_first: bool, json: impl FnOnce() -> String, cells: impl FnOnce() -> Vec<String>, text: &mut String) {
    match fmt {
        Format::Json => {
            text.push_str(if is_first { "\n" } else { ",\n" });
            text.push_str(&json());
            return;
        }
        Format::Ndjson => text.push_str(&json()),
        Format::Csv => text.push_str(&cells().iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(",")),
        Format::Text => text.push_str(&cells().join("\t")),
    }
    text.push('\n');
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
                let h: Vec<_> = cols.iter().map(|c| csv_cell(c)).collect();
                out.line(&h.join(","))?;
            }
            _ => {}
        }
        Ok(RecordSink { out, n: 0 })
    }
    /// `json` renders the record; `cells` gives CSV/text cells.
    pub fn push(&mut self, json: &str, cells: impl FnOnce() -> Vec<String>) -> std::io::Result<()> {
        let mut text = String::new();
        render(self.out.fmt, self.n == 0, || json.to_string(), cells, &mut text);
        self.out.w.write_all(text.as_bytes())?;
        self.n += 1;
        Ok(())
    }
    /// [`RecordSink::push`] each of `records`, made into text in parallel.
    pub fn push_all<R: Sync>(&mut self, records: &[R], json: impl Fn(&R) -> String + Sync, cells: impl Fn(&R) -> Vec<String> + Sync) -> std::io::Result<()> {
        const STRETCH: usize = 1 << 8;
        let (fmt, first) = (self.out.fmt, self.n);
        let texts: Vec<String> = records
            .par_chunks(STRETCH)
            .enumerate()
            .map(|(k, stretch)| {
                let mut text = String::with_capacity(1 << 15);
                for (i, r) in stretch.iter().enumerate() {
                    render(fmt, first + k + i == 0, || json(r), || cells(r), &mut text);
                }
                text
            })
            .collect();
        for text in &texts {
            self.out.w.write_all(text.as_bytes())?;
        }
        self.n += records.len();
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
