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
use ifcnext::units::Units;
use ifcnext::query::{Filter, RecordBuilder, NeededFields};
use ifcnext::{FxMap, FxSet, Model};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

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

/// An element, with its entity type.
#[derive(Clone, Copy)]
struct Element<'m> {
    id: u64,
    ty: &'m str,
}

impl<'m> Element<'m> {
    fn of(m: &'m Model, id: u64) -> Element<'m> {
        Element { id, ty: m.type_of(id).unwrap_or("") }
    }
}

/// Whether the entity type `ty` matches one of `globs`; without globs every type does.
fn is_of_types(ty: &str, globs: &[String]) -> bool {
    globs.is_empty() || globs.iter().any(|glob| type_glob(ty, glob))
}

/// Whether `element` is of one of `types` (also as the IFC4 class an IFC2X3
/// occurrence stands for) and passes `filters`.
fn in_scope(env: &Env, types: &[String], filters: &[Filter], element: Element) -> bool {
    if !env.cx.is_of(element.id, element.ty, types) {
        return false;
    }
    if filters.is_empty() {
        return true;
    }
    match env.record(element.id) {
        Ok(r) => filters.iter().all(|f| f.matches(&r)),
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
                let env = Env::new(cx, &cache, Some(id));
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

/// The failure message: the rule's template (`aggs`: the aggregates of its
/// formulas), else a default.
fn message(env: &Env, rule: &Rule, aggs: &[Vec<AggData>], outcome: Outcome, error: Option<&str>) -> String {
    if let Some(e) = error {
        return e.to_string();
    }
    match &rule.message {
        Some(parts) => {
            let mut s = String::new();
            let mut k = 0;
            for part in parts {
                match part {
                    Part::Text(t) => s.push_str(t),
                    Part::Expr(f) => {
                        let e = Env { aggs: &f.aggs, agg_data: aggs.get(k).map_or(&[][..], |v| v.as_slice()), found: None, ..env.clone() };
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

/// Check rule `p` on `element`; nothing is counted when the element is outside its scope.
fn check(env: &Env, p: &Prepared, element: Element, tally: &mut Tally, options: &Options) {
    let rule = p.rule;
    if !in_scope(env, &rule.types, &rule.filters, element) {
        return;
    }
    tally.scope += 1;
    let mut error = None;
    if let Some(when) = &rule.when {
        let env = Env { aggs: &when.aggs, agg_data: &p.when_aggs, found: Some(&p.when_found), ..env.clone() };
        match env.eval(&when.root).and_then(|v| v.truth()) {
            Ok(Some(true)) => {}
            Ok(_) => return,
            Err(msg) => error = Some(format!("in \"if\": {msg}")),
        }
    }
    tally.applicable += 1;
    let check_env = Env { aggs: &rule.check.aggs, agg_data: &p.check_aggs, found: Some(&p.check_found), ..env.clone() };
    let (outcome, error) = match error {
        Some(e) => (Outcome::Error, Some(e)),
        None => verdict(check_env.eval(&rule.check.root)),
    };
    match outcome {
        Outcome::Pass => {
            tally.passed += 1;
            return;
        }
        Outcome::Fail => tally.failed += 1,
        Outcome::Missing => tally.missing += 1,
        Outcome::Error => tally.errors += 1,
    }
    if options.max_failures.is_some_and(|max| tally.failures.len() >= max) {
        return;
    }
    let record = env.record(element.id).ok();
    let field = |name: &str| record.as_ref().and_then(|r| r.get(name)).map(|v| v.to_text()).filter(|s| !s.is_empty());
    tally.failures.push(Failure {
        id: element.id,
        guid: field("guid"),
        class: element.ty.to_string(),
        name: field("name"),
        outcome,
        message: message(env, rule, &p.msg_aggs, outcome, error.as_deref()),
        values: if options.no_values { Vec::new() } else { values_read(&check_env, &rule.check) },
    });
}

/// The values of the fields `check` reads, with their names.
fn values_read(env: &Env, check: &Formula) -> Vec<(String, Value)> {
    // showing a value is no use of the field by the check
    let env = Env { found: None, ..env.clone() };
    check.shown.iter().map(|(label, c)| (label.clone(), env.eval(c).map(|v| env.named(v)).unwrap_or(Value::Null))).collect()
}

/// Run `set` on `m`.
pub fn validate(m: &Model, set: &RuleSet, o: &Options) -> Report {
    let clock = Clock::start();
    let rules = selected_rules(set, o);
    let mut reads = Reads::default();
    for rule in &rules {
        reads = rule.formulas().fold(reads, |reads, f| reads.or(f.reads));
        add_filter_reads(&mut reads, &rule.filters);
    }
    let cx = context(m, reads);

    let element_rules: Vec<&Rule> = rules.iter().copied().filter(|r| r.scope == Scope::Elements).collect();
    let types = types_to_check(&cx, &element_rules);
    let ids = elements_to_check(&cx, &element_rules, &types, o.ids.as_deref());
    let prepared: Vec<Prepared> = element_rules.iter().map(|r| prepare(&cx, r, &ids)).collect();
    let tallies = check_elements(&cx, &types, &ids, &prepared, o);

    // reports, in rule set order
    let mut results = prepared.iter().zip(tallies);
    let reports = rules
        .iter()
        .map(|rule| match rule.scope {
            Scope::Model => model_rule_report(&cx, rule),
            Scope::Elements => {
                let (prepared, tally) = results.next().expect("one result per element rule");
                element_rule_report(&cx, prepared, tally)
            }
        })
        .collect();
    Report { name: set.name.clone(), schema: cx.schema.clone(), elements: ids.len(), rules: reports, ms: clock.ms() }
}

/// The rules of the set that the options leave in.
fn selected_rules<'r>(set: &'r RuleSet, o: &Options) -> Vec<&'r Rule> {
    set.rules
        .iter()
        .filter(|r| o.only.as_ref().is_none_or(|ids| ids.iter().any(|i| i.eq_ignore_ascii_case(&r.id))))
        .filter(|r| o.min_severity.is_none_or(|s| r.severity >= s))
        .collect()
}

/// Add the fields that `filters` read.
fn add_filter_reads(reads: &mut Reads, filters: &[Filter]) {
    let need = NeededFields::for_fields(Some(filters.iter().map(|f| f.field.as_str())));
    reads.props |= need.props;
    reads.spatial |= need.spatial;
    reads.types |= need.types;
    reads.material |= need.material;
    reads.classification |= need.classification;
}

/// The model with the indices for what is read.
fn context(m: &Model, reads: Reads) -> Ctx<'_> {
    let need = NeededFields { attrs: true, props: reads.props, spatial: reads.spatial, types: reads.types, material: reads.material, classification: reads.classification };
    let cx = Ctx::new(m, RecordBuilder::new(m, need).in_project_units(Units::of(m)), Graph::build(m, reads.graph));
    cx.warm(reads);
    cx
}

/// The entity types of the model that some rule selects.
fn types_to_check(cx: &Ctx, rules: &[&Rule]) -> Vec<String> {
    let mut types = cx.types_for(rules.iter().flat_map(|r| r.types.iter().map(String::as_str)));
    types.retain(|t| rules.iter().any(|r| is_of_types(t, &r.types)));
    // IFC2X3: the occurrence types of the stand-ins for the classes the rules name
    for r in rules {
        for t in cx.stand_in_types(&r.types) {
            if !types.iter().any(|x| x == t) {
                types.push(t.to_string());
            }
        }
    }
    types
}

/// The elements of `types` that some rule selects, of those in `only` when
/// given, by id: all of a type a rule names, and of a type there only for
/// IFC2X3 stand-ins (`IfcFlowSegment` for `IfcDuctSegment`), those stand-ins.
fn elements_to_check(cx: &Ctx, rules: &[&Rule], types: &[String], only: Option<&[u64]>) -> Vec<u64> {
    let m = cx.model;
    let mut ids: Vec<u64> = Vec::new();
    for t in types {
        if rules.iter().any(|r| is_of_types(t, &r.types)) {
            ids.extend(m.by_type(t).map(|e| e.id()));
        } else {
            ids.extend(m.by_type(t).map(|e| e.id()).filter(|&id| rules.iter().any(|r| cx.is_of(id, t, &r.types))));
        }
    }
    if let Some(only) = only {
        let keep: FxSet<u64> = only.iter().copied().collect();
        ids.retain(|i| keep.contains(i));
    }
    ids.par_sort_unstable();
    ids.dedup();
    ids
}

/// Prepare `rule`: a pre-pass over its scope when it has aggregates.
fn prepare<'r>(cx: &Ctx, rule: &'r Rule, ids: &[u64]) -> Prepared<'r> {
    let mut p = Prepared {
        rule,
        when_aggs: Vec::new(),
        check_aggs: Vec::new(),
        msg_aggs: Vec::new(),
        when_found: rule.when.as_ref().map(flags).unwrap_or_default(),
        check_found: flags(&rule.check),
    };
    if rule.formulas().any(Formula::has_aggregates) {
        let scope = rule_scope(cx, rule, ids);
        if let Some(when) = &rule.when {
            p.when_aggs = aggregate(cx, when, &scope);
        }
        p.check_aggs = aggregate(cx, &rule.check, &scope);
        p.msg_aggs = rule.message_formulas().map(|f| aggregate(cx, f, &scope)).collect();
    }
    p
}

/// The elements of `ids` in the scope of `rule`.
fn rule_scope(cx: &Ctx, rule: &Rule, ids: &[u64]) -> Vec<u64> {
    ids.par_iter()
        .fold(
            || (Vec::new(), Cache::default()),
            |(mut scope, cache), &id| {
                if in_scope(&Env::new(cx, &cache, Some(id)), &rule.types, &rule.filters, Element::of(cx.model, id)) {
                    scope.push(id);
                }
                cache.trim();
                (scope, cache)
            },
        )
        .map(|(scope, _)| scope)
        .reduce(Vec::new, |mut a, b| {
            a.extend(b);
            a
        })
}

/// The main pass: every rule on every element of its types.
fn check_elements(cx: &Ctx, types: &[String], ids: &[u64], prepared: &[Prepared], options: &Options) -> Vec<Tally> {
    let empty_tallies = || -> Vec<Tally> { prepared.iter().map(|_| Tally::default()).collect() };
    let add = |totals: &mut [Tally], part: Vec<Tally>| {
        for (total, tally) in totals.iter_mut().zip(part) {
            total.merge(tally, options.max_failures);
        }
    };
    // the rules (their places in `prepared`) of each entity type, and of each
    // IFC4 class that IFC2X3 occurrences stand for
    let mut rules_of_type: FxMap<&str, Vec<usize>> = FxMap::default();
    for ty in types {
        rules_of_type.insert(ty, (0..prepared.len()).filter(|i| is_of_types(ty, &prepared[*i].rule.types)).collect());
    }
    let mut rules_of_class: FxMap<(&str, &str), Vec<usize>> = FxMap::default();
    for (class, occ, _, _) in cx.stand_ins().summary() {
        let rules: Vec<usize> = (0..prepared.len()).filter(|i| is_of_types(occ, &prepared[*i].rule.types) || is_of_types(class, &prepared[*i].rule.types)).collect();
        rules_of_class.insert((occ, class), rules);
    }
    let mut totals = empty_tallies();
    for batch in ids.chunks(BATCH) {
        let part = batch
            .par_iter()
            .fold(
                || (empty_tallies(), Cache::default()),
                |(mut tallies, cache), &id| {
                    let element = Element::of(cx.model, id);
                    let env = Env::new(cx, &cache, Some(id));
                    let rules = match cx.stand_ins().class_of(id) {
                        Some(class) => rules_of_class.get(&(element.ty, class)),
                        None => rules_of_type.get(element.ty),
                    };
                    for &i in rules.map(|v| v.as_slice()).unwrap_or(&[]) {
                        check(&env, &prepared[i], element, &mut tallies[i], options);
                    }
                    cache.trim();
                    (tallies, cache)
                },
            )
            .map(|(tallies, _)| tallies)
            .reduce(empty_tallies, |mut a, b| {
                add(&mut a, b);
                a
            });
        add(&mut totals, part);
    }
    totals
}

/// Run a rule on the model as a whole.
fn model_rule_report(cx: &Ctx, rule: &Rule) -> RuleReport {
    let cache = Cache::default();
    let env = Env::new(cx, &cache, None);
    let (outcome, error) = verdict(env.eval(&rule.check.root));
    let mut report = RuleReport::new(rule);
    report.scope = 1;
    report.applicable = 1;
    match outcome {
        Outcome::Pass => {
            report.passed = 1;
            return report;
        }
        Outcome::Fail => report.failed = 1,
        Outcome::Missing => report.missing = 1,
        Outcome::Error => report.errors = 1,
    }
    report.status = if outcome == Outcome::Error { Status::Error } else { Status::Failed };
    report.failures.push(Failure { id: 0, guid: None, class: String::new(), name: None, outcome, message: message(&env, rule, &[], outcome, error.as_deref()), values: Vec::new() });
    report
}

/// The report of a rule checked on elements.
fn element_rule_report(cx: &Ctx, p: &Prepared, tally: Tally) -> RuleReport {
    let mut report = RuleReport::new(p.rule);
    report.scope = tally.scope;
    report.applicable = tally.applicable;
    report.passed = tally.passed;
    report.failed = tally.failed;
    report.missing = tally.missing;
    report.errors = tally.errors;
    report.truncated = tally.failed + tally.missing + tally.errors > tally.failures.len();
    report.failures = tally.failures;
    if tally.applicable > 0 {
        report.fields_without_value = fields_not_found(&p.rule.check, &p.check_found);
    }
    if let (Some(when), true) = (&p.rule.when, tally.scope > 0) {
        for name in fields_not_found(when, &p.when_found) {
            if !report.fields_without_value.contains(&name) {
                report.fields_without_value.push(name);
            }
        }
    }
    report.hints.extend(hints(cx, p.rule, tally.scope, &report.fields_without_value));
    report.status = if tally.scope == 0 {
        Status::Empty
    } else if tally.applicable == 0 {
        Status::NotApplicable
    } else if tally.failed + tally.missing > 0 {
        Status::Failed
    } else if tally.errors > 0 {
        Status::Error
    } else {
        Status::Passed
    };
    report
}

/// The fields of `f` that had no value on any element.
fn fields_not_found(f: &Formula, found: &[AtomicBool]) -> Vec<String> {
    // a field written several times (coalesce(a, b, [F]), both sides of an
    // `or`) counts as found when any of its uses found a value: a use that
    // was never evaluated says nothing about the model
    let seen: Vec<&String> = f.accesses.iter().zip(found).filter(|(_, x)| x.load(Ordering::Relaxed)).map(|(n, _)| n).collect();
    let mut names: Vec<String> = Vec::new();
    for name in &f.accesses {
        if !seen.contains(&name) && !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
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
    'types: for ty in have.iter().filter(|t| is_of_types(t, &r.types)) {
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
pub fn evaluate(m: &Model, formula: &Formula, types: &[String], filters: &[Filter], limit: usize) -> Vec<Evaluation> {
    let types: Vec<String> = types.iter().map(|t| t.to_ascii_uppercase()).collect();
    let mut reads = formula.reads;
    add_filter_reads(&mut reads, filters);
    let cx = context(m, reads);
    let cache = Cache::default();
    // a formula about the model (`schema()`, `count(elements(...))`): one value
    if formula.is_constant() || (formula.is_model_level() && types.is_empty() && filters.is_empty()) {
        let env = Env::new(&cx, &cache, None);
        if let Ok(v) = env.eval(&formula.root) {
            return vec![Evaluation { id: 0, class: String::new(), name: None, value: Ok(env.named(v)) }];
        }
    }
    let mut scope: Vec<u64> = cx.types_for(types.iter().map(|t| t.as_ref())).iter().filter(|t| is_of_types(t, &types)).flat_map(|t| m.by_type(t).map(|e| e.id())).collect();
    for t in cx.stand_in_types(&types) {
        scope.extend(m.by_type(t).map(|e| e.id()));
    }
    scope.sort_unstable();
    scope.dedup();
    scope.retain(|&id| {
        let ok = in_scope(&Env::new(&cx, &cache, Some(id)), &types, filters, Element::of(m, id));
        cache.trim();
        ok
    });
    let aggs = aggregate(&cx, formula, &scope);
    scope
        .iter()
        .take(limit)
        .map(|&id| {
            let env = Env { aggs: &formula.aggs, agg_data: &aggs, ..Env::new(&cx, &cache, Some(id)) };
            let r = env.record(id).ok();
            let value = env.eval(&formula.root).map(|v| env.named(v));
            cache.trim();
            Evaluation { id, class: Element::of(m, id).ty.to_string(), name: r.and_then(|r| r.get("name").map(|v| v.to_text())).filter(|s| !s.is_empty()), value }
        })
        .collect()
}
