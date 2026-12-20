//! Lists, and the functions that test or compute each item: their second
//! argument is evaluated with `it` (and the current element) set to the item.

use super::math::finite_number;
use super::{Env, EvalResult};
use crate::compile::Expr;
use crate::value::{Key, Value};
use std::cmp::Ordering;

/// Most memory of a list that a formula computes item by item (`map`, `(a, b)`).
const MAX_LIST: usize = 64 << 20;

/// Add the size of `v` to `size`, inner lists and their text too; stops above [`MAX_LIST`].
fn add_size(v: &Value, size: &mut usize) {
    *size += size_of::<Value>();
    match v {
        Value::Str(s) => *size += s.len(),
        Value::List(l) => {
            for x in l.iter() {
                if *size > MAX_LIST {
                    return;
                }
                add_size(x, size);
            }
        }
        _ => {}
    }
}

/// The list of `values`, unless it gets too large.
fn bounded(values: impl Iterator<Item = EvalResult>) -> EvalResult {
    let mut out = Vec::new();
    let mut size = 0;
    for v in values {
        let v = v?;
        add_size(&v, &mut size);
        if size > MAX_LIST {
            return Err(format!("list larger than {} MiB", MAX_LIST >> 20));
        }
        out.push(v);
    }
    Ok(Value::list(out))
}

/// Whether `x` passes the test of a list function; without one, whether it is true.
fn passes(env: &Env, args: &[Expr], x: &Value) -> Result<bool, String> {
    let truth = match args.get(1) {
        Some(test) => env.with(x).truth(test)?,
        None => x.truth()?,
    };
    Ok(truth == Some(true))
}

/// As [`passes`], but without a test, whether `x` has a value (`count()`, `first()`).
fn passes_or_present(env: &Env, args: &[Expr], x: &Value) -> Result<bool, String> {
    if args.len() > 1 {
        passes(env, args, x)
    } else {
        Ok(!x.is_null())
    }
}

fn any_passes(env: &Env, args: &[Expr]) -> Result<bool, String> {
    for x in &env.arg_list(args)? {
        if passes(env, args, x)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn any(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(Value::Bool(any_passes(env, args)?))
}

pub(crate) fn none(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(Value::Bool(!any_passes(env, args)?))
}

pub(crate) fn all(env: &Env, args: &[Expr]) -> EvalResult {
    for x in &env.arg_list(args)? {
        if !passes(env, args, x)? {
            return Ok(Value::Bool(false));
        }
    }
    Ok(Value::Bool(true))
}

pub(crate) fn count(env: &Env, args: &[Expr]) -> EvalResult {
    let mut n = 0usize;
    for x in &env.arg_list(args)? {
        n += usize::from(passes_or_present(env, args, x)?);
    }
    Ok(Value::Num(n as f64))
}

pub(crate) fn first(env: &Env, args: &[Expr]) -> EvalResult {
    for x in env.arg_list(args)? {
        if passes_or_present(env, args, &x)? {
            return Ok(x);
        }
    }
    Ok(Value::Null)
}

pub(crate) fn filter(env: &Env, args: &[Expr]) -> EvalResult {
    let mut out = Vec::new();
    for x in env.arg_list(args)? {
        if passes(env, args, &x)? {
            out.push(x);
        }
    }
    Ok(Value::list(out))
}

pub(crate) fn map(env: &Env, args: &[Expr]) -> EvalResult {
    let items = env.arg_list(args)?;
    bounded(items.iter().map(|x| env.with(x).eval(&args[1])))
}

/// Sum and number of the items (or of the second argument on each) that have a value.
fn total(env: &Env, args: &[Expr], what: &str) -> Result<(f64, usize), String> {
    let (mut sum, mut n) = (0.0, 0);
    for x in env.arg_list(args)? {
        let v = match args.get(1) {
            Some(c) => env.with(&x).eval(c)?,
            None => x,
        };
        if let Some(k) = env.num(&v, what)? {
            sum += k;
            n += 1;
        }
    }
    Ok((sum, n))
}

pub(crate) fn sum(env: &Env, args: &[Expr]) -> EvalResult {
    finite_number(total(env, args, "sum()")?.0)
}

pub(crate) fn avg(env: &Env, args: &[Expr]) -> EvalResult {
    match total(env, args, "avg()")? {
        (_, 0) => Ok(Value::Null),
        (sum, n) => finite_number(sum / n as f64),
    }
}

/// The first item whose second argument is `better` than that of every other.
fn best_by(env: &Env, args: &[Expr], better: fn(&f64, &f64) -> bool) -> EvalResult {
    let mut best: Option<(f64, Value)> = None;
    for x in env.arg_list(args)? {
        let Some(k) = env.num(&env.with(&x).eval(&args[1])?, "minby()/maxby()")? else { continue };
        if best.as_ref().is_none_or(|(b, _)| better(&k, b)) {
            best = Some((k, x));
        }
    }
    Ok(best.map_or(Value::Null, |b| b.1))
}

pub(crate) fn min_by(env: &Env, args: &[Expr]) -> EvalResult {
    best_by(env, args, f64::lt)
}

pub(crate) fn max_by(env: &Env, args: &[Expr]) -> EvalResult {
    best_by(env, args, f64::gt)
}

pub(crate) fn elements(env: &Env, args: &[Expr]) -> EvalResult {
    let pattern = env.arg_text(args, 0)?.unwrap_or_default();
    let mut out = Vec::new();
    for &id in env.cx.elements_of(&pattern).iter() {
        let item = Value::Elem(id);
        if args.len() < 2 || passes(env, args, &item)? {
            out.push(item);
        }
    }
    Ok(Value::list(out))
}

pub(crate) fn list(env: &Env, args: &[Expr]) -> EvalResult {
    bounded(args.iter().map(|a| env.eval(a)))
}

pub(crate) fn at(env: &Env, args: &[Expr]) -> EvalResult {
    let l = env.arg_list(args)?;
    let Some(i) = env.arg_int(args, 1, "at() index")? else { return Ok(Value::Null) };
    let i = if i < 0 { l.len() as i64 + i } else { i };
    Ok(if i < 0 { Value::Null } else { l.get(i as usize).cloned().unwrap_or(Value::Null) })
}

pub(crate) fn last(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(env.arg_list(args)?.pop().unwrap_or(Value::Null))
}

pub(crate) fn distinct(env: &Env, args: &[Expr]) -> EvalResult {
    let mut seen = std::collections::HashSet::new();
    let mut items = env.arg_list(args)?;
    items.retain(|x| seen.insert(Key::of(&env.named(x.clone()))));
    Ok(Value::list(items))
}

pub(crate) fn sort(env: &Env, args: &[Expr]) -> EvalResult {
    let mut l: Vec<Value> = env.arg_list(args)?.into_iter().map(|x| env.named(x)).collect();
    let all_num = l.iter().all(|x| x.is_null() || x.as_num().is_some());
    l.sort_by(|a, b| {
        if all_num {
            a.as_num().unwrap_or(f64::NEG_INFINITY).partial_cmp(&b.as_num().unwrap_or(f64::NEG_INFINITY)).unwrap_or(Ordering::Equal)
        } else {
            a.to_string().cmp(&b.to_string())
        }
    });
    Ok(Value::list(l))
}
