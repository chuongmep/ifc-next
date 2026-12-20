//! The sheets of an Excel workbook (`.xlsx`) as rows of text, for rule
//! tables (see [`crate::table`]). Reads the zip archive and the sheet XML
//! itself: no Excel, no C code.

use std::collections::HashMap;

/// Largest workbook read, and largest part unpacked (a zip bomb stops here).
const MAX_FILE: usize = 64 << 20;
const MAX_PART: usize = 64 << 20;

/// A zip archive's files: name → (method, compressed bytes, size).
/// A zip member: (compression method, compressed bytes, uncompressed size).
type Entry<'a> = (u16, &'a [u8], usize);

fn entries(b: &[u8]) -> Result<HashMap<String, Entry<'_>>, String> {
    let u16_at = |i: usize| b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]]));
    let u32_at = |i: usize| b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize);
    // the end of central directory record, in the last 64 KiB
    let from = b.len().saturating_sub(22 + 65_535);
    let eocd = (from..b.len().saturating_sub(21)).rev().find(|&i| b[i..].starts_with(b"PK\x05\x06")).ok_or("not a zip archive (no central directory)")?;
    let count = u16_at(eocd + 10).ok_or("truncated")? as usize;
    let mut at = u32_at(eocd + 16).ok_or("truncated")?;
    let mut out = HashMap::new();
    for _ in 0..count {
        if !b.get(at..).is_some_and(|s| s.starts_with(b"PK\x01\x02")) {
            return Err("damaged central directory".into());
        }
        let bad = || "damaged central directory".to_string();
        let method = u16_at(at + 10).ok_or_else(bad)?;
        let csize = u32_at(at + 20).ok_or_else(bad)?;
        let size = u32_at(at + 24).ok_or_else(bad)?;
        let (nlen, xlen, clen) = (u16_at(at + 28).ok_or_else(bad)? as usize, u16_at(at + 30).ok_or_else(bad)? as usize, u16_at(at + 32).ok_or_else(bad)? as usize);
        let local = u32_at(at + 42).ok_or_else(bad)?;
        let name = String::from_utf8_lossy(b.get(at + 46..at + 46 + nlen).ok_or_else(bad)?).into_owned();
        at += 46 + nlen + xlen + clen;
        if !b.get(local..).is_some_and(|s| s.starts_with(b"PK\x03\x04")) {
            return Err(format!("{name}: damaged entry"));
        }
        let (ln, lx) = (u16_at(local + 26).ok_or_else(bad)? as usize, u16_at(local + 28).ok_or_else(bad)? as usize);
        let start = local + 30 + ln + lx;
        let data = b.get(start..start + csize).ok_or_else(|| format!("{name}: truncated"))?;
        out.insert(name, (method, data, size));
    }
    Ok(out)
}

fn unpack(files: &HashMap<String, (u16, &[u8], usize)>, name: &str) -> Result<Option<String>, String> {
    let Some((method, data, size)) = files.get(name) else { return Ok(None) };
    if *size > MAX_PART {
        return Err(format!("{name} is larger than {} MiB", MAX_PART >> 20));
    }
    let bytes = match method {
        0 => data.to_vec(),
        8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, MAX_PART).map_err(|e| format!("{name}: cannot unpack ({e:?})"))?,
        m => return Err(format!("{name}: compression method {m} is not supported (save the workbook again from Excel)")),
    };
    String::from_utf8(bytes).map(Some).map_err(|_| format!("{name} is not UTF-8 text"))
}

/// Column index of a cell reference (`C12` → 2).
fn column(r: &str) -> Option<usize> {
    let letters: String = r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    Some(letters.bytes().fold(0usize, |n, c| n * 26 + usize::from(c.to_ascii_uppercase() - b'A' + 1)) - 1)
}

/// The text of a node's `<t>` descendants (rich text runs joined).
fn text(n: roxmltree::Node) -> String {
    n.descendants().filter(|d| d.has_tag_name("t") && !d.ancestors().any(|a| a.has_tag_name("rPh"))).filter_map(|d| d.text()).collect()
}

/// A number as Excel shows it in a cell (`813`, `0.8`, not `813.0000000001`).
fn number(v: &str) -> String {
    match v.parse::<f64>() {
        Ok(x) if x.is_finite() => {
            let r = (x * 1e9).round() / 1e9;
            if r == r.trunc() && r.abs() < 1e15 {
                format!("{}", r as i64)
            } else {
                format!("{r}")
            }
        }
        _ => v.to_string(),
    }
}

/// One sheet: its name and rows (row number, cells).
pub(crate) struct Sheet {
    pub name: String,
    pub rows: Vec<(usize, Vec<String>)>,
}

/// Most cells read from a workbook (with the empty ones left of a value).
const MAX_CELLS: usize = 2_000_000;

/// Most text in the cells: many cells can share one long text.
const MAX_CELL_TEXT: usize = 256 << 20;

/// The sheets of a workbook, in order.
pub(crate) fn sheets(b: &[u8]) -> Result<Vec<Sheet>, String> {
    if b.len() > MAX_FILE {
        return Err(format!("the workbook is larger than {} MiB", MAX_FILE >> 20));
    }
    let files = entries(b)?;
    let xml = |name: &str| unpack(&files, name);
    let wb = xml("xl/workbook.xml")?.ok_or("not an Excel workbook (.xlsx): xl/workbook.xml is missing (an .xls or .ods file: save it as .xlsx or .csv)")?;
    let rels = xml("xl/_rels/workbook.xml.rels")?.unwrap_or_default();
    let strings: Vec<String> = match xml("xl/sharedStrings.xml")? {
        Some(s) => {
            let d = roxmltree::Document::parse(&s).map_err(|e| format!("xl/sharedStrings.xml: {e}"))?;
            d.root_element().children().filter(|n| n.has_tag_name("si")).map(text).collect()
        }
        None => Vec::new(),
    };
    let rd = roxmltree::Document::parse(if rels.is_empty() { "<r/>" } else { &rels }).map_err(|e| format!("workbook relations: {e}"))?;
    let targets: HashMap<&str, &str> = rd.descendants().filter(|n| n.has_tag_name("Relationship")).filter_map(|n| Some((n.attribute("Id")?, n.attribute("Target")?))).collect();
    let wd = roxmltree::Document::parse(&wb).map_err(|e| format!("xl/workbook.xml: {e}"))?;
    let mut reader = SheetReader { strings, cell_count: 0, cell_text: 0 };
    let mut out = Vec::new();
    for (i, s) in wd.descendants().filter(|n| n.has_tag_name("sheet")).enumerate() {
        let name = s.attribute("name").unwrap_or("Sheet").to_string();
        let rid = s.attributes().find(|a| a.name() == "id").map(|a| a.value());
        let target = rid.and_then(|r| targets.get(r)).map(|t| {
            let t = t.trim_start_matches('/');
            if t.starts_with("xl/") { t.to_string() } else { format!("xl/{t}") }
        });
        let path = target.unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", i + 1));
        let Some(sx) = xml(&path)? else { continue };
        let sd = roxmltree::Document::parse(&sx).map_err(|e| format!("sheet {name:?}: {e}"))?;
        let mut rows = Vec::new();
        for (k, row) in sd.descendants().filter(|n| n.has_tag_name("row")).enumerate() {
            let line = row.attribute("r").and_then(|r| r.parse().ok()).unwrap_or(k + 1);
            rows.push((line, reader.cells(row)?));
        }
        out.push(Sheet { name, rows });
    }
    Ok(out)
}

/// Reads the cells of a workbook, and counts them.
struct SheetReader {
    /// The shared texts.
    strings: Vec<String>,
    cell_count: usize,
    cell_text: usize,
}

impl SheetReader {
    fn cells(&mut self, row: roxmltree::Node) -> Result<Vec<String>, String> {
        let mut cells: Vec<String> = Vec::new();
        for (j, c) in row.children().filter(|n| n.has_tag_name("c")).enumerate() {
            let col = c.attribute("r").and_then(column).unwrap_or(j);
            if col > 1000 {
                continue;
            }
            let value = self.cell_value(c);
            self.cell_text += value.len();
            if self.cell_text > MAX_CELL_TEXT {
                return Err(format!("the cells of the workbook have more than {} MiB of text", MAX_CELL_TEXT >> 20));
            }
            if cells.len() <= col {
                self.cell_count += col + 1 - cells.len();
                if self.cell_count > MAX_CELLS {
                    return Err(format!("the workbook has more than {MAX_CELLS} cells"));
                }
                cells.resize(col + 1, String::new());
            }
            cells[col] = value;
        }
        Ok(cells)
    }

    fn cell_value(&self, c: roxmltree::Node) -> String {
        let v = c.children().find(|n| n.has_tag_name("v")).and_then(|v| v.text()).unwrap_or("");
        match c.attribute("t") {
            Some("s") => v.trim().parse::<usize>().ok().and_then(|i| self.strings.get(i)).cloned().unwrap_or_default(),
            Some("inlineStr") => c.children().find(|n| n.has_tag_name("is")).map(text).unwrap_or_default(),
            Some("b") => if v == "1" { "true" } else { "false" }.to_string(),
            Some("str") | Some("e") => v.to_string(),
            _ => number(v),
        }
    }
}

/// Whether `b` is a zip archive (an `.xlsx` workbook, or another).
pub(crate) fn is_zip(b: &[u8]) -> bool {
    b.starts_with(b"PK\x03\x04")
}
