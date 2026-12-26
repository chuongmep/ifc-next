//! ISO 10303-21 lexing: statement indexing, argument decoding, string decoding.

use crate::{attr, bail, Error, Result};
use memchr::{memchr, memchr2, memchr3, memmem};
use std::borrow::Cow;

/// A decoded STEP parameter. Strings, enums and binaries borrow the file buffer.
#[derive(Debug, Clone, PartialEq)]
pub enum Value<'a> {
    /// `$`
    Null,
    /// `*`
    Derived,
    /// Integer.
    Int(i64),
    /// Real number.
    Real(f64),
    /// Raw string contents (still STEP-encoded; see [`Value::as_str`]).
    Str(&'a [u8]),
    /// `.ENUM.` without the dots.
    Enum(&'a [u8]),
    /// `"0ABC"` binary without the quotes.
    Binary(&'a [u8]),
    /// Entity reference `#id`.
    Ref(u64),
    /// Aggregate `( ... )`.
    List(Vec<Value<'a>>),
    /// `IFCLABEL('x')` style typed parameter.
    Typed(&'a [u8], Box<Value<'a>>),
}

impl<'a> Value<'a> {
    #[inline]
    fn inner(&self) -> &Value<'a> {
        match self {
            Value::Typed(_, v) => v.inner(),
            v => v,
        }
    }
    /// Numeric value (integers converted; typed values unwrapped).
    pub fn as_f64(&self) -> Option<f64> {
        match self.inner() {
            Value::Int(i) => Some(*i as f64),
            Value::Real(r) => Some(*r),
            _ => None,
        }
    }
    /// Integer value (reals without a fraction are accepted).
    pub fn as_int(&self) -> Option<i64> {
        match self.inner() {
            Value::Int(i) => Some(*i),
            Value::Real(r) if r.fract() == 0.0 => Some(*r as i64),
            _ => None,
        }
    }
    /// Referenced id of `#id`.
    pub fn as_ref(&self) -> Option<u64> {
        match self.inner() {
            Value::Ref(r) => Some(*r),
            _ => None,
        }
    }
    /// Items of a list.
    pub fn as_list(&self) -> Option<&[Value<'a>]> {
        match self.inner() {
            Value::List(l) => Some(l),
            _ => None,
        }
    }
    /// Enumeration value without the dots, e.g. `NOTDEFINED`.
    pub fn as_enum(&self) -> Option<&'a str> {
        match self.inner() {
            Value::Enum(e) => std::str::from_utf8(e).ok(),
            _ => None,
        }
    }
    /// `.T.` / `.F.` (`.U.` and anything else yields `None`).
    pub fn as_bool(&self) -> Option<bool> {
        match self.as_enum()? {
            "T" | "TRUE" => Some(true),
            "F" | "FALSE" => Some(false),
            _ => None,
        }
    }
    /// Decoded string value (handles `''`, `\X\`, `\X2\`, `\X4\`, `\S\`, `\P.\`).
    pub fn as_str(&self) -> Option<Cow<'a, str>> {
        match self.inner() {
            Value::Str(s) => Some(decode_string(s)),
            _ => None,
        }
    }
    /// Type name of a typed parameter, e.g. `IFCLABEL`.
    pub fn type_name(&self) -> Option<&'a str> {
        match self {
            Value::Typed(t, _) => std::str::from_utf8(t).ok(),
            _ => None,
        }
    }
    /// Whether this is `$` or `*`.
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null | Value::Derived)
    }
    /// List of numbers, e.g. coordinates.
    pub fn as_f64s(&self) -> Option<Vec<f64>> {
        self.as_list()?.iter().map(|v| v.as_f64()).collect()
    }
    /// List of references.
    pub fn as_refs(&self) -> Vec<u64> {
        self.as_list().map(|l| l.iter().filter_map(|v| v.as_ref()).collect()).unwrap_or_default()
    }
}

/// A real as STEP writes it, always with a `.` so that it reads back as a
/// real: `3.0`, `0.25`, `1.E15`, `-2.5E20`. STEP has no infinity or NaN: a
/// non-finite value is written `$` (unset).
fn write_real(f: &mut std::fmt::Formatter<'_>, r: f64) -> std::fmt::Result {
    if !r.is_finite() {
        f.write_str("$")
    } else if r.abs() >= 1e15 {
        // `{:E}` gives the shortest round-tripping mantissa: `1E15`, `1.5E20`
        let s = format!("{r:E}");
        match s.split_once('E') {
            Some((m, e)) if !m.contains('.') => write!(f, "{m}.E{e}"),
            _ => f.write_str(&s),
        }
    } else if r.fract() == 0.0 {
        write!(f, "{r:.1}")
    } else {
        write!(f, "{r}")
    }
}

impl std::fmt::Display for Value<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Null => f.write_str("$"),
            Value::Derived => f.write_str("*"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Real(r) => write_real(f, *r),
            Value::Str(s) => write!(f, "'{}'", String::from_utf8_lossy(s)),
            Value::Enum(e) => write!(f, ".{}.", String::from_utf8_lossy(e)),
            Value::Binary(b) => write!(f, "\"{}\"", String::from_utf8_lossy(b)),
            Value::Ref(r) => write!(f, "#{r}"),
            Value::List(l) => {
                f.write_str("(")?;
                for (i, v) in l.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    write!(f, "{v}")?;
                }
                f.write_str(")")
            }
            Value::Typed(t, v) => write!(f, "{}({v})", String::from_utf8_lossy(t)),
        }
    }
}

// ---------------------------------------------------------------- strings

fn hex(b: u8) -> Option<u32> {
    (b as char).to_digit(16)
}

/// ISO-8859-1 (Latin-1) bytes as a string: every byte is its own code point.
fn latin1(raw: &[u8]) -> String {
    raw.iter().map(|&b| b as char).collect()
}

/// ISO 8859-2, -3, -4 and -9 from A0 on: Latin alphabets, whose letters follow no rule.
const LATIN_2: &str = "\u{a0}Ą˘Ł¤ĽŚ§¨ŠŞŤŹ\u{ad}ŽŻ°ą˛ł´ľśˇ¸šşťź˝žżŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢßŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙";
const LATIN_3: &str = "\u{a0}Ħ˘£¤\u{fffd}Ĥ§¨İŞĞĴ\u{ad}\u{fffd}Ż°ħ²³´µĥ·¸ışğĵ½\u{fffd}żÀÁÂ\u{fffd}ÄĊĈÇÈÉÊËÌÍÎÏ\u{fffd}ÑÒÓÔĠÖ×ĜÙÚÛÜŬŜßàáâ\u{fffd}äċĉçèéêëìíîï\u{fffd}ñòóôġö÷ĝùúûüŭŝ˙";
const LATIN_4: &str = "\u{a0}ĄĸŖ¤ĨĻ§¨ŠĒĢŦ\u{ad}Ž¯°ą˛ŗ´ĩļˇ¸šēģŧŊžŋĀÁÂÃÄÅÆĮČÉĘËĖÍÎĪĐŅŌĶÔÕÖ×ØŲÚÛÜŨŪßāáâãäåæįčéęëėíîīđņōķôõö÷øųúûüũū˙";
const LATIN_5: &str = "\u{a0}¡¢£¤¥¦§¨©ª«¬\u{ad}®¯°±²³´µ¶·¸¹º»¼½¾¿ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏĞÑÒÓÔÕÖ×ØÙÚÛÜİŞßàáâãäåæçèéêëìíîïğñòóôõö÷øùúûüışÿ";

/// The character of byte `b` (A0 to FF) in the part of ISO 8859 that `\P?\`
/// names: `A` is ISO 8859-1, `I` is ISO 8859-9. What a part does not define is
/// U+FFFD, and an unknown part is read as the first.
fn code_page(page: u8, b: u8) -> u32 {
    let c = u32::from(b);
    let of = |table: &str| c.checked_sub(0xA0).and_then(|i| table.chars().nth(i as usize)).map_or(c, u32::from);
    match (page, b) {
        (_, ..0xA0) => c,
        (b'B', _) => of(LATIN_2),
        (b'C', _) => of(LATIN_3),
        (b'D', _) => of(LATIN_4),
        // Cyrillic
        (b'E', 0xA0 | 0xAD) => c,
        (b'E', 0xF0) => 0x2116,
        (b'E', 0xFD) => 0xA7,
        (b'E', _) => 0x400 + c - 0xA0,
        // Arabic
        (b'F', 0xA0 | 0xA4 | 0xAD) => c,
        (b'F', 0xAC | 0xBB | 0xBF | 0xC1..=0xDA | 0xE0..=0xF2) => 0x600 + c - 0xA0,
        // Greek
        (b'G', 0xA1) => 0x2018,
        (b'G', 0xA2) => 0x2019,
        (b'G', 0xA4) => 0x20AC,
        (b'G', 0xA5) => 0x20AF,
        (b'G', 0xAA) => 0x37A,
        (b'G', 0xAF) => 0x2015,
        (b'G', 0xA0 | 0xA3 | 0xA6..=0xA9 | 0xAB..=0xAD | 0xB0..=0xB3 | 0xB7 | 0xBB | 0xBD) => c,
        (b'G', 0xB4..=0xD1 | 0xD3..=0xFE) => 0x370 + c - 0xA0,
        // Hebrew
        (b'H', 0xAA) => 0xD7,
        (b'H', 0xBA) => 0xF7,
        (b'H', 0xDF) => 0x2017,
        (b'H', 0xE0..=0xFA) => 0x5D0 + c - 0xE0,
        (b'H', 0xFD | 0xFE) => 0x200E + c - 0xFD,
        (b'H', 0xA0 | 0xA2..=0xBE) => c,
        (b'I', _) => of(LATIN_5),
        (b'F'..=b'H', _) => 0xFFFD,
        _ => c,
    }
}

/// Decode an ISO 10303-21 string body into UTF-8.
///
/// Raw non-ASCII bytes are not allowed by the standard, but old exporters
/// write them anyway: they are taken as UTF-8 when the string is valid
/// UTF-8, otherwise as ISO-8859-1 (the standard's default code page).
pub fn decode_string(raw: &[u8]) -> Cow<'_, str> {
    // escape sequences are pure ASCII, so the raw bytes decide the encoding
    let utf8 = std::str::from_utf8(raw).is_ok();
    if memchr(b'\\', raw).is_none() && memchr(b'\'', raw).is_none() {
        return match std::str::from_utf8(raw) {
            Ok(s) => Cow::Borrowed(s),
            Err(_) => Cow::Owned(latin1(raw)),
        };
    }
    let mut out: Vec<u8> = Vec::with_capacity(raw.len());
    let push = |out: &mut Vec<u8>, c: u32| {
        if let Some(ch) = char::from_u32(c) {
            let mut b = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut b).as_bytes());
        }
    };
    // the alphabet of `\S\`, until the end of the string
    let mut page = b'A';
    let n = raw.len();
    let mut i = 0;
    while i < n {
        let c = raw[i];
        if c == b'\'' && i + 1 < n && raw[i + 1] == b'\'' {
            out.push(b'\'');
            i += 2;
        } else if c == b'\\' {
            let rest = &raw[i..];
            if rest.starts_with(b"\\\\") {
                out.push(b'\\');
                i += 2;
            } else if rest.len() >= 4 && rest.starts_with(b"\\S\\") && rest[3].is_ascii() {
                // \S\ applies to the next character; an apostrophe or a
                // backslash is itself written doubled (`''`, `\\`)
                let doubled = matches!(rest[3], b'\'' | b'\\') && rest.get(4) == Some(&rest[3]);
                push(&mut out, code_page(page, rest[3] + 128));
                i += if doubled { 5 } else { 4 };
            } else if rest.len() >= 4 && rest[1] == b'P' && rest[3] == b'\\' {
                page = rest[2];
                i += 4;
            } else if rest.len() >= 5 && rest.starts_with(b"\\X\\") {
                match (hex(rest[3]), hex(rest[4])) {
                    (Some(a), Some(b)) => push(&mut out, a * 16 + b),
                    _ => out.extend_from_slice(&rest[..5]),
                }
                i += 5;
            } else if rest.starts_with(b"\\X2\\") || rest.starts_with(b"\\X4\\") {
                let w = if rest[2] == b'2' { 4 } else { 8 };
                let mut j = 4;
                let mut units: Vec<u32> = Vec::new();
                while j + w <= rest.len() && rest[j] != b'\\' {
                    let mut v = 0u32;
                    for k in 0..w {
                        v = v * 16 + hex(rest[j + k]).unwrap_or(0);
                    }
                    units.push(v);
                    j += w;
                }
                if w == 4 {
                    let u16s: Vec<u16> = units.iter().map(|&u| u as u16).collect();
                    for ch in char::decode_utf16(u16s) {
                        push(&mut out, ch.map(|c| c as u32).unwrap_or(0xFFFD));
                    }
                } else {
                    units.into_iter().for_each(|u| push(&mut out, u));
                }
                // skip the terminating \X0\
                i += if rest[j..].starts_with(b"\\X0\\") { j + 4 } else { j };
            } else if rest.starts_with(b"\\N\\") {
                out.push(b'\n');
                i += 3;
            } else {
                out.push(b'\\');
                i += 1;
            }
        } else if !utf8 && c >= 0x80 {
            push(&mut out, c as u32);
            i += 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    Cow::Owned(String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

// ---------------------------------------------------------------- arguments

/// White space between tokens. Vertical tabs and form feeds are outside the
/// alphabet of the standard, but some exporters put page breaks in; other
/// control bytes stay an error (a block of zeros is a damaged file).
#[inline]
pub(crate) fn is_ws(c: u8) -> bool {
    c == b' ' || matches!(c, b'\t'..=b'\r')
}
#[inline]
fn is_kw(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

/// Maximum nesting depth of aggregates and typed parameters accepted by
/// [`parse_args`]. Real IFC files nest a handful of levels; the cap keeps
/// hostile input (thousands of `(`) from overflowing the stack, both while
/// parsing and in every recursive walk over the resulting [`Value`]s
/// (`Display`, `Drop`, JSON conversion, ...).
pub const MAX_NESTING: usize = 256;

/// Parse a parenthesised argument list such as `('a',#1,(1.,2.),$)`.
///
/// Values nested deeper than [`MAX_NESTING`] levels are rejected with an
/// error, and so is anything but whitespace and comments after the closing
/// `)` (such as a following statement when its `;` is missing).
pub fn parse_args(s: &[u8]) -> Result<Vec<Value<'_>>> {
    let mut p = Parser { s, i: 0, depth: 0, too_deep: false };
    match p.value() {
        Ok(Value::List(v)) => {
            p.ws();
            if p.i < s.len() {
                let rest = &s[p.i..s.len().min(p.i + 60)];
                bail!("unexpected `{}` after the argument list at offset {} (missing `;`?)", String::from_utf8_lossy(rest), p.i);
            }
            Ok(v)
        }
        Ok(_) => bail!("argument list expected"),
        Err(at) if p.too_deep => bail!("values nested deeper than {MAX_NESTING} levels at offset {at}"),
        Err(at) => bail!("syntax error at offset {at} in `{}`", String::from_utf8_lossy(&s[..s.len().min(120)])),
    }
}

/// One token of an argument list read by [`Scan`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Tok<'a> {
    /// `(`
    Open,
    /// `)`
    Close,
    /// Integer.
    Int(i64),
    /// Real number.
    Real(f64),
    /// Entity reference `#id`.
    Ref(u64),
    /// `$`
    Null,
    /// `.ENUM.` without the dots.
    Enum(&'a [u8]),
    /// Anything else (a string, a typed value, `*`, a syntax error): the
    /// scan cannot go on, the caller decodes the entity with [`parse_args`].
    Other,
}

/// Reads the tokens of an argument list (`raw_args` of an entity) one by one,
/// without building [`Value`]s: for the long lists of numbers and references
/// that geometry is made of (face sets, breps), where a `Vec` per list costs
/// more than the numbers. Commas, whitespace and comments are skipped.
pub(crate) struct Scan<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Scan<'a> {
    pub(crate) fn new(raw: &'a [u8]) -> Scan<'a> {
        Scan { s: raw, i: 0 }
    }

    /// Whether the statement's `;` is next: for a scan that starts at an
    /// entity's arguments and was not told where they end
    /// ([`Entity::args_text`](crate::Entity::args_text)).
    #[inline]
    pub(crate) fn at_end(&self) -> bool {
        self.s.get(skip_ws(self.s, self.i, self.s.len())) == Some(&b';')
    }

    /// The next token; `None` at the end of the text.
    #[inline]
    pub(crate) fn next(&mut self) -> Option<Tok<'a>> {
        let s = self.s;
        let mut i = self.i;
        loop {
            i = skip_ws(s, i, s.len());
            if s.get(i) == Some(&b',') {
                i += 1;
            } else {
                break;
            }
        }
        let start = i;
        let tok = match *s.get(i)? {
            b'(' => {
                i += 1;
                Tok::Open
            }
            b')' => {
                i += 1;
                Tok::Close
            }
            b'$' => {
                i += 1;
                Tok::Null
            }
            b'#' => {
                i += 1;
                let mut v: u64 = 0;
                while i < s.len() && s[i].is_ascii_digit() {
                    match v.checked_mul(10).and_then(|v| v.checked_add((s[i] - b'0') as u64)) {
                        Some(x) => v = x,
                        None => return Some(Tok::Other),
                    }
                    i += 1;
                }
                if i == start + 1 {
                    return Some(Tok::Other);
                }
                Tok::Ref(v)
            }
            b'.' if s.get(i + 1).is_some_and(|c| !c.is_ascii_digit()) => match memchr(b'.', &s[i + 1..]) {
                Some(r) => {
                    i += r + 2;
                    Tok::Enum(&s[start + 1..i - 1])
                }
                None => return Some(Tok::Other),
            },
            b'-' | b'+' | b'0'..=b'9' => {
                if let Some((tok, end)) = plain_number(s, i) {
                    self.i = end;
                    return Some(tok);
                }
                i += 1;
                let mut real = false;
                while i < s.len() {
                    match s[i] {
                        b'0'..=b'9' | b'+' | b'-' => {}
                        b'.' | b'e' | b'E' => real = true,
                        _ => break,
                    }
                    i += 1;
                }
                // SAFETY: only ASCII number characters were accepted above.
                let txt = unsafe { std::str::from_utf8_unchecked(&s[start..i]) };
                match if real { None } else { txt.parse::<i64>().ok() } {
                    Some(v) => Tok::Int(v),
                    None => match txt.parse::<f64>() {
                        Ok(v) => Tok::Real(v),
                        Err(_) => return Some(Tok::Other),
                    },
                }
            }
            _ => return Some(Tok::Other),
        };
        self.i = i;
        Some(tok)
    }
}

/// 1 / 10^k for k in 0..20 as `(r, e)`: `r / 2^e`, with the 64 bits of `r`
/// cut off, not rounded, and its highest bit set.
const INVERSE_POW10: [(u64, i32); 20] = {
    let mut t = [(0, 0); 20];
    let (mut k, mut p) = (0, 1u128);
    while k < 20 {
        let q = (1u128 << 127) / p;
        let cut = 64 - q.leading_zeros();
        t[k] = ((q >> cut) as u64, 127 - cut as i32);
        p *= 10;
        k += 1;
    }
    t
};

/// `digits / 10^k` (k < 20) rounded as `str::parse` rounds it; `None` when
/// the 64 bits computed do not tell which way that is.
#[inline]
fn decimal(digits: u64, k: usize) -> Option<f64> {
    if digits == 0 {
        return Some(0.0);
    }
    let (r, e) = INVERSE_POW10[k];
    let lz = digits.leading_zeros();
    let p = (digits << lz) as u128 * r as u128;
    let up = (p >> 127 == 0) as u32;
    // the quotient is at least m, and less than m + 3 (`r` was cut off)
    let m = (p >> (64 - up)) as u64;
    let rest = m & 0x7ff;
    if (0x3fe..=0x400).contains(&rest) {
        return None; // half way between two numbers, or too close to it
    }
    let m = (m >> 11) + (rest > 0x400) as u64;
    let exp = 64 - up as i32 - lz as i32 - e + 11;
    // m is at most 2^53 and the power of two is in range: exact
    Some(m as f64 * f64::from_bits(((1023 + exp) as u64) << 52))
}

/// The number starting at `s[i]` and where it ends, when it is a plain
/// `-123` or `-1.25` of at most 19 digits: the value is that of
/// `str::parse`. `None` for any other, or when [`decimal`] cannot tell.
#[inline]
fn plain_number(s: &[u8], mut i: usize) -> Option<(Tok<'static>, usize)> {
    let negative = s[i] == b'-';
    i += (negative || s[i] == b'+') as usize;
    let (first, mut value, mut point) = (i, 0u64, None);
    loop {
        // the text ends in the middle of a number: not a whole argument list
        match *s.get(i)? {
            // wraps after 19 digits: such a number is refused below
            c @ b'0'..=b'9' => value = value.wrapping_mul(10).wrapping_add((c - b'0') as u64),
            b'.' if point.is_none() => point = Some(i),
            b'.' | b'+' | b'-' | b'e' | b'E' => return None,
            _ => break,
        }
        i += 1;
    }
    let digits = i - first - point.is_some() as usize;
    if digits == 0 || digits > 19 {
        return None;
    }
    let tok = match point {
        None if digits > 18 => return None, // may not fit an i64
        None => Tok::Int(if negative { -(value as i64) } else { value as i64 }),
        Some(p) => {
            let x = decimal(value, i - p - 1)?;
            Tok::Real(if negative { -x } else { x })
        }
    };
    Some((tok, i))
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    /// Number of `value` calls currently on the stack.
    depth: usize,
    /// Set when parsing stopped because of [`MAX_NESTING`].
    too_deep: bool,
}

impl<'a> Parser<'a> {
    #[inline]
    fn ws(&mut self) {
        self.i = skip_ws(self.s, self.i, self.s.len());
    }

    fn value(&mut self) -> std::result::Result<Value<'a>, usize> {
        if self.depth >= MAX_NESTING {
            self.too_deep = true;
            return Err(self.i);
        }
        self.depth += 1;
        let r = self.value_inner();
        self.depth -= 1;
        r
    }

    #[expect(clippy::too_many_lines, reason = "one arm per kind of value; a hot path")]
    fn value_inner(&mut self) -> std::result::Result<Value<'a>, usize> {
        self.ws();
        let s = self.s;
        let start = self.i;
        let c = *s.get(start).ok_or(start)?;
        match c {
            b'$' => {
                self.i += 1;
                Ok(Value::Null)
            }
            b'*' => {
                self.i += 1;
                Ok(Value::Derived)
            }
            b'#' => {
                let mut j = start + 1;
                let mut v: u64 = 0;
                while j < s.len() && s[j].is_ascii_digit() {
                    v = v.checked_mul(10).and_then(|v| v.checked_add((s[j] - b'0') as u64)).ok_or(start)?;
                    j += 1;
                }
                if j == start + 1 {
                    return Err(start);
                }
                self.i = j;
                Ok(Value::Ref(v))
            }
            b'\'' => {
                let r = string_end(s, start + 1, s.len()).ok_or(start)?;
                self.i = r + 1;
                Ok(Value::Str(&s[start + 1..r]))
            }
            b'"' => {
                let r = start + 1 + memchr(b'"', &s[start + 1..]).ok_or(start)?;
                self.i = r + 1;
                Ok(Value::Binary(&s[start + 1..r]))
            }
            b'.' => {
                let r = start + 1 + memchr(b'.', &s[start + 1..]).ok_or(start)?;
                self.i = r + 1;
                Ok(Value::Enum(&s[start + 1..r]))
            }
            b'(' => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if s.get(self.i) == Some(&b')') {
                    self.i += 1;
                    return Ok(Value::List(v));
                }
                loop {
                    v.push(self.value()?);
                    self.ws();
                    match s.get(self.i) {
                        Some(b')') => {
                            self.i += 1;
                            return Ok(Value::List(v));
                        }
                        Some(b',') => self.i += 1,
                        // complex entity instances list their partial
                        // entities without separators: `(A(1)B(2))`
                        Some(c) if (c.is_ascii_alphabetic() || *c == b'_') && matches!(v.last(), Some(Value::Typed(..))) => {}
                        _ => return Err(self.i),
                    }
                }
            }
            b'-' | b'+' | b'0'..=b'9' => {
                let mut j = start + 1;
                let mut real = false;
                while j < s.len() {
                    match s[j] {
                        b'0'..=b'9' | b'+' | b'-' => {}
                        b'.' | b'e' | b'E' => real = true,
                        _ => break,
                    }
                    j += 1;
                }
                self.i = j;
                // SAFETY: only ASCII number characters were accepted above.
                let txt = unsafe { std::str::from_utf8_unchecked(&s[start..j]) };
                if !real {
                    if let Ok(i) = txt.parse::<i64>() {
                        return Ok(Value::Int(i));
                    }
                }
                txt.parse::<f64>().map(Value::Real).map_err(|_| start)
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let mut j = start;
                while j < s.len() && is_kw(s[j]) {
                    j += 1;
                }
                let name = &s[start..j];
                self.i = j;
                self.ws();
                if s.get(self.i) != Some(&b'(') {
                    return Err(self.i);
                }
                self.i += 1;
                self.ws();
                let inner = if s.get(self.i) == Some(&b')') {
                    Value::Null
                } else {
                    let mut items = vec![self.value()?];
                    // complex / multi-parameter typed values are kept as a list
                    loop {
                        self.ws();
                        match s.get(self.i) {
                            Some(b',') => {
                                self.i += 1;
                                items.push(self.value()?);
                            }
                            Some(b')') => break,
                            _ => return Err(self.i),
                        }
                    }
                    if items.len() == 1 {
                        items.pop().unwrap()
                    } else {
                        Value::List(items)
                    }
                };
                self.i += 1;
                Ok(Value::Typed(name, Box::new(inner)))
            }
            _ => Err(start),
        }
    }
}

// ---------------------------------------------------------------- statements

/// One indexed `#id=TYPE(args);` statement (byte offsets into the buffer).
#[derive(Clone, Copy, Debug)]
pub(crate) struct StatementStart {
    pub id: u64,
    /// Offset of the leading `#`.
    pub start: usize,
    pub ty: (usize, usize),
}

/// Skip whitespace and `/* */` comments in `buf[i..end]`: the offset of the
/// next token, or `Err` with the offset of a comment still open at `end`.
fn skip_ws_or_open_comment(buf: &[u8], mut i: usize, end: usize) -> std::result::Result<usize, usize> {
    loop {
        while i < end && is_ws(buf[i]) {
            i += 1;
        }
        if i + 1 < end && buf[i] == b'/' && buf[i + 1] == b'*' {
            match memmem::find(&buf[i + 2..end], b"*/") {
                Some(p) => i += p + 4,
                None => return Err(i),
            }
        } else {
            return Ok(i);
        }
    }
}

/// Skip whitespace and comments in `buf[i..end]` (`end` if a comment is
/// still open there).
#[inline]
pub(crate) fn skip_ws(buf: &[u8], i: usize, end: usize) -> usize {
    // most tokens follow the last one at once
    if i < end && buf[i] > b' ' && buf[i] != b'/' {
        return i;
    }
    skip_ws_or_open_comment(buf, i, end).unwrap_or(end)
}

/// Position of the `'` closing the string whose text starts at `from` (after
/// its opening quote); `None` when it is not closed before `end`.
///
/// `''` is an apostrophe in the text, and so is the one of `\S\'` (the
/// character 39 + 128, `§` in ISO 8859-1): the standard has it written once,
/// some exporters double it. `\S\''` is then either that or a string ending in
/// `\S\'`: what follows tells.
#[inline]
pub fn string_end(s: &[u8], from: usize, end: usize) -> Option<usize> {
    let s = &s[..end];
    let mut q = from;
    loop {
        let r = q + memchr(b'\'', s.get(q..)?)?;
        let doubled = s.get(r + 1) == Some(&b'\'');
        if r >= from + 3 && s[r - 3..r] == *b"\\S\\" && opens_escape(&s[from..r - 2]) {
            match (doubled, value_ends(s, r + 1 + usize::from(doubled))) {
                (true, true) => return Some(r + 1),
                // `'C:\S\'`: not an escape, a path whose backslashes are not doubled
                (false, true) => return Some(r),
                (_, false) => q = r + 1 + usize::from(doubled),
            }
        } else if doubled {
            q = r + 2;
        } else {
            return Some(r);
        }
    }
}

/// Whether the backslash that ends `text` begins an escape: it is not the
/// second of a `\\`, nor the one closing `\X0\`, `\N\` or `\PA\`.
#[cold]
fn opens_escape(text: &[u8]) -> bool {
    let before = text.iter().rposition(|&c| c != b'\\').map_or(0, |p| p + 1);
    let run = text.len() - before;
    let head = &text[..before];
    let closes_one = head.ends_with(b"\\X0") || head.ends_with(b"\\N") || (head.len() >= 3 && head[before - 3..before - 1] == *b"\\P");
    (run - usize::from(closes_one)) % 2 == 1
}

/// Whether the text at `i` can follow a value that just ended: `)` or a comma
/// and the start of another value, up to the end of the statement and the next one.
/// Told from the next [`LOOK_AHEAD`] bytes: no if they do not tell.
#[cold]
fn value_ends(s: &[u8], mut i: usize) -> bool {
    // a string of nothing but `\S\'` and open comments asks this at every one
    const LOOK_AHEAD: usize = 1 << 10;
    let cut = s.len() - i > LOOK_AHEAD;
    let s = if cut { &s[..i + LOOK_AHEAD] } else { s };
    let mut closed = false;
    loop {
        i = skip_ws(s, i, s.len());
        match s.get(i) {
            Some(b')') => closed = true,
            Some(b',') => {
                let next = skip_ws(s, i + 1, s.len());
                return match s.get(next) {
                    Some(b'$' | b'*' | b'\'' | b'"' | b'#' | b'(' | b'.') => true,
                    // `, 5` may well be text; a writer puts no space there
                    Some(c) => next == i + 1 && (c.is_ascii_digit() || matches!(c, b'-' | b'+') || s[next..].starts_with(b"IFC")),
                    None => false,
                };
            }
            Some(b';') if closed => return statement_starts(&s[skip_ws(s, i + 1, s.len())..], cut),
            Some(_) => return false,
            None => return !cut,
        }
        i += 1;
    }
}

/// Whether `s`, what follows a `;`, is empty (and not `cut`), an entity, or a keyword:
/// `ENDSEC;`, or an entry of the header such as `FILE_SCHEMA(`.
fn statement_starts(s: &[u8], cut: bool) -> bool {
    let word = s.iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'!')).count();
    match s.first() {
        None => !cut,
        Some(b'#') => true,
        _ => word > 0 && matches!(s.get(skip_ws(s, word, s.len())), Some(b'(' | b';')),
    }
}

/// Position of the `;` closing the statement that starts at `i`, honouring
/// quoted strings (with `''` escapes) and comments.
#[inline]
pub(crate) fn stmt_end(buf: &[u8], mut i: usize, end: usize) -> Option<usize> {
    loop {
        let p = i + memchr3(b'\'', b';', b'/', &buf[i..end])?;
        match buf[p] {
            b';' => return Some(p),
            b'\'' => i = string_end(buf, p + 1, end)? + 1,
            _ => {
                if p + 1 < end && buf[p + 1] == b'*' {
                    i = p + 2 + memmem::find(&buf[p + 2..end], b"*/")? + 2;
                } else {
                    i = p + 1;
                }
            }
        }
    }
}

fn line_of(buf: &[u8], pos: usize) -> usize {
    memchr::memchr_iter(b'\n', &buf[..pos.min(buf.len())]).count() + 1
}

fn err_at(buf: &[u8], pos: usize, what: &str) -> Error {
    Error(format!("{what} at line {} (byte {pos})", line_of(buf, pos)))
}

/// Like [`skip_ws`], but a comment still open at `end` is an error: in the
/// middle of a file the range is a parallel chunk whose boundary then cannot
/// be a real statement boundary, and at its end the comment has swallowed all
/// that follows it. Only after the entity data (`after_data`) is that no loss.
fn skip_ws_checked(buf: &[u8], i: usize, end: usize, part: bool, after_data: bool) -> Result<usize> {
    match skip_ws_or_open_comment(buf, i, end) {
        Ok(i) => Ok(i),
        Err(open) if part || end < buf.len() => Err(err_at(buf, open, "comment crosses a chunk boundary")),
        Err(_) if after_data => Ok(end),
        Err(open) => Err(err_at(buf, open, "unterminated comment")),
    }
}

/// Head of a `#id = TYPE ( ... ) ;` statement.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StmtHead {
    /// The `#id`.
    pub id: u64,
    /// Byte range of the type keyword (as written).
    pub ty: (usize, usize),
    /// Offset of the `(` opening the arguments.
    pub args: usize,
}

/// Parse the head `#id = TYPE (` of the statement whose `#` is at
/// `buf[start]`, looking no further than `end`. On failure: the offset and
/// a description of the problem.
#[inline]
pub(crate) fn stmt_head(buf: &[u8], start: usize, end: usize) -> std::result::Result<StmtHead, (usize, &'static str)> {
    head::<true>(buf, start, end)
}

/// [`stmt_head`]; with `ID = false` the id digits are only skipped (`id`
/// is then 0), for callers that already know the id.
#[inline(always)]
fn head<const ID: bool>(buf: &[u8], start: usize, end: usize) -> std::result::Result<StmtHead, (usize, &'static str)> {
    if start >= end || buf[start] != b'#' {
        return Err((start, "expected '#'"));
    }
    let mut j = start + 1;
    let mut id: u64 = 0;
    while j < end && buf[j].is_ascii_digit() {
        if ID {
            id = id.checked_mul(10).and_then(|v| v.checked_add((buf[j] - b'0') as u64)).ok_or((start, "entity id too large"))?;
        }
        j += 1;
    }
    if j == start + 1 {
        return Err((start, "invalid entity id"));
    }
    j = skip_ws(buf, j, end);
    if j >= end || buf[j] != b'=' {
        return Err((j, "expected '='"));
    }
    let ts = skip_ws(buf, j + 1, end);
    let mut te = ts;
    while te < end && is_kw(buf[te]) {
        te += 1;
    }
    let a0 = skip_ws(buf, te, end);
    if a0 >= end || buf[a0] != b'(' {
        return Err((a0, "expected '('"));
    }
    Ok(StmtHead { id, ty: (ts, te), args: a0 })
}

/// End of the arguments `buf[a0..semi]` without the whitespace before the
/// closing `;`, so that they end with `)`.
#[inline]
fn trim_args(buf: &[u8], a0: usize, semi: usize) -> usize {
    let mut ae = semi;
    while ae > a0 && is_ws(buf[ae - 1]) {
        ae -= 1;
    }
    ae
}

/// [`scan_with`] collecting the statements (tests).
#[cfg(test)]
pub(crate) fn scan(buf: &[u8], i: usize, end: usize, out: &mut Vec<StatementStart>) -> Result<usize> {
    scan_with(buf, i, end, |r| out.push(r))
}

/// Scan `#id=TYPE(...);` statements in `buf[i..end]`, handing each to `f`.
/// Stops at the final `ENDSEC;` (further `DATA;` sections are followed).
/// Returns the stop offset.
///
/// A statement, string or comment still open at `end` is an error. When
/// `end < buf.len()` the range is one chunk of a parallel scan, and the
/// caller then falls back to a sequential scan.
pub(crate) fn scan_with(buf: &[u8], i: usize, end: usize, f: impl FnMut(StatementStart)) -> Result<usize> {
    scan_impl(buf, i, end, false, f)
}

/// [`scan_with`] over a buffer that is only part of the file, so that its
/// end is a chunk boundary too (a comment open there is an error).
pub(crate) fn scan_part(buf: &[u8], i: usize, end: usize, f: impl FnMut(StatementStart)) -> Result<usize> {
    scan_impl(buf, i, end, true, f)
}

fn scan_impl(buf: &[u8], mut i: usize, end: usize, part: bool, mut f: impl FnMut(StatementStart)) -> Result<usize> {
    loop {
        i = skip_ws_checked(buf, i, end, part, false)?;
        if i >= end {
            return Ok(end);
        }
        if buf[i] == b'#' {
            let h = stmt_head(buf, i, end).map_err(|(at, what)| err_at(buf, at, what))?;
            let a1 = stmt_end(buf, h.args, end).ok_or_else(|| err_at(buf, i, "unterminated entity"))?;
            f(StatementStart { id: h.id, start: i, ty: h.ty });
            i = a1 + 1;
        } else if is_word(&buf[..end], i, b"ENDSEC") {
            let e = stmt_end(buf, i, end).ok_or_else(|| err_at(buf, i, "unterminated ENDSEC"))?;
            let n = skip_ws_checked(buf, e + 1, end, part, true)?;
            if is_word(&buf[..end], n, b"DATA") {
                i = stmt_end(buf, n, end).ok_or_else(|| err_at(buf, n, "unterminated DATA"))? + 1;
            } else {
                return Ok(i);
            }
        } else {
            return Err(err_at(buf, i, "unexpected token"));
        }
    }
}

/// Argument range `(a0, a1)` of the statement starting at `start` (its `#`),
/// re-derived lazily so that the index needs to store only the start.
pub(crate) fn args_at(buf: &[u8], start: usize) -> Option<(usize, usize)> {
    let a0 = args_start(buf, start)?;
    let semi = stmt_end(buf, a0, buf.len())?;
    Some((a0, trim_args(buf, a0, semi)))
}

/// Offset of the `(` opening the arguments of the statement at `buf[start]`.
#[inline]
pub(crate) fn args_start(buf: &[u8], start: usize) -> Option<usize> {
    // `#id=TYPE(`: the first `(`, unless a comment before it has one
    let text = buf.get(start..)?;
    if text.first() == Some(&b'#') {
        let p = memchr2(b'(', b'/', text)?;
        if text[p] == b'(' {
            return Some(start + p);
        }
    }
    Some(head::<false>(buf, start, buf.len()).ok()?.args)
}

/// Parsed HEADER section.
#[derive(Debug, Default, Clone)]
pub struct Header {
    /// FILE_DESCRIPTION description.
    pub description: Vec<String>,
    /// FILE_DESCRIPTION implementation level, e.g. `2;1`.
    pub implementation_level: String,
    /// FILE_NAME name.
    pub name: String,
    /// FILE_NAME time stamp (as written).
    pub time_stamp: String,
    /// FILE_NAME authors.
    pub author: Vec<String>,
    /// FILE_NAME organizations.
    pub organization: Vec<String>,
    /// FILE_NAME preprocessor version.
    pub preprocessor_version: String,
    /// FILE_NAME originating system.
    pub originating_system: String,
    /// FILE_NAME authorization.
    pub authorization: String,
    /// FILE_SCHEMA identifiers, e.g. `IFC4`.
    pub schemas: Vec<String>,
}

fn string_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::List(l)) => l.iter().filter_map(|x| x.as_str().map(|s| s.into_owned())).collect(),
        Some(x) => x.as_str().map(|s| vec![s.into_owned()]).unwrap_or_default(),
        None => vec![],
    }
}

/// Whether `word`, a keyword of the file's structure, is at `buf[i]`, in any
/// case: the standard has them in capitals, some exporters do not.
#[inline]
fn is_word(buf: &[u8], i: usize, word: &[u8]) -> bool {
    buf.get(i..i + word.len()).is_some_and(|b| b.eq_ignore_ascii_case(word))
}

/// Parse the header; returns it with the offset where DATA content starts.
///
/// A leading UTF-8 byte order mark is skipped; offsets stay relative to the
/// whole buffer.
pub(crate) fn parse_header(buf: &[u8]) -> Result<(Header, usize)> {
    let bom = if buf.starts_with(b"\xEF\xBB\xBF") { 3 } else { 0 };
    let mut i = skip_ws(buf, bom, buf.len());
    if buf.starts_with(b"PK\x03\x04") || buf.starts_with(b"\x1f\x8b") {
        bail!("this file is packed (zip or gzip): unpack it to an .ifc file first");
    }
    if !is_word(buf, i, b"ISO-10303-21") {
        bail!("not a STEP file: missing ISO-10303-21 signature");
    }
    i = stmt_end(buf, i, buf.len()).ok_or_else(|| err_at(buf, i, "bad signature"))? + 1;
    i = skip_ws(buf, i, buf.len());
    if !is_word(buf, i, b"HEADER") {
        bail!("missing HEADER section");
    }
    i = stmt_end(buf, i, buf.len()).ok_or_else(|| err_at(buf, i, "bad HEADER"))? + 1;
    let mut h = Header::default();
    loop {
        i = skip_ws(buf, i, buf.len());
        if i >= buf.len() {
            bail!("unterminated HEADER section");
        }
        let e = stmt_end(buf, i, buf.len()).ok_or_else(|| err_at(buf, i, "unterminated header entry"))?;
        if is_word(buf, i, b"ENDSEC") {
            i = e + 1;
            break;
        }
        let mut k = i;
        while k < e && is_kw(buf[k]) {
            k += 1;
        }
        let name = buf[i..k].to_ascii_uppercase();
        let a0 = skip_ws(buf, k, e);
        let args = parse_args(&buf[a0..e]).map_err(|er| err_at(buf, i, &er.0))?;
        match name.as_slice() {
            b"FILE_DESCRIPTION" => {
                h.description = string_list(args.first());
                h.implementation_level = attr::text(&args, 1).unwrap_or_default();
            }
            b"FILE_NAME" => {
                h.name = attr::text(&args, 0).unwrap_or_default();
                h.time_stamp = attr::text(&args, 1).unwrap_or_default();
                h.author = string_list(args.get(2));
                h.organization = string_list(args.get(3));
                h.preprocessor_version = attr::text(&args, 4).unwrap_or_default();
                h.originating_system = attr::text(&args, 5).unwrap_or_default();
                h.authorization = attr::text(&args, 6).unwrap_or_default();
            }
            b"FILE_SCHEMA" => h.schemas = string_list(args.first()),
            _ => {}
        }
        i = e + 1;
    }
    i = skip_ws(buf, i, buf.len());
    if !is_word(buf, i, b"DATA") {
        bail!("missing DATA section (line {})", line_of(buf, i));
    }
    let d = stmt_end(buf, i, buf.len()).ok_or_else(|| err_at(buf, i, "bad DATA"))? + 1;
    Ok((h, d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_reads_tokens_without_values() {
        let mut s = Scan::new(b"( (1, -2.5 ,3.E-2), #12 ,$, .T. , /* c */ ( ) )");
        let mut toks = vec![];
        while let Some(t) = s.next() {
            toks.push(t);
        }
        use Tok::*;
        assert_eq!(toks, [Open, Open, Int(1), Real(-2.5), Real(0.03), Close, Ref(12), Null, Enum(b"T"), Open, Close, Close]);
        // what it does not read stops the scan: the caller decodes the entity instead
        for raw in [&b"('a')"[..], b"(IFCLABEL('x'))", b"(*)", b"(#)", b"(.T)", b"(1.2.3)"] {
            let mut s = Scan::new(raw);
            assert_eq!(s.next(), Some(Open));
            assert_eq!(s.next(), Some(Other), "{}", String::from_utf8_lossy(raw));
            assert_eq!(s.next(), Some(Other), "it stays there");
        }
        assert_eq!(Scan::new(b"  ").next(), None);
    }

    #[test]
    fn values() {
        let a = parse_args(b"('a''b',$,*,#12,.T.,(1,-2.5,3.E-2),IFCLABEL('x'),\"0FF\",1.)").unwrap();
        assert_eq!(a[0].as_str().unwrap(), "a'b");
        assert!(a[1].is_null() && a[2].is_null());
        assert_eq!(a[3].as_ref(), Some(12));
        assert_eq!(a[4].as_bool(), Some(true));
        assert_eq!(a[5].as_f64s().unwrap(), vec![1.0, -2.5, 0.03]);
        assert_eq!(a[6].type_name(), Some("IFCLABEL"));
        assert_eq!(a[6].as_str().unwrap(), "x");
        assert_eq!(a[7], Value::Binary(b"0FF"));
        assert_eq!(a[8], Value::Real(1.0));
    }

    /// IFClite issue 7540: the apostrophe of `\S\'` is the character `§`, not
    /// the end of the string.
    #[test]
    fn an_apostrophe_after_s_is_text() {
        let cases: [(&str, &[&str]); 12] = [
            (r"('\S\' 5 of the code','b')", &["§ 5 of the code", "b"]),
            (r"('see \S\'','b')", &["see §", "b"]),
            (r"('see (\S\')','b')", &["see (§)", "b"]),
            (r"('\S\', next','b')", &["§, next", "b"]),
            // written doubled by some exporters
            (r"('\S\'' 5','b')", &["§ 5", "b"]),
            (r"('\S\''','b')", &["§", "b"]),
            (r"('\S\'\S\'','b')", &["§§", "b"]),
            (r"('\X2\00E4\X0\\S\' 5','b')", &["ä§ 5", "b"]),
            (r"('\PA\\S\' 5','b')", &["§ 5", "b"]),
            // `\\` is a backslash: the quote after `\S\\` ends the string
            (r"('C:\\S\\','b')", &[r"C:\S\", "b"]),
            (r"('a\\S\','b')", &[r"a\S\", "b"]),
            (r"('it''s','b')", &["it's", "b"]),
        ];
        for (args, want) in cases {
            let got = parse_args(args.as_bytes()).unwrap_or_else(|e| panic!("{args}: {e}"));
            assert_eq!(got.iter().map(|v| v.as_str().unwrap()).collect::<Vec<_>>(), want, "{args}");
            let line = format!("#1=IFCWALL{args};\n#2=IFCWALL($);");
            let end = line.find(";\n").unwrap();
            assert_eq!(stmt_end(line.as_bytes(), 0, line.len()), Some(end), "{line}");
        }
        // the last value of the last entity, and a path with single backslashes
        for (text, want) in [(r"#1=IFCWALL('\S\''); ENDSEC;", 18), (r"#1=IFCWALL('C:\S\');", 19), (r"#1=IFCWALL(('\S\''),$);", 22)] {
            assert_eq!(stmt_end(text.as_bytes(), 0, text.len()), Some(want), "{text}");
        }
        // the last value of a header entry, and of a section that ends in lower case
        for (text, want) in [
            (r"FILE_NAME('C:\S\');FILE_SCHEMA(('IFC4'));", 18),
            ("FILE_NAME('C:\\S\\');\n/* x */ file_schema (('IFC4'));", 18),
            (r"FILE_NAME('C:\S\');!X('a');", 18),
            (r"#1=IFCWALL('C:\S\');endsec;", 19),
            (r"#1=IFCWALL('see (\S\'); then 5','b');", 36),
        ] {
            assert_eq!(stmt_end(text.as_bytes(), 0, text.len()), Some(want), "{text}");
        }
        assert_eq!(string_end(b"'open", 1, 5), None);
        assert_eq!(string_end(b"'", 1, 1), None);
    }

    /// Looking at what follows each `\S\'` must not read the rest of the string every time.
    #[test]
    fn a_long_string_of_escapes_is_read_in_one_go() {
        let text = format!("'{}*/x')", r"\S\'/*".repeat(200_000));
        let t = std::time::Instant::now();
        assert_eq!(string_end(text.as_bytes(), 1, text.len()), Some(text.len() - 2));
        assert!(t.elapsed().as_secs_f64() < 2.0, "{:?}", t.elapsed());
    }

    #[test]
    fn nested_and_whitespace() {
        let a = parse_args(b"( ( (1 , 2) ,(3,4) ) , /* c */ #5 )").unwrap();
        let l = a[0].as_list().unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[1].as_f64s().unwrap(), vec![3.0, 4.0]);
        assert_eq!(a[1].as_ref(), Some(5));
        assert!(parse_args(b"()").unwrap().is_empty());
    }

    #[test]
    fn errors() {
        assert!(parse_args(b"(1,").is_err());
        assert!(parse_args(b"('abc").is_err());
        assert!(parse_args(b"(#)").is_err());
    }

    #[test]
    fn nesting_is_capped() {
        // 5000 nested lists used to overflow the stack.
        let deep = format!("{}{}", "(".repeat(5000), ")".repeat(5000));
        let e = parse_args(deep.as_bytes()).unwrap_err();
        assert!(e.0.contains("nested deeper"), "{}", e.0);
        // unterminated, and nested typed parameters
        assert!(parse_args("(".repeat(100_000).as_bytes()).is_err());
        let typed = format!("({}1{})", "IFCX(".repeat(5000), ")".repeat(5000));
        assert!(parse_args(typed.as_bytes()).is_err());
        // exactly at the cap is fine, and the result can be walked
        let ok = format!("{}{}", "(".repeat(MAX_NESTING), ")".repeat(MAX_NESTING));
        let v = Value::List(parse_args(ok.as_bytes()).unwrap());
        assert_eq!(v.to_string(), ok);
        assert!(crate::meta::value_json(&v).starts_with("[[["));
        let over = format!("{}{}", "(".repeat(MAX_NESTING + 1), ")".repeat(MAX_NESTING + 1));
        assert!(parse_args(over.as_bytes()).is_err());
    }

    #[test]
    fn huge_ids_are_errors() {
        assert_eq!(parse_args(b"(#18446744073709551615)").unwrap()[0].as_ref(), Some(u64::MAX));
        assert!(parse_args(b"(#18446744073709551616)").is_err());
        assert!(parse_args(b"(#99999999999999999999999999)").is_err());
        let mut out = vec![];
        let src = b"#18446744073709551615=A();";
        scan(src, 0, src.len(), &mut out).unwrap();
        assert_eq!(out[0].id, u64::MAX);
        // 2^64 + 1 used to wrap around to #1
        let src = b"#1=A();#18446744073709551617=B();";
        let e = scan(src, 0, src.len(), &mut vec![]).unwrap_err();
        assert!(e.0.contains("too large"), "{}", e.0);
    }

    /// IFClite issue 3733: a form feed or a vertical tab between two tokens
    /// is white space; a zero byte is not.
    #[test]
    fn page_breaks_are_white_space() {
        let src = b"#1=\x0cIFCA(\x0b1 ,\x0c2\x0c)\x0c;\x0c\x0b\n#2=IFCB();";
        let mut out = vec![];
        scan(src, 0, src.len(), &mut out).unwrap();
        assert_eq!(out.iter().map(|s| &src[s.ty.0..s.ty.1]).collect::<Vec<_>>(), [b"IFCA", b"IFCB"]);
        let (a0, a1) = args_at(src, 0).unwrap();
        assert_eq!(parse_args(&src[a0..a1]).unwrap(), [Value::Int(1), Value::Int(2)]);
        assert!(scan(b"#1=A();\0\0#2=B();", 0, 16, &mut vec![]).is_err());
        assert!(parse_args(b"(1,\0 2)").is_err());
    }

    #[test]
    fn open_comment_at_chunk_end() {
        let src = b"#1=A(); /* ;\n#2=B(); */ #3=C();";
        let cut = src.iter().position(|&c| c == b'\n').unwrap() + 1;
        // the first "chunk" ends inside the comment: an error, not a silent stop
        assert!(scan(src, 0, cut, &mut vec![]).is_err());
        // the whole buffer is fine
        let mut out = vec![];
        scan(src, 0, src.len(), &mut out).unwrap();
        assert_eq!(out.iter().map(|r| r.id).collect::<Vec<_>>(), vec![1, 3]);
    }

    #[test]
    fn display_roundtrip() {
        let src = b"('x',#1,(1.5,2),.T.,$,IFCREAL(2.0))";
        let a = parse_args(src).unwrap();
        let s = Value::List(a.clone()).to_string();
        assert_eq!(parse_args(s.as_bytes()).unwrap(), a);
    }

    #[test]
    fn large_and_non_finite_reals_round_trip() {
        for r in [1e15, -1e15, 1.5e20, 1e300, f64::MAX, 123456789012345680.0, 2.5, -0.0, 1e-20, 999999999999999.0] {
            let s = format!("({})", Value::Real(r));
            assert!(s.contains('.'), "{s}");
            assert_eq!(parse_args(s.as_bytes()).unwrap(), [Value::Real(r)], "{s}");
        }
        assert_eq!(Value::Real(1e15).to_string(), "1.E15");
        assert_eq!(Value::Real(1.5e20).to_string(), "1.5E20");
        // STEP has no infinity: written as unset, which reads back
        let inf = parse_args(b"(1E999,-1E999)").unwrap();
        assert!(matches!(inf[0], Value::Real(r) if r.is_infinite()));
        assert_eq!(Value::List(inf).to_string(), "($,$)");
        assert_eq!(Value::Real(f64::NAN).to_string(), "$");
    }

    #[test]
    fn trailing_garbage_after_the_arguments_is_an_error() {
        for bad in ["(1) #2=B(2)", "(1)x", "(1))", "(1)(2)", "('a') 'b'"] {
            let e = parse_args(bad.as_bytes()).unwrap_err();
            assert!(e.0.contains("after the argument list"), "{bad}: {}", e.0);
        }
        for good in ["(1) ", "(1)\r\n", "(1) /* c */", "(1)/* open"] {
            assert_eq!(parse_args(good.as_bytes()).unwrap(), [Value::Int(1)], "{good}");
        }
        // a missing `;` between two statements: the first one reports it
        let src = "ISO-10303-21;HEADER;FILE_SCHEMA(('IFC4'));ENDSEC;DATA;#1=IFCA(1) #2=IFCB(2);#3=IFCC(3);ENDSEC;END-ISO-10303-21;";
        let m = crate::Model::from_bytes(src.as_bytes().to_vec()).unwrap();
        assert!(m.args(1).is_err());
        assert_eq!(m.args(3).unwrap(), [Value::Int(3)]);
    }

    /// IFClite issue 4661: `file_schema(('ifc4'))` was read as no schema at all.
    #[test]
    fn keywords_of_the_header_in_any_case() {
        let src = "ISO-10303-21;HEADER;FILE_DESCRIPTION(('v'),'2;1');FILE_NAME('n','t',('a'),('o'),'p','s','z');FILE_SCHEMA(('IFC4'));ENDSEC;DATA;#1=IFCWALL();ENDSEC;DATA;#2=IFCWALL();ENDSEC;END-ISO-10303-21;";
        for text in [src.to_string(), src.to_lowercase()] {
            let m = crate::Model::from_bytes(text.clone().into_bytes()).unwrap();
            assert_eq!(m.schema(), "IFC4", "{text}");
            let h = &m.header;
            assert_eq!((h.name.as_str(), h.preprocessor_version.as_str(), h.implementation_level.as_str()), ("n", "p", "2;1"), "{text}");
            assert_eq!((m.len(), m.by_type("IfcWall").len(), m.is_complete()), (2, 2, true), "{text}");
        }
    }

    #[test]
    fn string_decoding() {
        assert_eq!(decode_string(b"plain"), "plain");
        assert_eq!(decode_string(b"it''s"), "it's");
        assert_eq!(decode_string(b"\\X\\E9t\\X\\E9"), "été");
        assert_eq!(decode_string(b"\\X2\\00E9006C\\X0\\ve"), "élve");
        assert_eq!(decode_string(b"\\X4\\0001F600\\X0\\"), "😀");
        assert_eq!(decode_string(b"\\S\\i"), "é");
        assert_eq!(decode_string(b"a\\\\b"), "a\\b");
        assert_eq!(decode_string("ü raw".as_bytes()), "ü raw");
    }

    /// `\P?\` chooses the alphabet of `\S\`, not of `\X\`, and only in its own string.
    #[test]
    fn code_pages_of_strings() {
        let words = [
            (&b"\\PB\\\\S\\#\\S\\sd\\S\\<"[..], "Łódź"),
            (b"\\PC\\\\S\\Fambro", "Ĉambro"),
            (b"\\PD\\\\S\\*ka", "Ēka"),
            (b"\\PE\\\\S\\A\\S\\b\\S\\U\\S\\]\\S\\P", "Стена"),
            (b"\\PF\\\\S\\L\\S\\O\\S\\G\\S\\Q", "\u{62c}\u{62f}\u{627}\u{631}"),
            (b"\\PG\\\\S\\T\\S\\o\\S\\_\\S\\w\\S\\o\\S\\r", "Τοίχος"),
            (b"\\PH\\\\S\\w\\S\\i\\S\\x", "\u{5e7}\u{5d9}\u{5e8}"),
            (b"\\PI\\I\\S\\~\\S\\}k", "Işık"),
            (b"\\PE\\\\S\\A \\X\\E9 \\PA\\\\S\\i", "С é é"),
        ];
        for (raw, text) in words {
            assert_eq!(decode_string(raw), text);
        }
        assert_eq!(decode_string(b"\\S\\A"), "Á", "the next string starts with the first alphabet");
    }

    #[test]
    fn scanning() {
        let src = b"#1=IFCA('a;b',/* ; */ 2);\n#20 = IFCB ( 'it''s;' ) ;\nENDSEC;\nDATA;\n#3=IFCC();ENDSEC;END-ISO-10303-21;";
        let mut out = vec![];
        scan(src, 0, src.len(), &mut out).unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(out[1].id, 20);
        assert_eq!(&src[out[1].ty.0..out[1].ty.1], b"IFCB");
        let (a0, a1) = args_at(src, out[1].start).unwrap();
        assert_eq!(&src[a0..a1], b"( 'it''s;' )");
        assert_eq!(out[2].id, 3);
    }

    #[test]
    fn header() {
        let src = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ViewDefinition [CoordinationView]'),'2;1');\nFILE_NAME('a.ifc','2024-01-01T00:00:00',('me'),('org'),'pp','sys','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n";
        let (h, d) = parse_header(src).unwrap();
        assert_eq!(h.schemas, vec!["IFC4"]);
        assert_eq!(h.implementation_level, "2;1");
        assert_eq!(h.author, vec!["me"]);
        assert_eq!(h.originating_system, "sys");
        assert_eq!(d, src.len() - 1);
    }

    #[test]
    fn plain_numbers_are_those_of_the_library() {
        let mut seed = 3u64;
        let mut noise = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut fast, mut all) = (0, 0);
        let mut check = |txt: &str| {
            all += 1;
            let text = format!("{txt},");
            let got = match plain_number(text.as_bytes(), 0) {
                Some((t, end)) => {
                    fast += 1;
                    assert_eq!(end, txt.len(), "{txt}");
                    t
                }
                // left to `str::parse` by `Scan::next`
                None => return,
            };
            match got {
                Tok::Int(v) => assert_eq!(Ok(v), txt.parse(), "{txt}"),
                Tok::Real(v) => assert_eq!(v.to_bits(), txt.parse::<f64>().unwrap().to_bits(), "{txt}"),
                t => panic!("{txt}: {t:?}"),
            }
        };
        for t in ["0", "-0", "0.", "-0.", "+1.5", "1.", "007", "0.1", "9007199254740993.", "9007199254740992.5", "999999999999999999", "9999999999999999999.", "0.9999999999999999999", "1.2.3", "1e5", "1-2", "-", "99999999999999999999."] {
            check(t);
        }
        for _ in 0..400_000 {
            // up to 19 digits, the point anywhere
            let digits = (noise() % (10u64.pow((noise() % 19) as u32 + 1))).to_string();
            let at = noise() as usize % (digits.len() + 1);
            let sign = if noise().is_multiple_of(2) { "-" } else { "" };
            check(&format!("{sign}{}.{}", &digits[..at], &digits[at..]));
            // as exporters write a coordinate, and numbers next to the middle of two
            let x = f64::from_bits((noise() & 0x800f_ffff_ffff_ffff) | ((1013 + noise() % 25) << 52));
            check(&format!("{x:?}"));
            check(&format!("{:.*}", 1 + noise() as usize % 12, x));
            let m = (1u64 << 53) + (noise() % (1 << 53));
            check(&format!("{}.5", m));
            check(&format!("{}.", (m | 1) + (noise() % 3)));
        }
        assert!(fast as f64 > all as f64 * 0.7, "{fast} of {all}");
    }
}
