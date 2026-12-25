//! Text functions.

use super::math::round_to;
use super::{Env, EvalResult};
use crate::compile::Expr;
use crate::value::{Key, Value};

/// Longest text a formula may build (`repeat`, `padleft`, `&`).
pub(super) const MAX_TEXT: usize = 1 << 20;

pub(super) const TOO_LONG: &str = "text longer than 1 MiB";

/// A text the formula built, unless it is too long.
pub(super) fn limited_text(s: String) -> EvalResult {
    if s.len() > MAX_TEXT {
        return Err(TOO_LONG.into());
    }
    Ok(Value::str(s))
}

/// The text of the first argument, changed by `op`.
fn changed(env: &Env, args: &[Expr], op: impl Fn(&str) -> String) -> EvalResult {
    Ok(env.arg_text(args, 0)?.map_or(Value::Null, |s| Value::str(op(&s))))
}

pub(crate) fn len(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(match env.eval(&args[0])? {
        Value::Null => Value::Null,
        Value::List(l) => Value::Num(l.len() as f64),
        x => Value::Num(env.text(&x).chars().count() as f64),
    })
}

pub(crate) fn upper(env: &Env, args: &[Expr]) -> EvalResult {
    changed(env, args, str::to_uppercase)
}

pub(crate) fn lower(env: &Env, args: &[Expr]) -> EvalResult {
    changed(env, args, str::to_lowercase)
}

pub(crate) fn trim(env: &Env, args: &[Expr]) -> EvalResult {
    changed(env, args, |s| s.trim().to_string())
}

pub(crate) fn trim_start(env: &Env, args: &[Expr]) -> EvalResult {
    changed(env, args, |s| s.trim_start().to_string())
}

pub(crate) fn trim_end(env: &Env, args: &[Expr]) -> EvalResult {
    changed(env, args, |s| s.trim_end().to_string())
}

/// The third argument of `contains()`, `startswith()` and `endswith()`.
fn ignore_case(env: &Env, args: &[Expr]) -> Result<bool, String> {
    Ok(match args.get(2) {
        Some(c) => env.truth(c)?.unwrap_or(false),
        None => false,
    })
}

/// `test` on the text of `v` and the second argument.
fn part_test(env: &Env, args: &[Expr], v: &Value, ignore_case: bool, test: impl Fn(&str, &str) -> bool) -> EvalResult {
    if v.is_null() {
        return Ok(Value::Null);
    }
    let Some(part) = env.arg_text(args, 1)? else { return Ok(Value::Null) };
    let s = env.text(v);
    Ok(Value::Bool(if ignore_case { test(&s.to_lowercase(), &part.to_lowercase()) } else { test(&s, &part) }))
}

pub(crate) fn contains(env: &Env, args: &[Expr]) -> EvalResult {
    let v = env.eval(&args[0])?;
    let ci = ignore_case(env, args)?;
    let Value::List(l) = &v else { return part_test(env, args, &v, ci, |s, part| s.contains(part)) };
    let item = env.eval(&args[1])?;
    for x in l.iter() {
        let hit = if ci { env.same_key(x, &item) } else { env.eq(x, &item)? == Some(true) };
        if hit {
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

pub(crate) fn starts_with(env: &Env, args: &[Expr]) -> EvalResult {
    let v = env.eval(&args[0])?;
    part_test(env, args, &v, ignore_case(env, args)?, |s, part| s.starts_with(part))
}

pub(crate) fn ends_with(env: &Env, args: &[Expr]) -> EvalResult {
    let v = env.eval(&args[0])?;
    part_test(env, args, &v, ignore_case(env, args)?, |s, part| s.ends_with(part))
}

/// The characters of the first argument.
fn arg_chars(env: &Env, args: &[Expr]) -> Result<Option<Vec<char>>, String> {
    Ok(env.arg_text(args, 0)?.map(|s| s.chars().collect()))
}

/// `count` characters from `start`, or as many as there are.
fn slice(chars: &[char], start: i64, count: i64) -> Value {
    let len = chars.len() as i64;
    let start = start.clamp(0, len);
    let end = (start + count.max(0)).min(len);
    Value::str(chars[start as usize..end as usize].iter().collect::<String>())
}

pub(crate) fn substring(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(chars) = arg_chars(env, args)? else { return Ok(Value::Null) };
    let len = chars.len() as i64;
    let start = env.arg_int(args, 1, "substring() start")?.unwrap_or(0);
    let start = if start < 0 { (len + start).max(0) } else { start.min(len) };
    let count = env.arg_int(args, 2, "substring() length")?.unwrap_or(len - start);
    Ok(slice(&chars, start, count))
}

pub(crate) fn mid(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(chars) = arg_chars(env, args)? else { return Ok(Value::Null) };
    let start = env.arg_int(args, 1, "mid() start")?.unwrap_or(1).max(1) - 1;
    let count = env.arg_int(args, 2, "mid() length")?.unwrap_or(0);
    Ok(slice(&chars, start, count))
}

pub(crate) fn left(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(chars) = arg_chars(env, args)? else { return Ok(Value::Null) };
    let count = env.arg_int(args, 1, "left() count")?.unwrap_or(0);
    Ok(slice(&chars, 0, count))
}

pub(crate) fn right(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(chars) = arg_chars(env, args)? else { return Ok(Value::Null) };
    let len = chars.len() as i64;
    let count = env.arg_int(args, 1, "right() count")?.unwrap_or(0).clamp(0, len);
    Ok(slice(&chars, len - count, count))
}

pub(crate) fn replace(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(s) = env.arg_text(args, 0)? else { return Ok(Value::Null) };
    let from = env.arg_text(args, 1)?.unwrap_or_default();
    let to = env.arg_text(args, 2)?.unwrap_or_default();
    if from.is_empty() {
        return Ok(Value::str(s));
    }
    let found = s.matches(&from).count();
    if found.saturating_mul(to.len()) > MAX_TEXT {
        return Err(TOO_LONG.into());
    }
    limited_text(s.replace(&from, &to))
}

pub(crate) fn concat(env: &Env, args: &[Expr]) -> EvalResult {
    let mut s = String::new();
    for a in args {
        let x = env.eval(a)?;
        s.push_str(&env.text(&x));
        if s.len() > MAX_TEXT {
            return Err(TOO_LONG.into());
        }
    }
    Ok(Value::str(s))
}

pub(crate) fn to_text(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(env.arg_text(args, 0)?.map_or(Value::Null, Value::str))
}

pub(crate) fn index_of(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(s) = env.arg_text(args, 0)? else { return Ok(Value::Null) };
    let part = env.arg_text(args, 1)?.unwrap_or_default();
    Ok(Value::Num(s.find(&part).map_or(-1.0, |b| s[..b].chars().count() as f64)))
}

pub(crate) fn split(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(s) = env.arg_text(args, 0)? else { return Ok(Value::Null) };
    let sep = env.arg_text(args, 1)?.unwrap_or_default();
    Ok(Value::list(if sep.is_empty() { s.chars().map(|c| Value::str(c.to_string())).collect() } else { s.split(sep.as_str()).map(Value::str).collect() }))
}

pub(crate) fn join(env: &Env, args: &[Expr]) -> EvalResult {
    let l = env.arg_list(args)?;
    let sep = if args.len() > 1 { env.arg_text(args, 1)?.unwrap_or_default() } else { ", ".into() };
    let mut s = String::new();
    for (i, x) in l.iter().enumerate() {
        if i > 0 {
            s.push_str(&sep);
        }
        s.push_str(&env.text(x));
        if s.len() > MAX_TEXT {
            return Err(TOO_LONG.into());
        }
    }
    Ok(Value::str(s))
}

pub(crate) fn repeat(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(s) = env.arg_text(args, 0)? else { return Ok(Value::Null) };
    let k = env.arg_int(args, 1, "repeat() count")?.unwrap_or(0).max(0) as usize;
    if s.len().saturating_mul(k) > MAX_TEXT {
        return Err(TOO_LONG.into());
    }
    Ok(Value::str(s.repeat(k)))
}

/// The text of `padleft()` / `padright()`, and what fills it to the width.
fn padding(env: &Env, args: &[Expr]) -> Result<Option<(String, String)>, String> {
    let Some(s) = env.arg_text(args, 0)? else { return Ok(None) };
    let width = env.arg_int(args, 1, "pad width")?.unwrap_or(0).clamp(0, 100_000) as usize;
    let pad = env.arg_text(args, 2)?.and_then(|p| p.chars().next()).unwrap_or(' ');
    let fill = std::iter::repeat_n(pad, width.saturating_sub(s.chars().count())).collect();
    Ok(Some((s, fill)))
}

pub(crate) fn pad_left(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(padding(env, args)?.map_or(Value::Null, |(s, fill)| Value::str(fill + &s)))
}

pub(crate) fn pad_right(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(padding(env, args)?.map_or(Value::Null, |(s, fill)| Value::str(s + &fill)))
}

pub(crate) fn same(env: &Env, args: &[Expr]) -> EvalResult {
    let (a, b) = (env.eval(&args[0])?, env.eval(&args[1])?);
    if a.is_null() || b.is_null() {
        return Ok(Value::Null);
    }
    Ok(Value::Bool(env.same_key(&a, &b)))
}

pub(crate) fn format(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(x) = env.eval_num(&args[0], "format()")? else { return Ok(Value::Null) };
    let d = env.arg_int(args, 1, "format() decimals")?.unwrap_or(0).clamp(0, 15) as usize;
    Ok(Value::str(format!("{:.*}", d, round_to(x, d as i32, 0))))
}

/// An IFC GlobalId: 22 characters of the IFC base-64 alphabet, the first
/// one `0`-`3` (128 bits).
pub fn is_global_id(s: &str) -> bool {
    s.len() == 22 && s.as_bytes()[0].is_ascii_digit() && s.as_bytes()[0] <= b'3' && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

pub(crate) fn is_guid(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(env.arg_text(args, 0)?.map_or(Value::Null, |s| Value::Bool(is_global_id(&s))))
}

pub(crate) fn rank(env: &Env, args: &[Expr]) -> EvalResult {
    let x = env.eval(&args[0])?;
    if x.is_null() {
        return Ok(Value::Null);
    }
    let scale = match env.eval(&args[1])? {
        Value::Str(s) => s.split(',').map(|p| Value::str(p.trim())).collect(),
        other => env.list_of(other),
    };
    let key = Key::of(&env.named(x));
    Ok(scale.into_iter().position(|s| Key::of(&env.named(s)) == key).map_or(Value::Null, |p| Value::Num(p as f64 + 1.0)))
}

#[cfg(test)]
mod tests {
    use super::is_global_id as is_guid;

    #[test]
    fn guids() {
        assert!(is_guid("1Ri6dAvFvEOxun_An4x7pU"));
        assert!(is_guid("3$$$$$$$$$$$$$$$$$$$$$"));
        assert!(!is_guid("4Ri6dAvFvEOxun_An4x7pU"), "more than 128 bits");
        assert!(!is_guid("1Ri6dAvFvEOxun_An4x7p"));
        assert!(!is_guid("1Ri6dAvFvEOxun-An4x7pU"));
    }
}
