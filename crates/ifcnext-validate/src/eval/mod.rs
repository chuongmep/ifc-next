//! The evaluator: a compiled formula against one element.
//!
//! Evaluation is free of shared mutable state (the current element, the
//! list item and the record cache are passed in), so elements are checked
//! in parallel.
//!
//! This module holds the environment and the walk over the expression; the
//! functions are in the modules below, one small function each.

pub(crate) mod date;
pub(crate) mod geometry;
pub(crate) mod list;
pub(crate) mod logic;
pub(crate) mod math;
pub(crate) mod model;
pub(crate) mod regex;
pub(crate) mod text;

mod context;
mod fields;

pub use context::{type_glob, Cache, Ctx};
pub(crate) use fields::known_attrs;

use crate::compile::{Agg, AggKind, Expr, Pattern, F, L};
use crate::syntax::{BinOp, UnOp};
use crate::value::{num_cmp, num_eq, parse_bool, parse_num, Key, Value};
use ifcnext::FxMap;
use logic::{and3, opt, or3, xor3};
use math::num_v;
use std::cmp::Ordering;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// An evaluation error: shown on the element's row, the run goes on.
pub type EvalResult = Result<Value, String>;

/// Data an aggregate computed over the scope.
#[derive(Clone, Debug)]
pub enum AggData {
    /// Key → number of elements, and the scope size.
    Tally(FxMap<Key, usize>, usize),
    /// A single value (sum, min, max, mean).
    Scalar(Value),
}

/// The state of one evaluation.
#[derive(Clone)]
pub struct Env<'a, 'm> {
    pub cx: &'a Ctx<'m>,
    pub cache: &'a Cache,
    /// The element being checked (`None` in model-level rules).
    pub cur: Option<u64>,
    /// The item of a list function.
    pub it: Option<Value>,
    /// The element a list function was called on.
    pub outer: Option<u64>,
    pub aggs: &'a [Agg],
    pub agg_data: &'a [AggData],
    /// Set when a field access finds a value (by slot), for the report of
    /// fields never found.
    pub found: Option<&'a [AtomicBool]>,
}

impl<'a, 'm> Env<'a, 'm> {
    /// The same environment with another current element and item.
    fn with(&self, item: &Value) -> Env<'a, 'm> {
        let mut e = self.clone();
        e.it = Some(item.clone());
        if let Value::Elem(id) = item {
            // `outer` is the element checked, however deep the list functions nest
            e.outer = self.outer.or(self.cur);
            e.cur = Some(*id);
        }
        e
    }

    fn cur(&self) -> Result<u64, String> {
        self.cur.ok_or_else(|| "this rule checks the model, not elements: fields cannot be read here".to_string())
    }

    /// Elements as their names (inside lists too), for comparison and text.
    pub(crate) fn named(&self, v: Value) -> Value {
        match v {
            Value::Elem(id) => Value::str(self.elem_name(id)),
            Value::List(l) if l.iter().any(|x| matches!(x, Value::Elem(_) | Value::List(_))) => Value::list(l.iter().map(|x| self.named(x.clone())).collect()),
            v => v,
        }
    }

    /// A value as text (elements by name).
    pub fn text(&self, v: &Value) -> String {
        match v {
            Value::Elem(_) | Value::List(_) => self.named(v.clone()).to_string(),
            v => v.to_string(),
        }
    }

    fn eval_text(&self, c: &Expr) -> Result<Option<String>, String> {
        let v = self.eval(c)?;
        Ok(if v.is_null() { None } else { Some(self.text(&v)) })
    }

    fn eval_num(&self, c: &Expr, what: &str) -> Result<Option<f64>, String> {
        let v = self.eval(c)?;
        self.num(&v, what)
    }

    fn num(&self, v: &Value, what: &str) -> Result<Option<f64>, String> {
        match v {
            Value::Null => Ok(None),
            Value::Str(s) if s.trim().is_empty() => Ok(None),
            v => v.as_num().map(Some).ok_or_else(|| format!("{what}: {} is {}, not a number", self.show(v), v.kind())),
        }
    }

    /// A value for a message: text in quotes.
    fn show(&self, v: &Value) -> String {
        match v {
            Value::Str(s) => format!("{:?}", &**s),
            v => self.text(v),
        }
    }

    fn truth(&self, c: &Expr) -> Result<Option<bool>, String> {
        let v = self.eval(c)?;
        v.truth()
    }

    /// `a == b`: `None` when either side is null.
    pub fn eq(&self, a: &Value, b: &Value) -> Result<Option<bool>, String> {
        let (a, b) = (self.named(a.clone()), self.named(b.clone()));
        Ok(Some(match (&a, &b) {
            (Value::Null, _) | (_, Value::Null) => return Ok(None),
            (Value::List(x), Value::List(y)) => {
                if x.len() != y.len() {
                    return Ok(Some(false));
                }
                for (p, q) in x.iter().zip(y.iter()) {
                    match self.eq(p, q)? {
                        Some(true) => {}
                        Some(false) => return Ok(Some(false)),
                        None if p.is_null() && q.is_null() => {}
                        None => return Ok(Some(false)),
                    }
                }
                true
            }
            (Value::List(_), _) | (_, Value::List(_)) => return Err("a list cannot be compared with a single value: use \"x in list\", any(list, ...) or count(list)".into()),
            (Value::Bool(x), o) | (o, Value::Bool(x)) => match o {
                Value::Bool(y) => x == y,
                Value::Num(n) => (*n != 0.0) == *x,
                Value::Str(s) => parse_bool(s) == Some(*x),
                _ => false,
            },
            (Value::Num(x), Value::Num(y)) => num_eq(*x, *y),
            (Value::Num(x), Value::Str(s)) | (Value::Str(s), Value::Num(x)) => parse_num(s).is_some_and(|y| num_eq(*x, y)),
            (Value::Str(x), Value::Str(y)) => x == y,
            _ => false,
        }))
    }

    /// Order of `a` and `b`: numbers as numbers (text that reads as a
    /// number too), text as text. `None` when either side is null.
    fn ord(&self, a: &Value, b: &Value) -> Result<Option<Ordering>, String> {
        let (a, b) = (self.named(a.clone()), self.named(b.clone()));
        if a.is_null() || b.is_null() {
            return Ok(None);
        }
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
            if !matches!((&a, &b), (Value::Str(_), Value::Str(_))) || (parse_num(&a.to_string()).is_some() && parse_num(&b.to_string()).is_some()) {
                return num_cmp(x, y).map(Some).ok_or_else(|| "cannot order NaN".into());
            }
        }
        match (&a, &b) {
            (Value::Str(x), Value::Str(y)) => Ok(Some(x.cmp(y))),
            (Value::List(_), _) | (_, Value::List(_)) => Err("a list cannot be ordered against a value: use min(), max() or any()".into()),
            _ => Err(format!("cannot compare {} ({}) with {} ({})", self.show(&a), a.kind(), self.show(&b), b.kind())),
        }
    }

    fn list_of(&self, v: Value) -> Vec<Value> {
        match v {
            Value::Null => Vec::new(),
            Value::List(l) => l.as_ref().clone(),
            v => vec![v],
        }
    }

    /// Whether `a` and `b` have the same tally key: elements by name, text
    /// trimmed and without case.
    fn same_key(&self, a: &Value, b: &Value) -> bool {
        Key::of(&self.named(a.clone())) == Key::of(&self.named(b.clone()))
    }

    /// Evaluate.
    pub fn eval(&self, c: &Expr) -> EvalResult {
        match c {
            Expr::Const(v) => Ok(v.clone()),
            Expr::Get(a) => self.get(self.cur()?, a),
            Expr::Raw(i) => self.raw(self.cur()?, *i),
            Expr::Rel(r) => {
                let id = self.cur()?;
                let v = self.cx.g.follow(self.cx.m, id, *r);
                Ok(if r.single() {
                    v.first().map_or(Value::Null, |x| Value::Elem(*x))
                } else {
                    Value::list(v.into_iter().map(Value::Elem).collect())
                })
            }
            Expr::On(base, inner) => {
                let on = |v: &Value| match v {
                    Value::Null => Ok(Value::Null),
                    Value::Elem(id) => Env { cur: Some(*id), ..self.clone() }.eval(inner),
                    v => Err(format!("{} is {}, not an element: \".[...]\" reads fields of elements", self.show(v), v.kind())),
                };
                match self.eval(base)? {
                    Value::List(l) => Ok(Value::list(l.iter().map(on).collect::<Result<_, _>>()?)),
                    v => on(&v),
                }
            }
            Expr::It => self.it.clone().ok_or_else(|| "\"it\" is the item inside any(), all(), count(), filter(), map(), ...".into()),
            Expr::Outer => self.outer.map(Value::Elem).ok_or_else(|| "\"outer\" is the element a list function is called on, inside any(), all(), ...".into()),
            Expr::Un(op, x) => {
                let v = self.eval(x)?;
                match op {
                    UnOp::Not => Ok(opt(v.truth()?.map(|b| !b))),
                    UnOp::Neg => Ok(self.num(&v, "-x")?.map_or(Value::Null, |n| Value::Num(-n))),
                    UnOp::Plus => Ok(self.num(&v, "+x")?.map_or(Value::Null, Value::Num)),
                }
            }
            Expr::Bin(op, a, b) => self.bin(*op, a, b),
            Expr::In(x, list, neg) => {
                let x = self.eval(x)?;
                if x.is_null() {
                    return Ok(Value::Null);
                }
                let l = self.eval(list)?;
                // `x in ('a')` is one item in parentheses: a list of one
                let items = match l {
                    Value::List(l) => l,
                    Value::Null => return Ok(Value::Null),
                    v => Arc::new(vec![v]),
                };
                let mut hit = false;
                for i in items.iter() {
                    if self.eq(&x, i)? == Some(true) {
                        hit = true;
                        break;
                    }
                }
                Ok(Value::Bool(hit != *neg))
            }
            Expr::Between(x, lo, hi, neg) => {
                let (x, lo, hi) = (self.eval(x)?, self.eval(lo)?, self.eval(hi)?);
                let (Some(a), Some(b)) = (self.ord(&x, &lo)?, self.ord(&x, &hi)?) else { return Ok(Value::Null) };
                let inside = a != Ordering::Less && b != Ordering::Greater;
                Ok(Value::Bool(inside != *neg))
            }
            Expr::Is(x, empty, neg) => {
                let v = self.eval(x)?;
                let r = if *empty { v.is_empty() } else { v.is_null() };
                Ok(Value::Bool(r != *neg))
            }
            Expr::Re(f, text, pattern, extra) => self.regex_call(*f, text, pattern, extra),
            Expr::Call(f, args) => self.call(*f, args),
            Expr::Lazy(l, args) => self.lazy(*l, args),
            Expr::Agg(slot) => self.agg(*slot),
            Expr::Once(x) => {
                // keyed by the node's address: the formula lives as long as the run
                let key = &**x as *const Expr as usize;
                if let Some(v) = self.cx.once.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
                    return Ok(v.clone());
                }
                let model = Env { cur: None, it: None, outer: None, ..self.clone() };
                let v = model.eval(x)?;
                self.cx.once.lock().unwrap_or_else(|e| e.into_inner()).insert(key, v.clone());
                Ok(v)
            }
        }
    }

    fn bin(&self, op: BinOp, a: &Expr, b: &Expr) -> EvalResult {
        match op {
            BinOp::And => {
                let x = self.truth(a)?;
                if x == Some(false) {
                    return Ok(Value::Bool(false));
                }
                Ok(opt(and3(x, self.truth(b)?)))
            }
            BinOp::Or => {
                let x = self.truth(a)?;
                if x == Some(true) {
                    return Ok(Value::Bool(true));
                }
                Ok(opt(or3(x, self.truth(b)?)))
            }
            BinOp::Implies => {
                let x = self.truth(a)?;
                if x == Some(false) {
                    return Ok(Value::Bool(true));
                }
                Ok(opt(or3(x.map(|v| !v), self.truth(b)?)))
            }
            BinOp::Xor => Ok(opt(xor3(self.truth(a)?, self.truth(b)?))),
            BinOp::Concat => {
                let (x, y) = (self.eval(a)?, self.eval(b)?);
                text::built(self.text(&x) + &self.text(&y))
            }
            BinOp::Eq | BinOp::Ne => {
                let (x, y) = (self.eval(a)?, self.eval(b)?);
                let r = self.eq(&x, &y)?;
                Ok(opt(if op == BinOp::Ne { r.map(|v| !v) } else { r }))
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let (x, y) = (self.eval(a)?, self.eval(b)?);
                let Some(o) = self.ord(&x, &y)? else { return Ok(Value::Null) };
                Ok(Value::Bool(match op {
                    BinOp::Lt => o == Ordering::Less,
                    BinOp::Le => o != Ordering::Greater,
                    BinOp::Gt => o == Ordering::Greater,
                    _ => o != Ordering::Less,
                }))
            }
            BinOp::Match | BinOp::NotMatch => unreachable!("compiled into Expr::Re"),
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow => {
                let (xv, yv) = (self.eval(a)?, self.eval(b)?);
                let what = if op == BinOp::Add { "arithmetic (join text with &)" } else { "arithmetic" };
                let (Some(x), Some(y)) = (self.num(&xv, what)?, self.num(&yv, what)?) else { return Ok(Value::Null) };
                match op {
                    BinOp::Add => num_v(x + y),
                    BinOp::Sub => num_v(x - y),
                    BinOp::Mul => num_v(x * y),
                    BinOp::Div if y == 0.0 => Err("division by zero".into()),
                    BinOp::Div => num_v(x / y),
                    BinOp::Mod if y == 0.0 => Err("modulo by zero".into()),
                    BinOp::Mod => num_v(x - y * (x / y).floor()),
                    _ => num_v(x.powf(y)),
                }
            }
        }
    }

    fn regex_call(&self, f: F, text: &Expr, pattern: &Pattern, extra: &[Expr]) -> EvalResult {
        let run = match f {
            F::RegexCi => regex::matches as fn(&Env, &::regex::Regex, &str, &[Expr]) -> EvalResult,
            F::Matches => regex::matches,
            F::Capture => regex::capture,
            F::Captures => regex::captures,
            F::RegexReplace => regex::replace,
            F::RegexSplit => regex::split,
            F::RegexCount => regex::count,
            F::RegexFindAll => regex::find_all,
            _ => unreachable!("not a regex function"),
        };
        let Some(re) = self.regex(pattern)? else { return Ok(Value::Null) };
        let v = self.eval(text)?;
        if v.is_null() {
            return Ok(Value::Null);
        }
        run(self, &re, &self.text(&v), extra)
    }

    fn lazy(&self, l: L, args: &[Expr]) -> EvalResult {
        let run = match l {
            L::If => logic::if_ as fn(&Env, &[Expr]) -> EvalResult,
            L::Ifs => logic::ifs,
            L::Switch => logic::switch,
            L::And => logic::and,
            L::Or => logic::or,
            L::Coalesce => logic::coalesce,
            L::IfError => logic::if_error,
            L::Any => list::any,
            L::All => list::all,
            L::NoneOf => list::none,
            L::Count => list::count,
            L::First => list::first,
            L::Filter => list::filter,
            L::Map => list::map,
            L::Sum => list::sum,
            L::Avg => list::avg,
            L::MinBy => list::min_by,
            L::MaxBy => list::max_by,
            L::Elements => list::elements,
        };
        run(self, args)
    }

    fn call(&self, f: F, args: &[Expr]) -> EvalResult {
        let run = match f {
            F::Not => logic::not as fn(&Env, &[Expr]) -> EvalResult,
            F::Xor => logic::xor,
            F::IsNull => logic::is_null,
            F::IsEmpty => logic::is_empty,
            F::Exists => logic::exists,
            F::TypeOf => logic::type_of,
            F::IsNumber => logic::is_number,
            F::IsInteger => logic::is_integer,
            F::IsText => logic::is_text,
            F::IsBool => logic::is_bool,
            F::Text => text::to_text,
            F::Num => math::to_number,
            F::Bool => logic::to_bool,
            F::List => list::list,
            F::At => list::at,
            F::Last => list::last,
            F::Distinct => list::distinct,
            F::Sort => list::sort,
            F::Len => text::len,
            F::Upper => text::upper,
            F::Lower => text::lower,
            F::Trim => text::trim,
            F::LTrim => text::trim_start,
            F::RTrim => text::trim_end,
            F::Contains => text::contains,
            F::StartsWith => text::starts_with,
            F::EndsWith => text::ends_with,
            F::Substring => text::substring,
            F::Mid => text::mid,
            F::Left => text::left,
            F::Right => text::right,
            F::Replace => text::replace,
            F::Concat => text::concat,
            F::IndexOf => text::index_of,
            F::Split => text::split,
            F::Join => text::join,
            F::Repeat => text::repeat,
            F::PadLeft => text::pad_left,
            F::PadRight => text::pad_right,
            F::Same => text::same,
            F::Format => text::format,
            F::Rank => text::rank,
            F::IsGuid => text::is_guid,
            F::IsDate => date::is_date,
            F::Today => date::today,
            F::RegexEscape => regex::escape,
            F::Abs => math::abs,
            F::Round => math::round,
            F::RoundUp => math::round_up,
            F::RoundDown => math::round_down,
            F::Floor => math::floor,
            F::Ceil => math::ceil,
            F::Trunc => math::trunc,
            F::Sqrt => math::sqrt,
            F::Pow => math::pow,
            F::Exp => math::exp,
            F::Ln => math::ln,
            F::Log => math::log,
            F::Log10 => math::log10,
            F::Sin => math::sin,
            F::Cos => math::cos,
            F::Tan => math::tan,
            F::Asin => math::asin,
            F::Acos => math::acos,
            F::Atan => math::atan,
            F::Atan2 => math::atan2,
            F::Pi => math::pi,
            F::Min => math::min,
            F::Max => math::max,
            F::Sign => math::sign,
            F::Mod => math::modulo,
            F::Clamp => math::clamp,
            F::Approx => math::approx,
            F::Degrees => math::degrees,
            F::Radians => math::radians,
            F::Convert => model::convert,
            F::Unit => model::unit,
            F::Schema => model::schema,
            F::IsA => model::is_a,
            F::HasPset => model::has_pset,
            F::Psets => model::psets,
            F::Attr => model::attr,
            F::IdsFacet => model::ids_facet,
            F::Location => geometry::location,
            F::BboxMin => geometry::bbox_min,
            F::BboxMax => geometry::bbox_max,
            F::BboxSize => geometry::bbox_size,
            F::RegexCi | F::Matches | F::Capture | F::Captures | F::RegexReplace | F::RegexSplit | F::RegexCount | F::RegexFindAll => unreachable!("regex functions compile to Expr::Re"),
        };
        run(self, args)
    }

    fn agg(&self, slot: usize) -> EvalResult {
        let (Some(agg), Some(data)) = (self.aggs.get(slot), self.agg_data.get(slot)) else {
            return Err("aggregates (count_of, is_unique, sum_of, ...) are computed over a rule's scope and cannot be used here".into());
        };
        match (data, agg.kind) {
            (AggData::Tally(_, n), AggKind::CountOf) if agg.key.is_none() => Ok(Value::Num(*n as f64)),
            (AggData::Tally(t, _), AggKind::CountOf | AggKind::IsUnique) => {
                let key = agg.key.as_ref().expect("count_of with a key");
                let v = self.key_value(key)?;
                let k = if agg.exact { Key::exact(&v) } else { Key::of(&v) };
                let c = t.get(&k).copied().unwrap_or(0);
                if agg.kind == AggKind::IsUnique && k == Key::Empty {
                    // a missing value is neither unique nor shared: the check is missing
                    return Ok(Value::Null);
                }
                Ok(if agg.kind == AggKind::CountOf { Value::Num(c as f64) } else { Value::Bool(c <= 1) })
            }
            (AggData::Tally(t, _), AggKind::DistinctOf) => Ok(Value::Num(t.keys().filter(|k| **k != Key::Empty).count() as f64)),
            (AggData::Scalar(v), _) => Ok(v.clone()),
            (AggData::Tally(..), _) => Err("internal: aggregate data of the wrong kind".into()),
        }
    }

    /// The tally key value of an element: elements and lists of elements by name.
    pub fn key_value(&self, c: &Expr) -> EvalResult {
        let v = self.eval(c)?;
        Ok(self.named(v))
    }

    /// The first argument as a list: a single value is a list of one, null an empty one.
    fn arg_list(&self, args: &[Expr]) -> Result<Vec<Value>, String> {
        Ok(self.list_of(self.eval(&args[0])?))
    }

    fn arg_text(&self, args: &[Expr], i: usize) -> Result<Option<String>, String> {
        match args.get(i) {
            Some(c) => self.eval_text(c),
            None => Ok(None),
        }
    }

    fn arg_int(&self, args: &[Expr], i: usize, what: &str) -> Result<Option<i64>, String> {
        let Some(c) = args.get(i) else { return Ok(None) };
        let Some(n) = self.eval_num(c, what)? else { return Ok(None) };
        if n.fract() != 0.0 || n.abs() > 1e12 {
            return Err(format!("{what}: {n} is not a whole number"));
        }
        Ok(Some(n as i64))
    }

    /// Element argument `i`, or the current element.
    fn arg_elem(&self, args: &[Expr], i: usize) -> Result<Option<u64>, String> {
        match args.get(i) {
            None => self.cur().map(Some),
            Some(c) => match self.eval(c)? {
                Value::Elem(id) => Ok(Some(id)),
                Value::Null => Ok(None),
                v => Err(format!("{} is {}, not an element", self.show(&v), v.kind())),
            },
        }
    }
}
