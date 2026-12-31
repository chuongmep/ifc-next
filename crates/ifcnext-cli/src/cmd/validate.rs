//! `ifcnext validate`: rules (see `ifcnext-validate`), the IFC schema, or syntax, a
//! file that is cut off, duplicate ids, dangling references and GlobalIds.

use super::Ctx;
use crate::cli::{Format, ValidateArgs};
use crate::error::{CommandResult, Fail};
use crate::output::Out;
use ifcnext::{FxHasher, FxSet, Model, Value};
use ifcnext_write::schema::tables;
use ifcnext_ops::ops::model::{incomplete_warning, unplaced_warning};
use rayon::prelude::*;
use serde_json::json;
use ifcnext_validate::only::{unknown_ids, Source};
use ifcnext_validate::{evaluate, is_global_id, Formula, Options, Report, RuleSet, Severity, V};
use std::hash::Hasher;
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

/// Dangling references in `v` (an argument of entity `id`), into `out`.
fn dangling(v: &Value, m: &Model, id: u64, out: &mut Vec<(u64, String)>) {
    match v {
        Value::Ref(r) if !m.contains(*r) => out.push((id, format!("#{id}: dangling reference #{r}"))),
        Value::List(l) => l.iter().for_each(|x| dangling(x, m, id, out)),
        Value::Typed(_, x) => dangling(x, m, id, out),
        _ => {}
    }
}

/// What one pass over the entities finds.
#[derive(Default)]
struct Found {
    /// Entity and problem.
    problems: Vec<(u64, String)>,
    /// The valid GlobalIds, as a hash and the entity: a large file has millions of them.
    global_ids: Vec<(u64, u64)>,
}

impl Found {
    fn join(mut self, mut other: Found) -> Found {
        self.problems.append(&mut other.problems);
        self.global_ids.append(&mut other.global_ids);
        self
    }

    /// The GlobalId of rooted entity `id`: missing, not valid, or one to compare with the others.
    fn global_id(&mut self, id: u64, v: Option<&Value>) {
        match v {
            Some(Value::Str(g)) if std::str::from_utf8(g).is_ok_and(is_global_id) => {
                let mut hash = FxHasher::default();
                hash.write(g);
                self.global_ids.push((hash.finish(), id));
            }
            Some(Value::Str(g)) => self.problems.push((id, format!("#{id}: {:?} is not a valid GlobalId", String::from_utf8_lossy(g)))),
            _ => self.problems.push((id, format!("#{id}: no GlobalId"))),
        }
    }
}

/// The GlobalIds in `used` that an entity before it has too.
fn repeated_ids(m: &Model, mut used: Vec<(u64, u64)>) -> Vec<(u64, String)> {
    let mut problems = vec![];
    used.par_sort_unstable();
    for same in used.chunk_by(|a, b| a.0 == b.0).filter(|same| same.len() > 1) {
        let text = |id: u64| m.get(id).and_then(|e| e.args().ok()?.first()?.as_str().map(|s| s.into_owned()));
        let mut first: Vec<(Option<String>, u64)> = vec![];
        for &(_, id) in same {
            let guid = text(id);
            match first.iter().find(|f| f.0 == guid) {
                Some((_, other)) => problems.push((id, format!("#{id}: GlobalId {:?} is already used by #{other}", guid.unwrap_or_default()))),
                None => first.push((guid, id)),
            }
        }
    }
    problems
}

/// Syntax, a file that is cut off, duplicate ids, dangling references and GlobalIds.
fn syntax(cx: &Ctx, file: &Path, max: usize) -> CommandResult {
    let (m, _) = cx.load(file)?;
    let schema = tables::of(&m.schema());
    let rooted: FxSet<&str> = m.type_names().iter().map(String::as_str).filter(|ty| schema.is_a(ty, "IFCROOT")).collect();
    let Found { mut problems, global_ids } = m
        .par_iter()
        .fold(Found::default, |mut found, e| {
            match e.args() {
                Err(er) => found.problems.push((e.id(), er.0)),
                Ok(a) => {
                    a.iter().for_each(|v| dangling(v, &m, e.id(), &mut found.problems));
                    if rooted.contains(e.type_name()) {
                        found.global_id(e.id(), a.first());
                    }
                }
            }
            found
        })
        .reduce(Found::default, Found::join);
    problems.extend(repeated_ids(&m, global_ids));
    problems.par_sort_by_key(|p| p.0);
    // first: what is missing at the end explains many of the others
    let mut all: Vec<String> = incomplete_warning(&m).into_iter().collect();
    all.extend(m.duplicates.iter().map(|d| format!("duplicate id #{d}")));
    all.extend(problems.into_iter().map(|p| p.1));
    // allowed, and so no problem of the file
    if let Some(w) = unplaced_warning(&m) {
        eprintln!("warning: {w}");
    }
    let n = all.len();
    let mut out = Out::new(cx.fmt);
    match cx.fmt {
        Format::Text => {
            for p in all.iter().take(max) {
                out.line(p)?;
            }
            if n > max {
                out.line(&format!("... {} more", n - max))?;
            }
            out.line(&format!("{} entities checked, {} problem(s)", m.len(), n))?;
        }
        Format::Csv => {
            out.line("problem")?;
            for p in all.iter().take(max) {
                out.line(&ifcnext_validate::csv_cell(p))?;
            }
        }
        Format::Ndjson => {
            for p in all.iter().take(max) {
                out.line(&json!({"problem": p}).to_string())?;
            }
        }
        Format::Json => out.doc(&json!({"entities": m.len(), "problem_count": n, "problems": all.iter().take(max).collect::<Vec<_>>(), "valid": n == 0}))?,
    }
    out.w.flush()?;
    Ok(if n == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// A rule file (`-`: stdin): JSON, IDS, a check table (CSV, TSV, an Excel
/// workbook) or formulas. A set without a name takes the file's.
fn rule_file(p: &std::path::Path) -> Result<RuleSet, Fail> {
    let mut b = Vec::new();
    if p.as_os_str() == "-" {
        std::io::stdin().read_to_end(&mut b)?;
    } else {
        b = std::fs::read(p).map_err(|e| Fail::io(format!("{}: {e}", p.display()), &e))?;
    }
    let mut set = RuleSet::parse_bytes(&b).map_err(|e| Fail::input(format!("{}:\n{e}\n(rules: {RULES_HELP})", p.display())))?;
    if set.name.is_empty() && p.as_os_str() != "-" {
        set.name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    Ok(set)
}

/// Where a mistaken rule file can see how rules are written.
const RULES_HELP: &str = "see https://ifcnext.org/docs/validate and the samples in examples/validate";

/// Compile rule files without a model: every mistake, or what each set holds.
fn lint(cx: &Ctx, a: &ValidateArgs) -> CommandResult {
    let mut out = Out::new(cx.fmt);
    let mut docs = Vec::new();
    for p in &a.rules {
        let set = rule_file(p)?;
        match cx.fmt {
            Format::Json => docs.push(json!({"source": p.display().to_string(), "name": set.name, "rules": set.rules.iter().map(|r| json!({"id": r.id, "name": r.name, "severity": r.severity.name(), "types": r.types, "check": r.check.src, "hints": r.hints})).collect::<Vec<_>>()})),
            _ => {
                out.line(&format!("{}: {} rule(s), no mistakes ({})", p.display(), set.rules.len(), if set.name.is_empty() { "unnamed" } else { &set.name }))?;
                for r in &set.rules {
                    let types = if r.types.is_empty() { "every element".to_string() } else { r.types.join(", ") };
                    out.line(&format!("  {:<8} {:<7} {}  [{}]", r.id, r.severity.name(), r.name, types))?;
                    for h in &r.hints {
                        out.line(&format!("           note: {h}"))?;
                    }
                }
            }
        }
    }
    if cx.fmt == Format::Json {
        out.doc(&json!({"ok": true, "sets": docs}))?;
    }
    out.w.flush()?;
    Ok(ExitCode::SUCCESS)
}

pub fn run(cx: &Ctx, a: ValidateArgs) -> CommandResult {
    if let Some(src) = &a.check {
        return check(cx, src);
    }
    if a.file.is_none() && !a.rules.is_empty() && a.eval.is_none() && !a.schema && !a.quality {
        return lint(cx, &a);
    }
    let file = a.file.as_deref().ok_or_else(|| Fail::input("validate needs a model (or --rules FILE alone, to check rule files)"))?;
    unused_options(&a);
    if let Some(src) = &a.eval {
        return eval(cx, file, src, &a);
    }
    if a.rules.is_empty() && a.rule.is_empty() && !a.schema && !a.quality {
        return syntax(cx, file, a.max);
    }
    // the rule sets first: a mistake in them is reported before the model is read
    let sets = rule_sets(&a)?;
    let o = Options {
        max_failures: Some(a.max),
        no_values: a.no_values,
        ids: None,
        only: (!a.only.is_empty()).then(|| a.only.clone()),
        min_severity: a.severity.as_deref().and_then(Severity::parse),
    };
    let (m, _) = cx.load(file)?;
    for w in ifcnext_ops::ops::validate::warnings(&m, a.schema || a.quality) {
        eprintln!("warning: {w}");
    }
    let mut sources: Vec<Source> = sets.iter().map(|s| Source::Rules(&s.1)).collect();
    sources.extend(a.schema.then_some(Source::Schema(&m)));
    sources.extend(a.quality.then_some(Source::Quality));
    for w in unknown_ids(&a.only, &sources).map_err(|e| Fail::input(format!("--{e}")))? {
        eprintln!("warning: --{w}");
    }
    let mut reports = vec![];
    if a.schema {
        reports.push(SourceReport { source: "--schema".into(), report: ifcnext_validate::check_schema(&m, &o).map_err(Fail::input)? });
    }
    if a.quality {
        reports.push(SourceReport { source: "--quality".into(), report: ifcnext_validate::check_quality(&m, &o) });
    }
    reports.extend(sets.into_iter().map(|(source, set)| SourceReport { source, report: ifcnext_validate::validate(&m, &set, &o) }));
    print_reports(cx.fmt, &reports, a.max)?;
    Ok(if reports.iter().all(|r| r.report.ok()) { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// Say which of the options that are given do nothing in this kind of check.
fn unused_options(a: &ValidateArgs) {
    let with_eval = [("--type", !a.r#type.is_empty()), ("--where", !a.r#where.is_empty())];
    let with_rules = [("--only", !a.only.is_empty()), ("--severity", a.severity.is_some()), ("--no-values", a.no_values)];
    let rules = !(a.rules.is_empty() && a.rule.is_empty()) || a.schema || a.quality;
    let unused = |options: &[(&str, bool)], used: bool, needs: &str| {
        for (option, _) in options.iter().filter(|(_, given)| *given && !used) {
            eprintln!("warning: {option} was ignored: it goes with {needs}");
        }
    };
    unused(&with_eval, a.eval.is_some(), "--eval");
    unused(&with_rules, rules, "--rules, --rule, --schema or --quality");
}

/// The rule sets of `--rules` and `--rule`, each with where it is from.
fn rule_sets(a: &ValidateArgs) -> Result<Vec<(String, RuleSet)>, Fail> {
    let mut sets = vec![];
    for p in &a.rules {
        sets.push((p.display().to_string(), rule_file(p)?));
    }
    if !a.rule.is_empty() {
        let mut set = RuleSet::parse(&a.rule.join("\n")).map_err(|e| Fail::input(format!("--rule:\n{e}")))?;
        if set.rules.is_empty() {
            return Err(Fail::input("--rule: there is no rule in it, e.g. \"IfcDoor: exists([Name])\""));
        }
        set.name = "command line".into();
        sets.push(("--rule".into(), set));
    }
    Ok(sets)
}

/// The report of one rule set, and where the set is from.
struct SourceReport {
    source: String,
    report: Report,
}

fn print_reports(fmt: Format, reports: &[SourceReport], max: usize) -> std::io::Result<()> {
    let mut out = Out::new(fmt);
    match fmt {
        Format::Text => {
            for (i, SourceReport { report, .. }) in reports.iter().enumerate() {
                if reports.len() > 1 {
                    out.line(&format!("{}== {}", if i > 0 { "\n" } else { "" }, report.name))?;
                }
                out.w.write_all(report.to_text(max).as_bytes())?;
            }
        }
        Format::Json => {
            if let [only] = reports {
                out.doc(&only.report.to_json())?;
            } else {
                let ok = reports.iter().all(|r| r.report.ok());
                let reports: Vec<_> = reports
                    .iter()
                    .map(|r| {
                        let mut j = r.report.to_json();
                        j["source"] = r.source.as_str().into();
                        j
                    })
                    .collect();
                out.doc(&json!({"ok": ok, "reports": reports}))?;
            }
        }
        Format::Csv => {
            for (i, SourceReport { report, .. }) in reports.iter().enumerate() {
                let csv = report.to_csv();
                // one header for all the sets
                let body = if i == 0 { csv.as_str() } else { csv.split_once('\n').map_or("", |x| x.1) };
                out.w.write_all(body.as_bytes())?;
            }
        }
        Format::Ndjson => {
            for rule in reports.iter().flat_map(|r| &r.report.rules) {
                for failure in &rule.failures {
                    let mut j = failure.to_json();
                    j["rule"] = rule.id.as_str().into();
                    j["severity"] = rule.severity.name().into();
                    out.line(&j.to_string())?;
                }
            }
        }
    }
    out.w.flush()
}

/// `--check`: compile only.
fn check(cx: &Ctx, src: &str) -> CommandResult {
    let mut out = Out::new(cx.fmt);
    match ifcnext_validate::check_formula(src) {
        Ok(fields) => {
            match cx.fmt {
                Format::Text => out.line(&format!("ok; reads {}", if fields.is_empty() { "no field".to_string() } else { fields.iter().map(|f| format!("[{f}]")).collect::<Vec<_>>().join(", ") }))?,
                _ => out.doc(&json!({"ok": true, "fields": fields}))?,
            }
            out.w.flush()?;
            Ok(ExitCode::SUCCESS)
        }
        Err(p) => match cx.fmt {
            Format::Text => Err(Fail::input(format!("{}{}", p.message, p.snippet.map(|s| format!("\n{s}")).unwrap_or_default()))),
            _ => {
                out.doc(&json!({"ok": false, "problem": p.to_json()}))?;
                out.w.flush()?;
                Ok(ExitCode::from(1))
            }
        },
    }
}

/// `--eval`: a formula's value on each element.
fn eval(cx: &Ctx, file: &Path, src: &str, a: &ValidateArgs) -> CommandResult {
    let f = Formula::compile(src).map_err(|e| Fail::input(e.render(src)))?;
    let filters = a.r#where.iter().map(|w| ifcnext::query::Filter::parse(w).map_err(|e| Fail::input(e.0))).collect::<Result<Vec<_>, _>>()?;
    let (m, _) = cx.load(file)?;
    let values = evaluate(&m, &f, &a.r#type, &filters, a.max);
    if values.is_empty() {
        let q = ifcnext::query::Query { types: a.r#type.clone(), filters, ..Default::default() };
        for h in ifcnext_ops::ops::model::name_hints(&m, &q, &[], false) {
            eprintln!("warning: {h}");
        }
    }
    let mut out = Out::new(cx.fmt);
    let show = |v: &V| match v {
        V::Str(s) => s.to_string(),
        v => v.to_string(),
    };
    match cx.fmt {
        Format::Text => {
            for e in &values {
                let who = if e.id == 0 { "model".to_string() } else { format!("#{} {} {:?}", e.id, e.class, e.name.as_deref().unwrap_or("")) };
                match &e.value {
                    Ok(v) => out.line(&format!("{who}: {}", show(v)))?,
                    Err(msg) => out.line(&format!("{who}: error: {msg}"))?,
                }
            }
            if values.is_empty() {
                out.line("no element matches")?;
            }
        }
        Format::Csv => {
            out.line("id,type,name,value,error")?;
            for e in &values {
                let cell = ifcnext_validate::csv_cell;
                let (v, err) = match &e.value {
                    Ok(v) => (show(v), String::new()),
                    Err(m) => (String::new(), m.clone()),
                };
                out.line(&format!("{},{},{},{},{}", e.id, e.class, cell(e.name.as_deref().unwrap_or("")), cell(&v), cell(&err)))?;
            }
        }
        _ => {
            let rows: Vec<serde_json::Value> = values
                .iter()
                .map(|e| match &e.value {
                    Ok(v) => json!({"id": e.id, "type": e.class, "name": e.name, "value": v.to_json()}),
                    Err(msg) => json!({"id": e.id, "type": e.class, "name": e.name, "error": msg}),
                })
                .collect();
            if cx.fmt == Format::Json {
                out.doc(&json!({"formula": src, "values": rows}))?;
            } else {
                for r in rows {
                    out.line(&r.to_string())?;
                }
            }
        }
    }
    out.w.flush()?;
    Ok(super::found(values.len()))
}
