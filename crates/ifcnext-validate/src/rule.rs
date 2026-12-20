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

/// `"Mark '{[Tag]}' is wrong"`: text with `{formula}` holes; `{{` and `}}`
/// are literal braces.
fn template(src: &str) -> Result<Vec<Part>, (String, Option<SyntaxError>, String)> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut it = src.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        match c {
            '{' if it.peek().map(|x| x.1) == Some('{') => {
                it.next();
                text.push('{');
            }
            '}' if it.peek().map(|x| x.1) == Some('}') => {
                it.next();
                text.push('}');
            }
            '{' => {
                // the hole ends at the `}` outside quotes and brackets
                let (mut quote, mut bracket, mut end, mut escaped) = (None::<char>, 0usize, None, false);
                for (j, d) in src[i + 1..].char_indices() {
                    if std::mem::take(&mut escaped) {
                        continue;
                    }
                    match (quote, d) {
                        // `\'` inside text is a quote and `\\` a pair, as the formula reads them
                        (Some(q), '\\') if src[i + 1 + j + 1..].starts_with([q, '\\']) => escaped = true,
                        (Some(q), d) if d == q => quote = None,
                        (Some(_), _) => {}
                        (None, '\'' | '"') if bracket == 0 => quote = Some(d),
                        (None, '[') => bracket += 1,
                        (None, ']') => bracket = bracket.saturating_sub(1),
                        (None, '}') if bracket == 0 => {
                            end = Some(i + 1 + j);
                            break;
                        }
                        _ => {}
                    }
                }
                let Some(end) = end else { return Err(("unclosed \"{\" in the message (write {{ for a literal brace)".into(), None, String::new())) };
                let inner = &src[i + 1..end];
                let f = Formula::compile(inner).map_err(|e| (e.message.clone(), Some(e), inner.to_string()))?;
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                parts.push(Part::Expr(f));
                while it.peek().is_some_and(|x| x.0 <= end) {
                    it.next();
                }
            }
            '}' => return Err(("lone \"}\" in the message (write }} for a literal brace)".into(), None, String::new())),
            c => text.push(c),
        }
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    Ok(parts)
}

/// Whether a message template compiles; else what is wrong, with a caret.
pub(crate) fn check_template(m: &str) -> Result<(), String> {
    template(m).map(|_| ()).map_err(|(msg, e, inner)| match e {
        Some(e) => format!("in the message template: {}", e.render(&inner)),
        None => format!("{msg} (in the message template)"),
    })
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

/// The value of a key that has several names, with the name used; `null` is
/// the same as no key. Two of the names at once are a problem.
fn one_of<'a>(obj: &'a Object, names: &[&'static str], rule: Option<&str>, problems: &mut Vec<Problem>) -> Option<(&'static str, &'a J)> {
    let mut given = names.iter().filter_map(|name| obj.get(*name).filter(|v| !v.is_null()).map(|v| (*name, v)));
    let first = given.next()?;
    if let Some((second, _)) = given.next() {
        problems.push(Problem::plain(rule, Some(second), format!("{:?} and {second:?} are the same key: give one", first.0)));
    }
    Some(first)
}

/// As [`one_of`], for a key that is text.
fn text_of(obj: &Object, names: &[&'static str], rule: Option<&str>, problems: &mut Vec<Problem>) -> Option<String> {
    let (name, value) = one_of(obj, names, rule, problems)?;
    if value.as_str().is_none() {
        problems.push(Problem::plain(rule, Some(name), format!("{name} is text, not {value}")));
    }
    value.as_str().map(str::to_string)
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

impl Rule {
    fn from_json(v: &J, index: usize, defaults: Severity, problems: &mut Vec<Problem>, ids: &mut FxSet<String>) -> Option<Rule> {
        let auto_id = format!("R{:02}", index + 1);
        let obj = match v {
            J::String(s) => {
                let (types, f) = shorthand(s);
                let mut o = serde_json::Map::new();
                o.insert("types".into(), J::from(types));
                o.insert("check".into(), J::from(f));
                o
            }
            J::Object(o) => o.clone(),
            _ => {
                problems.push(Problem::plain(Some(&auto_id), None, "a rule is an object ({\"check\": \"...\"}) or a formula string"));
                return None;
            }
        };
        let id = match obj.get("id") {
            None | Some(J::Null) => auto_id,
            Some(J::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
            Some(J::Number(n)) => n.to_string(),
            Some(_) => {
                problems.push(Problem::plain(Some(&auto_id), Some("id"), "id must be non-empty text"));
                auto_id
            }
        };
        let rid = id.as_str();
        if !ids.insert(id.clone()) {
            problems.push(Problem::plain(Some(rid), Some("id"), "two rules have this id"));
        }
        let before = problems.len();
        for k in obj.keys() {
            if !RULE_KEYS.contains(&k.as_str()) {
                let start = k.get(..3).unwrap_or(k);
                let near = RULE_KEYS.iter().find(|x| x.len() > 2 && (x.starts_with(start) || k.starts_with(&x[..3])));
                problems.push(Problem::plain(Some(rid), Some(k), format!("unknown key {k:?}{}", near.map(|n| format!(" (did you mean {n:?}?)")).unwrap_or_default())));
            }
        }
        let name = text_of(&obj, &["name", "title"], Some(rid), problems);
        let description = text_of(&obj, &["description"], Some(rid), problems).unwrap_or_default();
        let severity = match one_of(&obj, &["severity", "level"], Some(rid), problems) {
            None => defaults,
            Some((_, J::String(s))) => Severity::parse(s).unwrap_or_else(|| {
                problems.push(Problem::plain(Some(rid), Some("severity"), format!("severity {s:?}: use \"error\", \"warning\" or \"info\"")));
                defaults
            }),
            Some(_) => {
                problems.push(Problem::plain(Some(rid), Some("severity"), "severity is text: \"error\", \"warning\" or \"info\""));
                defaults
            }
        };
        let scope = match text_of(&obj, &["scope"], Some(rid), problems).map(|s| s.to_ascii_lowercase()) {
            None => Scope::Elements,
            Some(s) if s == "model" || s == "file" || s == "project" => Scope::Model,
            Some(s) if s == "elements" || s == "element" || s == "objects" => Scope::Elements,
            Some(s) => {
                problems.push(Problem::plain(Some(rid), Some("scope"), format!("scope {s:?}: use \"elements\" or \"model\"")));
                Scope::Elements
            }
        };
        let types_v = one_of(&obj, &["types", "type", "entity", "entities"], Some(rid), problems).map_or(&J::Null, |(_, v)| v);
        let types = str_list(types_v).unwrap_or_else(|| {
            problems.push(Problem::plain(Some(rid), Some("types"), "types is a type name or a list of them (\"IfcDoor\", [\"IfcWall*\"])"));
            Vec::new()
        });
        let types_shown = types.join(", ");
        let types: Vec<String> = types.iter().map(|t| t.to_ascii_uppercase()).collect();
        let where_v = one_of(&obj, &["where", "filter", "filters"], Some(rid), problems).map_or(&J::Null, |(_, v)| v);
        // one string is one filter: a value may contain commas
        let where_src: Vec<String> = match where_v {
            J::String(s) => vec![s.clone()],
            v => str_list(v).unwrap_or_else(|| {
                problems.push(Problem::plain(Some(rid), Some("where"), "where is a filter or a list of filters (\"storey=Level 1\")"));
                Vec::new()
            }),
        };
        let mut filters = Vec::new();
        for w in &where_src {
            match Filter::parse(w) {
                Ok(f) => filters.push(f),
                Err(e) => problems.push(Problem::plain(Some(rid), Some("where"), e.0)),
            }
        }
        let formula = |key: &str, src: &str, problems: &mut Vec<Problem>| match Formula::compile(src) {
            Ok(f) => Some(f),
            Err(e) => {
                problems.push(Problem::syntax(rid, key, src, &e));
                None
            }
        };
        // conditions with names (`{"property": ..., "op": "at least", ...}`) become formulas
        let mut auto_message = None;
        let mut built = |key: &str, v: &J, problems: &mut Vec<Problem>| -> Option<J> {
            match crate::table::conditions(v) {
                Ok((f, m)) => {
                    if key == "check" {
                        auto_message = Some(m);
                    }
                    Some(J::from(f))
                }
                Err(e) => {
                    problems.push(Problem::plain(Some(rid), Some(key), e));
                    None
                }
            }
        };
        let structured = |v: &J| matches!(v, J::Object(_)) || matches!(v, J::Array(a) if a.iter().all(J::is_object) && !a.is_empty());
        let when_src = one_of(&obj, &["if", "when", "applies_if"], Some(rid), problems);
        let when_built = match when_src {
            Some((k, v)) if structured(v) => Some((k, built(k, v, problems).unwrap_or(J::Bool(true)))),
            _ => None,
        };
        let when_src = when_built.as_ref().map(|(k, v)| (*k, v)).or(when_src);
        let when = match when_src {
            None => None,
            Some((k, J::String(s))) if !s.trim().is_empty() => formula(k, s, problems),
            Some((k, J::Bool(b))) => formula(k, if *b { "true" } else { "false" }, problems),
            Some((k, _)) => {
                problems.push(Problem::plain(Some(rid), Some(k), "the condition is a formula (text)"));
                None
            }
        };
        let check_src = one_of(&obj, &["check", "formula", "expression"], Some(rid), problems);
        let check_built = match check_src {
            Some((k, v)) if structured(v) => Some((k, built(k, v, problems).unwrap_or(J::Bool(true)))),
            _ => None,
        };
        let check_src = check_built.as_ref().map(|(k, v)| (*k, v)).or(check_src);
        let check = match check_src {
            Some((k, J::String(s))) => formula(k, s, problems),
            Some((k, J::Bool(b))) => formula(k, if *b { "true" } else { "false" }, problems),
            Some((k, _)) => {
                problems.push(Problem::plain(Some(rid), Some(k), "the check is a formula (text)"));
                None
            }
            None => {
                problems.push(Problem::plain(Some(rid), Some("check"), "missing \"check\": the formula that must be true"));
                None
            }
        };
        let message_src = text_of(&obj, &["message"], Some(rid), problems).or(auto_message);
        let message = match &message_src {
            None => None,
            Some(m) => match template(m) {
                Ok(p) => Some(p),
                Err((msg, e, inner)) => {
                    let mut p = match e {
                        Some(e) => Problem::syntax(rid, "message", &inner, &e),
                        None => Problem::plain(Some(rid), Some("message"), msg.clone()),
                    };
                    p.message = format!("{} (in the message template)", p.message);
                    problems.push(p);
                    None
                }
            },
        };
        let tags = str_list(obj.get("tags").unwrap_or(&J::Null)).unwrap_or_else(|| {
            problems.push(Problem::plain(Some(rid), Some("tags"), "tags is text or a list of texts (\"fire\", [\"fire\", \"doors\"])"));
            Vec::new()
        });
        let enabled = one_of(&obj, &["enabled", "active"], Some(rid), problems).map(|(_, v)| v.as_bool());
        if let Some(None) = enabled {
            problems.push(Problem::plain(Some(rid), Some("enabled"), "enabled is true or false"));
        }
        if scope == Scope::Model && (!types.is_empty() || !filters.is_empty() || when.is_some()) {
            problems.push(Problem::plain(Some(rid), Some("scope"), "a model rule has no types, where or if: it runs once on the model"));
        }
        if let (Some(c), Scope::Model) = (&check, scope) {
            if c.has_aggregates() {
                problems.push(Problem::plain(Some(rid), Some("check"), "count_of(), is_unique(), sum_of(), ... work over a rule's elements; in a model rule use count(elements('IfcDoor'), ...)"));
            }
        }
        if problems.len() > before || enabled == Some(Some(false)) {
            return None;
        }
        let check = check?;
        // no name: the rule as written, shortened
        let name = name.unwrap_or_else(|| {
            let s = if types_shown.is_empty() { check.src.clone() } else { format!("{types_shown}: {}", check.src) };
            let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
            if s.chars().count() > 80 { format!("{}...", s.chars().take(77).collect::<String>()) } else { s }
        });
        Some(Rule { id, name, description, severity, scope, types, filters, where_src, when, check, message, message_src, tags })
    }
}

impl Rule {
    /// Most memory of the fixed patterns of its formulas.
    fn pattern_size(&self) -> usize {
        let message = self.message.iter().flatten().filter_map(|part| match part {
            Part::Expr(f) => Some(f),
            Part::Text(_) => None,
        });
        self.when.iter().chain([&self.check]).chain(message).map(|f| f.pattern_size).sum()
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

impl RuleSet {
    /// Parse and compile a rule set: an object with `rules`, a list of
    /// rules, or one rule. Disabled rules (`"enabled": false`) are dropped.
    /// Every problem is reported at once.
    pub fn from_json(v: &J) -> Result<RuleSet, RuleError> {
        let (name, description, defaults, rules) = match v {
            J::Object(o) if o.contains_key("rules") => {
                if let Some(ver) = o.get("schema_version") {
                    if ver.as_u64() != Some(1) {
                        return Err(RuleError::one(Problem::plain(None, Some("schema_version"), format!("schema_version {ver} is not supported (this version reads 1)"))));
                    }
                }
                for k in o.keys() {
                    if !["schema_version", "name", "description", "severity", "rules", "version", "author", "tags"].contains(&k.as_str()) {
                        return Err(RuleError::one(Problem::plain(None, Some(k), format!("unknown key {k:?} in the rule set"))));
                    }
                }
                let mut problems = Vec::new();
                let name = text_of(o, &["name"], None, &mut problems).unwrap_or_default();
                let description = text_of(o, &["description"], None, &mut problems).unwrap_or_default();
                let severity = text_of(o, &["severity"], None, &mut problems);
                if !problems.is_empty() {
                    return Err(RuleError { problems });
                }
                let sev = match severity {
                    None => Severity::Error,
                    Some(s) => Severity::parse(&s).ok_or_else(|| RuleError::one(Problem::plain(None, Some("severity"), format!("severity {s:?}: use \"error\", \"warning\" or \"info\""))))?,
                };
                let rules = match o.get("rules") {
                    Some(J::Array(a)) => a.clone(),
                    _ => return Err(RuleError::one(Problem::plain(None, Some("rules"), "\"rules\" is a list"))),
                };
                (name, description, sev, rules)
            }
            J::Array(a) => (String::new(), String::new(), Severity::Error, a.clone()),
            J::Object(_) | J::String(_) => (String::new(), String::new(), Severity::Error, vec![v.clone()]),
            _ => return Err(RuleError::one(Problem::plain(None, None, "a rule set is an object with \"rules\", a list of rules, or one rule"))),
        };
        if rules.len() > MAX_RULES {
            return Err(RuleError::one(Problem::plain(None, Some("rules"), format!("more than {MAX_RULES} rules"))));
        }
        let mut problems = Vec::new();
        let mut out = Vec::new();
        let mut ids = FxSet::default();
        let mut pattern_size = 0;
        for (i, r) in rules.iter().enumerate() {
            if let Some(r) = Rule::from_json(r, i, defaults, &mut problems, &mut ids) {
                pattern_size += r.pattern_size();
                if pattern_size > MAX_PATTERNS {
                    problems.push(Problem::plain(Some(&r.id), None, "the regular expressions of the rules are too large together: split the rule set"));
                    break;
                }
                out.push(r);
            }
        }
        if !problems.is_empty() {
            return Err(RuleError { problems });
        }
        Ok(RuleSet { name, description, rules: out })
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
