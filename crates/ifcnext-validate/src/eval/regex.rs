//! Regular expressions: the pattern of a regex operation, and what each
//! function does with it and the text.

use super::text::built;
use super::{Env, EvalResult};
use crate::compile::{Expr, Pattern};
use crate::value::{parse_num, Value};
use ifcnext::FxMap;
use regex::Regex;
use std::cell::RefCell;
use std::sync::Arc;

thread_local! {
    static REGEX_CACHE: RefCell<FxMap<(String, String), Arc<Regex>>> = RefCell::new(FxMap::default());
}

/// A pattern computed per element, compiled at most once per thread.
fn dynamic_regex(pattern: &str, flags: &str) -> Result<Arc<Regex>, String> {
    REGEX_CACHE.with(|c| {
        let key = (pattern.to_string(), flags.to_string());
        if let Some(r) = c.borrow().get(&key) {
            return Ok(r.clone());
        }
        let r = Arc::new(crate::compile::regex_with_flags(pattern, flags, false)?);
        let mut c = c.borrow_mut();
        if c.len() > 512 {
            c.clear();
        }
        c.insert(key, r.clone());
        Ok(r)
    })
}

impl Env<'_, '_> {
    /// The expression of `pattern`; `None` when it is computed and has no value.
    pub(super) fn regex(&self, pattern: &Pattern) -> Result<Option<Arc<Regex>>, String> {
        match pattern {
            Pattern::Fixed(r) => Ok(Some(r.clone())),
            Pattern::Dynamic(p, flags) => {
                let Some(p) = self.eval_text(p)? else { return Ok(None) };
                let flags = match flags {
                    Some(f) => self.eval_text(f)?.unwrap_or_default(),
                    None => String::new(),
                };
                dynamic_regex(&p, &flags).map(Some)
            }
        }
    }
}

pub(crate) fn matches(_env: &Env, re: &Regex, text: &str, _extra: &[Expr]) -> EvalResult {
    Ok(Value::Bool(re.is_match(text)))
}

pub(crate) fn capture(env: &Env, re: &Regex, text: &str, extra: &[Expr]) -> EvalResult {
    let Some(caps) = re.captures(text) else { return Ok(Value::Null) };
    let is_index = |n: f64| n >= 0.0 && n.fract() == 0.0;
    let m = match extra.first() {
        None => caps.get(if caps.len() > 1 { 1 } else { 0 }),
        Some(g) => match env.eval(g)? {
            Value::Num(n) if is_index(n) => caps.get(n as usize),
            Value::Str(name) => match parse_num(&name) {
                Some(n) if is_index(n) => caps.get(n as usize),
                _ => caps.name(&name),
            },
            v => return Err(format!("capture(): the group is a number or a name, not {}", env.show(&v))),
        },
    };
    Ok(m.map_or(Value::Null, |m| Value::str(m.as_str())))
}

pub(crate) fn captures(_env: &Env, re: &Regex, text: &str, _extra: &[Expr]) -> EvalResult {
    Ok(Value::list(match re.captures(text) {
        None => Vec::new(),
        Some(caps) => caps.iter().skip(1).map(|m| m.map_or(Value::Null, |m| Value::str(m.as_str()))).collect(),
    }))
}

pub(crate) fn replace(env: &Env, re: &Regex, text: &str, extra: &[Expr]) -> EvalResult {
    let replacement = env.arg_text(extra, 0)?.unwrap_or_default();
    built(re.replace_all(text, replacement.as_str()).into_owned())
}

pub(crate) fn split(_env: &Env, re: &Regex, text: &str, _extra: &[Expr]) -> EvalResult {
    Ok(Value::list(re.split(text).map(Value::str).collect()))
}

pub(crate) fn count(_env: &Env, re: &Regex, text: &str, _extra: &[Expr]) -> EvalResult {
    Ok(Value::Num(re.find_iter(text).count() as f64))
}

pub(crate) fn find_all(_env: &Env, re: &Regex, text: &str, _extra: &[Expr]) -> EvalResult {
    Ok(Value::list(re.find_iter(text).map(|m| Value::str(m.as_str())).collect()))
}

pub(crate) fn escape(env: &Env, args: &[Expr]) -> EvalResult {
    Ok(env.arg_text(args, 0)?.map_or(Value::Null, |s| Value::str(regex::escape(&s))))
}
