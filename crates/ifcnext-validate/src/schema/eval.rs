//! Evaluates the expressions and functions of the schema rules on a model.
//!
//! EXPRESS has no exceptions: what has no value (a missing attribute, an
//! index out of range, an operation that makes no sense) is `?`, and a rule
//! whose value is `?` is not violated. Work is limited, so a hostile file
//! (a curve that is made of itself) cannot hang or overflow a check: beyond
//! the limits the value is `?` too.

use super::rules::{Expr, Kind, Local, Op, Rules, Source, Stmt};
use ifcnext::{Model, Value};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

/// A value. Strings are as in the file, still encoded.
#[derive(Clone, Debug)]
pub enum V<'m> {
    /// `?`: no value, or a LOGICAL that is UNKNOWN.
    Unset,
    Bool(bool),
    Int(i64),
    Real(f64),
    Str(&'m [u8]),
    Enum(&'m [u8]),
    /// Binary data as in the file: the number of unused bits, then hexadecimal digits.
    Binary(&'m [u8]),
    /// An instance of the file.
    Ref(u64),
    /// An instance a rule made.
    Made(Arc<Made<'m>>),
    List(Arc<List<'m>>),
    /// `IFCLABEL('x')`.
    Typed(&'m str, Arc<V<'m>>),
}

/// An instance made by a function: some attributes, by name.
#[derive(Clone, Debug)]
pub struct Made<'m> {
    ty: &'static str,
    attributes: Vec<(&'static str, V<'m>)>,
}

/// An aggregate.
#[derive(Clone, Debug)]
pub struct List<'m> {
    /// No item twice, and in no particular order.
    set: bool,
    /// Index of the first item.
    low: i64,
    items: Vec<V<'m>>,
}

/// Function calls inside each other.
const MAX_DEPTH: u32 = 40;
/// Expressions evaluated for one rule on one instance.
const MAX_STEPS: u32 = 20_000_000;
/// Instances kept read, per thread.
const MAX_CACHED: usize = 20_000;

/// A variable: its name, what is assigned to it becomes, and its value.
struct Var<'m> {
    name: &'static str,
    set: bool,
    low: Option<i64>,
    value: V<'m>,
}

type Vars<'m> = Vec<Var<'m>>;

/// How a statement ends.
enum Flow<'m> {
    Next,
    Escape,
    Return(V<'m>),
}

/// The instances that refer to others, for the inverse attributes.
pub struct Referrers {
    /// Per inverse attribute, `(referred to, referring)` in id order.
    pairs: Vec<Vec<(u64, u64)>>,
}

impl Referrers {
    pub fn new(m: &Model, rules: &Rules) -> Referrers {
        use rayon::prelude::*;
        // several inverses read the same attribute (HasAssociations of objects, types, ...)
        let pairs = rules.inverses.par_iter().map(|inverse| referring(m, rules, inverse.from, inverse.attribute)).collect();
        Referrers { pairs }
    }

    /// Every `(referred to, referring)` of an inverse attribute.
    pub fn pairs(&self, inverse: usize) -> &[(u64, u64)] {
        &self.pairs[inverse]
    }

    /// The instances that name `id`.
    pub fn of(&self, inverse: usize, id: u64) -> &[(u64, u64)] {
        let pairs = &self.pairs[inverse];
        let first = pairs.partition_point(|p| p.0 < id);
        let count = pairs[first..].iter().take_while(|p| p.0 == id).count();
        &pairs[first..first + count]
    }
}

/// `(referred to, referring)` for the instances of `from` and their `attribute`.
fn referring(m: &Model, rules: &Rules, from: &str, attribute: &str) -> Vec<(u64, u64)> {
    let mut out = vec![];
    for ty in m.type_names() {
        if !rules.tables.is_a(ty, from) {
            continue;
        }
        let Some(i) = rules.position(ty, attribute) else { continue };
        for e in m.by_type(ty) {
            let Ok(args) = e.args() else { continue };
            match args.get(i) {
                Some(Value::Ref(r)) => out.push((*r, e.id())),
                Some(list) => out.extend(list.as_refs().into_iter().map(|r| (r, e.id()))),
                None => {}
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Evaluates rules on one thread.
pub struct Evaluator<'m> {
    pub m: &'m Model,
    pub rules: &'static Rules,
    pub referrers: &'m Referrers,
    read: RefCell<HashMap<u64, Arc<[V<'m>]>>>,
    steps: Cell<u32>,
    depth: Cell<u32>,
}

impl<'m> Evaluator<'m> {
    pub fn new(m: &'m Model, rules: &'static Rules, referrers: &'m Referrers) -> Evaluator<'m> {
        Evaluator { m, rules, referrers, read: RefCell::new(HashMap::new()), steps: Cell::new(0), depth: Cell::new(0) }
    }

    /// Whether `check` is violated for `me`: it is FALSE, not merely unknown.
    pub fn violated(&self, check: &Expr, me: &V<'m>) -> bool {
        self.steps.set(0);
        matches!(self.eval(check, me, &mut vec![]), V::Bool(false))
    }

    /// The checks of a global rule that are violated.
    pub fn global(&self, rule: &super::rules::GlobalRule, instances: Vec<u64>) -> Vec<&'static str> {
        self.steps.set(0);
        let instances = V::list(instances.into_iter().map(V::Ref).collect());
        let mut vars = vec![Var { name: rule.entity, set: false, low: None, value: instances }];
        self.declare(&rule.locals, &V::Unset, &mut vars);
        self.run(&rule.body, &V::Unset, &mut vars);
        rule.checks.iter().filter(|(_, check)| matches!(self.eval(check, &V::Unset, &mut vars), V::Bool(false))).map(|(name, _)| *name).collect()
    }

    /// The attributes of an instance, in file order.
    fn attributes(&self, id: u64) -> Arc<[V<'m>]> {
        if let Some(read) = self.read.borrow().get(&id) {
            return read.clone();
        }
        let args: Arc<[V<'m>]> = self.m.args(id).unwrap_or_default().iter().map(V::of).collect();
        let mut read = self.read.borrow_mut();
        if read.len() >= MAX_CACHED {
            read.clear();
        }
        read.insert(id, args.clone());
        args
    }

    /// The entity of an instance; `None` for anything else.
    fn entity(&self, v: &V<'m>) -> Option<&'m str> {
        match v {
            V::Ref(id) => self.m.type_of(*id),
            V::Made(made) => Some(made.ty),
            _ => None,
        }
    }

    fn attribute(&self, v: &V<'m>, name: &'static str) -> V<'m> {
        if let V::Made(made) = v {
            if let Some((_, value)) = made.attributes.iter().find(|(n, _)| *n == name) {
                return value.clone();
            }
        }
        let source = self.entity(v).and_then(|ty| self.rules.source(ty, name));
        match (source, v) {
            (Some(Source::Stored(i, set)), V::Ref(id)) => {
                let value = self.attributes(*id).get(i).cloned().unwrap_or(V::Unset);
                if set { value.into_set() } else { value }
            }
            (Some(Source::Derived(i)), _) => {
                let (kind, value) = &self.rules.derived[i];
                let mut vars = vec![];
                let value = self.nested(|| self.eval(value, v, &mut vars));
                self.converted(kind, value, v)
            }
            (Some(Source::Inverse(i)), V::Ref(id)) => {
                let inverse = &self.rules.inverses[i];
                let referring = self.referrers.of(i, *id);
                if (inverse.low, inverse.high) == (1, Some(1)) {
                    referring.first().map_or(V::Unset, |p| V::Ref(p.1))
                } else {
                    V::set(referring.iter().map(|p| V::Ref(p.1)).collect())
                }
            }
            _ => V::Unset,
        }
    }

    /// `f`, one function or derived attribute deeper; `?` when that is too deep.
    fn nested(&self, f: impl FnOnce() -> V<'m>) -> V<'m> {
        if self.depth.get() >= MAX_DEPTH {
            return V::Unset;
        }
        self.depth.set(self.depth.get() + 1);
        let out = f();
        self.depth.set(self.depth.get() - 1);
        out
    }

    fn converted(&self, kind: &Kind, value: V<'m>, me: &V<'m>) -> V<'m> {
        match kind {
            Kind::Plain => value,
            Kind::Set => value.into_set(),
            Kind::Array(low) => match self.eval(low, me, &mut vec![]) {
                V::Int(low) => value.starting_at(low),
                _ => value,
            },
        }
    }

    // ------------------------------------------------------------ expressions

    fn eval(&self, e: &Expr, me: &V<'m>, vars: &mut Vars<'m>) -> V<'m> {
        if self.steps.get() >= MAX_STEPS {
            return V::Unset;
        }
        self.steps.set(self.steps.get() + 1);
        match e {
            Expr::SelfRef => me.clone(),
            Expr::Unset => V::Unset,
            Expr::Bool(b) => V::Bool(*b),
            Expr::Int(i) => V::Int(*i),
            Expr::Real(r) => V::Real(*r),
            Expr::Str(s) => V::Str(s.as_bytes()),
            Expr::Enum(s) => V::Enum(s.as_bytes()),
            Expr::Var(name) => vars.iter().rev().find(|v| v.name == *name).map_or(V::Unset, |v| v.value.clone()),
            Expr::Attr(x, name) => {
                let x = self.eval(x, me, vars);
                self.attribute(&x, name)
            }
            Expr::As(x, ty) => {
                let x = self.eval(x, me, vars);
                match self.entity(&x) {
                    Some(of) if self.rules.tables.is_a(of, ty) => x,
                    _ => V::Unset,
                }
            }
            Expr::Item(x, i) => match (self.eval(x, me, vars).plain(), self.eval(i, me, vars)) {
                (V::List(l), V::Int(i)) => usize::try_from(i.saturating_sub(l.low)).ok().and_then(|i| l.items.get(i)).cloned().unwrap_or(V::Unset),
                _ => V::Unset,
            },
            Expr::List(items) => {
                let mut out = vec![];
                for item in items {
                    if let Expr::Repeat(value, count) = item {
                        let count = if let V::Int(n) = self.eval(count, me, vars) { n.clamp(0, 1_000_000) as usize } else { 0 };
                        out.extend(std::iter::repeat_n(self.eval(value, me, vars), count));
                    } else {
                        out.push(self.eval(item, me, vars));
                    }
                }
                V::list(out)
            }
            Expr::Repeat(..) => V::Unset,
            Expr::Query(name, source, condition) => {
                let V::List(source) = self.eval(source, me, vars).plain() else { return V::Unset };
                let mut items = vec![];
                for item in &source.items {
                    vars.push(Var { name, set: false, low: None, value: item.clone() });
                    let keep = matches!(self.eval(condition, me, vars), V::Bool(true));
                    vars.pop();
                    if keep {
                        items.push(item.clone());
                    }
                }
                V::List(Arc::new(List { set: source.set, low: 1, items }))
            }
            Expr::Call(name, arguments) => {
                let Some(f) = self.rules.functions.get(name) else { return V::Unset };
                let mut inner: Vars = Vec::with_capacity(f.parameters.len() + f.locals.len());
                for (name, argument) in f.parameters.iter().zip(arguments) {
                    let value = self.eval(argument, me, vars);
                    inner.push(Var { name, set: false, low: None, value });
                }
                self.nested(|| {
                    self.declare(&f.locals, me, &mut inner);
                    match self.run(&f.body, me, &mut inner) {
                        Flow::Return(v) => v,
                        _ => V::Unset,
                    }
                })
            }
            Expr::New(ty, arguments) => {
                // the attributes the entity itself declares come last
                let all = self.rules.tables.attributes(ty);
                let own = &all[all.len().saturating_sub(arguments.len())..];
                let attributes = own.iter().zip(arguments).map(|((_, a), x)| (a.name, self.eval(x, me, vars))).collect();
                V::Made(Arc::new(Made { ty, attributes }))
            }
            Expr::Op(op, operands) => self.operation(*op, operands, me, vars),
        }
    }

    fn operation(&self, op: Op, operands: &[Expr], me: &V<'m>, vars: &mut Vars<'m>) -> V<'m> {
        // 'IFCWALL' IN TYPEOF(x): asked in most rules, needs no list
        if let (Op::In, [Expr::Str(ty), Expr::Op(Op::TypeOf, of)]) = (op, operands) {
            let v = self.eval(&of[0], me, vars);
            return V::Bool(self.is_type(&v, ty));
        }
        let first = self.eval(&operands[0], me, vars);
        match (op, &first) {
            // these need no second operand
            (Op::And, V::Bool(false)) => return V::Bool(false),
            (Op::Or, V::Bool(true)) => return V::Bool(true),
            _ => {}
        }
        let second = operands.get(1).map_or(V::Unset, |x| self.eval(x, me, vars));
        match op {
            Op::And => match (first, second) {
                (V::Bool(a), V::Bool(b)) => V::Bool(a && b),
                (_, V::Bool(false)) => V::Bool(false),
                _ => V::Unset,
            },
            Op::Or => match (first, second) {
                (V::Bool(a), V::Bool(b)) => V::Bool(a || b),
                (_, V::Bool(true)) => V::Bool(true),
                _ => V::Unset,
            },
            Op::Xor => if let (V::Bool(a), V::Bool(b)) = (first, second) { V::Bool(a != b) } else { V::Unset },
            Op::Not => if let V::Bool(a) = first { V::Bool(!a) } else { V::Unset },
            Op::Exists => V::Bool(!matches!(first, V::Unset)),
            Op::Nvl => if matches!(first, V::Unset) { second } else { first },
            Op::TypeOf => V::set(self.types(&first).into_iter().map(|t| V::Str(t.as_bytes())).collect()),
            Op::UsedIn => self.used_in(&first, &second),
            Op::Merge => self.merge(first, second),
            Op::Equal | Op::NotEqual => {
                let (a, b) = (first.plain(), second.plain());
                if matches!(a, V::Unset) || matches!(b, V::Unset) {
                    return V::Unset;
                }
                V::Bool(self.equal(&a, &b, 0) == (op == Op::Equal))
            }
            Op::Same | Op::NotSame => {
                if matches!(first, V::Unset) || matches!(second, V::Unset) {
                    return V::Unset;
                }
                V::Bool(self.same(&first, &second) == (op == Op::Same))
            }
            Op::In => match second.plain() {
                V::List(l) if !matches!(first, V::Unset) => V::Bool(l.items.iter().any(|x| self.same(&first, x))),
                _ => V::Unset,
            },
            Op::Less | Op::Greater | Op::AtMost | Op::AtLeast => compare(op, &first.plain(), &second.plain()),
            Op::SizeOf | Op::HiIndex | Op::LoIndex => match first.plain() {
                V::List(l) => V::Int(match op {
                    Op::SizeOf => l.items.len() as i64,
                    Op::HiIndex => l.low + l.items.len() as i64 - 1,
                    _ => l.low,
                }),
                _ => V::Unset,
            },
            Op::BLength => match first.plain() {
                V::Binary([unused, digits @ ..]) => V::Int(digits.len() as i64 * 4 - i64::from(unused.saturating_sub(b'0'))),
                _ => V::Unset,
            },
            Op::Neg | Op::Abs => match first.plain() {
                V::Int(i) => V::Int(if op == Op::Neg { i.saturating_neg() } else { i.saturating_abs() }),
                V::Real(r) => V::Real(if op == Op::Neg { -r } else { r.abs() }),
                _ => V::Unset,
            },
            Op::Sqrt => first.plain().number().map_or(V::Unset, |r| V::Real(r.sqrt())),
            Op::Add | Op::Sub | Op::Mul if first.is_list() || second.is_list() => self.combine(op, first, second),
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::IntDiv | Op::Mod => arithmetic(op, &first.plain(), &second.plain()),
        }
    }

    /// Union, difference and intersection of aggregates, or an aggregate with one more item.
    fn combine(&self, op: Op, a: V<'m>, b: V<'m>) -> V<'m> {
        if matches!(a, V::Unset) || matches!(b, V::Unset) {
            return V::Unset;
        }
        let items = |v: &V<'m>| if let V::List(l) = v.plain() { l.items.clone() } else { vec![v.clone()] };
        let is_set = |v: &V<'m>| matches!(v.plain(), V::List(l) if l.set);
        let (left, right) = (items(&a), items(&b));
        let has = |l: &[V<'m>], x: &V<'m>| l.iter().any(|y| self.same(x, y));
        match op {
            Op::Add => {
                let out = V::list(left.into_iter().chain(right).collect());
                if is_set(&a) || is_set(&b) { self.without_repeats(out) } else { out }
            }
            Op::Sub => V::list(left.into_iter().filter(|x| !has(&right, x)).collect()),
            _ => V::set(left.into_iter().filter(|x| has(&right, x)).collect()),
        }
    }

    /// `v` as a set: each item once.
    fn without_repeats(&self, v: V<'m>) -> V<'m> {
        let V::List(l) = &v else { return v };
        let mut items: Vec<V<'m>> = Vec::with_capacity(l.items.len());
        for x in &l.items {
            if !items.iter().any(|y| self.same(x, y)) {
                items.push(x.clone());
            }
        }
        V::set(items)
    }

    /// Whether two values are the same: the same instance, or equal values.
    fn same(&self, a: &V<'m>, b: &V<'m>) -> bool {
        match (a, b) {
            (V::Ref(a), V::Ref(b)) => a == b,
            (V::Ref(_) | V::Made(_), _) | (_, V::Ref(_) | V::Made(_)) => false,
            _ => self.equal(&a.plain(), &b.plain(), 0),
        }
    }

    /// Whether two values that are not `?` are equal; instances by their
    /// attributes. Beyond a few levels, instances are equal only if the same.
    fn equal(&self, a: &V<'m>, b: &V<'m>, level: u32) -> bool {
        self.steps.set(self.steps.get() + 1);
        if self.steps.get() >= MAX_STEPS {
            return false;
        }
        match (a, b) {
            (V::Unset, V::Unset) => true,
            (V::Bool(a), V::Bool(b)) => a == b,
            (V::Str(a), V::Str(b)) | (V::Enum(a), V::Enum(b)) | (V::Binary(a), V::Binary(b)) => a == b,
            (V::Ref(a), V::Ref(b)) if a == b => true,
            (V::Ref(_) | V::Made(_), V::Ref(_) | V::Made(_)) => {
                let ty = self.entity(a);
                ty.is_some() && ty == self.entity(b) && level < 6 && {
                    let names = self.rules.tables.attributes(ty.unwrap_or(""));
                    names.iter().all(|(_, x)| self.equal(&self.attribute(a, x.name).plain(), &self.attribute(b, x.name).plain(), level + 1))
                }
            }
            (V::List(a), V::List(b)) => {
                a.items.len() == b.items.len() && {
                    let same = |x: &V<'m>, y: &V<'m>| self.equal(&x.plain(), &y.plain(), level);
                    if a.set && b.set { a.items.iter().all(|x| b.items.iter().any(|y| same(x, y))) } else { a.items.iter().zip(&b.items).all(|(x, y)| same(x, y)) }
                }
            }
            (V::Int(a), V::Int(b)) => a == b,
            _ => a.number().zip(b.number()).is_some_and(|(a, b)| a == b),
        }
    }

    /// Whether `ty` is among the types of `v`.
    fn is_type(&self, v: &V<'m>, ty: &str) -> bool {
        let t = self.rules.tables;
        match v {
            V::Typed(name, _) => t.bases(name).iter().any(|base| t.accepts(ty, base)),
            _ => self.entity(v).is_some_and(|e| t.accepts(ty, e)),
        }
    }

    /// The names of the types of `v` (TYPEOF): the entity and its supertypes,
    /// or the defined type and the types it is made from.
    fn types(&self, v: &V<'m>) -> Vec<&'static str> {
        match v {
            V::Typed(name, _) => self.rules.tables.bases(name),
            _ => self.entity(v).map_or(vec![], |e| self.rules.tables.chain(e)),
        }
    }

    /// USEDIN: the instances that refer to `v` through `ENTITY.ATTRIBUTE`.
    fn used_in(&self, v: &V<'m>, role: &V<'m>) -> V<'m> {
        let (V::Ref(id), V::Str(role)) = (v, role) else { return V::Unset };
        let Some((entity, attribute)) = std::str::from_utf8(role).ok().and_then(|r| r.split_once('.')) else { return V::Unset };
        let used = |i: &super::rules::Inverse| i.from == entity && i.attribute.eq_ignore_ascii_case(attribute);
        if let Some(i) = self.rules.inverses.iter().position(used) {
            return V::list(self.referrers.of(i, *id).iter().map(|p| V::Ref(p.1)).collect());
        }
        // no inverse attribute has it (IFC2X3 dimension curves): search
        let name = self.rules.tables.attributes(entity).into_iter().find(|(_, a)| a.name.eq_ignore_ascii_case(attribute));
        let Some((_, name)) = name else { return V::Unset };
        V::list(referring(self.m, self.rules, entity, name.name).iter().filter(|p| p.0 == *id).map(|p| V::Ref(p.1)).collect())
    }

    /// `IfcRepresentationItem() || IfcDirection(...)`: one instance with the attributes of both.
    fn merge(&self, a: V<'m>, b: V<'m>) -> V<'m> {
        let (V::Made(a), V::Made(b)) = (a, b) else { return V::Unset };
        let ty = if self.rules.tables.is_a(a.ty, b.ty) { a.ty } else { b.ty };
        V::Made(Arc::new(Made { ty, attributes: a.attributes.iter().chain(&b.attributes).cloned().collect() }))
    }

    // ------------------------------------------------------------- statements

    fn declare(&self, locals: &[Local], me: &V<'m>, vars: &mut Vars<'m>) {
        for (name, kind, value) in locals {
            let low = if let Kind::Array(low) = kind { self.eval(low, me, vars).index() } else { None };
            let value = self.eval(value, me, vars);
            let mut var = Var { name, set: matches!(kind, Kind::Set), low, value: V::Unset };
            var.assign(self, value);
            vars.push(var);
        }
    }

    fn run(&self, s: &Stmt, me: &V<'m>, vars: &mut Vars<'m>) -> Flow<'m> {
        match s {
            Stmt::Do(all) => {
                for s in all {
                    match self.run(s, me, vars) {
                        Flow::Next => {}
                        end => return end,
                    }
                }
                Flow::Next
            }
            Stmt::Set(target, value) => {
                let value = self.eval(value, me, vars);
                self.assign(target, value, me, vars);
                Flow::Next
            }
            Stmt::If(condition, then, otherwise) => match (self.eval(condition, me, vars), otherwise) {
                (V::Bool(true), _) => self.run(then, me, vars),
                (_, Some(otherwise)) => self.run(otherwise, me, vars),
                _ => Flow::Next,
            },
            Stmt::Case(value, cases) => {
                let value = self.eval(value, me, vars).plain();
                for (labels, s) in cases {
                    if labels.is_empty() || labels.iter().any(|l| !matches!(value, V::Unset) && self.equal(&value, &self.eval(l, me, vars).plain(), 0)) {
                        return self.run(s, me, vars);
                    }
                }
                Flow::Next
            }
            Stmt::For(name, first, last, body) => {
                let (V::Int(first), V::Int(last)) = (self.eval(first, me, vars), self.eval(last, me, vars)) else { return Flow::Next };
                let at = vars.len();
                vars.push(Var { name, set: false, low: None, value: V::Unset });
                let mut out = Flow::Next;
                for i in first..=last {
                    if self.steps.get() >= MAX_STEPS {
                        break;
                    }
                    vars[at].value = V::Int(i);
                    match self.run(body, me, vars) {
                        Flow::Next => {}
                        Flow::Escape => break,
                        Flow::Return(v) => {
                            out = Flow::Return(v);
                            break;
                        }
                    }
                }
                vars.truncate(at);
                out
            }
            Stmt::Return(value) => Flow::Return(self.eval(value, me, vars)),
            Stmt::Escape => Flow::Escape,
        }
    }

    /// `target := value`, where the target may be an item or an attribute of a variable.
    fn assign(&self, target: &Expr, value: V<'m>, me: &V<'m>, vars: &mut Vars<'m>) {
        match target {
            Expr::Var(name) => {
                if let Some(i) = vars.iter().rposition(|v| v.name == *name) {
                    let var = &mut vars[i];
                    var.assign(self, value);
                }
            }
            Expr::Attr(of, name) => {
                let made = match self.eval(of, me, vars) {
                    V::Made(made) => made,
                    // an instance of the file is copied, never changed
                    V::Ref(id) => {
                        let Some(ty) = self.m.type_of(id).and_then(|ty| self.rules.tables.chain(ty).first().copied()) else { return };
                        let all = self.rules.tables.attributes(ty);
                        Arc::new(Made { ty, attributes: all.iter().map(|(_, a)| (a.name, self.attribute(&V::Ref(id), a.name))).collect() })
                    }
                    _ => return,
                };
                let mut made = Arc::unwrap_or_clone(made);
                match made.attributes.iter_mut().find(|(n, _)| n == name) {
                    Some(a) => a.1 = value,
                    None => made.attributes.push((name, value)),
                }
                self.assign(of, V::Made(Arc::new(made)), me, vars);
            }
            Expr::Item(of, i) => {
                let V::Int(i) = self.eval(i, me, vars) else { return };
                let V::List(l) = self.eval(of, me, vars) else { return };
                let mut l = Arc::unwrap_or_clone(l);
                let Ok(at) = usize::try_from(i.saturating_sub(l.low)) else { return };
                if at > l.items.len() + 1_000 {
                    return;
                }
                if at >= l.items.len() {
                    l.items.resize(at + 1, V::Unset);
                }
                l.items[at] = value;
                self.assign(of, V::List(Arc::new(l)), me, vars);
            }
            Expr::As(of, _) => self.assign(of, value, me, vars),
            _ => {}
        }
    }
}

impl<'m> Var<'m> {
    fn assign(&mut self, evaluator: &Evaluator<'m>, value: V<'m>) {
        self.value = match (self.set, self.low) {
            (true, _) => evaluator.without_repeats(value),
            (_, Some(low)) => value.starting_at(low),
            _ => value,
        };
    }
}

fn compare<'m>(op: Op, a: &V<'m>, b: &V<'m>) -> V<'m> {
    let order = match (a, b) {
        (V::Str(a), V::Str(b)) => Some(a.cmp(b)),
        _ => a.number().zip(b.number()).and_then(|(a, b)| a.partial_cmp(&b)),
    };
    let holds = |o: Ordering| match op {
        Op::Less => o.is_lt(),
        Op::Greater => o.is_gt(),
        Op::AtMost => o.is_le(),
        _ => o.is_ge(),
    };
    order.map_or(V::Unset, |o| V::Bool(holds(o)))
}

fn arithmetic<'m>(op: Op, a: &V<'m>, b: &V<'m>) -> V<'m> {
    if let (V::Int(a), V::Int(b)) = (a, b) {
        let out = match op {
            Op::Add => a.checked_add(*b),
            Op::Sub => a.checked_sub(*b),
            Op::Mul => a.checked_mul(*b),
            Op::IntDiv => a.checked_div(*b),
            Op::Mod => a.checked_rem(*b),
            _ => None,
        };
        if op != Op::Div {
            return out.map_or(V::Unset, V::Int);
        }
    }
    let Some((a, b)) = a.number().zip(b.number()) else { return V::Unset };
    let out = match op {
        Op::Add => a + b,
        Op::Sub => a - b,
        Op::Mul => a * b,
        Op::Div => a / b,
        Op::IntDiv => (a / b).trunc(),
        _ => a % b,
    };
    if out.is_finite() { V::Real(out) } else { V::Unset }
}

impl<'m> V<'m> {
    /// The value of a parameter.
    pub fn of(v: &Value<'m>) -> V<'m> {
        match v {
            Value::Null | Value::Derived => V::Unset,
            Value::Int(i) => V::Int(*i),
            Value::Real(r) => V::Real(*r),
            Value::Str(s) => V::Str(s),
            Value::Enum(b"T") => V::Bool(true),
            Value::Enum(b"F") => V::Bool(false),
            Value::Enum(b"U") => V::Unset,
            Value::Enum(e) => V::Enum(e),
            Value::Binary(b) => V::Binary(b),
            Value::Ref(id) => V::Ref(*id),
            Value::List(l) => V::list(l.iter().map(V::of).collect()),
            Value::Typed(name, inner) => std::str::from_utf8(name).map_or(V::Unset, |name| V::Typed(name, Arc::new(V::of(inner)))),
        }
    }

    fn list(items: Vec<V<'m>>) -> V<'m> {
        V::List(Arc::new(List { set: false, low: 1, items }))
    }

    fn set(items: Vec<V<'m>>) -> V<'m> {
        V::List(Arc::new(List { set: true, low: 1, items }))
    }

    /// An aggregate as a set (its items as they are).
    fn into_set(self) -> V<'m> {
        match self {
            V::List(l) if !l.set => V::List(Arc::new(List { set: true, ..Arc::unwrap_or_clone(l) })),
            v => v,
        }
    }

    /// An aggregate with its first item at the index `low`.
    fn starting_at(self, low: i64) -> V<'m> {
        match self {
            V::List(l) if l.low != low => V::List(Arc::new(List { low, ..Arc::unwrap_or_clone(l) })),
            v => v,
        }
    }

    /// The value without its type name: `IFCLABEL('x')` is `'x'`.
    fn plain(&self) -> V<'m> {
        match self {
            V::Typed(_, v) => v.plain(),
            v => v.clone(),
        }
    }

    fn is_list(&self) -> bool {
        matches!(self.plain(), V::List(_))
    }

    fn index(&self) -> Option<i64> {
        if let V::Int(i) = self { Some(*i) } else { None }
    }

    fn number(&self) -> Option<f64> {
        match self {
            V::Int(i) => Some(*i as f64),
            V::Real(r) => Some(*r),
            _ => None,
        }
    }
}
