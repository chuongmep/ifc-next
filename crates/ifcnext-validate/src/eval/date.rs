//! Dates.

use super::{Env, EvalResult};
use crate::compile::Expr;
use crate::value::Value;

/// The hours and minutes after the sign of a time zone: `07:00`, `0700` or `07`.
fn is_zone_offset(s: &str) -> bool {
    let (hours, minutes) = match s.len() {
        2 => (s, "00"),
        4 => (s.get(..2).unwrap_or(""), s.get(2..).unwrap_or("")),
        _ => s.split_once(':').unwrap_or(("", "")),
    };
    let up_to = |part: &str, max: u32| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit()) && part.parse::<u32>().is_ok_and(|n| n <= max);
    up_to(hours, 23) && up_to(minutes, 59)
}

/// `YYYY-MM-DD`, optionally followed by `T` or a space and a time, with or
/// without a time zone (`Z`, `+07:00`, `-05:00`).
fn is_iso_date(s: &str) -> bool {
    let s = s.trim();
    let date = s.split(['T', ' ']).next().unwrap_or("");
    let p: Vec<&str> = date.split('-').collect();
    if p.len() != 3 || p[0].len() != 4 || p[1].len() != 2 || p[2].len() != 2 || !date.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (p[0].parse::<u32>(), p[1].parse::<u32>(), p[2].parse::<u32>()) else { return false };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&m) || d == 0 || d > days[m as usize - 1] {
        return false;
    }
    let rest = &s[date.len()..];
    if rest.is_empty() {
        return true;
    }
    let t = &rest[1..];
    let time = match t.find(['+', '-']) {
        Some(sign) if !is_zone_offset(&t[sign + 1..]) => return false,
        Some(sign) => &t[..sign],
        None => t.strip_suffix('Z').unwrap_or(t),
    };
    let hms: Vec<&str> = time.split(':').collect();
    if hms.len() < 2 || hms.len() > 3 {
        return false;
    }
    // hours 0-23 (24:00 is midnight), minutes 0-59, seconds 0-60 (leap second), with a fraction
    let max = [24.0, 59.0, 60.999_999];
    hms.iter().zip(max).all(|(x, max)| {
        let whole = x.split('.').next().unwrap_or("");
        whole.len() == 2 && whole.bytes().all(|b| b.is_ascii_digit()) && x.parse::<f64>().is_ok_and(|n| n <= max)
    }) && !(hms[0] == "24" && hms[1..].iter().any(|x| x.parse::<f64>().unwrap_or(1.0) != 0.0))
}

/// Today as `YYYY-MM-DD` (UTC).
fn utc_today() -> EvalResult {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    return Err("today() has no clock in the browser".into());
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs() as i64;
        Ok(Value::str(ifcnext_write::calendar::UtcTime::from_unix(secs).date()))
    }
}

pub(crate) fn is_date(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(env.arg_text(args, 0)?.map_or(Value::Null, |s| Value::Bool(is_iso_date(&s))))
}

pub(crate) fn today(_env: &Env, _args: &[Expr]) -> EvalResult {
    utc_today()
}

#[cfg(test)]
mod tests {
    use super::{is_iso_date as is_date, utc_today as today};
    use crate::value::V;

    #[test]
    fn dates() {
        assert!(is_date("2026-12-13"));
        assert!(is_date("2024-02-29"));
        assert!(!is_date("2023-02-29"));
        assert!(!is_date("2026-13-01"));
        assert!(!is_date("2026-1-01"));
        assert!(is_date("2026-12-13T10:20:30Z"));
        assert!(is_date("2026-12-13 10:20"));
        assert!(!is_date("2026-12-13Tnoon"));
        assert!(!is_date(""));
        assert!(matches!(today(), Ok(V::Str(s)) if is_date(&s)));
    }
}
