//! Running a rule set over a model.
//!
//! 1. The fields, properties and relations every rule reads are gathered,
//!    and the indices for them are built once.
//! 2. Rules with aggregates (`count_of`, `is_unique`, `sum_of`, ...) get a
//!    pre-pass over their scope.
//! 3. One parallel pass over the elements: each element's record is built
//!    once and every rule that applies to its type is checked on it.
//! 4. Model rules run once.

use crate::compile::{AggKind, Formula, Reads};
use crate::eval::{type_glob, AggData, Cache, Ctx, Env};
use crate::graph::Graph;
use crate::report::{Failure, Outcome, Report, RuleReport, Status};
use crate::rule::{Part, Rule, RuleSet, Scope, Severity};
use crate::value::{Key, Value};
use ifcnext::query::{Index, Need};
use ifcnext::{FxMap, Model};
use rayon::prelude::*;
use std::sync::atomic::AtomicBool;

/// Options of a run.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Most failures kept per rule (all are counted); `None` keeps all.
    pub max_failures: Option<usize>,
    /// Leave out the values of the fields a check reads.
    pub no_values: bool,
    /// Check only these elements (STEP ids).
    pub ids: Option<Vec<u64>>,
    /// Run only the rules with these ids.
    pub only: Option<Vec<String>>,
    /// Run only rules at least this severe.
    pub min_severity: Option<Severity>,
}

/// Elements handled per parallel batch.
const BATCH: usize = 1 << 16;

/// What a run needs of one rule.
struct Prepared<'r> {
    rule: &'r Rule,
    /// Aggregate data per formula: `when`, `check`, message holes.
    when_aggs: Vec<AggData>,
    check_aggs: Vec<AggData>,
    msg_aggs: Vec<Vec<AggData>>,
    /// Field-found flags per formula.
    when_found: Vec<AtomicBool>,
    check_found: Vec<AtomicBool>,
}

fn flags(f: &Formula) -> Vec<AtomicBool> {
    (0..f.accesses.len()).map(|_| AtomicBool::new(false)).collect()
}

fn formulas(r: &Rule) -> impl Iterator<Item = &Formula> {
    r.when.iter().chain(std::iter::once(&r.check)).chain(r.message.iter().flatten().filter_map(|p| match p {
        Part::Expr(f) => Some(f),
        Part::Text(_) => None,
    }))
}

fn message_formulas(r: &Rule) -> Vec<&Formula> {
    r.message
        .iter()
        .flatten()
        .filter_map(|p| match p {
            Part::Expr(f) => Some(f),
            Part::Text(_) => None,
        })
        .collect()
}

/// Running totals of one aggregate.
#[derive(Default, Clone)]
struct Acc {
    tally: FxMap<Key, usize>,
    sum: f64,
    n: usize,
    min: Option<f64>,
    max: Option<f64>,
}

impl Acc {
    fn merge(mut self, o: Acc) -> Acc {
        for (k, c) in o.tally {
            *self.tally.entry(k).or_insert(0) += c;
        }
        self.sum += o.sum;
        self.n += o.n;
        self.min = match (self.min, o.min) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.max = match (self.max, o.max) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        self
    }
}

/// Whether element `id` of type `ty` is in the scope of `rule` (types and
/// `where` filters).
fn in_scope(cx: &Ctx, env: &Env, rule: &Rule, ty: &str, id: u64) -> bool {
    if !rule.types.is_empty() && !rule.types.iter().any(|t| type_glob(ty, t)) {
        return false;
    }
    if rule.filters.is_empty() {
        return true;
    }
    let _ = cx;
    match env.record(id) {
        Ok(r) => rule.filters.iter().all(|f| f.matches(&r)),
        Err(_) => false,
    }
}

/// The aggregates of formula `f` over the elements `scope`.
fn aggregate(cx: &Ctx, f: &Formula, scope: &[u64]) -> Vec<AggData> {
    if f.aggs.is_empty() {
        return Vec::new();
    }
    let accs = scope
        .par_iter()
        .fold(
            || (vec![Acc::default(); f.aggs.len()], Cache::default()),
            |(mut accs, cache), &id| {
                let env = Env { cx, cache: &cache, element: Some(id), it: None, outer: None, aggs: &[], agg_data: &[], found: None };
                for (a, acc) in f.aggs.iter().zip(accs.iter_mut()) {
                    let Some(key) = &a.key else {
                        acc.n += 1;
                        continue;
                    };
                    let Ok(v) = env.key_value(key) else { continue };
                    match a.kind {
                        AggKind::CountOf | AggKind::IsUnique | AggKind::DistinctOf => {
                            let k = if a.exact { Key::exact(&v) } else { Key::of(&v) };
                            *acc.tally.entry(k).or_insert(0) += 1;
                        }
                        _ => {
                            if let Some(x) = v.as_num().filter(|_| !matches!(v, Value::Bool(_))) {
                                acc.sum += x;
                                acc.n += 1;
                                acc.min = Some(acc.min.map_or(x, |m| m.min(x)));
                                acc.max = Some(acc.max.map_or(x, |m| m.max(x)));
                            }
                        }
                    }
                }
                cache.trim();
                (accs, cache)
            },
        )
        .map(|(a, _)| a)
        .reduce(|| vec![Acc::default(); f.aggs.len()], |a, b| a.into_iter().zip(b).map(|(x, y)| x.merge(y)).collect());
    f.aggs
        .iter()
        .zip(accs)
        .map(|(a, acc)| match a.kind {
            AggKind::CountOf | AggKind::IsUnique | AggKind::DistinctOf => AggData::Tally(acc.tally, scope.len()),
            AggKind::SumOf => AggData::Scalar(Value::Num(acc.sum)),
            AggKind::MinOf => AggData::Scalar(acc.min.map_or(Value::Null, Value::Num)),
            AggKind::MaxOf => AggData::Scalar(acc.max.map_or(Value::Null, Value::Num)),
            AggKind::AvgOf => AggData::Scalar(if acc.n == 0 { Value::Null } else { Value::Num(acc.sum / acc.n as f64) }),
        })
        .collect()
}

/// Results of one rule on part of the elements.
#[derive(Default)]
struct Tally {
    scope: usize,
    applicable: usize,
    passed: usize,
    failed: usize,
    missing: usize,
    errors: usize,
    failures: Vec<Failure>,
}

impl Tally {
    fn merge(&mut self, o: Tally, cap: Option<usize>) {
        self.scope += o.scope;
        self.applicable += o.applicable;
        self.passed += o.passed;
        self.failed += o.failed;
        self.missing += o.missing;
        self.errors += o.errors;
        self.failures.extend(o.failures);
        if let Some(c) = cap {
            self.failures.truncate(c);
        }
    }
}

/// The verdict of a check value.
fn verdict(v: Result<Value, String>) -> (Outcome, Option<String>) {
    match v {
        Ok(Value::Bool(true)) => (Outcome::Pass, None),
        Ok(Value::Bool(false)) => (Outcome::Fail, None),
        Ok(Value::Null) => (Outcome::Missing, None),
        Ok(v) => match v.truth() {
            Ok(Some(true)) => (Outcome::Pass, None),
            // a number or a list reads as a test: 0 and an empty list fail
            Ok(Some(false)) => (Outcome::Fail, None),
            _ => (Outcome::Error, Some(format!("the check gave {} ({}), not true or false", if let Value::Str(s) = &v { format!("{:?}", &**s) } else { v.to_string() }, v.kind()))),
        },
        Err(e) => (Outcome::Error, Some(e)),
    }
}

/// The failure message: the rule's template, else a default.
fn message(env: &Env, p: &Prepared, outcome: Outcome, error: Option<&str>) -> String {
    if let Some(e) = error {
        return e.to_string();
    }
    match &p.rule.message {
        Some(parts) => {
            let mut s = String::new();
            let mut k = 0;
            for part in parts {
                match part {
                    Part::Text(t) => s.push_str(t),
                    Part::Expr(f) => {
                        let e = Env { aggs: &f.aggs, agg_data: p.msg_aggs.get(k).map_or(&[][..], |v| v.as_slice()), found: None, ..env.clone() };
                        k += 1;
                        match e.eval(&f.root) {
                            Ok(v) => s.push_str(&e.text(&v)),
                            Err(_) => s.push('?'),
                        }
                    }
                }
            }
            s
        }
        None => match outcome {
            Outcome::Missing => "no value: a field the check reads is missing".to_string(),
            _ => "the check is false".to_string(),
        },
    }
}

/// Check rule `p` on element `id`; `false` when the element is outside its scope.
fn check(env: &Env, p: &Prepared, id: u64, ty: &str, t: &mut Tally, cap: Option<usize>, values: bool) {
    let r = p.rule;
    if !in_scope(env.cx, env, r, ty, id) {
        return;
    }
    t.scope += 1;
    let mut error = None;
    if let Some(w) = &r.when {
        let e = Env { aggs: &w.aggs, agg_data: &p.when_aggs, found: Some(&p.when_found), ..env.clone() };
        match e.eval(&w.root).and_then(|v| v.truth()) {
            Ok(Some(true)) => {}
            Ok(_) => return,
            Err(msg) => error = Some(format!("in \"if\": {msg}")),
        }
    }
    t.applicable += 1;
    let e = Env { aggs: &r.check.aggs, agg_data: &p.check_aggs, found: Some(&p.check_found), ..env.clone() };
    let (outcome, err) = match error {
        Some(m) => (Outcome::Error, Some(m)),
        None => verdict(e.eval(&r.check.root)),
    };
    match outcome {
        Outcome::Pass => {
            t.passed += 1;
            return;
        }
        Outcome::Fail => t.failed += 1,
        Outcome::Missing => t.missing += 1,
        Outcome::Error => t.errors += 1,
    }
    if cap.is_some_and(|c| t.failures.len() >= c) {
        return;
    }
    let rec = env.record(id).ok();
    let field = |k: &str| rec.as_ref().and_then(|r| r.get(k)).map(|v| v.to_text()).filter(|s| !s.is_empty());
    let shown = if values {
        let e = Env { found: None, ..e.clone() };
        r.check.shown.iter().map(|(label, c)| (label.clone(), e.eval(c).map(|v| e.named(v)).unwrap_or(Value::Null))).collect()
    } else {
        Vec::new()
    };
    t.failures.push(Failure {
        id,
        guid: field("guid"),
        class: ty.to_string(),
        name: field("name"),
        outcome,
        message: message(env, p, outcome, err.as_deref()),
        values: shown,
    });
}

/// Run `set` on `m`.
pub fn validate(m: &Model, set: &RuleSet, o: &Options) -> Report {
    let clock = Clock::start();
    let rules: Vec<&Rule> = set
        .rules
        .iter()
        .filter(|r| o.only.as_ref().is_none_or(|ids| ids.iter().any(|i| i.eq_ignore_ascii_case(&r.id))))
        .filter(|r| o.min_severity.is_none_or(|s| r.severity >= s))
        .collect();
    // what the rules read
    let mut reads = Reads { attrs: true, ..Reads::default() };
    for r in &rules {
        for f in formulas(r) {
            reads = reads.or(f.reads);
        }
        let n = Need::for_fields(Some(r.filters.iter().map(|f| f.field.as_str())));
        reads.props |= n.props;
        reads.spatial |= n.spatial;
        reads.types |= n.types;
        reads.material |= n.material;
    }
    let need = Need { attrs: true, props: reads.props, spatial: reads.spatial, types: reads.types, material: reads.material };
    let cx = Ctx::new(m, Index::new(m, need), Graph::build(m, reads.graph));
    cx.warm(reads);
    let cap = o.max_failures;
    let values = !o.no_values;

    // elements: every object of a type some element rule selects
    let elem_rules: Vec<&Rule> = rules.iter().copied().filter(|r| r.scope == Scope::Elements).collect();
    let all_types = cx.types_for(elem_rules.iter().flat_map(|r| r.types.iter().map(String::as_str)));
    let types: Vec<String> = all_types.iter().filter(|t| elem_rules.iter().any(|r| r.types.is_empty() || r.types.iter().any(|p| type_glob(t, p)))).cloned().collect();
    let mut ids: Vec<u64> = types.iter().flat_map(|t| m.by_type(t).map(|e| e.id())).collect();
    if let Some(only) = &o.ids {
        let keep: ifcnext::FxSet<u64> = only.iter().copied().collect();
        ids.retain(|i| keep.contains(i));
    }
    ids.par_sort_unstable();
    ids.dedup();

    // pre-pass: aggregates over each rule's scope
    let mut prepared: Vec<Prepared> = Vec::with_capacity(elem_rules.len());
    for r in &elem_rules {
        let mut p = Prepared { rule: r, when_aggs: Vec::new(), check_aggs: Vec::new(), msg_aggs: Vec::new(), when_found: r.when.as_ref().map(flags).unwrap_or_default(), check_found: flags(&r.check) };
        if formulas(r).any(Formula::has_aggregates) {
            let scope: Vec<u64> = ids
                .par_iter()
                .copied()
                .fold(
                    || (Vec::new(), Cache::default()),
                    |(mut v, cache), id| {
                        let env = Env { cx: &cx, cache: &cache, element: Some(id), it: None, outer: None, aggs: &[], agg_data: &[], found: None };
                        if in_scope(&cx, &env, r, m.type_of(id).unwrap_or(""), id) {
                            v.push(id);
                        }
                        cache.trim();
                        (v, cache)
                    },
                )
                .map(|x| x.0)
                .reduce(Vec::new, |mut a, b| {
                    a.extend(b);
                    a
                });
            if let Some(w) = &r.when {
                p.when_aggs = aggregate(&cx, w, &scope);
            }
            p.check_aggs = aggregate(&cx, &r.check, &scope);
            p.msg_aggs = message_formulas(r).into_iter().map(|f| aggregate(&cx, f, &scope)).collect();
        }
        prepared.push(p);
    }

    // rules per entity type
    let mut by_type: FxMap<&str, Vec<usize>> = FxMap::default();
    for t in &types {
        let v: Vec<usize> = prepared.iter().enumerate().filter(|(_, p)| p.rule.types.is_empty() || p.rule.types.iter().any(|g| type_glob(t, g))).map(|(i, _)| i).collect();
        by_type.insert(t.as_str(), v);
    }

    // main pass
    let n = prepared.len();
    let mut totals: Vec<Tally> = (0..n).map(|_| Tally::default()).collect();
    for chunk in ids.chunks(BATCH) {
        let part = chunk
            .par_iter()
            .fold(
                || ((0..n).map(|_| Tally::default()).collect::<Vec<_>>(), Cache::default()),
                |(mut tallies, cache), &id| {
                    let ty = m.type_of(id).unwrap_or("");
                    let env = Env { cx: &cx, cache: &cache, element: Some(id), it: None, outer: None, aggs: &[], agg_data: &[], found: None };
                    for &ri in by_type.get(ty).map(|v| v.as_slice()).unwrap_or(&[]) {
                        check(&env, &prepared[ri], id, ty, &mut tallies[ri], cap, values);
                    }
                    cache.trim();
                    (tallies, cache)
                },
            )
            .map(|x| x.0)
            .reduce(
                || (0..n).map(|_| Tally::default()).collect(),
                |mut a, b| {
                    for (x, y) in a.iter_mut().zip(b) {
                        x.merge(y, cap);
                    }
                    a
                },
            );
        for (x, y) in totals.iter_mut().zip(part) {
            x.merge(y, cap);
        }
    }

    // reports, in rule set order
    let mut out = Vec::with_capacity(rules.len());
    let mut elem_iter = prepared.iter().zip(totals);
    for r in &rules {
        if r.scope == Scope::Model {
            let cache = Cache::default();
            let env = Env { cx: &cx, cache: &cache, element: None, it: None, outer: None, aggs: &[], agg_data: &[], found: None };
            let (outcome, err) = verdict(env.eval(&r.check.root));
            let mut rep = RuleReport::new(r);
            rep.scope = 1;
            rep.applicable = 1;
            match outcome {
                Outcome::Pass => rep.passed = 1,
                Outcome::Fail => rep.failed = 1,
                Outcome::Missing => rep.missing = 1,
                Outcome::Error => rep.errors = 1,
            }
            if outcome != Outcome::Pass {
                let p = Prepared { rule: r, when_aggs: vec![], check_aggs: vec![], msg_aggs: vec![], when_found: vec![], check_found: vec![] };
                rep.failures.push(Failure { id: 0, guid: None, class: String::new(), name: None, outcome, message: message(&env, &p, outcome, err.as_deref()), values: Vec::new() });
            }
            rep.status = if rep.passed == 1 { Status::Passed } else if rep.errors == 1 { Status::Error } else { Status::Failed };
            out.push(rep);
            continue;
        }
        let (p, t) = elem_iter.next().expect("one prepared rule per element rule");
        let mut rep = RuleReport::new(r);
        rep.scope = t.scope;
        rep.applicable = t.applicable;
        rep.passed = t.passed;
        rep.failed = t.failed;
        rep.missing = t.missing;
        rep.errors = t.errors;
        rep.truncated = t.failed + t.missing + t.errors > t.failures.len();
        rep.failures = t.failures;
        // a field written several times (coalesce(a, b, [F]), both sides of an
        // `or`) counts as found when any of its uses found a value: a use that
        // was never evaluated says nothing about the model
        let unfound = |f: &Formula, found: &[AtomicBool]| -> Vec<String> {
            let seen: Vec<&String> = f.accesses.iter().zip(found).filter(|(_, x)| x.load(std::sync::atomic::Ordering::Relaxed)).map(|(n, _)| n).collect();
            let mut v: Vec<String> = Vec::new();
            for name in &f.accesses {
                if !seen.contains(&name) && !v.contains(name) {
                    v.push(name.clone());
                }
            }
            v
        };
        if t.applicable > 0 {
            rep.fields_without_value = unfound(&r.check, &p.check_found);
        }
        if let (Some(w), true) = (&r.when, t.scope > 0) {
            for name in unfound(w, &p.when_found) {
                if !rep.fields_without_value.contains(&name) {
                    rep.fields_without_value.push(name);
                }
            }
        }
        rep.hints = hints(&cx, r, t.scope, &rep.fields_without_value);
        rep.status = if t.scope == 0 {
            Status::Empty
        } else if t.applicable == 0 {
            Status::NotApplicable
        } else if t.failed + t.missing > 0 {
            Status::Failed
        } else if t.errors > 0 {
            Status::Error
        } else {
            Status::Passed
        };
        out.push(rep);
    }
    Report { name: set.name.clone(), schema: cx.schema.clone(), elements: ids.len(), rules: out, ms: clock.ms() }
}

/// Milliseconds since a run started; 0 where there is no clock (the plain
/// browser module, where `Instant::now` panics: the host times the call).
pub(crate) struct Clock {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    t: std::time::Instant,
}

impl Clock {
    pub(crate) fn start() -> Clock {
        Clock {
            #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
            t: std::time::Instant::now(),
        }
    }
    pub(crate) fn ms(&self) -> f64 {
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        return self.t.elapsed().as_secs_f64() * 1e3;
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        return 0.0;
    }
}

/// The value of a formula on elements: for trying a formula out.
#[derive(Clone, Debug)]
pub struct Evaluation {
    /// Element id (0 for a formula that reads no element).
    pub id: u64,
    /// Entity type.
    pub class: String,
    /// Name, when it has one.
    pub name: Option<String>,
    /// The value, or the error.
    pub value: Result<Value, String>,
}

/// What a rule may have misspelt: a class the model has none of (and one it
/// has, close to it), a field no element has (and a property close to it).
fn hints(cx: &Ctx, r: &Rule, scope: usize, unfound: &[String]) -> Vec<String> {
    use crate::table::{did_you_mean, nearest};
    let mut out = Vec::new();
    let have = cx.object_types();
    if scope == 0 {
        let names: Vec<&str> = have.iter().map(String::as_str).collect();
        for t in &r.types {
            if t.contains(['*', '?']) || have.iter().any(|h| h == t) {
                continue;
            }
            let near = nearest(t, &names);
            if near.is_some() {
                out.push(format!("the model has no {t}{}", did_you_mean(near)));
            }
        }
    }
    if unfound.is_empty() {
        return out;
    }
    // the property names of (some of) the rule's elements
    let mut names: Vec<String> = Vec::new();
    let mut seen = 0;
    'types: for ty in have.iter().filter(|t| r.types.is_empty() || r.types.iter().any(|p| type_glob(t, p))) {
        for a in crate::eval::known_attrs(ty, &cx.schema) {
            if !names.iter().any(|n| n == a) {
                names.push(a.to_string());
            }
        }
        for e in cx.model.by_type(ty) {
            let rec = cx.index.record(&e);
            for (set, p, _) in &rec.props {
                for n in [format!("{set}.{p}"), p.clone()] {
                    if !names.contains(&n) {
                        names.push(n);
                    }
                }
            }
            seen += 1;
            if seen >= 200 || names.len() > 5000 {
                break 'types;
            }
        }
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    for f in unfound {
        if let Some(n) = nearest(f, &refs) {
            out.push(format!("[{f}]: did you mean [{n}]?"));
        }
    }
    out
}

/// Evaluate `formula` on the elements of `types` (globs; empty: every
/// object) that pass `filters`, at most `limit` of them, with aggregates
/// over those elements. Elements are rendered by name.
pub fn evaluate(m: &Model, formula: &Formula, types: &[String], filters: &[ifcnext::query::Filter], limit: usize) -> Vec<Evaluation> {
    let types: Vec<String> = types.iter().map(|t| t.to_ascii_uppercase()).collect();
    let mut reads = formula.reads;
    let n = Need::for_fields(Some(filters.iter().map(|f| f.field.as_str())));
    reads.props |= n.props;
    reads.spatial |= n.spatial;
    let need = Need { attrs: true, props: reads.props, spatial: reads.spatial, types: reads.types || n.types, material: reads.material || n.material };
    let cx = Ctx::new(m, Index::new(m, need), Graph::build(m, reads.graph));
    cx.warm(reads);
    let cache = Cache::default();
    let base = Env { cx: &cx, cache: &cache, element: None, it: None, outer: None, aggs: &[], agg_data: &[], found: None };
    // a formula about the model (`schema()`, `count(elements(...))`): one value
    if formula.is_constant() || (formula.is_model_level() && types.is_empty() && filters.is_empty()) {
        if let Ok(v) = base.eval(&formula.root) {
            return vec![Evaluation { id: 0, class: String::new(), name: None, value: Ok(base.named(v)) }];
        }
    }
    let rule = Rule {
        id: String::new(),
        name: String::new(),
        description: String::new(),
        severity: Severity::Info,
        scope: Scope::Elements,
        types: types.clone(),
        filters: filters.to_vec(),
        where_src: Vec::new(),
        when: None,
        check: Formula::compile("true").expect("constant"),
        message: None,
        message_src: None,
        tags: Vec::new(),
    };
    let mut scope: Vec<u64> = cx.types_for(types.iter().map(|t| t.as_ref())).iter().filter(|t| types.is_empty() || types.iter().any(|p| type_glob(t, p))).flat_map(|t| m.by_type(t).map(|e| e.id())).collect();
    scope.sort_unstable();
    scope.retain(|&id| {
        let env = Env { element: Some(id), ..base.clone() };
        let ok = in_scope(&cx, &env, &rule, m.type_of(id).unwrap_or(""), id);
        cache.trim();
        ok
    });
    let aggs = aggregate(&cx, formula, &scope);
    scope
        .iter()
        .take(limit)
        .map(|&id| {
            let env = Env { element: Some(id), aggs: &formula.aggs, agg_data: &aggs, ..base.clone() };
            let r = env.record(id).ok();
            let value = env.eval(&formula.root).map(|v| env.named(v));
            cache.trim();
            Evaluation { id, class: m.type_of(id).unwrap_or("").to_string(), name: r.and_then(|r| r.get("name").map(|v| v.to_text())).filter(|s| !s.is_empty()), value }
        })
        .collect()
}
