//! Results as a table for people (`--format table`, and what `elements` prints
//! in a terminal): a header, aligned columns, and how many rows there are.
//! It fits the width of the terminal and shows the first rows only; programs
//! read the other formats.

use std::io::{IsTerminal, Write};

/// Rows shown when nobody says how many.
pub const ROWS: usize = 20;
/// Groups shown: a building has more storeys than fit in [`ROWS`].
pub const GROUPS: usize = 100;
/// The widest a column gets, and the narrowest it is cut to.
const WIDEST: usize = 60;
const NARROWEST: usize = 8;
/// The width when the output is not a terminal.
const PLAIN_WIDTH: usize = 120;

pub struct Table {
    pub columns: Vec<String>,
    /// The first rows.
    pub rows: Vec<Vec<String>>,
    /// Rows there are in all.
    pub total: usize,
    /// How to see the rest, when there are more.
    pub more: &'static str,
}

impl Table {
    pub fn print(&self, out: &mut impl Write) -> std::io::Result<()> {
        out.write_all(self.render(width()).as_bytes())?;
        out.flush()
    }

    /// The table in at most `width` columns of text.
    fn render(&self, width: usize) -> String {
        let clean = |s: &String| s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
        let head: Vec<String> = self.columns.iter().map(clean).collect();
        let rows: Vec<Vec<String>> = self.rows.iter().map(|r| r.iter().map(clean).collect()).collect();
        let is_number: Vec<bool> = (0..head.len()).map(|c| rows.iter().any(|r| !r[c].is_empty()) && rows.iter().all(|r| r[c].is_empty() || r[c].parse::<f64>().is_ok())).collect();
        let natural = |c: usize| rows.iter().map(|r| text_width(&r[c])).chain([text_width(&head[c])]).max().unwrap_or(0).min(WIDEST);
        let widths = fit((0..head.len()).map(natural).collect(), width);

        let shown = widths.len();
        let line = |left: &str, middle: &str, right: &str| format!("{left}{}{right}\n", widths.iter().map(|w| "─".repeat(w + 2)).collect::<Vec<_>>().join(middle));
        let row = |cells: &[String], is_head: bool| {
            let cut = |s: &str, w: usize| if is_head { cut_name(s, w) } else { cut(s, w) };
            let cells: Vec<String> = cells.iter().zip(&widths).enumerate().map(|(c, (s, &w))| pad(cut(s, w), w, is_number[c] && !is_head)).collect();
            format!("│ {} │\n", cells.join(" │ "))
        };
        let mut s = String::new();
        if self.total > 0 && shown > 0 {
            s += &line("┌", "┬", "┐");
            s += &row(&head, true);
            s += &line("├", "┼", "┤");
            rows.iter().for_each(|r| s += &row(r, false));
            s += &line("└", "┴", "┘");
        }
        s += &match (rows.len(), self.total) {
            (_, 1) => "1 row\n".to_string(),
            (n, total) if n >= total => format!("{} rows\n", thousands(total)),
            (n, total) => format!("{} of {} rows. {}\n", thousands(n), thousands(total), self.more),
        };
        if shown < head.len() && self.total > 0 {
            s += &format!("Not shown, too wide: {}. Choose columns with -s\n", head[shown..].join(", "));
        }
        s
    }
}

/// Make `widths` fit in a table of `width`: the last columns go when there is no
/// room for all of them cut short; then the widest give way.
fn fit(mut widths: Vec<usize>, width: usize) -> Vec<usize> {
    let total = |w: &mut dyn Iterator<Item = usize>| w.fold(1, |sum, w| sum + w + 3);
    while widths.len() > 1 && total(&mut widths.iter().map(|&w| w.min(NARROWEST))) > width {
        widths.pop();
    }
    while total(&mut widths.iter().copied()) > width {
        match widths.iter_mut().max() {
            Some(w) if *w > NARROWEST => *w -= 1,
            _ => break,
        }
    }
    widths
}

/// `s` in at most `width` columns, with `…` for the rest.
fn cut(s: &str, width: usize) -> String {
    if text_width(s) <= width {
        return s.to_string();
    }
    let mut used = 1;
    let start = s.chars().take_while(|&c| {
        used += char_width(c);
        used <= width
    });
    start.chain(['…']).collect()
}

/// The name of a column in at most `width`: of `Pset_DoorCommon.FireRating` the
/// end says more than the start.
fn cut_name(s: &str, width: usize) -> String {
    if !s.contains('.') || text_width(s) <= width {
        return cut(s, width);
    }
    let backwards: String = cut(&s.chars().rev().collect::<String>(), width);
    backwards.chars().rev().collect()
}

/// `text` with spaces up to `width`.
fn pad(text: String, width: usize, to_the_right: bool) -> String {
    let space = " ".repeat(width.saturating_sub(text_width(&text)));
    if to_the_right {
        space + &text
    } else {
        text + &space
    }
}

fn text_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// Columns a character takes in a terminal: none for marks put on the one
/// before it, two for Chinese, Japanese, Korean and emoji.
fn char_width(c: char) -> usize {
    match c as u32 {
        0x300..=0x36F | 0x200B..=0x200F | 0xFE00..=0xFE0F => 0,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1FAFF | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// `1234567` as `1,234,567`.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut s = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            s.push(',');
        }
        s.push(c);
    }
    s
}

/// A number for reading: four decimals are enough, unless it is very small.
pub fn short_number(text: String) -> String {
    match text.parse::<f64>() {
        Ok(n) if text.len() > 8 && text.contains('.') && n.abs() >= 0.001 && n.abs() < 1e15 => {
            let s = format!("{n:.4}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        _ => text,
    }
}

/// Whether somebody reads the output in a terminal.
pub fn is_read_by_people() -> bool {
    std::io::stdout().is_terminal()
}

/// The width to fill: of the terminal, or `COLUMNS` when that is set.
fn width() -> usize {
    let set = std::env::var("COLUMNS").ok().and_then(|c| c.trim().parse().ok());
    set.or_else(terminal_width).filter(|&w| w > 0).unwrap_or(PLAIN_WIDTH)
}

#[cfg(windows)]
fn terminal_width() -> Option<usize> {
    use std::os::windows::io::AsRawHandle;
    /// `CONSOLE_SCREEN_BUFFER_INFO`, all of it 16-bit numbers.
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        size_and_cursor: [i16; 4],
        attributes: u16,
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
        most: [i16; 2],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleScreenBufferInfo(output: *mut std::ffi::c_void, info: *mut Info) -> i32;
    }
    let mut info = Info::default();
    // SAFETY: the handle is this process's (or none: then it fails), and `info` is what the call fills.
    let ok = unsafe { GetConsoleScreenBufferInfo(std::io::stdout().as_raw_handle(), &mut info) };
    if ok == 0 {
        return None;
    }
    usize::try_from(i32::from(info.right) - i32::from(info.left) + 1).ok()
}

#[cfg(unix)]
fn terminal_width() -> Option<usize> {
    let mut size = libc::winsize { ws_row: 0, ws_col: 0, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: the call writes a `winsize` to `size`, or fails.
    let failed = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ as _, &mut size) };
    (failed == 0).then_some(size.ws_col as usize)
}

#[cfg(not(any(windows, unix)))]
fn terminal_width() -> Option<usize> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(columns: &[&str], rows: &[&[&str]], total: usize) -> Table {
        let own = |r: &[&str]| r.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Table { columns: own(columns), rows: rows.iter().map(|r| own(r)).collect(), total, more: "More: -l 100" }
    }

    #[test]
    fn columns_line_up() {
        let t = table(&["id", "name", "area"], &[&["9", "Façade nord", "2.5"], &["1200", "外壁\n2", ""]], 1234);
        let want = "\
┌──────┬─────────────┬──────┐
│ id   │ name        │ area │
├──────┼─────────────┼──────┤
│    9 │ Façade nord │  2.5 │
│ 1200 │ 外壁 2      │      │
└──────┴─────────────┴──────┘
2 of 1,234 rows. More: -l 100
";
        assert_eq!(t.render(80), want);
    }

    #[test]
    fn it_fits_the_terminal() {
        let long = "x".repeat(200);
        let t = table(&["id", "name", "storey", "type_name"], &[&["1", &long, &long, "ab"]], 1);
        for width in [30, 40, 80, 120, 400] {
            let s = t.render(width);
            let drawn: Vec<usize> = s.lines().filter(|l| l.contains(['│', '─'])).map(text_width).collect();
            assert!(drawn.iter().all(|&w| w <= width && w == drawn[0]), "{width}\n{s}");
            assert!(s.contains('…') && s.contains("\n1 row\n"), "{s}");
        }
        assert!(t.render(30).contains("Not shown, too wide: type_name."), "{}", t.render(30));
        // narrower than anything can be: still a table
        assert!(t.render(1).contains("│  1 │"), "{}", t.render(1));
        assert_eq!(table(&["id"], &[], 0).render(80), "0 rows\n");
    }

    #[test]
    fn a_property_keeps_its_name() {
        let t = table(&["id", "Pset_DoorCommon.FireRating", "a long name without a set"], &[&["1", "REI60", "x"]], 1);
        assert!(t.render(42).contains("│ …mon.FireRating │ a long name wi… │"), "{}", t.render(42));
    }

    #[test]
    fn numbers_for_reading() {
        for (n, want) in [("2.500000000001", "2.5"), ("12.3456789012", "12.3457"), ("0.000012345678", "0.000012345678"), ("1200", "1200"), ("3000.0000001", "3000"), ("2 HR", "2 HR"), ("123456789012", "123456789012")] {
            assert_eq!(short_number(n.to_string()), want);
        }
        assert_eq!([0, 999, 1000, 1234567].map(thousands), ["0", "999", "1,000", "1,234,567"]);
    }
}
