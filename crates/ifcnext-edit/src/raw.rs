//! Byte-level helpers on STEP argument text. Edits replace one argument (or
//! one list item) and keep every other byte as it was, so untouched values
//! are never re-formatted.

use crate::{Error, Result};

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

/// Top-level items of a parenthesised list: `(a,'b,c',(d,e))` → `a`, `'b,c'`, `(d,e)`
/// (trimmed). An empty list `()` has no items.
pub fn split(list: &[u8]) -> Result<Vec<&[u8]>> {
    let t = trim(list);
    if t.len() < 2 || t[0] != b'(' || t[t.len() - 1] != b')' {
        return Err(Error(format!("not a list: {}", String::from_utf8_lossy(&t[..t.len().min(80)]))));
    }
    let body = &t[1..t.len() - 1];
    if trim(body).is_empty() {
        return Ok(vec![]);
    }
    let mut out = vec![];
    let (mut depth, mut start, mut i) = (0i32, 0usize, 0usize);
    while i < body.len() {
        match body[i] {
            b'\'' => {
                i = string_end(body, i);
                continue;
            }
            b'"' => {
                i += 1 + memchr::memchr(b'"', &body[i + 1..]).map(|p| p + 1).unwrap_or(body.len() - i - 1);
                continue;
            }
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => {
                out.push(trim(&body[start..i]));
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(trim(&body[start..]));
    Ok(out)
}

/// The items of an argument list (see [`split`]) as owned bytes, to be
/// edited and joined again: an error, not a panic later, when the list has
/// fewer than `min_len` items (a malformed entity of the file).
pub fn split_owned_n(list: &[u8], min_len: usize) -> Result<Vec<Vec<u8>>> {
    let items = split(list)?;
    if items.len() < min_len {
        return Err(Error(format!("expected at least {min_len} arguments, found {}", items.len())));
    }
    Ok(items.into_iter().map(<[u8]>::to_vec).collect())
}

/// `s` without leading and trailing ASCII whitespace.
pub fn trim(s: &[u8]) -> &[u8] {
    let a = s.iter().position(|c| !c.is_ascii_whitespace()).unwrap_or(s.len());
    let b = s.iter().rposition(|c| !c.is_ascii_whitespace()).map(|p| p + 1).unwrap_or(a);
    &s[a..b.max(a)]
}

/// `(a,b,c)` from items.
pub fn join<S: AsRef<[u8]>>(items: &[S]) -> String {
    let mut out = Vec::with_capacity(items.iter().map(|i| i.as_ref().len() + 1).sum::<usize>() + 2);
    out.push(b'(');
    for (k, i) in items.iter().enumerate() {
        if k > 0 {
            out.push(b',');
        }
        out.extend_from_slice(i.as_ref());
    }
    out.push(b')');
    String::from_utf8_lossy(&out).into_owned()
}

/// Replace argument `index` of an argument list.
pub fn set_arg(args: &[u8], index: usize, value: &str) -> Result<String> {
    let items = split(args)?;
    if index >= items.len() {
        return Err(Error(format!("attribute {index} does not exist (the entity has {})", items.len())));
    }
    let mut v: Vec<&[u8]> = items;
    v[index] = value.as_bytes();
    Ok(join(&v))
}

/// The GlobalId of an `IfcRoot` from its raw arguments: the 22 characters
/// when the first argument is a 22-character string (`('2XiFkWF...',#5,...`),
/// else `None` (the entity is not rooted).
pub fn guid_of(args: &[u8]) -> Option<&[u8]> {
    (args.len() > 25 && args[1] == b'\'' && args[24] == b'\'').then(|| &args[2..24])
}

/// The id of a bare reference `#12`.
pub fn as_ref(item: &[u8]) -> Option<u64> {
    let t = trim(item);
    if t.len() < 2 || t[0] != b'#' {
        return None;
    }
    std::str::from_utf8(&t[1..]).ok()?.parse().ok()
}

/// Call `f` for every `#id` in `s` outside strings.
pub fn refs(s: &[u8], mut f: impl FnMut(u64)) {
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'\'' => {
                i = string_end(s, i);
                continue;
            }
            b'"' => {
                i += 1 + memchr::memchr(b'"', &s[i + 1..]).map(|p| p + 1).unwrap_or(s.len() - i - 1);
                continue;
            }
            b'#' => {
                let mut j = i + 1;
                let mut v: u64 = 0;
                while j < s.len() && s[j].is_ascii_digit() {
                    v = v.wrapping_mul(10).wrapping_add((s[j] - b'0') as u64);
                    j += 1;
                }
                if j > i + 1 {
                    f(v);
                }
                i = j;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
}

/// Statements `#id=TYPE(args);` as written by `ifcnext-write`: (id, TYPE, (args)).
pub fn statements(s: &[u8]) -> Result<Vec<(u64, String, String)>> {
    let mut out = vec![];
    let mut i = 0;
    let bad = |i: usize| Error(format!("malformed statement at byte {i}: {}", String::from_utf8_lossy(&s[i..s.len().min(i + 80)])));
    loop {
        while i < s.len() && s[i].is_ascii_whitespace() {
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
    fn refs_skip_strings() {
        let mut r = vec![];
        refs(b"('#9',#1,(#22,#3),\"0F\",'a''#4')", |x| r.push(x));
        assert_eq!(r, [1, 22, 3]);
        assert_eq!(as_ref(b" #12 "), Some(12));
        assert_eq!(as_ref(b"$"), None);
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
