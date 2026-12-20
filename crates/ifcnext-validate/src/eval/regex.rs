//! Regular expressions: the pattern of a regex operation, and what each
//! function does with it and the text.

use super::text::{limited_text, MAX_TEXT, TOO_LONG};
use super::{Env, EvalResult};
use crate::compile::{Expr, Pattern};
use crate::value::{parse_num, Value};
use ifcnext::FxMap;
use regex::{Captures, Regex};
use std::cell::RefCell;
use std::sync::Arc;

/// Compiled expressions by pattern and flags, and the memory they can take.
#[derive(Default)]
struct RegexCache {
    compiled: FxMap<(String, String), Arc<Regex>>,
    size: usize,
}

/// Most memory of the expressions a thread keeps.
const CACHE_SIZE: usize = 16 << 20;

thread_local! {
    static REGEX_CACHE: RefCell<RegexCache> = RefCell::new(RegexCache::default());
}

/// A pattern computed per element, compiled at most once per thread.
fn dynamic_regex(pattern: &str, flags: &str) -> Result<Arc<Regex>, String> {
    REGEX_CACHE.with(|c| {
        let key = (pattern.to_string(), flags.to_string());
        if let Some(r) = c.borrow().compiled.get(&key) {
            return Ok(r.clone());
        }
        let (r, size) = crate::compile::sized_regex(pattern, flags, false)?;
        let r = Arc::new(r);
        let mut c = c.borrow_mut();
        if c.size + size > CACHE_SIZE {
            *c = RegexCache::default();
        }
        c.size += size;
        c.compiled.insert(key, r.clone());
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
    let references = replacement.matches('$').count();
    let mut added = 0usize;
    let mut too_long = false;
    let replaced = re.replace_all(text, |found: &Captures| {
        // each `$1` adds at most what was found; far beyond the limit it is not even built
        let most = replacement.len() + references.saturating_mul(found[0].len());
        too_long |= added > MAX_TEXT || most > 16 * MAX_TEXT;
        let mut part = String::new();
        if !too_long {
            found.expand(&replacement, &mut part);
            added += part.len();
        }
        part
    });
    let replaced = replaced.into_owned();
    if too_long {
        return Err(TOO_LONG.into());
    }
    limited_text(replaced)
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
    env.arg_text(args, 0)?.map_or(Ok(Value::Null), |s| limited_text(regex::escape(&s)))
}
