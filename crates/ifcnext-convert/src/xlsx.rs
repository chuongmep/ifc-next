//! Excel workbooks (Office Open XML, `.xlsx`): one sheet per table.
//!
//! Text is written as inline strings, so rows stream into the sheet without a
//! shared-string table. The header row is bold, frozen and has a filter.
//! Excel's limits are kept: a table longer than a sheet continues on the next
//! sheet (`elements 2`, ...), and text longer than a cell holds is cut (both
//! are reported as warnings).

use crate::data::TableSink;
use crate::output::Sink;
use crate::table::{Cell, Column, Dataset};
use crate::zip::{EntryWriter, Part, ZipWriter};
use crate::{Error, Result, Table, TableReport};
use ifcnext::query::Record;
use rayon::prelude::*;
use std::fmt::Write as _;
use std::io::Write;

/// Rows in a sheet, the header included.
const MAX_ROWS: u64 = 1_048_576;
/// Columns in a sheet.
const MAX_COLUMNS: usize = 16_384;
/// Characters in a cell.
const MAX_CELL_CHARS: usize = 32_767;

const XML_HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A sheet written so far.
struct Sheet {
    name: String,
    columns: usize,
    /// Data rows (the header not counted).
    rows: u64,
}

pub(crate) struct Workbook<'a> {
    zip: Option<ZipWriter<&'a mut Sink>>,
    sheets: Vec<Sheet>,
    /// The sheet being written.
    cur: Option<EntryWriter>,
    header: Vec<Column>,
    /// The letters of each column.
    letters: Vec<String>,
    /// [`MAX_ROWS`] (fewer in tests).
    max_rows: u64,
    table: String,
    /// Rows of the current table, all its sheets together.
    table_rows: u64,
    /// The current table's first sheet.
    table_first_sheet: usize,
    cut_cells: u64,
    warnings: Vec<String>,
    buf: String,
}

/// Column letters of a 0-based index (0 = A, 26 = AA).
fn col_name(mut i: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

/// Text as XML character data: `& < > "` escaped; characters XML cannot hold
/// (control characters) and a literal `_xHHHH_` written as Excel's `_xHHHH_`
/// escapes, so the cell shows the original text.
fn xml_text(s: &str, out: &mut String) {
    let b = s.as_bytes();
    for (i, c) in s.char_indices() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' => out.push(c),
            // XML parsers turn a raw CR (and CR LF) into LF: Excel's escape keeps it
            '\r' => out.push_str("_x000D_"),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => out.push_str(&format!("_x{:04X}_", c as u32)),
            '_' if b.len() >= i + 7 && b[i + 1] == b'x' && b[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit) && b[i + 6] == b'_' => out.push_str("_x005F_"),
            c => out.push(c),
        }
    }
}

/// A sheet name Excel accepts: at most 31 characters, none of `[]:*?/\`.
fn sheet_name(s: &str) -> String {
    let clean: String = s.chars().map(|c| if "[]:*?/\\".contains(c) { '_' } else { c }).collect();
    clean.chars().take(31).collect()
}

impl<'a> Workbook<'a> {
    pub fn new(out: &'a mut Sink) -> Workbook<'a> {
        Workbook { zip: Some(ZipWriter::new(out)), sheets: Vec::new(), cur: None, header: Vec::new(), letters: Vec::new(), max_rows: MAX_ROWS, table: String::new(), table_rows: 0, table_first_sheet: 0, cut_cells: 0, warnings: Vec::new(), buf: String::new() }
    }

    fn zip(&mut self) -> &mut ZipWriter<&'a mut Sink> {
        self.zip.as_mut().expect("the workbook is open")
    }

    /// Start a new sheet for the current table, with its header row.
    fn open_sheet(&mut self) -> Result<()> {
        let n = self.sheets.len() + 1;
        let part = self.sheets.len() - self.table_first_sheet;
        let name = if part == 0 { sheet_name(&self.table) } else { sheet_name(&format!("{} {}", self.table, part + 1)) };
        let mut e = self.zip().entry(&format!("xl/worksheets/sheet{n}.xml"));
        let mut s = String::new();
        s.push_str(XML_HEAD);
        s.push_str(&format!(r#"<worksheet xmlns="{NS_MAIN}" xmlns:r="{NS_REL}">"#));
        s.push_str(r#"<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><sheetData><row r="1">"#);
        for (i, c) in self.header.iter().enumerate() {
            s.push_str(&format!(r#"<c r="{}1" t="inlineStr" s="1"><is><t>"#, col_name(i)));
            xml_text(&c.name, &mut s);
            s.push_str("</t></is></c>");
        }
        s.push_str("</row>");
        e.write_all(s.as_bytes())?;
        self.cur = Some(e);
        self.sheets.push(Sheet { name, columns: self.header.len(), rows: 0 });
        Ok(())
    }

    /// Close the current sheet: the end of its data, the filter on its header.
    fn close_sheet(&mut self) -> Result<()> {
        let Some(mut e) = self.cur.take() else { return Ok(()) };
        let sh = self.sheets.last().expect("a sheet is open");
        let last = format!("{}{}", col_name(sh.columns.max(1) - 1), sh.rows + 1);
        write!(e, r#"</sheetData><autoFilter ref="A1:{last}"/></worksheet>"#)?;
        self.zip().finish(e)
    }
}

/// Row `r` of a sheet, added to `s`; returns how many cells were cut.
fn row_xml(s: &mut String, letters: &[String], r: u64, cells: &[Cell]) -> u64 {
    let mut cut = 0;
    // (writing to a String does not fail)
    let _ = write!(s, r#"<row r="{r}">"#);
    for (at, c) in letters.iter().zip(cells) {
        let _ = match c {
            Cell::Null => Ok(()),
            Cell::Int(v) => write!(s, r#"<c r="{at}{r}"><v>{v}</v></c>"#),
            Cell::Real(v) if v.is_finite() => write!(s, r#"<c r="{at}{r}"><v>{}</v></c>"#, crate::table::real(*v)),
            Cell::Real(_) => Ok(()),
            Cell::Bool(b) => write!(s, r#"<c r="{at}{r}" t="b"><v>{}</v></c>"#, *b as u8),
            Cell::Text(t) => {
                let _ = write!(s, r#"<c r="{at}{r}" t="inlineStr"><is><t xml:space="preserve">"#);
                let end = if t.len() > MAX_CELL_CHARS { t.char_indices().nth(MAX_CELL_CHARS).map(|c| c.0) } else { None };
                cut += end.is_some() as u64;
                xml_text(&t[..end.unwrap_or(t.len())], s);
                s.push_str("</t></is></c>");
                Ok(())
            }
        };
    }
    s.push_str("</row>");
    cut
}

/// Rows of one sheet, compressed.
struct Rows {
    /// Counted from 0 over all sheets of the table.
    first: u64,
    rows: u64,
    cut_cells: u64,
    part: Part,
}

impl Workbook<'_> {
    /// Go on with the next sheet when the current one is full.
    fn make_room(&mut self) -> Result<()> {
        if self.sheets.last().is_some_and(|s| s.rows + 1 >= self.max_rows) {
            self.close_sheet()?;
            let full = self.sheets.last().map(|s| s.name.clone()).unwrap_or_default();
            self.open_sheet()?;
            let next = self.sheets.last().map(|s| s.name.clone()).unwrap_or_default();
            self.warnings.push(format!("{full} is full ({} rows): {} continues on {next}", self.max_rows - 1, self.table));
        }
        Ok(())
    }
}

/// The rows of `table` that `records` have, the first being `first` of the
/// table: one [`Rows`], or more where a sheet of `per_sheet` rows ends.
fn render(ds: &Dataset, table: Table, records: &[Record], letters: &[String], first: u64, per_sheet: u64) -> std::io::Result<Vec<Rows>> {
    let mut done: Vec<std::io::Result<Rows>> = Vec::new();
    let mut xml = String::with_capacity(1 << 17);
    let (mut first, mut at, mut cut_cells) = (first, first, 0);
    let mut end = |xml: &mut String, at: u64, cut_cells: &mut u64| {
        if at > first {
            let (rows, cut_cells) = (at - first, std::mem::take(cut_cells));
            done.push(Part::new(xml.as_bytes()).map(|part| Rows { first, rows, cut_cells, part }));
            xml.clear();
            first = at;
        }
    };
    for r in records {
        ds.rows_of(table, r, &mut |cells| {
            if at % per_sheet == 0 {
                end(&mut xml, at, &mut cut_cells);
            }
            // the header is row 1
            cut_cells += row_xml(&mut xml, letters, at % per_sheet + 2, cells);
            at += 1;
        });
    }
    end(&mut xml, at, &mut cut_cells);
    done.into_iter().collect()
}

impl TableSink for Workbook<'_> {
    fn begin_table(&mut self, table: Table, columns: &[Column], _ds: &Dataset) -> Result<()> {
        if columns.len() > MAX_COLUMNS {
            return Err(Error::limit(format!("{} has {} columns, more than an Excel sheet holds ({MAX_COLUMNS}): turn the wide layout off", table.name(), columns.len())));
        }
        self.header = columns.to_vec();
        self.letters = (0..columns.len()).map(col_name).collect();
        self.table = table.name().to_string();
        self.table_rows = 0;
        self.table_first_sheet = self.sheets.len();
        self.open_sheet()
    }

    fn row(&mut self, cells: &[Cell]) -> Result<()> {
        self.make_room()?;
        let r = self.sheets.last().map_or(2, |s| s.rows + 2);
        self.buf.clear();
        self.cut_cells += row_xml(&mut self.buf, &self.letters, r, cells);
        self.cur.as_mut().expect("a sheet is open").write_all(self.buf.as_bytes())?;
        if let Some(sh) = self.sheets.last_mut() {
            sh.rows += 1;
        }
        self.table_rows += 1;
        Ok(())
    }

    fn takes_batches(&self) -> bool {
        true
    }

    fn batch(&mut self, ds: &Dataset, table: Table, records: &[Record]) -> Result<()> {
        // where the rows of each stretch begin
        let mut next = self.table_rows;
        let stretches: Vec<(&[Record], u64)> = records
            .chunks(ds.stretch())
            .map(|s| {
                let first = next;
                next += s.iter().map(|r| ds.count_of(table, r)).sum::<u64>();
                (s, first)
            })
            .collect();
        let (letters, per_sheet) = (&self.letters, self.max_rows - 1);
        let done: Vec<std::io::Result<Vec<Rows>>> = stretches.par_iter().map(|&(s, first)| render(ds, table, s, letters, first, per_sheet)).collect();
        for stretch in done {
            for rows in stretch? {
                debug_assert_eq!(rows.first, self.table_rows);
                self.make_room()?;
                self.cur.as_mut().expect("a sheet is open").append(rows.part)?;
                if let Some(sh) = self.sheets.last_mut() {
                    sh.rows += rows.rows;
                }
                self.table_rows += rows.rows;
                self.cut_cells += rows.cut_cells;
            }
        }
        Ok(())
    }

    fn end_table(&mut self) -> Result<Vec<TableReport>> {
        self.close_sheet()?;
        Ok(self.sheets[self.table_first_sheet..].iter().map(|s| TableReport { name: s.name.clone(), rows: s.rows, columns: s.columns }).collect())
    }

    fn finish_file(mut self: Box<Self>) -> Result<Vec<String>> {
        let mut warnings = std::mem::take(&mut self.warnings);
        if self.cut_cells > 0 {
            warnings.push(format!("{} cells were longer than Excel's {MAX_CELL_CHARS} characters and were cut", self.cut_cells));
        }
        let n = self.sheets.len();
        let mut types = format!(r#"{XML_HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>"#);
        let mut sheets = String::new();
        let mut rels = format!(r#"{XML_HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
        let mut names = String::new();
        for (i, s) in self.sheets.iter().enumerate() {
            let k = i + 1;
            types.push_str(&format!(r#"<Override PartName="/xl/worksheets/sheet{k}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#));
            let mut nm = String::new();
            xml_text(&s.name, &mut nm);
            sheets.push_str(&format!(r#"<sheet name="{nm}" sheetId="{k}" r:id="rId{k}"/>"#));
            rels.push_str(&format!(r#"<Relationship Id="rId{k}" Type="{NS_REL}/worksheet" Target="worksheets/sheet{k}.xml"/>"#));
            let quoted = s.name.replace('\'', "''");
            let mut range = String::new();
            xml_text(&format!("'{quoted}'!$A$1:${}${}", col_name(s.columns.max(1) - 1), s.rows + 1), &mut range);
            names.push_str(&format!(r#"<definedName name="_xlnm._FilterDatabase" localSheetId="{i}" hidden="1">{range}</definedName>"#));
        }
        types.push_str("</Types>");
        rels.push_str(&format!(r#"<Relationship Id="rId{}" Type="{NS_REL}/styles" Target="styles.xml"/></Relationships>"#, n + 1));
        let workbook = format!(r#"{XML_HEAD}<workbook xmlns="{NS_MAIN}" xmlns:r="{NS_REL}"><bookViews><workbookView/></bookViews><sheets>{sheets}</sheets><definedNames>{names}</definedNames></workbook>"#);
        let styles = format!(
            r#"{XML_HEAD}<styleSheet xmlns="{NS_MAIN}"><fonts count="2"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font><font><b/><sz val="11"/><name val="Calibri"/><family val="2"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#
        );
        let root = format!(
            r#"{XML_HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{NS_REL}/officeDocument" Target="xl/workbook.xml"/><Relationship Id="rId2" Type="{NS_REL}/extended-properties" Target="docProps/app.xml"/></Relationships>"#
        );
        let app = format!(r#"{XML_HEAD}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>ifcnext-convert {}</Application></Properties>"#, env!("CARGO_PKG_VERSION"));
        let zip = self.zip();
        zip.add("[Content_Types].xml", types.as_bytes())?;
        zip.add("_rels/.rels", root.as_bytes())?;
        zip.add("docProps/app.xml", app.as_bytes())?;
        zip.add("xl/workbook.xml", workbook.as_bytes())?;
        zip.add("xl/_rels/workbook.xml.rels", rels.as_bytes())?;
        zip.add("xl/styles.xml", styles.as_bytes())?;
        self.zip.take().expect("the workbook is open").close()?;
        Ok(warnings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rendered in parallel, a workbook is the one that comes row by row: also
    /// where a table goes on to the next sheet in the middle of an element.
    #[test]
    fn batches_and_rows_write_the_same() {
        let mut d = String::from("#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,$);\n");
        for k in 0..700u64 {
            let i = 100 + 20 * k;
            let name = match k % 4 {
                0 => "$".to_string(),
                1 => format!("'{}'", "long ".repeat(7000)),
                _ => format!("'W <{k}> & _x0041_'"),
            };
            d += &format!("#{i}=IFCWALL('{k:022}',$,{name},$,$,$,$,$,$);\n");
            // from none to four properties; one name twice in a set
            let props: Vec<String> = (0..k % 5).map(|p| format!("#{}", i + 1 + p)).collect();
            for p in 0..k % 5 {
                let value = ["IFCREAL(0.5)", "IFCBOOLEAN(.T.)", "$", "IFCLENGTHMEASURE(2.)"][((k + p) % 4) as usize];
                d += &format!("#{}=IFCPROPERTYSINGLEVALUE('P{}',$,{value},$);\n", i + 1 + p, p % 3);
            }
            if !props.is_empty() {
                d += &format!("#{}=IFCPROPERTYSET('1{k:021}',$,'Set {}',$,({}));\n#{}=IFCRELDEFINESBYPROPERTIES('2{k:021}',$,$,$,(#{i}),#{});\n", i + 10, k % 3, props.join(","), i + 11, i + 10);
            }
        }
        let file = format!("ISO-10303-21;\nHEADER;FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{d}ENDSEC;\nEND-ISO-10303-21;\n");
        let m = ifcnext::Model::from_bytes(file.into_bytes()).unwrap();
        let tables = [Table::Elements, Table::Properties];
        let ds = Dataset::new(&m, &crate::Options::default(), true, &tables).unwrap();
        for max_rows in [2, 7, 100, 257, 701, 702, MAX_ROWS] {
            let write = |in_batches: bool| {
                let mut sink = Sink::Mem(Default::default(), 1 << 30);
                let mut w = Workbook::new(&mut sink);
                w.max_rows = max_rows;
                let mut reports = vec![];
                for t in tables {
                    w.begin_table(t, &ds.columns(t), &ds).unwrap();
                    if in_batches {
                        ds.batches(|records| w.batch(&ds, t, records)).unwrap();
                    } else {
                        ds.rows(t, |cells| w.row(cells)).unwrap();
                    }
                    reports.extend(w.end_table().unwrap().into_iter().map(|r| (r.name, r.rows, r.columns)));
                }
                let warnings = Box::new(w).finish_file().unwrap();
                let Sink::Mem(bytes, _) = sink else { unreachable!() };
                (crate::zip::tests::read(bytes.get_ref()), reports, warnings)
            };
            let (batches, rows) = (write(true), write(false));
            assert!(batches == rows, "{max_rows} rows a sheet: {:?} {:?}", batches.1, rows.1);
            assert_eq!(rows.1.iter().filter(|r| r.0.starts_with("elements")).map(|r| r.1).sum::<u64>(), 701, "the project too");
            assert!(rows.2.iter().any(|w| w.contains("175 cells were longer")), "{:?}", rows.2.last());
        }
    }

    /// A property that is a number in one element and text in another: Excel adds up the numbers.
    #[test]
    fn numbers_stay_numbers_next_to_text() {
        let mut d = String::from("#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,$);\n");
        for (k, value) in ["IFCREAL(2.5)", "IFCLABEL('n/a')", "IFCLABEL('007')", "IFCBOOLEAN(.T.)"].iter().enumerate() {
            let i = 100 + 10 * k;
            d += &format!("#{i}=IFCWALL('{k:022}',$,'W',$,$,$,$,$,$);\n#{}=IFCPROPERTYSINGLEVALUE('Cost',$,{value},$);\n", i + 1);
            d += &format!("#{}=IFCPROPERTYSET('1{k:021}',$,'My',$,(#{}));\n#{}=IFCRELDEFINESBYPROPERTIES('2{k:021}',$,$,$,(#{i}),#{});\n", i + 2, i + 1, i + 3, i + 2);
        }
        let file = format!("ISO-10303-21;\nHEADER;FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{d}ENDSEC;\nEND-ISO-10303-21;\n");
        let m = ifcnext::Model::from_bytes(file.into_bytes()).unwrap();
        let options = |format| crate::Options { format: Some(format), select: Some(vec!["My.Cost".into()]), types: vec!["IfcWall".into()], tables: Some(vec![Table::Elements]), ..Default::default() };
        let book = crate::convert_bytes(&m, &options(crate::Format::Xlsx)).unwrap().0;
        let files = crate::zip::tests::read(&book);
        let sheet = files.iter().find(|f| f.0.contains("sheet1")).map(|f| String::from_utf8_lossy(&f.1).into_owned()).unwrap();
        for cell in [r#"<c r="A2"><v>2.5</v></c>"#, r#"<t xml:space="preserve">n/a</t>"#, r#"<t xml:space="preserve">007</t>"#, r#"<c r="A5" t="b"><v>1</v></c>"#] {
            assert!(sheet.contains(cell), "{cell}: {sheet}");
        }
        let csv = crate::convert_bytes(&m, &options(crate::Format::Csv)).unwrap().0;
        assert_eq!(String::from_utf8(csv).unwrap().lines().collect::<Vec<_>>(), ["My.Cost", "2.5", "n/a", "007", "true"]);
    }

    #[test]
    fn column_names() {
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(25), "Z");
        assert_eq!(col_name(26), "AA");
        assert_eq!(col_name(701), "ZZ");
        assert_eq!(col_name(702), "AAA");
        assert_eq!(col_name(16_383), "XFD");
    }

    #[test]
    fn text_escapes() {
        let mut s = String::new();
        xml_text("a\r\nb<&\u{1}_x0041_", &mut s);
        assert_eq!(s, "a_x000D_\nb&lt;&amp;_x0001__x005F_x0041_");
    }

    #[test]
    fn text_is_escaped() {
        let mut s = String::new();
        xml_text("a<b>&\"c\" \u{1} _x0041_ _xZZ", &mut s);
        assert_eq!(s, "a&lt;b&gt;&amp;&quot;c&quot; _x0001_ _x005F_x0041_ _xZZ");
        assert_eq!(sheet_name("a/b:c*d?e[f]g\\h-long-name-that-goes-on"), "a_b_c_d_e_f_g_h-long-name-that-");
    }
}
