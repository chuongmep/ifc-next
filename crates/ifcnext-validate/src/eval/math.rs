//! Numbers.

use super::{Env, EvalResult};
use crate::compile::Expr;
use crate::value::{num_text, parse_num, Value};

pub(super) fn finite_number(n: f64) -> EvalResult {
    if n.is_finite() {
        Ok(Value::Num(n))
    } else {
        Err("the result is not a finite number".into())
    }
}

/// Round half away from zero to `d` decimals (negative: tens, hundreds).
/// `mode` 0 rounds to the nearest, 1 away from zero, 2 towards zero.
pub(super) fn round_to(x: f64, d: i32, mode: i8) -> f64 {
    let p = 10f64.powi(d);
    let y = x * p;
    if !y.is_finite() || y.abs() >= 4_503_599_627_370_496.0 {
        // 2^52 and up: already whole at this scale, nothing to round
        return x;
    }
    // nudge by a few ULPs so that 2.675 (stored as 2.67499999...) rounds like it reads
    let y = y + y.signum() * y.abs() * 4.0 * f64::EPSILON;
    let r = match mode {
        0 => y.round(),
        // the nudge must not lift a whole number to the next one
        1 if (x * p - y.round()).abs() <= y.abs() * 4.0 * f64::EPSILON => y.round(),
        1 if y >= 0.0 => y.ceil(),
        1 => y.floor(),
        _ => y.trunc(),
    };
    r / p
}

/// The first `N` arguments as numbers; `None` when one of them has no value.
fn numbers<const N: usize>(env: &Env, args: &[Expr], what: &str) -> Result<Option<[f64; N]>, String> {
    let mut out = [0.0; N];
    let mut missing = false;
    for (slot, a) in out.iter_mut().zip(args) {
        match env.eval_num(a, what)? {
            Some(n) => *slot = n,
            None => missing = true,
        }
    }
    Ok((!missing).then_some(out))
}

pub(crate) fn to_number(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(match env.eval(&args[0])? {
        Value::Num(n) => Value::Num(n),
        Value::Bool(b) => Value::Num(b as u8 as f64),
        Value::Str(s) => parse_num(&s).map_or(Value::Null, Value::Num),
        _ => Value::Null,
    })
}

/// `op` on the first argument.
fn unary(env: &Env, args: &[Expr], what: &str, op: impl Fn(f64) -> f64) -> EvalResult {
    env.eval_num(&args[0], what)?.map_or(Ok(Value::Null), |x| finite_number(op(x)))
}

pub(crate) fn abs(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "abs()", f64::abs)
}

pub(crate) fn floor(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "floor()", f64::floor)
}

pub(crate) fn ceil(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "ceil()", f64::ceil)
}

pub(crate) fn trunc(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "trunc()", f64::trunc)
}

pub(crate) fn exp(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "exp()", f64::exp)
}

pub(crate) fn sin(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "sin()", f64::sin)
}

pub(crate) fn cos(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "cos()", f64::cos)
}

pub(crate) fn tan(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "tan()", f64::tan)
}

pub(crate) fn asin(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "asin()", f64::asin)
}

pub(crate) fn acos(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "acos()", f64::acos)
}

pub(crate) fn atan(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "atan()", f64::atan)
}

pub(crate) fn degrees(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "degrees()", f64::to_degrees)
}

pub(crate) fn radians(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "radians()", f64::to_radians)
}

pub(crate) fn sign(env: &Env, args: &[Expr]) -> EvalResult {
    unary(env, args, "sign()", |x| if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { 0.0 })
}

/// `mode` as in [`round_to`].
fn rounded(env: &Env, args: &[Expr], mode: i8) -> EvalResult {
    let Some(x) = env.eval_num(&args[0], "round()")? else { return Ok(Value::Null) };
    let d = env.arg_int(args, 1, "round() decimals")?.unwrap_or(0).clamp(-15, 15) as i32;
    finite_number(round_to(x, d, mode))
}

pub(crate) fn round(env: &Env, args: &[Expr]) -> EvalResult {
    rounded(env, args, 0)
}

pub(crate) fn round_up(env: &Env, args: &[Expr]) -> EvalResult {
    rounded(env, args, 1)
}

pub(crate) fn round_down(env: &Env, args: &[Expr]) -> EvalResult {
    rounded(env, args, 2)
}

pub(crate) fn sqrt(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(x) = env.eval_num(&args[0], "sqrt()")? else { return Ok(Value::Null) };
    if x < 0.0 {
        return Err(format!("sqrt() of a negative number ({})", num_text(x)));
    }
    finite_number(x.sqrt())
}

pub(crate) fn pow(env: &Env, args: &[Expr]) -> EvalResult {
    let Some([a, b]) = numbers(env, args, "pow()")? else { return Ok(Value::Null) };
    finite_number(a.powf(b))
}

/// The number a logarithm is taken of.
fn log_arg(env: &Env, args: &[Expr]) -> Result<Option<f64>, String> {
    match env.eval_num(&args[0], "log()")? {
        Some(x) if x <= 0.0 => Err(format!("logarithm of {} (must be > 0)", num_text(x))),
        x => Ok(x),
    }
}

pub(crate) fn ln(env: &Env, args: &[Expr]) -> EvalResult {
    log_arg(env, args)?.map_or(Ok(Value::Null), |x| finite_number(x.ln()))
}

pub(crate) fn log10(env: &Env, args: &[Expr]) -> EvalResult {
    log_arg(env, args)?.map_or(Ok(Value::Null), |x| finite_number(x.log10()))
}

pub(crate) fn log(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(base) = args.get(1) else { return log10(env, args) };
    let Some(x) = log_arg(env, args)? else { return Ok(Value::Null) };
    let Some(b) = env.eval_num(base, "log() base")? else { return Ok(Value::Null) };
    if b <= 0.0 || b == 1.0 {
        return Err(format!("log() base {} (must be > 0 and not 1)", num_text(b)));
    }
    finite_number(x.log(b))
}

pub(crate) fn atan2(env: &Env, args: &[Expr]) -> EvalResult {
    let Some([y, x]) = numbers::<2>(env, args, "atan2()")? else { return Ok(Value::Null) };
    finite_number(y.atan2(x))
}

pub(crate) fn pi(_env: &Env, _args: &[Expr]) -> EvalResult {
    Ok(Value::Num(std::f64::consts::PI))
}

/// The number `pick` keeps of all the arguments and the items of lists.
fn extreme(env: &Env, args: &[Expr], what: &str, pick: fn(f64, f64) -> f64) -> EvalResult {
    let mut best: Option<f64> = None;
    for a in args {
        for x in env.list_of(env.eval(a)?) {
            if let Some(k) = env.num(&x, what)? {
                best = Some(best.map_or(k, |b| pick(b, k)));
            }
        }
    }
    Ok(best.map_or(Value::Null, Value::Num))
}

pub(crate) fn min(env: &Env, args: &[Expr]) -> EvalResult {
    extreme(env, args, "min()", f64::min)
}

pub(crate) fn max(env: &Env, args: &[Expr]) -> EvalResult {
    extreme(env, args, "max()", f64::max)
}

pub(crate) fn modulo(env: &Env, args: &[Expr]) -> EvalResult {
    let Some([a, b]) = numbers::<2>(env, args, "mod()")? else { return Ok(Value::Null) };
    if b == 0.0 {
        return Err("mod() by zero".into());
    }
    finite_number(a - b * (a / b).floor())
}

pub(crate) fn clamp(env: &Env, args: &[Expr]) -> EvalResult {
    let Some([x, lo, hi]) = numbers::<3>(env, args, "clamp()")? else { return Ok(Value::Null) };
    if lo > hi {
        return Err("clamp(): the low bound is above the high bound".into());
    }
    finite_number(x.clamp(lo, hi))
}

pub(crate) fn approx(env: &Env, args: &[Expr]) -> EvalResult {
    let Some([a, b, tol]) = numbers::<3>(env, args, "approx()")? else { return Ok(Value::Null) };
    // the bounds b - tol and b + tol, widened by a few ULPs: |a - b|
    // and the bounds themselves round, so a value written on the
    // bound (1.000002 for 1 within 2e-6) would fall just outside it
    let tol = tol.abs();
    let (lo, hi) = (b - tol, b + tol);
    let ulps = |x: f64| x.abs() * 8.0 * f64::EPSILON;
    Ok(Value::Bool(a >= lo - ulps(lo) && a <= hi + ulps(hi)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding() {
        assert_eq!(round_to(2.5, 0, 0), 3.0);
        assert_eq!(round_to(-2.5, 0, 0), -3.0);
        assert_eq!(round_to(2.675, 2, 0), 2.68);
        assert_eq!(round_to(1234.0, -2, 0), 1200.0);
        assert_eq!(round_to(1.01, 0, 1), 2.0);
        assert_eq!(round_to(-1.01, 0, 1), -2.0);
        assert_eq!(round_to(1.99, 0, 2), 1.0);
        assert_eq!(round_to(-1.99, 0, 2), -1.0);
    }
}
