//! Rules and rule sets: JSON in, compiled rules out.
//!
//! ```json
//! {
//!   "schema_version": 1,
//!   "name": "Doors",
//!   "rules": [
//!     {
//!       "id": "DOOR-01",
//!       "name": "Door marks follow D-000",
//!       "severity": "error",
//!       "types": ["IfcDoor"],
//!       "where": ["storey=Level 1"],
//!       "if": "[Pset_DoorCommon.IsExternal]",
//!       "check": "[Tag] =~ '^D-\\d{3}$'",
//!       "message": "Mark '{[Tag]}' does not read D-000"
//!     }
//!   ]
//! }
//! ```
//!
//! A rule set may also be a list of rules, and a rule a single string,
//! `"IfcDoor, IfcWindow: <formula>"` or `"<formula>"`.

use crate::compile::{Formula, MAX_PATTERNS};
use crate::syntax::SyntaxError;
use ifcnext::query::Filter;
use ifcnext::FxSet;
use serde_json::Value as J;
use std::fmt;

/// How serious a failed rule is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// For information.
    Info,
    /// Should be fixed.
    Warning,
    /// Must be fixed: `ifcnext validate` exits with 1.
    Error,
}

impl Severity {
    /// Parse `error`, `warning` (`warn`), `info` (`information`, `note`).
    pub fn parse(s: &str) -> Option<Severity> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "error" | "err" | "critical" | "must" => Severity::Error,
            "warning" | "warn" | "should" => Severity::Warning,
            "info" | "information" | "note" | "hint" | "may" => Severity::Info,
            _ => return None,
        })
    }
    /// Lower-case name.
    pub fn name(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

/// A problem in a rule set: which rule, which part, where in the formula.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    /// Rule id (`None`: the rule set itself).
    pub rule: Option<String>,
    /// The rule key the problem is in (`check`, `if`, `message`, `where`, ...).
    pub field: Option<String>,
    /// What is wrong.
    pub message: String,
    /// 1-based line and column in the formula.
    pub line: Option<usize>,
    pub column: Option<usize>,
    /// The formula line with a caret under the problem.
    pub snippet: Option<String>,
}

impl Problem {
    pub(crate) fn plain(rule: Option<&str>, field: Option<&str>, message: impl Into<String>) -> Problem {
        Problem { rule: rule.map(str::to_string), field: field.map(str::to_string), message: message.into(), line: None, column: None, snippet: None }
    }
    fn syntax(rule: &str, field: &str, src: &str, e: &SyntaxError) -> Problem {
        let (line, col) = e.line_col(src);
        let r = e.render(src);
        let snippet = r.split_once('\n').map(|x| x.1.to_string());
        Problem { rule: Some(rule.into()), field: Some(field.into()), message: e.message.clone(), line: Some(line), column: Some(col), snippet }
    }
    /// JSON object.
    pub fn to_json(&self) -> J {
        let mut o = serde_json::Map::new();
        if let Some(r) = &self.rule {
            o.insert("rule".into(), J::from(r.as_str()));
        }
        if let Some(f) = &self.field {
            o.insert("field".into(), J::from(f.as_str()));
        }
        o.insert("message".into(), J::from(self.message.as_str()));
        if let (Some(l), Some(c)) = (self.line, self.column) {
            o.insert("line".into(), J::from(l));
            o.insert("column".into(), J::from(c));
        }
        if let Some(s) = &self.snippet {
            o.insert("snippet".into(), J::from(s.as_str()));
        }
        J::Object(o)
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.rule, &self.field) {
            (Some(r), Some(k)) => write!(f, "rule {r}, {k}: ")?,
            (Some(r), None) => write!(f, "rule {r}: ")?,
            (None, Some(k)) => write!(f, "{k}: ")?,
            (None, None) => {}
        }
        if let (Some(l), Some(c)) = (self.line, self.column) {
            write!(f, "{l}:{c}: ")?;
        }
        f.write_str(&self.message)?;
        if let Some(s) = &self.snippet {
            write!(f, "\n{s}")?;
        }
        Ok(())
    }
}

/// A rule set that cannot be used, with every problem found.
#[derive(Clone, Debug, PartialEq)]
pub struct RuleError {
    /// The problems, in rule order.
    pub problems: Vec<Problem>,
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, p) in self.problems.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            write!(f, "{p}")?;
        }
        Ok(())
    }
}
impl std::error::Error for RuleError {}

impl RuleError {
    pub(crate) fn one(p: Problem) -> RuleError {
        RuleError { problems: vec![p] }
    }
    /// JSON: `{"error": "...", "problems": [...]}`.
    pub fn to_json(&self) -> J {
        serde_json::json!({ "error": self.to_string(), "problems": self.problems.iter().map(Problem::to_json).collect::<Vec<_>>() })
    }
}

/// A part of a message template.
#[derive(Debug)]
pub(crate) enum Part {
    Text(String),
    Expr(Formula),
}

/// What is wrong with a message template.
#[derive(Debug)]
enum TemplateError {
    /// An unclosed or a lone brace.
    Brace(&'static str),
    /// The formula of a hole does not compile.
    Formula { src: String, error: SyntaxError },
}

/// `"Mark '{[Tag]}' is wrong"`: text with `{formula}` holes; `{{` and `}}`
/// are literal braces.
fn template(src: &str) -> Result<Vec<Part>, TemplateError> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut it = src.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        match c {
            '{' | '}' if it.peek().is_some_and(|x| x.1 == c) => {
                it.next();
                text.push(c);
            }
            '{' => {
                let end = hole_end(src, i + 1).ok_or(TemplateError::Brace("unclosed \"{\" in the message (write {{ for a literal brace)"))?;
                let hole = &src[i + 1..end];
                let formula = Formula::compile(hole).map_err(|error| TemplateError::Formula { src: hole.to_string(), error })?;
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                parts.push(Part::Expr(formula));
                while it.peek().is_some_and(|x| x.0 <= end) {
                    it.next();
                }
            }
            '}' => return Err(TemplateError::Brace("lone \"}\" in the message (write }} for a literal brace)")),
            c => text.push(c),
        }
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    Ok(parts)
}

/// The end of the hole that starts at byte `start`: the `}` outside quotes and brackets.
fn hole_end(src: &str, start: usize) -> Option<usize> {
    let (mut quote, mut bracket, mut escaped) = (None::<char>, 0usize, false);
    for (offset, c) in src[start..].char_indices() {
        let i = start + offset;
        if std::mem::take(&mut escaped) {
            continue;
        }
        match (quote, c) {
            // `\'` inside text is a quote and `\\` a pair, as the formula reads them
            (Some(q), '\\') if src[i + 1..].starts_with([q, '\\']) => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') if bracket == 0 => quote = Some(c),
            (None, '[') => bracket += 1,
            (None, ']') => bracket = bracket.saturating_sub(1),
            (None, '}') if bracket == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// Whether a message template compiles; else what is wrong, with a caret.
pub(crate) fn check_template(m: &str) -> Result<(), String> {
    match template(m) {
        Ok(_) => Ok(()),
        Err(TemplateError::Brace(message)) => Err(format!("{message} (in the message template)")),
        Err(TemplateError::Formula { src, error }) => Err(format!("in the message template: {}", error.render(&src))),
    }
}

/// Where a rule applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Each element of the given types (and filters).
    Elements,
    /// The model as a whole: the check runs once.
    Model,
}

/// One rule, compiled.
#[derive(Debug)]
pub struct Rule {
    /// Unique id (`R01`, `R02`, ... when not given).
    pub id: String,
    /// Short name (the id when not given).
    pub name: String,
    /// Longer explanation.
    pub description: String,
    /// How serious a failure is.
    pub severity: Severity,
    /// Elements or the whole model.
    pub scope: Scope,
    /// Entity type globs, upper case (`IFCDOOR`, `IFCWALL*`); empty = every object.
    pub types: Vec<String>,
    /// `ifcnext elements -w` filters (`storey=Level 1`).
    pub filters: Vec<Filter>,
    /// The filters as written.
    pub where_src: Vec<String>,
    /// Applicability: the rule checks only elements where this is true.
    pub when: Option<Formula>,
    /// The check: true passes, false fails, null (no value) fails as "missing".
    pub check: Formula,
    /// Message template for failures.
    pub(crate) message: Option<Vec<Part>>,
    /// The template as written.
    pub message_src: Option<String>,
    /// Free labels (`ISO 19650`, `fire`).
    pub tags: Vec<String>,
    /// What is odd about the rule, found when it was read (mistakes in an IDS
    /// specification that do not stop the check); part of its report.
    pub hints: Vec<String>,
}

/// A compiled rule set.
#[derive(Debug, Default)]
pub struct RuleSet {
    /// Name of the set.
    pub name: String,
    /// What it checks.
    pub description: String,
    /// The rules, in order.
    pub rules: Vec<Rule>,
}

/// Keys a rule object may have (others are refused: a typo such as
/// `"chek"` must not silently disable a check).
const RULE_KEYS: &[&str] = &[
    "id", "name", "title", "description", "severity", "level", "enabled", "active", "scope", "types", "type", "entity", "entities", "where", "filter", "filters", "if", "when", "applies_if", "check",
    "formula", "expression", "message", "tags",
];

type Object = serde_json::Map<String, J>;

/// The keys of a rule or a rule set, with the problems found in them.
struct Reader<'a> {
    object: &'a Object,
    /// The rule (`None`: the rule set itself).
    rule: Option<&'a str>,
    problems: &'a mut Vec<Problem>,
}

impl<'a> Reader<'a> {
    fn report(&mut self, key: &str, message: impl Into<String>) {
        self.problems.push(Problem::plain(self.rule, Some(key), message));
    }

    /// The value of a key that has several names, with the name used; `null` is
    /// the same as no key. Two of the names at once are a problem.
    fn one_of(&mut self, names: &[&'static str]) -> Option<(&'static str, &'a J)> {
        let object = self.object;
        let mut given = names.iter().filter_map(|name| object.get(*name).filter(|v| !v.is_null()).map(|v| (*name, v)));
        let first = given.next()?;
        if let Some((second, _)) = given.next() {
            self.report(second, format!("{:?} and {second:?} are the same key: give one", first.0));
        }
        Some(first)
    }

    /// As [`Reader::one_of`], for a key that is text.
    fn text(&mut self, names: &[&'static str]) -> Option<String> {
        let (name, value) = self.one_of(names)?;
        if value.as_str().is_none() {
            self.report(name, format!("{name} is text, not {value}"));
        }
        value.as_str().map(str::to_string)
    }
}

/// The keys of a rule.
impl Reader<'_> {
    fn report_unknown_keys(&mut self) {
        for k in self.object.keys() {
            if RULE_KEYS.contains(&k.as_str()) {
                continue;
            }
            let start = k.get(..3).unwrap_or(k);
            let near = RULE_KEYS.iter().find(|x| x.len() > 2 && (x.starts_with(start) || k.starts_with(&x[..3])));
            self.report(k, format!("unknown key {k:?}{}", near.map(|n| format!(" (did you mean {n:?}?)")).unwrap_or_default()));
        }
    }

    fn severity(&mut self, default: Severity) -> Severity {
        let message = match self.one_of(&["severity", "level"]) {
            None => return default,
            Some((_, J::String(s))) => match Severity::parse(s) {
                Some(severity) => return severity,
                None => format!("severity {s:?}: use \"error\", \"warning\" or \"info\""),
            },
            Some(_) => "severity is text: \"error\", \"warning\" or \"info\"".to_string(),
        };
        self.report("severity", message);
        default
    }

    fn scope(&mut self) -> Scope {
        let Some(scope) = self.text(&["scope"]).map(|s| s.to_ascii_lowercase()) else { return Scope::Elements };
        match scope.as_str() {
            "model" | "file" | "project" => Scope::Model,
            "elements" | "element" | "objects" => Scope::Elements,
            _ => {
                self.report("scope", format!("scope {scope:?}: use \"elements\" or \"model\""));
                Scope::Elements
            }
        }
    }

    /// The types, as written.
    fn types(&mut self) -> Vec<String> {
        let Some((_, types)) = self.one_of(&["types", "type", "entity", "entities"]) else { return Vec::new() };
        str_list(types).unwrap_or_else(|| {
            self.report("types", "types is a type name or a list of them (\"IfcDoor\", [\"IfcWall*\"])");
            Vec::new()
        })
    }

    /// The filters, as written.
    fn filter_texts(&mut self) -> Vec<String> {
        match self.one_of(&["where", "filter", "filters"]) {
            None => Vec::new(),
            // one string is one filter: a value may contain commas
            Some((_, J::String(s))) => vec![s.clone()],
            Some((_, v)) => str_list(v).unwrap_or_else(|| {
                self.report("where", "where is a filter or a list of filters (\"storey=Level 1\")");
                Vec::new()
            }),
        }
    }

    fn filters(&mut self, texts: &[String]) -> Vec<Filter> {
        let mut filters = Vec::new();
        for text in texts {
            match Filter::parse(text) {
                Ok(f) => filters.push(f),
                Err(e) => self.report("where", e.0),
            }
        }
        filters
    }

    /// The formula of `if`.
    fn when(&mut self) -> Option<Formula> {
        const NOT_A_FORMULA: &str = "the condition is a formula (text)";
        match self.one_of(&["if", "when", "applies_if"])? {
            (key, J::String(s)) if s.trim().is_empty() => {
                self.report(key, NOT_A_FORMULA);
                None
            }
            (key, v) => self.condition(key, v, NOT_A_FORMULA).0,
        }
    }

    /// The formula of the check, and the message made from a check written as conditions.
    fn check(&mut self) -> (Option<Formula>, Option<String>) {
        let Some((key, v)) = self.one_of(&["check", "formula", "expression"]) else {
            self.report("check", "missing \"check\": the formula that must be true");
            return (None, None);
        };
        let (formula, message) = self.condition(key, v, "the check is a formula (text)");
        (formula, message.filter(|_| key == "check"))
    }

    /// The formula of a condition: `v` itself, or made from conditions with names
    /// (`{"property": ..., "op": "at least", ...}`), which give a message too.
    fn condition(&mut self, key: &str, v: &J, not_a_formula: &str) -> (Option<Formula>, Option<String>) {
        match v {
            J::String(s) => (self.formula(key, s), None),
            J::Bool(b) => (self.formula(key, if *b { "true" } else { "false" }), None),
            v if is_structured(v) => match crate::table::conditions(v) {
                Ok((formula, message)) => (self.formula(key, &formula), Some(message)),
                Err(e) => {
                    self.report(key, e);
                    // the rule has this key: the checks after it must see it
                    (self.formula(key, "true"), None)
                }
            },
            _ => {
                self.report(key, not_a_formula);
                (None, None)
            }
        }
    }

    fn formula(&mut self, key: &str, src: &str) -> Option<Formula> {
        match Formula::compile(src) {
            Ok(f) => Some(f),
            Err(e) => {
                self.problems.push(Problem::syntax(self.rule.unwrap_or_default(), key, src, &e));
                None
            }
        }
    }

    fn message(&mut self, src: &str) -> Option<Vec<Part>> {
        let mut problem = match template(src) {
            Ok(parts) => return Some(parts),
            Err(TemplateError::Brace(message)) => Problem::plain(self.rule, Some("message"), message),
            Err(TemplateError::Formula { src, error }) => Problem::syntax(self.rule.unwrap_or_default(), "message", &src, &error),
        };
        problem.message.push_str(" (in the message template)");
        self.problems.push(problem);
        None
    }

    fn tags(&mut self) -> Vec<String> {
        str_list(self.object.get("tags").unwrap_or(&J::Null)).unwrap_or_else(|| {
            self.report("tags", "tags is text or a list of texts (\"fire\", [\"fire\", \"doors\"])");
            Vec::new()
        })
    }

    fn is_enabled(&mut self) -> bool {
        let Some((_, enabled)) = self.one_of(&["enabled", "active"]) else { return true };
        enabled.as_bool().unwrap_or_else(|| {
            self.report("enabled", "enabled is true or false");
            true
        })
    }
}

/// Whether `v` is a condition with names, or a list of them.
fn is_structured(v: &J) -> bool {
    match v {
        J::Object(_) => true,
        J::Array(a) => !a.is_empty() && a.iter().all(J::is_object),
        _ => false,
    }
}

fn str_list(v: &J) -> Option<Vec<String>> {
    match v {
        J::String(s) => Some(s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()),
        J::Array(a) => a.iter().map(|x| x.as_str().map(|s| s.trim().to_string())).collect(),
        J::Null => Some(Vec::new()),
        _ => None,
    }
}

/// `IfcDoor, IfcWindow: formula` → types and formula.
fn shorthand(s: &str) -> (Vec<String>, &str) {
    if let Some((head, rest)) = s.split_once(':') {
        let types: Vec<&str> = head.split(',').map(str::trim).collect();
        let ok = !types.is_empty()
            && types.iter().all(|t| t.len() > 3 && t.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("ifc")) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'*' || b == b'?' || b == b'_'));
        if ok {
            return (types.into_iter().map(str::to_string).collect(), rest.trim());
        }
    }
    (Vec::new(), s)
}

/// The keys of a rule, also of one written as a formula string.
fn rule_object(v: &J) -> Option<Object> {
    match v {
        J::String(s) => {
            let (types, formula) = shorthand(s);
            let mut object = Object::new();
            object.insert("types".into(), J::from(types));
            object.insert("check".into(), J::from(formula));
            Some(object)
        }
        J::Object(object) => Some(object.clone()),
        _ => None,
    }
}

/// The name of a rule that has none: the rule as written, shortened.
fn name_from_check(types: &[String], check: &str) -> String {
    let rule = if types.is_empty() { check.to_string() } else { format!("{}: {check}", types.join(", ")) };
    let rule = rule.split_whitespace().collect::<Vec<_>>().join(" ");
    if rule.chars().count() > 80 { format!("{}...", rule.chars().take(77).collect::<String>()) } else { rule }
}

impl Rule {
    /// Rule number `index` of a set; `None` when it is disabled or has a problem.
    fn from_json(v: &J, index: usize, default_severity: Severity, problems: &mut Vec<Problem>, ids: &mut FxSet<String>) -> Option<Rule> {
        let auto_id = format!("R{:02}", index + 1);
        let Some(object) = rule_object(v) else {
            problems.push(Problem::plain(Some(&auto_id), None, "a rule is an object ({\"check\": \"...\"}) or a formula string"));
            return None;
        };
        let id = match object.get("id") {
            None | Some(J::Null) => auto_id,
            Some(J::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
            Some(J::Number(n)) => n.to_string(),
            Some(_) => {
                problems.push(Problem::plain(Some(&auto_id), Some("id"), "id must be non-empty text"));
                auto_id
            }
        };
        if !ids.insert(id.clone()) {
            problems.push(Problem::plain(Some(&id), Some("id"), "two rules have this id"));
        }
        let before = problems.len();
        let mut reader = Reader { object: &object, rule: Some(&id), problems };
        reader.report_unknown_keys();
        let name = reader.text(&["name", "title"]);
        let description = reader.text(&["description"]).unwrap_or_default();
        let severity = reader.severity(default_severity);
        let scope = reader.scope();
        let types = reader.types();
        let where_src = reader.filter_texts();
        let filters = reader.filters(&where_src);
        let when = reader.when();
        let (check, check_message) = reader.check();
        let message_src = reader.text(&["message"]).or(check_message);
        let message = message_src.as_deref().and_then(|src| reader.message(src));
        let tags = reader.tags();
        let is_enabled = reader.is_enabled();
        if scope == Scope::Model {
            if !types.is_empty() || !filters.is_empty() || when.is_some() {
                reader.report("scope", "a model rule has no types, where or if: it runs once on the model");
            }
            if check.as_ref().is_some_and(Formula::has_aggregates) {
                reader.report("check", "count_of(), is_unique(), sum_of(), ... work over a rule's elements; in a model rule use count(elements('IfcDoor'), ...)");
            }
        }
        if problems.len() > before || !is_enabled {
            return None;
        }
        let check = check?;
        let name = name.unwrap_or_else(|| name_from_check(&types, &check.src));
        let types = types.iter().map(|t| t.to_ascii_uppercase()).collect();
        Some(Rule { id, name, description, severity, scope, types, filters, where_src, when, check, message, message_src, tags, hints: Vec::new() })
    }
}

impl Rule {
    /// Its formulas: `if`, the check, those in the message.
    pub(crate) fn formulas(&self) -> impl Iterator<Item = &Formula> {
        self.when.iter().chain([&self.check]).chain(self.message_formulas())
    }

    /// The formulas in the holes of the message.
    pub(crate) fn message_formulas(&self) -> impl Iterator<Item = &Formula> {
        self.message.iter().flatten().filter_map(|part| match part {
            Part::Expr(f) => Some(f),
            Part::Text(_) => None,
        })
    }

    /// Most memory of the fixed patterns of its formulas.
    fn pattern_size(&self) -> usize {
        self.formulas().map(|f| f.pattern_size).sum()
    }
}

/// Text from the bytes of a file, whatever Excel or an editor saved it as.
fn decode(b: &[u8]) -> String {
    let utf16 = |b: &[u8], le: bool| {
        let units: Vec<u16> = b.chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, true);
    }
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, false);
    }
    if let Ok(s) = std::str::from_utf8(b) {
        // UTF-16 without a mark: every other byte is zero
        let zeros = b.iter().skip(1).step_by(2).filter(|x| **x == 0).count();
        if b.len() >= 4 && zeros * 2 >= b.len() / 2 {
            return utf16(b, true);
        }
        return s.to_string();
    }
    // Windows-1252: Latin-1 with printable characters in 0x80..0x9F
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    b.iter().map(|&c| if (0x80..0xA0).contains(&c) { HIGH[usize::from(c - 0x80)] } else { char::from(c) }).collect()
}

/// Most rules in one set.
pub const MAX_RULES: usize = 10_000;

/// A rule set as JSON, before its rules are read.
struct SetJson<'a> {
    name: String,
    description: String,
    /// The severity of the rules that give none.
    severity: Severity,
    rules: &'a [J],
}

impl<'a> SetJson<'a> {
    /// An object with `rules`, a list of rules, or one rule.
    fn read(v: &'a J) -> Result<SetJson<'a>, RuleError> {
        let rules = match v {
            J::Object(o) if o.contains_key("rules") => return SetJson::from_object(o),
            J::Array(a) => a.as_slice(),
            J::Object(_) | J::String(_) => std::slice::from_ref(v),
            _ => return Err(RuleError::one(Problem::plain(None, None, "a rule set is an object with \"rules\", a list of rules, or one rule"))),
        };
        Ok(SetJson { name: String::new(), description: String::new(), severity: Severity::Error, rules })
    }

    fn from_object(object: &'a Object) -> Result<SetJson<'a>, RuleError> {
        let error = |key: &str, message: String| RuleError::one(Problem::plain(None, Some(key), message));
        if let Some(version) = object.get("schema_version").filter(|v| v.as_u64() != Some(1)) {
            return Err(error("schema_version", format!("schema_version {version} is not supported (this version reads 1)")));
        }
        for k in object.keys() {
            if !["schema_version", "name", "description", "severity", "rules", "version", "author", "tags"].contains(&k.as_str()) {
                return Err(error(k, format!("unknown key {k:?} in the rule set")));
            }
        }
        let mut problems = Vec::new();
        let mut reader = Reader { object, rule: None, problems: &mut problems };
        let name = reader.text(&["name"]).unwrap_or_default();
        let description = reader.text(&["description"]).unwrap_or_default();
        let severity = reader.text(&["severity"]);
        if !problems.is_empty() {
            return Err(RuleError { problems });
        }
        let severity = match severity {
            None => Severity::Error,
            Some(s) => Severity::parse(&s).ok_or_else(|| error("severity", format!("severity {s:?}: use \"error\", \"warning\" or \"info\"")))?,
        };
        let Some(J::Array(rules)) = object.get("rules") else { return Err(error("rules", "\"rules\" is a list".into())) };
        Ok(SetJson { name, description, severity, rules })
    }
}

impl RuleSet {
    /// Parse and compile a rule set: an object with `rules`, a list of
    /// rules, or one rule. Disabled rules (`"enabled": false`) are dropped.
    /// Every problem is reported at once.
    pub fn from_json(v: &J) -> Result<RuleSet, RuleError> {
        let set = SetJson::read(v)?;
        if set.rules.len() > MAX_RULES {
            return Err(RuleError::one(Problem::plain(None, Some("rules"), format!("more than {MAX_RULES} rules"))));
        }
        let mut problems = Vec::new();
        let mut rules = Vec::new();
        let mut ids = FxSet::default();
        let mut pattern_size = 0;
        for (i, rule) in set.rules.iter().enumerate() {
            let Some(rule) = Rule::from_json(rule, i, set.severity, &mut problems, &mut ids) else { continue };
            pattern_size += rule.pattern_size();
            if pattern_size > MAX_PATTERNS {
                problems.push(Problem::plain(Some(&rule.id), None, "the regular expressions of the rules are too large together: split the rule set"));
                break;
            }
            rules.push(rule);
        }
        if !problems.is_empty() {
            return Err(RuleError { problems });
        }
        Ok(RuleSet { name: set.name, description: set.description, rules })
    }

    /// Parse JSON text (see [`RuleSet::from_json`]) or an IDS file (XML, see
    /// [`crate::ids`]), a check table (CSV or TSV, see [`crate::table`]); other
    /// text is read as one formula, or one formula per line.
    pub fn parse(text: &str) -> Result<RuleSet, RuleError> {
        let t = text.trim_start_matches('\u{feff}').trim();
        if crate::ids::is_ids(t) {
            return crate::ids::from_ids(t);
        }
        if let Some(d) = crate::table::delimiter(t) {
            return RuleSet::from_json(&crate::table::from_table(t, d)?);
        }
        if t.starts_with('{') || t.starts_with('[') || t.starts_with('"') {
            match serde_json::from_str::<J>(t) {
                Ok(v) => return RuleSet::from_json(&v),
                Err(e) if t.starts_with('{') => return Err(RuleError::one(Problem::plain(None, None, format!("rule set is not valid JSON: {e}")))),
                // `[Mark] == 'x'` is a formula, not a JSON list
                Err(_) => {}
            }
        }
        let lines: Vec<J> = t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("//")).map(J::from).collect();
        RuleSet::from_json(&J::Array(lines))
    }

    /// Parse a rule file as read from disk: an Excel workbook (`.xlsx`, its
    /// rule tables), or text (see [`RuleSet::parse`]) in UTF-8 (with or
    /// without a byte order mark), UTF-16 (Excel's "Unicode text") or
    /// Windows-1252 (Excel's plain "CSV" on a Western Windows).
    pub fn parse_bytes(b: &[u8]) -> Result<RuleSet, RuleError> {
        if crate::xlsx::is_zip(b) {
            return RuleSet::from_json(&crate::table::from_workbook(b)?);
        }
        if b.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
            return Err(RuleError::one(Problem::plain(None, None, "an old Excel file (.xls): save it as an Excel workbook (.xlsx) or as \"CSV UTF-8\"")));
        }
        const KINDS: &str = "rule files are JSON, IDS (.ids), a check table (CSV, TSV, Excel .xlsx) or one formula per line";
        let t = decode(b);
        if t.trim().is_empty() {
            return Err(RuleError::one(Problem::plain(None, None, format!("the file is empty: {KINDS}"))));
        }
        let odd = t.chars().filter(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n')).count();
        if odd > 0 && (t.contains('\0') || odd * 100 > t.chars().count()) {
            return Err(RuleError::one(Problem::plain(None, None, format!("not a text file: {KINDS}"))));
        }
        let set = RuleSet::parse(&t)?;
        if set.rules.is_empty() {
            return Err(RuleError::one(Problem::plain(None, None, format!("the file has no rule: {KINDS}"))));
        }
        Ok(set)
    }

    /// One rule from a formula: `"IfcDoor: [Tag] =~ '^D'"` or `"[Tag] != ''"`.
    pub fn formula(text: &str) -> Result<RuleSet, RuleError> {
        RuleSet::from_json(&J::from(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn problems(v: J) -> Vec<String> {
        RuleSet::from_json(&v).expect_err("should fail").problems.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn full_rule() {
        let s = RuleSet::from_json(&json!({
            "schema_version": 1, "name": "Doors", "severity": "warning",
            "rules": [{"id": "D1", "name": "Mark", "types": ["IfcDoor", "ifcwindow*"], "where": "storey=Level 1, east",
                       "if": "[Pset_DoorCommon.IsExternal]", "check": "[Tag] =~ '^D'", "message": "Mark {[Tag]} {{ok}}", "tags": "fire, iso"},
                      {"check": "true", "severity": "info"}]
        }))
        .unwrap();
        assert_eq!(s.name, "Doors");
        let r = &s.rules[0];
        assert_eq!((r.id.as_str(), r.name.as_str(), r.severity), ("D1", "Mark", Severity::Warning));
        assert_eq!(r.types, ["IFCDOOR", "IFCWINDOW*"]);
        assert_eq!(r.where_src, ["storey=Level 1, east"], "one string is one filter");
        assert_eq!(r.tags, ["fire", "iso"]);
        assert!(r.when.is_some());
        assert!(matches!(r.message.as_deref(), Some([Part::Text(a), Part::Expr(_), Part::Text(b)]) if a == "Mark " && b == " {ok}"));
        assert_eq!((s.rules[1].id.as_str(), s.rules[1].severity), ("R02", Severity::Info));
    }

    #[test]
    fn shorthand_rules() {
        let s = RuleSet::parse("IfcDoor, IfcWindow: [Tag] != ''\n# comment\n\n[Name] =~ 'a:b'").unwrap();
        assert_eq!(s.rules.len(), 2);
        assert_eq!(s.rules[0].types, ["IFCDOOR", "IFCWINDOW"]);
        assert!(s.rules[1].types.is_empty(), "'[Name] =~ 'a' is not a type list");
        let s = RuleSet::formula("[Mark] =~ '^(a|b):'").unwrap();
        assert!(s.rules[0].types.is_empty());
        let s = RuleSet::parse("[\"IfcSlab: [Name] != ''\", {\"check\": \"true\"}]").unwrap();
        assert_eq!(s.rules[0].types, ["IFCSLAB"]);
        let s = RuleSet::parse("[Name] in ('a', 'b')").unwrap();
        assert_eq!(s.rules.len(), 1, "not JSON: a formula");
    }

    #[test]
    fn every_problem_is_reported_with_its_place() {
        let p = problems(json!([
            {"id": "A", "check": "lenght([Tag]) > 2"},
            {"id": "B", "chek": "true"},
            {"id": "C", "check": "true", "severity": "fatal"},
            {"id": "D", "check": "true", "where": "nonsense"},
            {"id": "E", "check": "true", "message": "bad {[Tag}"},
            {"id": "F", "check": "true", "message": "x }"},
            {"id": "G", "check": "count_of([Tag]) == 1", "scope": "model"},
            {"id": "A", "check": "true"},
            {"id": "H", "check": 3},
        ]));
        let all = p.join("\n");
        assert!(all.contains("rule A, check: 1:1: unknown function \"lenght\" (did you mean \"length\"?)\n  lenght([Tag]) > 2\n  ^^^^^^"), "{all}");
        assert!(all.contains("rule B, chek: unknown key \"chek\" (did you mean \"check\"?)"), "{all}");
        assert!(all.contains("rule B, check: missing \"check\""), "{all}");
        assert!(all.contains("rule C, severity: severity \"fatal\""), "{all}");
        assert!(all.contains("rule D, where: filter \"nonsense\""), "{all}");
        assert!(all.contains("rule E, message:") && all.contains("in the message template"), "{all}");
        assert!(all.contains("rule F, message: lone \"}\""), "{all}");
        assert!(all.contains("rule G, check: count_of()"), "{all}");
        assert!(all.contains("rule A, id: two rules have this id"), "{all}");
        assert!(all.contains("rule H, check: the check is a formula"), "{all}");
    }

    #[test]
    fn set_level_errors() {
        assert!(RuleSet::from_json(&json!({"schema_version": 2, "rules": []})).unwrap_err().to_string().contains("schema_version 2"));
        assert!(RuleSet::from_json(&json!({"rules": {}})).unwrap_err().to_string().contains("is a list"));
        assert!(RuleSet::from_json(&json!({"rules": [], "rulez": 1})).unwrap_err().to_string().contains("unknown key \"rulez\""));
        assert!(RuleSet::from_json(&json!(3)).is_err());
        assert!(RuleSet::parse("{not json").unwrap_err().to_string().contains("not valid JSON"));
        assert!(RuleSet::parse("").unwrap().rules.is_empty());
        let e = RuleSet::parse("[A] ==").unwrap_err();
        assert_eq!(e.problems[0].line, Some(1));
        assert!(e.to_json()["problems"][0]["column"].is_number());
    }

    #[test]
    fn disabled_rules_are_dropped_and_model_rules_checked() {
        let s = RuleSet::from_json(&json!([{"check": "true", "enabled": false}, {"check": "schema() == 'IFC4'", "scope": "model"}])).unwrap();
        assert_eq!(s.rules.len(), 1);
        assert_eq!(s.rules[0].scope, Scope::Model);
        assert_eq!(s.rules[0].id, "R02");
        assert!(problems(json!([{"check": "true", "scope": "model", "types": "IfcWall"}]))[0].contains("a model rule has no types"));
    }

    #[test]
    fn templates() {
        assert!(template("a {[X] & '}' } b").is_ok(), "a brace inside quotes does not end the hole");
        assert!(template("{[a}b]}").is_ok(), "nor inside a field name");
        assert!(matches!(template("{{}}").unwrap().as_slice(), [Part::Text(t)] if t == "{}"));
        assert!(template("{").is_err());
        assert!(template("ü{[X]}ö").is_ok());
        assert!(template(r"{'a\\' & '}'}").is_ok(), "a backslash pair before the closing quote");
        assert!(template(r"{'it\'s' & 'x'}").is_ok());
    }
}
