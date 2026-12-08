//! ISO 10303-21 value encoding.

use std::fmt::Write as _;

/// A STEP string literal: `'...'` with `'` doubled, `\` doubled and
/// non-ASCII characters as `\X2\hhhh\X0\` (UTF-16 code units).
pub fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    let mut wide: Vec<u16> = Vec::new();
    let flush = |out: &mut String, wide: &mut Vec<u16>| {
        if !wide.is_empty() {
            out.push_str("\\X2\\");
            for u in wide.iter() {
                let _ = write!(out, "{u:04X}");
            }
            out.push_str("\\X0\\");
            wide.clear();
        }
    };
    for c in s.chars() {
        if c.is_ascii() && !c.is_ascii_control() {
            flush(&mut out, &mut wide);
            match c {
                '\'' => out.push_str("''"),
                '\\' => out.push_str("\\\\"),
                _ => out.push(c),
            }
        } else if c.is_ascii_control() {
            // control characters are not allowed in STEP strings
            flush(&mut out, &mut wide);
            out.push(' ');
        } else {
            let mut buf = [0u16; 2];
            wide.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    flush(&mut out, &mut wide);
    out.push('\'');
    out
}

/// Optional string: `$` when absent.
pub fn opt_string(s: Option<&str>) -> String {
    match s {
        Some(s) => string(s),
        None => "$".into(),
    }
}

/// A STEP real: always has a decimal point (`1.`, `0.25`, `1.5E-07`).
pub fn real(v: f64) -> String {
    let mut s = String::new();
    push_real(&mut s, v);
    s
}

/// Append a STEP real to `out`.
pub fn push_real(out: &mut String, v: f64) {
    if !v.is_finite() {
        out.push_str("0.");
        return;
    }
    if v == 0.0 {
        out.push_str("0.");
        return;
    }
    let s = format!("{v:?}"); // shortest round-trip: "1.0", "0.25", "1e-7", "1.5e20"
    let (mant, exp) = match s.find('e') {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (&s[..], None),
    };
    let mant = mant.strip_suffix(".0").unwrap_or(mant);
    out.push_str(mant);
    if !mant.contains('.') {
        out.push('.');
    }
    if let Some(e) = exp {
        out.push('E');
        out.push_str(e);
    }
}

/// `(a,b,c)` of reals.
pub fn reals(v: &[f64]) -> String {
    let mut s = String::from("(");
    for (i, x) in v.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        push_real(&mut s, *x);
    }
    s.push(')');
    s
}

/// `(#1,#2)`.
pub fn refs(ids: &[u64]) -> String {
    let mut s = String::from("(");
    for (i, x) in ids.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let _ = write!(s, "#{x}");
    }
    s.push(')');
    s
}

/// `.VALUE.`: enumerations are upper-case identifiers.
pub fn enumeration(s: &str) -> String {
    let id: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>().to_ascii_uppercase();
    format!(".{}.", if id.is_empty() { "NOTDEFINED" } else { &id })
}

/// Is `s` a valid entity / type name (letters, digits, `_`)?
pub fn is_identifier(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}

/// ISO 8601 UTC timestamp for `secs` since the Unix epoch.
pub fn timestamp(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // civil-from-days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings() {
        assert_eq!(string("Wall 'A'"), "'Wall ''A'''");
        assert_eq!(string("a\\b"), "'a\\\\b'");
        assert_eq!(string("École"), "'\\X2\\00C9\\X0\\cole'");
        assert_eq!(string("😀x"), "'\\X2\\D83DDE00\\X0\\x'");
        assert_eq!(string("a\nb"), "'a b'");
    }

    #[test]
    fn reals_have_a_point() {
        assert_eq!(real(1.0), "1.");
        assert_eq!(real(-2.0), "-2.");
        assert_eq!(real(0.25), "0.25");
        assert_eq!(real(0.0), "0.");
        assert_eq!(real(-0.0), "0.");
        assert_eq!(real(1e-7), "1.E-7");
        assert_eq!(real(1.5e20), "1.5E20");
        assert_eq!(real(f64::NAN), "0.");
        assert_eq!(reals(&[1.0, 2.5]), "(1.,2.5)");
    }

    #[test]
    fn misc() {
        assert_eq!(enumeration("notdefined"), ".NOTDEFINED.");
        assert_eq!(enumeration("solid wall"), ".SOLIDWALL.");
        assert_eq!(enumeration(""), ".NOTDEFINED.");
        assert_eq!(refs(&[1, 22]), "(#1,#22)");
        assert!(is_identifier("IfcWall") && !is_identifier("Ifc Wall") && !is_identifier("1a"));
        assert_eq!(timestamp(0), "1970-01-01T00:00:00");
        assert_eq!(timestamp(1_798_761_600), "2027-01-01T00:00:00");
        assert_eq!(timestamp(951_782_400), "2000-02-29T00:00:00");
    }
}
