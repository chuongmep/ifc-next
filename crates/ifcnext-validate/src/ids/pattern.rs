//! `xs:pattern` as a [`Regex`]: the regular expressions of XML Schema are
//! close to those of the `regex` crate, but not the same.
//!
//! * They match the whole value; `^` and `$` are plain characters.
//! * `[a-z-[aeiou]]` takes one class away from another (`--` for the crate).
//! * `&&`, `--` and `~~` have no meaning in a class.
//! * `\p{IsBasicLatin}` names a block of Unicode, which the crate does not know.
//! * `\i` and `\c` are the first and the other characters of an XML name.
//! * `.` is any character but a line feed and a carriage return.

use regex::Regex;
use std::fmt::Write;

/// `p` compiled, anchored at both ends.
pub fn xsd_regex(p: &str) -> Result<Regex, String> {
    let wrong = |why: &dyn std::fmt::Display| format!("the pattern {p:?} is not a valid regular expression: {why}");
    let translated = translate(p).map_err(|e| wrong(&e))?;
    regex::RegexBuilder::new(&format!("^(?:{translated})$")).size_limit(1 << 20).build().map_err(|e| wrong(&e))
}

/// `p` in the syntax of the `regex` crate.
fn translate(p: &str) -> Result<String, String> {
    let mut out = String::with_capacity(p.len() + 16);
    // where each open class begins in `out`
    let mut classes: Vec<usize> = Vec::new();
    let mut chars = p.chars().peekable();
    // the last character was the `[` or `[^` that opened a class
    let mut first = false;
    while let Some(c) = chars.next() {
        let opened = std::mem::take(&mut first);
        match c {
            '\\' => {
                let Some(e) = chars.next() else { return Err("it ends with a backslash".into()) };
                match e {
                    'i' => out.push_str("[_:A-Za-z]"),
                    'I' => out.push_str("[^_:A-Za-z]"),
                    'c' => out.push_str("[-._:A-Za-z0-9]"),
                    'C' => out.push_str("[^-._:A-Za-z0-9]"),
                    'p' | 'P' => {
                        let name: String = chars.by_ref().take_while(|&c| c != '}').collect();
                        let name = name.strip_prefix('{').ok_or("\\p needs a name in braces, as \\p{Lu}")?;
                        match name.strip_prefix("Is") {
                            Some(block) => {
                                let (a, b) = block_range(block).ok_or_else(|| format!("unknown block of Unicode {name:?}"))?;
                                let not = if e == 'P' { "^" } else { "" };
                                let _ = write!(out, "[{not}\\x{{{a:X}}}-\\x{{{b:X}}}]");
                            }
                            None => {
                                let _ = write!(out, "\\{e}{{{name}}}");
                            }
                        }
                    }
                    e => out.extend(['\\', e]),
                }
            }
            '[' if classes.is_empty() => {
                classes.push(out.len());
                first = true;
                out.push('[');
            }
            // `[a-z-[aeiou]]`: the class after the hyphen is taken away
            // (from a class in brackets of its own, so that a `^` stays with it)
            '-' if !opened && !classes.is_empty() && chars.peek() == Some(&'[') => {
                chars.next();
                out.insert(classes.last().copied().unwrap_or_default(), '[');
                out.push_str("]--");
                classes.push(out.len());
                first = true;
                out.push('[');
            }
            '^' if opened && !out.ends_with('^') => {
                first = true;
                out.push('^');
            }
            ']' if !classes.is_empty() => {
                classes.pop();
                out.push(']');
            }
            '.' if classes.is_empty() => out.push_str("[^\\n\\r]"),
            '^' | '$' if classes.is_empty() => out.extend(['\\', c]),
            '&' | '~' | '[' | '^' if !classes.is_empty() => out.extend(['\\', c]),
            c => out.push(c),
        }
    }
    Ok(out)
}

/// First and last character of the block that XML Schema calls `Is{name}`.
fn block_range(name: &str) -> Option<(u32, u32)> {
    BLOCKS.iter().find(|b| b.0 == name).map(|b| (b.1, b.2))
}

/// The blocks of XML Schema 1.0 (Unicode 3.1) up to the scripts and symbols
/// that names and codes of a building model are written in.
const BLOCKS: &[(&str, u32, u32)] = &[
    ("BasicLatin", 0x0, 0x7F),
    ("Latin-1Supplement", 0x80, 0xFF),
    ("LatinExtended-A", 0x100, 0x17F),
    ("LatinExtended-B", 0x180, 0x24F),
    ("IPAExtensions", 0x250, 0x2AF),
    ("SpacingModifierLetters", 0x2B0, 0x2FF),
    ("CombiningDiacriticalMarks", 0x300, 0x36F),
    ("Greek", 0x370, 0x3FF),
    ("GreekandCoptic", 0x370, 0x3FF),
    ("Cyrillic", 0x400, 0x4FF),
    ("Armenian", 0x530, 0x58F),
    ("Hebrew", 0x590, 0x5FF),
    ("Arabic", 0x600, 0x6FF),
    ("Syriac", 0x700, 0x74F),
    ("Thaana", 0x780, 0x7BF),
    ("Devanagari", 0x900, 0x97F),
    ("Bengali", 0x980, 0x9FF),
    ("Gurmukhi", 0xA00, 0xA7F),
    ("Gujarati", 0xA80, 0xAFF),
    ("Oriya", 0xB00, 0xB7F),
    ("Tamil", 0xB80, 0xBFF),
    ("Telugu", 0xC00, 0xC7F),
    ("Kannada", 0xC80, 0xCFF),
    ("Malayalam", 0xD00, 0xD7F),
    ("Sinhala", 0xD80, 0xDFF),
    ("Thai", 0xE00, 0xE7F),
    ("Lao", 0xE80, 0xEFF),
    ("Tibetan", 0xF00, 0xFFF),
    ("Myanmar", 0x1000, 0x109F),
    ("Georgian", 0x10A0, 0x10FF),
    ("HangulJamo", 0x1100, 0x11FF),
    ("Ethiopic", 0x1200, 0x137F),
    ("Khmer", 0x1780, 0x17FF),
    ("Mongolian", 0x1800, 0x18AF),
    ("LatinExtendedAdditional", 0x1E00, 0x1EFF),
    ("GreekExtended", 0x1F00, 0x1FFF),
    ("GeneralPunctuation", 0x2000, 0x206F),
    ("SuperscriptsandSubscripts", 0x2070, 0x209F),
    ("CurrencySymbols", 0x20A0, 0x20CF),
    ("LetterlikeSymbols", 0x2100, 0x214F),
    ("NumberForms", 0x2150, 0x218F),
    ("Arrows", 0x2190, 0x21FF),
    ("MathematicalOperators", 0x2200, 0x22FF),
    ("MiscellaneousTechnical", 0x2300, 0x23FF),
    ("EnclosedAlphanumerics", 0x2460, 0x24FF),
    ("BoxDrawing", 0x2500, 0x257F),
    ("BlockElements", 0x2580, 0x259F),
    ("GeometricShapes", 0x25A0, 0x25FF),
    ("MiscellaneousSymbols", 0x2600, 0x26FF),
    ("Dingbats", 0x2700, 0x27BF),
    ("CJKSymbolsandPunctuation", 0x3000, 0x303F),
    ("Hiragana", 0x3040, 0x309F),
    ("Katakana", 0x30A0, 0x30FF),
    ("Bopomofo", 0x3100, 0x312F),
    ("HangulCompatibilityJamo", 0x3130, 0x318F),
    ("EnclosedCJKLettersandMonths", 0x3200, 0x32FF),
    ("CJKCompatibility", 0x3300, 0x33FF),
    ("CJKUnifiedIdeographsExtensionA", 0x3400, 0x4DBF),
    ("CJKUnifiedIdeographs", 0x4E00, 0x9FFF),
    ("HangulSyllables", 0xAC00, 0xD7A3),
    ("PrivateUse", 0xE000, 0xF8FF),
    ("CJKCompatibilityIdeographs", 0xF900, 0xFAFF),
    ("ArabicPresentationForms-A", 0xFB50, 0xFDFF),
    ("CJKCompatibilityForms", 0xFE30, 0xFE4F),
    ("ArabicPresentationForms-B", 0xFE70, 0xFEFF),
    ("HalfwidthandFullwidthForms", 0xFF00, 0xFFEF),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// IFClite issues 5183 and 7400: patterns that XML Schema reads in
    /// another way than most regular expressions.
    #[test]
    fn patterns_as_xml_schema_reads_them() {
        let cases: [(&str, &[&str], &[&str]); 15] = [
            ("[a-z-[aeiou]]+", &["xyz", "b"], &["hello", "a", "-"]),
            ("[a-z-[aeiou-[e]]]+", &["bed"], &["bad"]),
            ("[^a-z-[0-9]]+", &["ABC"], &["abc", "AB1"]),
            (r"\p{IsBasicLatin}+", &["Wall 1"], &["Wänd"]),
            (r"\P{IsBasicLatin}+", &["äö"], &["a"]),
            (r"[\p{IsGreek}\d]+", &["Ω1"], &["O1"]),
            (r"\p{Lu}\p{Nd}", &["W1"], &["w1"]),
            ("US$", &["US$"], &["US"]),
            ("^A", &["^A"], &["A"]),
            ("[$^]+", &["$^"], &["a"]),
            ("[a&&b~~]+", &["a&b~"], &["c"]),
            (r"\i\c*", &["a-1.b"], &["1a"]),
            (r"[\w-]+", &["a-b"], &["a b"]),
            (r"A.B|C\.D|\$", &["AxB", "C.D", "$"], &["CxD", "A\nB", "xAxB"]),
            (r"\[\d{2,3}\]", &["[12]", "[123]"], &["[1]", "12"]),
        ];
        for (p, yes, no) in cases {
            let r = xsd_regex(p).unwrap_or_else(|e| panic!("{e}"));
            for text in yes {
                assert!(r.is_match(text), "{p} should match {text:?} ({r})");
            }
            for text in no {
                assert!(!r.is_match(text), "{p} should not match {text:?} ({r})");
            }
        }
        for bad in ["[a-z", "(", r"\p{IsNoSuchBlock}", "a\\", r"\pL"] {
            let e = xsd_regex(bad).unwrap_err();
            assert!(e.contains("is not a valid regular expression"), "{bad}: {e}");
        }
    }
}
