//! Conditions, three-valued logic and the kind of a value.

use super::{Env, EvalResult};
use crate::compile::Expr;
use crate::value::{parse_bool, parse_num, Value};

/// Kleene `and` / `or` on known-or-null booleans.
pub(super) fn and_nullable(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}
pub(super) fn or_nullable(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}
pub(super) fn xor_nullable(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    Some(a? != b?)
}
pub(super) fn nullable_bool(b: Option<bool>) -> Value {
    b.map_or(Value::Null, Value::Bool)
}

/// The last argument of `if()`, `ifs()` and `switch()`, when there is one.
fn otherwise(env: &Env, arg: Option<&Expr>) -> EvalResult {
    arg.map_or(Ok(Value::Null), |e| env.eval(e))
}

pub(crate) fn if_(env: &Env, args: &[Expr]) -> EvalResult {
    if env.truth(&args[0])? == Some(true) {
        env.eval(&args[1])
    } else {
        otherwise(env, args.get(2))
    }
}

pub(crate) fn ifs(env: &Env, args: &[Expr]) -> EvalResult {
    let pairs = args.chunks_exact(2);
    let last = pairs.remainder().first();
    for pair in pairs {
        if env.truth(&pair[0])? == Some(true) {
            return env.eval(&pair[1]);
        }
    }
    otherwise(env, last)
}

pub(crate) fn switch(env: &Env, args: &[Expr]) -> EvalResult {
    let x = env.eval(&args[0])?;
    let pairs = args[1..].chunks_exact(2);
    let last = pairs.remainder().first();
    for pair in pairs {
        let key = env.eval(&pair[0])?;
        if env.eq(&x, &key)? == Some(true) {
            return env.eval(&pair[1]);
        }
    }
    otherwise(env, last)
}

pub(crate) fn and(env: &Env, args: &[Expr]) -> EvalResult {
    let mut acc = Some(true);
    for a in args {
        acc = and_nullable(acc, env.truth(a)?);
        if acc == Some(false) {
            break;
        }
    }
    Ok(nullable_bool(acc))
}

pub(crate) fn or(env: &Env, args: &[Expr]) -> EvalResult {
    let mut acc = Some(false);
    for a in args {
        acc = or_nullable(acc, env.truth(a)?);
        if acc == Some(true) {
            break;
        }
    }
    Ok(nullable_bool(acc))
}

pub(crate) fn not(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(nullable_bool(env.truth(&args[0])?.map(|b| !b)))
}

pub(crate) fn xor(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(nullable_bool(xor_nullable(env.truth(&args[0])?, env.truth(&args[1])?)))
}

pub(crate) fn coalesce(env: &Env, args: &[Expr]) -> EvalResult {
    for a in args {
        let v = env.eval(a)?;
        if !v.is_empty() {
            return Ok(v);
        }
    }
    Ok(Value::Null)
}

pub(crate) fn if_error(env: &Env, args: &[Expr]) -> EvalResult {
    env.eval(&args[0]).or_else(|_| env.eval(&args[1]))
}

pub(crate) fn is_null(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(Value::Bool(env.eval(&args[0])?.is_null()))
}

pub(crate) fn is_empty(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(Value::Bool(env.eval(&args[0])?.is_empty()))
}

pub(crate) fn exists(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(Value::Bool(!env.eval(&args[0])?.is_empty()))
}

pub(crate) fn type_of(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(Value::str(env.eval(&args[0])?.kind()))
}

pub(crate) fn is_number(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(Value::Bool(match env.eval(&args[0])? {
        Value::Num(_) => true,
        Value::Str(s) => parse_num(&s).is_some(),
        _ => false,
    }))
}

pub(crate) fn is_integer(env: &Env, args: &[Expr]) -> EvalResult {
    let v = env.eval(&args[0])?;
    Ok(Value::Bool(v.as_num().is_some_and(|x| x.fract() == 0.0) && !matches!(v, Value::Bool(_))))
}

pub(crate) fn is_text(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(Value::Bool(matches!(env.eval(&args[0])?, Value::Str(_))))
}

pub(crate) fn is_bool(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(Value::Bool(match env.eval(&args[0])? {
        Value::Bool(_) => true,
        Value::Str(s) => !s.trim().is_empty() && parse_bool(&s).is_some(),
        _ => false,
    }))
}

pub(crate) fn to_bool(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(nullable_bool(match env.eval(&args[0])? {
        Value::Str(s) => parse_bool(&s),
        x => x.truth().unwrap_or(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kleene() {
        assert_eq!(and_nullable(None, Some(false)), Some(false));
        assert_eq!(and_nullable(None, Some(true)), None);
        assert_eq!(or_nullable(None, Some(true)), Some(true));
        assert_eq!(or_nullable(None, Some(false)), None);
    }
}
