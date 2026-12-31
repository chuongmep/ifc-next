//! Checks a model against its IFC schema, as buildingSMART publishes it:
//!
//! * every instance is of an entity the schema has, with the right number of
//!   attributes, each with a value of the declared type (mandatory ones
//!   present, enumeration values known, references to the right entity, lists
//!   of the right size, strings not too long);
//! * inverse attributes have the number of instances the schema allows;
//! * no two instances share a value that must be UNIQUE (GlobalId);
//! * every WHERE rule of entities and types, and the global RULEs, holds;
//! * property and quantity sets with a standard name (`Pset_*`, `Qto_*`) are
//!   what buildingSMART defines under it. These are warnings.
//!
//! The rules come from tables that `tools/gen_rules.py` translates from the
//! EXPRESS files of IFC4 ADD2 TC1 and IFC4X3 ADD2, with the functions they
//! call; [`eval`] runs them. For IFC2X3 TC1 the WHERE rules, inverse attributes
//! and list sizes are not checked, and the report says so. The result is a [`Report`] like
//! that of a rule set: one entry per rule that does not hold, and one for
//! each group of rules that holds as a whole.

pub mod eval;
pub mod psets;
pub mod rules;
mod structure;

use crate::report::{Failure, Outcome, Report, RuleReport, Status};
use crate::rule::Severity;
use crate::run::Options;
use eval::{Evaluator, Referrers, V};
use ifcnext::{Entity, Model, Value};
use ifcnext_write::schema::Schema;
use rayon::prelude::*;
use rules::{Rules, Where};
use std::collections::{BTreeMap, HashMap, HashSet};
use structure::{Plan, Problem};

/// The groups of checks, in the order of the report.
const GROUPS: [(&str, &str); 6] = [
    ("schema.entities", "Entities the schema has, with all their attributes"),
    ("schema.attributes", "Attribute values of the declared type"),
    ("schema.inverses", "Number of instances of inverse attributes"),
    ("schema.unique", "Values no two instances share"),
    ("schema.where", "WHERE rules"),
    ("schema.psets", "Standard property and quantity sets"),
];
const ENTITIES: usize = 0;
const ATTRIBUTES: usize = 1;
const INVERSES: usize = 2;
const UNIQUE: usize = 3;
const WHERE: usize = 4;
const PSETS: usize = 5;

/// A rule that does not hold somewhere.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Broken {
    group: usize,
    id: String,
    /// The entity or type it belongs to; empty: the whole model.
    owner: String,
}

/// Where a rule does not hold.
struct Hit {
    /// 0: the whole model.
    id: u64,
    message: String,
}

type Hits = BTreeMap<Broken, Vec<Hit>>;

fn add(hits: &mut Hits, group: usize, owner: &str, name: &str, id: u64, message: String) {
    let rule = if name.is_empty() { owner.to_string() } else { format!("{owner}.{name}") };
    hits.entry(Broken { group, id: rule, owner: owner.to_string() }).or_default().push(Hit { id, message });
}

/// The schema whose rules apply to `m`, or why there is none.
fn schema_of(m: &Model) -> Result<Schema, String> {
    let name = m.schema().trim().to_ascii_uppercase();
    match name.as_str() {
        "IFC4" => Ok(Schema::Ifc4),
        n if n.starts_with("IFC2X3") => Ok(Schema::Ifc2x3),
        n if n.starts_with("IFC4X3") && !n.contains("RC") => Ok(Schema::Ifc4x3),
        _ => Err(format!("the rules of {name:?} are not known: IFC2X3, IFC4 and IFC4X3 can be checked")),
    }
}

/// Check `m` against its schema. `o` chooses the instances (`ids`) and the
/// rules or groups (`only`) to report and how many failures to list, and with
/// `min_severity` leaves out the standard property sets, which are warnings.
/// An error when the file is of a schema whose rules are not known.
pub fn check_schema(m: &Model, o: &Options) -> Result<Report, String> {
    #[cfg(not(target_arch = "wasm32"))]
    let start = std::time::Instant::now();
    let schema = schema_of(m)?;
    let rules = rules::rules(schema);
    let referrers = Referrers::new(m, rules);
    let plans: HashMap<&str, Plan> = m.type_names().iter().filter_map(|ty| Some((ty.as_str(), Plan::new(rules, ty)?))).collect();

    let entities: Vec<Entity> = m.iter().collect();
    // in pieces, each with an evaluator that keeps the instances it read
    let pieces: Vec<Hits> = entities
        .par_chunks(4096)
        .map(|piece| {
            let evaluator = Evaluator::new(m, rules, &referrers);
            let mut hits = Hits::new();
            for e in piece {
                check_instance(e, plans.get(e.type_name()), &evaluator, &mut hits);
            }
            hits
        })
        .collect();
    let mut hits = Hits::new();
    for piece in pieces {
        for (rule, mut more) in piece {
            hits.entry(rule).or_default().append(&mut more);
        }
    }
    for id in m.duplicate_ids() {
        add(&mut hits, ENTITIES, "duplicate id", "", *id, format!("#{id} is in the file more than once"));
    }
    check_inverses(m, rules, &referrers, &mut hits);
    check_unique(m, rules, &mut hits);
    check_globals(m, rules, &referrers, &mut hits);
    for p in psets::misuses(m, rules.tables, psets::templates(schema)) {
        add(&mut hits, PSETS, &p.set, &p.property, p.id, p.message);
    }

    if let Some(ids) = &o.ids {
        let ids: HashSet<u64> = ids.iter().copied().collect();
        hits.values_mut().for_each(|found| found.retain(|h| ids.contains(&h.id)));
    }
    hits.retain(|rule, found| !found.is_empty() && (wanted(o, &rule.id) || wanted(o, GROUPS[rule.group].0)));

    #[cfg(not(target_arch = "wasm32"))]
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    #[cfg(target_arch = "wasm32")]
    let ms = 0.0;
    Ok(Report { name: "IFC schema".into(), schema: m.schema(), elements: m.len(), rules: reports(m, rules, &hits, schema, o), ms })
}

/// The ids under which something of the whole file is reported.
const FILE_IDS: [&str; 2] = ["syntax", "duplicate id"];

/// The ids of the groups, and of the rules with a name in the schema of `m`.
pub(crate) fn rule_ids(m: &Model) -> Vec<String> {
    let Ok(schema) = schema_of(m) else { return vec![] };
    let rules = rules::rules(schema);
    let mut ids: Vec<String> = GROUPS.iter().map(|g| g.0).chain(FILE_IDS).map(str::to_string).collect();
    ids.extend(rules.wheres.values().flatten().map(|w| w.id.clone()));
    ids.extend(rules.uniques.iter().map(|u| format!("{}.{}", u.entity, u.label)));
    ids.extend(rules.inverses.iter().map(|i| format!("{}.{}", i.entity, i.name)));
    ids.extend(rules.globals.iter().flat_map(|g| g.checks.iter().map(|c| format!("{}.{}", g.name, c.0))));
    ids
}

/// Whether [`check_schema`] may report something of `m` as `id`. All ids when the schema is
/// not known: that is an error of its own.
pub(crate) fn has_rule(m: &Model, id: &str) -> bool {
    let Ok(schema) = schema_of(m) else { return true };
    let tables = rules::rules(schema).tables;
    // an entity, one of its attributes, a property set or a property
    let (owner, name) = id.split_once('.').map_or((id, None), |(o, n)| (o, Some(n)));
    let entity = owner.to_ascii_uppercase();
    let of_entity = tables.has(&entity) && name.is_none_or(|n| !rules::complete(schema) || tables.attributes(&entity).iter().any(|(_, a)| a.name.eq_ignore_ascii_case(n)));
    let of_set = psets::templates(schema).all().iter().find(|t| t.name.eq_ignore_ascii_case(owner)).is_some_and(|t| name.is_none_or(|n| t.properties.iter().any(|p| p.name.eq_ignore_ascii_case(n))));
    of_entity || of_set || rule_ids(m).iter().any(|k| k.eq_ignore_ascii_case(id))
}

/// Whether `o` asks for the rule or group `id`.
fn wanted(o: &Options, id: &str) -> bool {
    o.only.as_ref().is_none_or(|only| only.iter().any(|x| x.eq_ignore_ascii_case(id)))
}

fn check_instance<'m>(e: &Entity<'m>, plan: Option<&Plan>, evaluator: &Evaluator<'m>, hits: &mut Hits) {
    let (id, ty) = (e.id(), e.type_name());
    let args = match e.args() {
        Ok(args) => args,
        Err(problem) => return add(hits, ENTITIES, "syntax", "", id, problem.0),
    };
    let Some(plan) = plan else {
        let why = if evaluator.rules.tables.has(ty) { "is abstract: only its subtypes can be in a file" } else { "is not an entity of the schema" };
        return add(hits, ENTITIES, ty, "", id, format!("{ty} {why}"));
    };
    if args.len() != plan.len() {
        return add(hits, ENTITIES, ty, "", id, format!("has {} attributes, not {}", args.len(), plan.len()));
    }
    let mut problems = vec![];
    plan.check(&args, evaluator, &mut problems);
    for problem in problems {
        match problem {
            Problem::Attribute { owner, name, message } => add(hits, ATTRIBUTES, owner, name, id, format!("{name} {message}")),
            Problem::Rule { rule, name } => broken(hits, rule, id, &format!("{name} breaks")),
        }
    }
    let me = V::Ref(id);
    for rule in &plan.wheres {
        if evaluator.violated(&rule.check, &me) {
            broken(hits, rule, id, "breaks");
        }
    }
}

fn broken(hits: &mut Hits, rule: &'static Where, id: u64, what: &str) {
    let key = Broken { group: WHERE, id: rule.id.clone(), owner: rule.owner.into() };
    let hits = hits.entry(key).or_default();
    // one entry per instance: a list may break the rule of its type many times
    if hits.last().is_none_or(|h| h.id != id) {
        hits.push(Hit { id, message: format!("{what} {}", rule.check) });
    }
}

/// The instances of `entity` and its subtypes, in id order.
fn instances<'m>(m: &'m Model, rules: &Rules, entity: &str) -> Vec<Entity<'m>> {
    let types = m.type_names().iter().filter(|ty| rules.tables.is_a(ty, entity));
    let mut out: Vec<Entity> = types.flat_map(|ty| m.by_type(ty)).collect();
    out.sort_unstable_by_key(|e| e.id());
    out
}

fn check_inverses(m: &Model, rules: &Rules, referrers: &Referrers, hits: &mut Hits) {
    for (i, inverse) in rules.inverses.iter().enumerate() {
        let size = match inverse.high {
            Some(high) if high == inverse.low => high.to_string(),
            Some(high) => format!("{} to {high}", inverse.low),
            None => format!("at least {}", inverse.low),
        };
        let mut wrong = |id: u64, n: usize| {
            let message = format!("{n} {} refer to it with {}, not {size} ({})", inverse.from, inverse.attribute, inverse.name);
            add(hits, INVERSES, inverse.entity, inverse.name, id, message);
        };
        if inverse.low > 0 {
            for e in instances(m, rules, inverse.entity) {
                let n = referrers.of(i, e.id()).len();
                if n < inverse.low || inverse.high.is_some_and(|h| n > h) {
                    wrong(e.id(), n);
                }
            }
        } else if let Some(high) = inverse.high {
            for referring in referrers.pairs(i).chunk_by(|a, b| a.0 == b.0) {
                let id = referring[0].0;
                if referring.len() > high && m.type_of(id).is_some_and(|ty| rules.tables.is_a(ty, inverse.entity)) {
                    wrong(id, referring.len());
                }
            }
        }
    }
}

fn check_unique(m: &Model, rules: &Rules, hits: &mut Hits) {
    for unique in &rules.uniques {
        let mut first: HashMap<Vec<u8>, u64> = HashMap::new();
        for e in instances(m, rules, unique.entity) {
            let Ok(args) = e.args() else { continue };
            let values: Option<Vec<&Value>> = unique.attributes.iter().map(|a| args.get(rules.position(unique.entity, a)?).filter(|v| !v.is_null())).collect();
            // a missing value is not equal to another
            let Some(values) = values else { continue };
            let key = match values.as_slice() {
                [Value::Str(s)] => s.to_vec(),
                all => format!("{all:?}").into_bytes(),
            };
            if let Some(other) = first.get(&key) {
                let message = format!("has the same {} as #{other}", unique.attributes.join(" and "));
                add(hits, UNIQUE, unique.entity, unique.label, e.id(), message);
            } else {
                first.insert(key, e.id());
            }
        }
    }
}

fn check_globals(m: &Model, rules: &'static Rules, referrers: &Referrers, hits: &mut Hits) {
    let evaluator = Evaluator::new(m, rules, referrers);
    for rule in &rules.globals {
        let ids = instances(m, rules, &rule.entity.to_ascii_uppercase()).iter().map(Entity::id).collect();
        for check in evaluator.global(rule, ids) {
            add(hits, WHERE, rule.name, check, 0, format!("breaks {}", rule.checks.iter().find(|c| c.0 == check).map(|c| c.1.to_string()).unwrap_or_default()));
        }
    }
}

/// Files with other data under a standard name are common, and still valid.
fn severity_of(group: usize) -> Severity {
    if group == PSETS {
        Severity::Warning
    } else {
        Severity::Error
    }
}

/// The report entries: the rules that do not hold, and the groups that do.
fn reports(m: &Model, rules: &Rules, hits: &Hits, schema: Schema, o: &Options) -> Vec<RuleReport> {
    let max = o.max_failures.unwrap_or(usize::MAX);
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (ty, n) in m.type_counts() {
        for t in rules.tables.chain(ty) {
            *counts.entry(t).or_default() += n;
        }
        counts.entry(ty).or_insert(n);
    }
    let mut out = vec![];
    for (group, (id, name)) in GROUPS.iter().enumerate() {
        let severity = severity_of(group);
        if o.min_severity.is_some_and(|least| severity < least) {
            continue;
        }
        if !rules::complete(schema) && matches!(group, INVERSES | WHERE) {
            // said whatever is asked for: nothing found is not the same as nothing wrong
            let hint = format!("{name}: not checked for IFC2X3, only for IFC4 and IFC4X3");
            out.push(RuleReport { status: Status::NotApplicable, hints: vec![hint], ..entry(id, name, 0, vec![], max) });
            continue;
        }
        if wanted(o, id) && !hits.keys().any(|b| b.group == group) {
            out.push(RuleReport { severity, ..entry(id, name, m.len(), vec![], max) });
        }
        for (broken, found) in hits.iter().filter(|(b, _)| b.group == group) {
            let failed: HashSet<u64> = found.iter().map(|h| h.id).collect();
            let scope = counts.get(broken.owner.as_str()).copied().unwrap_or(0).max(failed.len());
            let failures = found.iter().take(max).map(|h| failure(m, rules, h)).collect();
            let mut r = entry(&broken.id, name, scope, failures, max);
            r.severity = severity;
            r.model = found.iter().all(|h| h.id == 0);
            r.failed = failed.len();
            r.passed = scope - failed.len();
            r.status = Status::Failed;
            r.truncated = found.len() > max;
            if let Some(first) = found.first().filter(|_| group == WHERE) {
                r.check = first.message.split_once("breaks ").map_or(String::new(), |x| x.1.to_string());
            }
            out.push(r);
        }
    }
    // WHERE rules asked for by name, that hold
    if o.only.is_some() {
        let mut hold: Vec<&Where> = rules.wheres.values().flatten().filter(|w| wanted(o, &w.id) && !hits.keys().any(|b| b.id == w.id)).collect();
        hold.sort_by(|a, b| a.id.cmp(&b.id));
        out.extend(hold.iter().map(|w| entry(&w.id, GROUPS[WHERE].1, counts.get(w.owner).copied().unwrap_or(0), vec![], max)));
    }
    out
}

fn entry(id: &str, name: &str, scope: usize, failures: Vec<Failure>, max: usize) -> RuleReport {
    RuleReport {
        id: id.into(),
        name: name.into(),
        description: String::new(),
        severity: Severity::Error,
        status: Status::Passed,
        model: false,
        scope,
        applicable: scope,
        passed: scope,
        failed: 0,
        missing: 0,
        errors: 0,
        truncated: failures.len() > max,
        failures,
        fields_without_value: vec![],
        hints: vec![],
        check: String::new(),
        tags: vec![],
    }
}

fn failure(m: &Model, rules: &Rules, hit: &Hit) -> Failure {
    let class = m.type_of(hit.id).unwrap_or("").to_string();
    let args = if rules.tables.is_a(&class, "IFCROOT") { m.args(hit.id).unwrap_or_default() } else { vec![] };
    let text = |i: usize| args.get(i).and_then(Value::as_str).map(|s| s.into_owned());
    Failure { id: hit.id, guid: text(0), class, name: text(2), outcome: Outcome::Fail, message: hit.message.clone(), values: vec![] }
}
