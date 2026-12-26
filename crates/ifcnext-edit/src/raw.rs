//! Byte-level helpers on STEP argument text. Edits replace one argument (or
//! one list item) and keep every other byte as it was, so untouched values
//! are never re-formatted.

use crate::{Error, Result};
use std::ops::Range;

/// End (exclusive) of the quoted string starting at `s[i] == '\''`.
fn string_end(s: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < s.len() {
        if s[i] == b'\'' {
            if s.get(i + 1) == Some(&b'\'') {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    s.len()
}

/// End (exclusive) of the string, binary or comment starting at `s[i]`, or
/// `i + 1` for any other byte.
fn token_end(s: &[u8], i: usize) -> usize {
    if s[i] == b'\'' {
        return string_end(s, i);
    }
    if s[i] == b'"' {
        return memchr::memchr(b'"', &s[i + 1..]).map_or(s.len(), |p| i + p + 2);
    }
    if s[i..].starts_with(b"/*") {
        return memchr::memmem::find(&s[i + 2..], b"*/").map_or(s.len(), |p| i + p + 4);
    }
    i + 1
}

/// White space as the reader takes it (`is_ascii_whitespace` has no vertical tab).
fn is_ws(c: u8) -> bool {
    c == b' ' || matches!(c, b'\t'..=b'\r')
}

/// Whether whitespace or a comment starts at `s[i]`.
fn is_blank(s: &[u8], i: usize) -> bool {
    is_ws(s[i]) || s[i..].starts_with(b"/*")
}

/// The byte range of every top-level item of a parenthesised list, without
/// the whitespace and comments around it. `None` when `list` is not one list.
fn item_ranges(list: &[u8]) -> Option<Vec<Range<usize>>> {
    let mut items = vec![];
    let mut item: Option<Range<usize>> = None;
    let mut depth = 0usize;
    let mut closed_at = None;
    let mut i = 0;
    while i < list.len() {
        let next = token_end(list, i);
        if is_blank(list, i) {
            i = next;
            continue;
        }
        if closed_at.is_some() || (depth == 0 && list[i] != b'(') {
            return None;
        }
        match list[i] {
            b'(' if depth == 0 => depth = 1,
            b')' if depth == 1 => closed_at = Some(i),
            b',' if depth == 1 => items.push(item.take().unwrap_or(i..i)),
            byte => {
                if byte == b'(' {
                    depth += 1;
                } else if byte == b')' {
                    depth -= 1;
                }
                let start = item.map_or(i, |range| range.start);
                item = Some(start..next);
            }
        }
        i = next;
    }
    let end = closed_at?;
    if item.is_some() || !items.is_empty() {
        items.push(item.unwrap_or(end..end));
    }
    Some(items)
}

/// [`item_ranges`], with an error that shows the text that is not a list.
fn checked_item_ranges(list: &[u8]) -> Result<Vec<Range<usize>>> {
    item_ranges(list).ok_or_else(|| Error::refused(format!("not a list: {}", String::from_utf8_lossy(&list[..list.len().min(80)]))))
}

/// Top-level items of a parenthesised list: `(a,'b,c',(d,e))` → `a`, `'b,c'`, `(d,e)`
/// (without the whitespace and comments around them). An empty list `()` has no items.
pub fn split(list: &[u8]) -> Result<Vec<&[u8]>> {
    Ok(checked_item_ranges(list)?.into_iter().map(|range| &list[range]).collect())
}

/// The items of an argument list (see [`split`]) as owned bytes, to be
/// edited and joined again: an error, not a panic later, when the list has
/// fewer than `min_len` items (a malformed entity of the file).
pub fn split_owned_n(list: &[u8], min_len: usize) -> Result<Vec<Vec<u8>>> {
    let items = split(list)?;
    if items.len() < min_len {
        return Err(Error::refused(format!("expected at least {min_len} arguments, found {}", items.len())));
    }
    Ok(items.into_iter().map(<[u8]>::to_vec).collect())
}

/// `s` without leading and trailing white space.
pub fn trim(s: &[u8]) -> &[u8] {
    let a = s.iter().position(|&c| !is_ws(c)).unwrap_or(s.len());
    let b = s.iter().rposition(|&c| !is_ws(c)).map(|p| p + 1).unwrap_or(a);
    &s[a..b.max(a)]
}

/// `(a,b,c)` from items, as text: bytes that are not UTF-8 are replaced.
/// To write a file, use [`join_bytes`].
pub fn join<S: AsRef<[u8]>>(items: &[S]) -> String {
    String::from_utf8_lossy(&join_bytes(items)).into_owned()
}

/// `(a,b,c)` from items, every byte as it is.
pub fn join_bytes<S: AsRef<[u8]>>(items: &[S]) -> Vec<u8> {
    let mut out = Vec::with_capacity(items.iter().map(|i| i.as_ref().len() + 1).sum::<usize>() + 2);
    out.push(b'(');
    for (k, i) in items.iter().enumerate() {
        if k > 0 {
            out.push(b',');
        }
        out.extend_from_slice(i.as_ref());
    }
    out.push(b')');
    out
}

/// Replace argument `index` of an argument list, as text: bytes that are not
/// UTF-8 are replaced. To write a file, use [`replace_arg`].
pub fn set_arg(args: &[u8], index: usize, value: &str) -> Result<String> {
    Ok(String::from_utf8_lossy(&replace_arg(args, index, value.as_bytes())?).into_owned())
}

/// Replace argument `index` of an argument list; every other byte stays.
pub fn replace_arg(args: &[u8], index: usize, value: &[u8]) -> Result<Vec<u8>> {
    let items = checked_item_ranges(args)?;
    let Some(range) = items.get(index) else {
        return Err(Error::refused(format!("attribute {index} does not exist (the entity has {})", items.len())));
    };
    Ok([&args[..range.start], value, &args[range.end..]].concat())
}

/// The GlobalId of an `IfcRoot` from its raw arguments: the 22 characters
/// when the first argument is a 22-character string (`('2XiFkWF...',#5,...`),
/// else `None` (the entity is not rooted).
pub fn guid_of(args: &[u8]) -> Option<&[u8]> {
    if args.first() != Some(&b'(') {
        return None;
    }
    let mut start = 1;
    while start < args.len() && is_blank(args, start) {
        start = token_end(args, start);
    }
    let quoted = args.get(start..start + 24)?;
    (quoted[0] == b'\'' && quoted[23] == b'\'').then(|| &quoted[1..23])
}

/// The id of a bare reference `#12`.
pub fn reference_of(item: &[u8]) -> Option<u64> {
    let t = trim(item);
    if t.len() < 2 || t[0] != b'#' {
        return None;
    }
    std::str::from_utf8(&t[1..]).ok()?.parse().ok()
}

/// Call `f` for every `#id` in `s` outside strings and comments.
pub fn each_reference(s: &[u8], mut f: impl FnMut(u64)) {
    let mut i = 0;
    while i < s.len() {
        if s[i] != b'#' {
            i = token_end(s, i);
            continue;
        }
        let digits = i + 1;
        let mut id: u64 = 0;
        i = digits;
        while i < s.len() && s[i].is_ascii_digit() {
            id = id.wrapping_mul(10).wrapping_add((s[i] - b'0') as u64);
            i += 1;
        }
        if i > digits {
            f(id);
        }
    }
}

/// Statements `#id=TYPE(args);` as written by `ifcnext-write`: (id, TYPE, (args)).
pub fn statements(s: &[u8]) -> Result<Vec<(u64, String, String)>> {
    let mut out = vec![];
    let mut i = 0;
    let bad = |i: usize| Error::refused(format!("malformed statement at byte {i}: {}", String::from_utf8_lossy(&s[i..s.len().min(i + 80)])));
    loop {
        while i < s.len() && is_ws(s[i]) {
            i += 1;
        }
        if i >= s.len() {
            return Ok(out);
        }
        if s[i] != b'#' {
            return Err(bad(i));
        }
        let eq = i + memchr::memchr(b'=', &s[i..]).ok_or_else(|| bad(i))?;
        let id: u64 = std::str::from_utf8(&s[i + 1..eq]).ok().and_then(|x| x.trim().parse().ok()).ok_or_else(|| bad(i))?;
        let open = eq + memchr::memchr(b'(', &s[eq..]).ok_or_else(|| bad(i))?;
        let ty = String::from_utf8_lossy(trim(&s[eq + 1..open])).to_ascii_uppercase();
        // the statement ends at the first ';' outside strings
        let mut j = open;
        let end = loop {
            match s.get(j) {
                None => return Err(bad(i)),
                Some(b'\'') => j = string_end(s, j),
                Some(b';') => break j,
                Some(_) => j += 1,
            }
        };
        out.push((id, ty, String::from_utf8_lossy(trim(&s[open..end])).into_owned()));
        i = end + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_keeps_nested_and_quoted() {
        let v = split(b"('a,b',#1, (#2,#3) ,IFCLABEL('x)'),$,'it''s')").unwrap();
        let v: Vec<&str> = v.iter().map(|x| std::str::from_utf8(x).unwrap()).collect();
        assert_eq!(v, ["'a,b'", "#1", "(#2,#3)", "IFCLABEL('x)')", "$", "'it''s'"]);
        assert!(split(b"()").unwrap().is_empty());
        assert_eq!(set_arg(b"('g',#5,'Old',$)", 2, "'New'").unwrap(), "('g',#5,'New',$)");
        assert!(set_arg(b"('g')", 3, "$").is_err());
    }

    #[test]
    fn page_breaks_are_not_part_of_arguments() {
        assert_eq!(split(b"(\x0b#1\x0b,\x0c#2)").unwrap(), [b"#1", b"#2"]);
    }

    #[test]
    fn comments_are_not_arguments() {
        let args = b"(/* a,( */'g' , $/* b' */,/* c,d */'n' /* e */,( #1 ,/* #9 */#2)) /* f */";
        assert_eq!(split(args).unwrap(), [&b"'g'"[..], b"$", b"'n'", b"( #1 ,/* #9 */#2)"]);
        assert_eq!(split(b"( #1 ,/* #9 */#2)").unwrap(), [b"#1", b"#2"]);
        assert!(split(b"(/* nothing */)").unwrap().is_empty());
        // only the bytes of the value change
        let new = replace_arg(args, 2, b"'x'").unwrap();
        assert_eq!(new, b"(/* a,( */'g' , $/* b' */,/* c,d */'x' /* e */,( #1 ,/* #9 */#2)) /* f */");
        let mut found = vec![];
        each_reference(args, |id| found.push(id));
        assert_eq!(found, [1, 2]);
        assert_eq!(guid_of(b"(/* id */ '2XiFkWFuXTUBRCLPUq1M3r',#5)"), Some(&b"2XiFkWFuXTUBRCLPUq1M3r"[..]));
        for bad in [&b"(1"[..], b"1,2", b"(1) 2", b"", b"(1))", b"(1 /* open)"] {
            assert!(split(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn bytes_that_are_not_utf8_stay() {
        assert_eq!(replace_arg(b"('Caf\xE9','a')", 1, b"'b'").unwrap(), b"('Caf\xE9','b')");
        assert_eq!(join_bytes(&[&b"'Caf\xE9'"[..], b"$"]), b"('Caf\xE9',$)");
    }

    #[test]
    fn refs_skip_strings() {
        let mut r = vec![];
        each_reference(b"('#9',#1,(#22,#3),\"0F\",'a''#4')", |x| r.push(x));
        assert_eq!(r, [1, 22, 3]);
        assert_eq!(reference_of(b" #12 "), Some(12));
        assert_eq!(reference_of(b"$"), None);
    }

    #[test]
    fn guid_of_rooted_arguments() {
        assert_eq!(guid_of(b"('2XiFkWFuXTUBRCLPUq1M3r',#5,'P')"), Some(&b"2XiFkWFuXTUBRCLPUq1M3r"[..]));
        assert_eq!(guid_of(b"('short',#5,'P',$,$,$,$,$,$,$,$)"), None);
        assert_eq!(guid_of(b"($,'Model',3,1.E-5,#16,#19)"), None);
    }

    #[test]
    fn statements_parse_writer_output() {
        let s = b"#10=IFCWALL('x;y',#2,$);\n#11=IFCRELAGGREGATES('g',#2,$,$,#1,(#10));\n";
        let v = statements(s).unwrap();
        assert_eq!(v[0], (10, "IFCWALL".into(), "('x;y',#2,$)".into()));
        assert_eq!(v[1].0, 11);
    }
}
