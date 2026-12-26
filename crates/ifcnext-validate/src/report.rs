//! The result of a run: per rule, counts and the failing elements.

use crate::rule::{Rule, Severity};
use crate::value::Value;
use serde_json::{json, Value as J};

/// The result of one check on one element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The check is true.
    Pass,
    /// The check is false.
    Fail,
    /// The check has no value: a field it reads is missing.
    Missing,
    /// The check could not be evaluated (text where a number is needed, ...).
    Error,
}

impl Outcome {
    /// Lower-case name.
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Pass => "pass",
            Outcome::Fail => "fail",
            Outcome::Missing => "missing",
            Outcome::Error => "error",
        }
    }
}

/// The verdict of a rule over the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Every element in scope passes.
    Passed,
    /// Some element fails or misses a value.
    Failed,
    /// No failure, but some elements could not be evaluated.
    Error,
    /// No element is in the rule's scope: the rule ran and found nothing to check.
    Empty,
    /// Elements are in scope, but the rule's `if` is false for all of them.
    NotApplicable,
}

impl Status {
    /// Lower-case name.
    pub fn name(self) -> &'static str {
        match self {
            Status::Passed => "passed",
            Status::Failed => "failed",
            Status::Error => "error",
            Status::Empty => "empty",
            Status::NotApplicable => "not_applicable",
        }
    }
}

/// One element that did not pass.
#[derive(Clone, Debug)]
pub struct Failure {
    /// STEP id (0 for model rules).
    pub id: u64,
    /// GlobalId.
    pub guid: Option<String>,
    /// Entity type (`IFCDOOR`).
    pub class: String,
    /// Name.
    pub name: Option<String>,
    /// Fail, missing or error.
    pub outcome: Outcome,
    /// The rule's message for this element, or the error.
    pub message: String,
    /// The fields the check reads, with this element's values.
    pub values: Vec<(String, Value)>,
}

impl Failure {
    /// JSON object.
    pub fn to_json(&self) -> J {
        let mut o = serde_json::Map::new();
        o.insert("id".into(), J::from(self.id));
        if let Some(g) = &self.guid {
            o.insert("guid".into(), J::from(g.as_str()));
        }
        if !self.class.is_empty() {
            o.insert("type".into(), J::from(self.class.as_str()));
        }
        if let Some(n) = &self.name {
            o.insert("name".into(), J::from(n.as_str()));
        }
        o.insert("result".into(), J::from(self.outcome.name()));
        o.insert("message".into(), J::from(self.message.as_str()));
        if !self.values.is_empty() {
            o.insert("values".into(), J::Object(self.values.iter().map(|(k, v)| (k.clone(), v.to_json())).collect()));
        }
        J::Object(o)
    }
}

/// The result of one rule.
#[derive(Clone, Debug)]
pub struct RuleReport {
    pub id: String,
    pub name: String,
    pub description: String,
    pub severity: Severity,
    pub status: Status,
    /// `true` for a model rule (runs once).
    pub model: bool,
    /// Elements of the rule's types that pass its `where` filters.
    pub scope: usize,
    /// Of those, the elements its `if` holds for (all of them without `if`).
    pub applicable: usize,
    pub passed: usize,
    pub failed: usize,
    pub missing: usize,
    pub errors: usize,
    /// The elements that did not pass, in id order (at most `max_failures`).
    pub failures: Vec<Failure>,
    /// More elements failed than are listed.
    pub truncated: bool,
    /// Fields the rule reads that no element in scope has a value for: a
    /// misspelt property name, or a property the model does not carry.
    pub fields_without_value: Vec<String>,
    /// What may be misspelt: a class the model does not have, a field close
    /// to one the elements carry ("did you mean ..."), and the notes on an IDS
    /// specification.
    pub hints: Vec<String>,
    /// The check as written.
    pub check: String,
    pub tags: Vec<String>,
}

impl RuleReport {
    pub(crate) fn new(r: &Rule) -> RuleReport {
        RuleReport {
            id: r.id.clone(),
            name: r.name.clone(),
            description: r.description.clone(),
            severity: r.severity,
            status: Status::Passed,
            model: r.scope == crate::rule::Scope::Model,
            scope: 0,
            applicable: 0,
            passed: 0,
            failed: 0,
            missing: 0,
            errors: 0,
            failures: Vec::new(),
            truncated: false,
            fields_without_value: Vec::new(),
            hints: r.hints.clone(),
            check: r.check.src.clone(),
            tags: r.tags.clone(),
        }
    }

    /// Elements that did not pass (fail, missing, error).
    pub fn not_passed(&self) -> usize {
        self.failed + self.missing + self.errors
    }

    /// JSON object.
    pub fn to_json(&self) -> J {
        let mut o = serde_json::Map::new();
        o.insert("id".into(), J::from(self.id.as_str()));
        o.insert("name".into(), J::from(self.name.as_str()));
        if !self.description.is_empty() {
            o.insert("description".into(), J::from(self.description.as_str()));
        }
        o.insert("severity".into(), J::from(self.severity.name()));
        o.insert("status".into(), J::from(self.status.name()));
        if self.model {
            o.insert("scope_kind".into(), J::from("model"));
        }
        o.insert("check".into(), J::from(self.check.as_str()));
        if !self.tags.is_empty() {
            o.insert("tags".into(), json!(self.tags));
        }
        o.insert("scope".into(), J::from(self.scope));
        o.insert("applicable".into(), J::from(self.applicable));
        o.insert("passed".into(), J::from(self.passed));
        o.insert("failed".into(), J::from(self.failed));
        o.insert("missing".into(), J::from(self.missing));
        o.insert("errors".into(), J::from(self.errors));
        if !self.fields_without_value.is_empty() {
            o.insert("fields_without_value".into(), json!(self.fields_without_value));
        }
        if !self.hints.is_empty() {
            o.insert("hints".into(), json!(self.hints));
        }
        o.insert("failures".into(), J::Array(self.failures.iter().map(Failure::to_json).collect()));
        o.insert("truncated".into(), J::Bool(self.truncated));
        J::Object(o)
    }
}

/// The result of a run.
#[derive(Clone, Debug)]
pub struct Report {
    /// Name of the rule set.
    pub name: String,
    /// Schema of the model (`IFC4`).
    pub schema: String,
    /// Elements looked at (objects of the types the rules select).
    pub elements: usize,
    /// One report per rule, in rule set order.
    pub rules: Vec<RuleReport>,
    /// Wall time in milliseconds (0 in the browser).
    pub ms: f64,
}

impl Report {
    /// No rule of severity `error` failed (missing values and evaluation
    /// errors count as failures).
    pub fn ok(&self) -> bool {
        !self.rules.iter().any(|r| r.severity == Severity::Error && r.not_passed() > 0)
    }

    /// `(rules passed, rules not passed, elements not passed)` per severity.
    pub fn summary(&self) -> J {
        let mut o = serde_json::Map::new();
        let mut rules_failed = 0;
        let mut issues = 0;
        for s in [Severity::Error, Severity::Warning, Severity::Info] {
            let rs: Vec<&RuleReport> = self.rules.iter().filter(|r| r.severity == s).collect();
            let failed = rs.iter().filter(|r| r.not_passed() > 0).count();
            let n: usize = rs.iter().map(|r| r.not_passed()).sum();
            rules_failed += failed;
            issues += n;
            o.insert(s.name().into(), json!({ "rules": rs.len(), "rules_failed": failed, "issues": n }));
        }
        o.insert("rules".into(), J::from(self.rules.len()));
        let skipped = self.rules.iter().filter(|r| matches!(r.status, Status::Empty | Status::NotApplicable)).count();
        o.insert("rules_passed".into(), J::from(self.rules.len() - rules_failed - skipped));
        o.insert("rules_failed".into(), J::from(rules_failed));
        o.insert("issues".into(), J::from(issues));
        o.insert("empty".into(), J::from(self.rules.iter().filter(|r| r.status == Status::Empty).count()));
        o.insert("not_applicable".into(), J::from(self.rules.iter().filter(|r| r.status == Status::NotApplicable).count()));
        J::Object(o)
    }

    /// JSON object.
    pub fn to_json(&self) -> J {
        json!({
            "name": self.name,
            "schema": self.schema,
            "ok": self.ok(),
            "elements": self.elements,
            "ms": (self.ms * 10.0).round() / 10.0,
            "summary": self.summary(),
            "rules": self.rules.iter().map(RuleReport::to_json).collect::<Vec<_>>(),
        })
    }

    /// One row per failure: `rule,severity,id,guid,type,name,result,message`.
    pub fn to_csv(&self) -> String {
        let mut out = String::from("rule,severity,id,guid,type,name,result,message\n");
        for r in &self.rules {
            for f in &r.failures {
                let row = [r.id.as_str(), r.severity.name(), &f.id.to_string(), f.guid.as_deref().unwrap_or(""), &f.class, f.name.as_deref().unwrap_or(""), f.outcome.name(), &f.message];
                out.push_str(&row.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","));
                out.push('\n');
            }
        }
        out
    }

    /// Readable text: one line per rule, the first failures under it.
    pub fn to_text(&self, per_rule: usize) -> String {
        let mut s = String::new();
        for r in &self.rules {
            let mark = match r.status {
                Status::Passed => "PASS",
                Status::Failed => "FAIL",
                Status::Error => "ERR ",
                Status::Empty => "NONE",
                Status::NotApplicable => "N/A ",
            };
            let counts = if r.model {
                String::new()
            } else {
                let mut c = format!("{}/{} passed", r.passed, r.applicable);
                if r.missing > 0 {
                    c.push_str(&format!(", {} missing", r.missing));
                }
                if r.errors > 0 {
                    c.push_str(&format!(", {} errors", r.errors));
                }
                if r.status == Status::Empty {
                    c = "no element in scope".into();
                }
                if r.status == Status::NotApplicable && r.scope == 0 {
                    c = "not checked".into();
                } else if r.status == Status::NotApplicable {
                    c = format!("{} in scope, none where \"if\" holds", r.scope);
                }
                format!("  ({c})")
            };
            s.push_str(&format!("{mark} {:<7} {}  {}{counts}\n", r.severity.name(), r.id, r.name));
            for f in r.failures.iter().take(per_rule) {
                if r.model {
                    s.push_str(&format!("       {}: {}\n", f.outcome.name(), f.message));
                    continue;
                }
                let vals = if f.values.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", f.values.iter().map(|(k, v)| format!("{k} = {}", if v.is_null() { "null".into() } else { format!("{v}") })).collect::<Vec<_>>().join("; "))
                };
                s.push_str(&format!("       #{} {} {:?}: {}{vals}\n", f.id, f.class, f.name.as_deref().unwrap_or(""), f.message));
            }
            let more = r.not_passed().saturating_sub(per_rule.min(r.failures.len()));
            if more > 0 {
                s.push_str(&format!("       ... {more} more\n"));
            }
            if !r.fields_without_value.is_empty() {
                s.push_str(&format!("       note: no element in scope has a value for {}\n", r.fields_without_value.iter().map(|f| format!("[{f}]")).collect::<Vec<_>>().join(", ")));
            }
            for h in &r.hints {
                s.push_str(&format!("       note: {h}\n"));
            }
        }
        let sum = self.summary();
        let skipped_rules = sum["empty"].as_u64().unwrap_or(0) + sum["not_applicable"].as_u64().unwrap_or(0);
        s.push_str(&format!(
            "{} rules: {} passed, {} failed ({} issues), {} not checked, over {} elements in {:.0} ms\n",
            sum["rules"], sum["rules_passed"], sum["rules_failed"], sum["issues"], skipped_rules, self.elements, self.ms
        ));
        s
    }
}

/// A CSV cell: quoted when needed, and with a `'` before a leading `=`, `+`,
/// `-` or `@` (a spreadsheet would run it as a formula) unless it is a number.
pub fn csv_cell(s: &str) -> String {
    let formula = s.starts_with(['=', '+', '-', '@', '\t', '\r']) && crate::value::parse_num(s).is_none();
    let text = if formula { format!("'{s}") } else { s.to_string() };
    ifcnext::common::csv_cell(&text).into_owned()
}
