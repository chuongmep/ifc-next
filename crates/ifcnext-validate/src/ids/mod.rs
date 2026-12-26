//! IDS import: a buildingSMART Information Delivery Specification (IDS 1.0
//! XML) as a rule set.
//!
//! Each `<specification>` becomes one rule: its applicability gives the
//! rule's types (the entity facet) and its `if`, its requirements the
//! `check`. Every facet is a call of the formula function `ids_facet()`,
//! checked natively with the semantics of the IDS documentation and of
//! buildingSMART's test cases (see [`check`]). A specification that must
//! apply to some element (`minOccurs="1"`, the IDS default) or to none
//! (`maxOccurs="0"`) also gets a model rule that counts its elements.
//!
//! A value is a `simpleValue` or an `xs:restriction` (enumeration, pattern,
//! bounds, lengths). A requirement is `required` (the value is there and
//! matches), `optional` (if it is there, it matches) or `prohibited` (it is
//! not there, or with a value: it does not match). A mistake in the IDS
//! (an entity name that is no IFC class, a pattern that is no regular
//! expression, an unknown facet, an empty name, an attribute the class does
//! not have, a value of the wrong type) is a problem of the import, reported
//! with the specification, never silently dropped. What is odd but does not
//! stop the check (a property its standard set does not have, an unknown
//! `ifcVersion`) becomes a note of the rule (`notes`).

pub mod check;
mod notes;
mod pattern;
mod temporal;
mod valid;
pub mod value;

use ifcnext_write::schema::tables;
use crate::rule::{Problem, RuleError, RuleSet};
use check::{Card, Check, EntitySpec, Facet};
use roxmltree::{Document, Node};
use serde_json::{json, Map, Value as J};
use value::{Restriction, Val};

/// Whether `text` looks like an IDS document (XML whose root is `ids`).
pub fn is_ids(text: &str) -> bool {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    t.starts_with('<')
}

/// The rule set of an IDS document.
pub fn from_ids(text: &str) -> Result<RuleSet, RuleError> {
    let (json, notes) = read(text)?;
    let mut set = RuleSet::from_json(&json)?;
    // one list for each rule, in the same order
    for (rule, notes) in set.rules.iter_mut().zip(notes) {
        rule.hints = notes;
    }
    Ok(set)
}

/// The rule set of an IDS document as JSON (what `RuleSet::from_json`
/// reads), to see or keep the rules an IDS turns into.
pub fn to_json(text: &str) -> Result<J, RuleError> {
    read(text).map(|(json, _)| json)
}

/// The rule set as JSON, and the notes on each of its rules.
fn read(text: &str) -> Result<(J, Vec<Vec<String>>), RuleError> {
    let doc = Document::parse(text.trim_start_matches('\u{feff}')).map_err(|e| one(None, format!("not an IDS file: {e}")))?;
    let root = doc.root_element();
    if root.tag_name().name() != "ids" {
        return Err(one(None, format!("not an IDS file: the root element is <{}>, not <ids>", root.tag_name().name())));
    }
    let title = child(root, "info").and_then(|i| child(i, "title")).and_then(|t| t.text()).map(|t| t.trim().to_string()).unwrap_or_else(|| "IDS".into());
    let mut rules = Vec::new();
    let mut notes = Vec::new();
    let mut problems = Vec::new();
    let specs: Vec<Node> = child(root, "specifications").map(|s| elements(s, "specification").collect()).unwrap_or_default();
    if specs.is_empty() {
        return Err(one(None, "the IDS has no <specification>".into()));
    }
    for (i, spec) in specs.iter().enumerate() {
        let id = spec.attribute("identifier").map(str::to_string).unwrap_or_else(|| format!("S{:02}", i + 1));
        match specification(*spec, &id) {
            Ok((mut of_spec, said)) => {
                notes.push(said);
                rules.append(&mut of_spec);
                // the model rule of its cardinality has none
                notes.resize(rules.len(), Vec::new());
            }
            Err(msg) => problems.push(Problem::plain(Some(&id), None, msg)),
        }
    }
    if !problems.is_empty() {
        return Err(RuleError { problems });
    }
    Ok((json!({"schema_version": 1, "name": title, "rules": rules}), notes))
}

fn one(rule: Option<&str>, msg: String) -> RuleError {
    RuleError { problems: vec![Problem::plain(rule, None, msg)] }
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

fn elements<'a, 'i: 'a>(n: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == name)
}

use crate::table::{message_template, shortened, text_literal};

/// The formula of one facet.
fn formula(c: &Check) -> String {
    format!("ids_facet({})", text_literal(&c.to_json().to_string()))
}

/// A specification's rules, the rule and a model rule for its cardinality, and
/// the notes on it.
fn specification(spec: Node, id: &str) -> Result<(Vec<J>, Vec<String>), String> {
    let name = spec.attribute("name").unwrap_or(id);
    let app = child(spec, "applicability").ok_or("no <applicability>")?;
    let applicability = applicability(app)?;
    let requirements = requirements(spec, applicability.entity.as_ref())?;
    let notes = notes::notes(spec, &applicability.facets, &requirements.checks);
    let mut rule = Map::new();
    rule.insert("id".into(), J::from(id));
    rule.insert("name".into(), J::from(name));
    if let Some(d) = spec.attribute("description").or_else(|| spec.attribute("instructions")) {
        rule.insert("description".into(), J::from(d));
    }
    if !applicability.types.is_empty() {
        rule.insert("types".into(), J::from(applicability.types.clone()));
    }
    if !applicability.condition.is_empty() {
        rule.insert("if".into(), J::from(applicability.condition.as_str()));
    }
    rule.insert("check".into(), J::from(requirements.check));
    if let Some(message) = requirements.message {
        rule.insert("message".into(), J::from(message));
    }
    rule.insert("tags".into(), json!(["ids"]));
    let mut out = vec![J::Object(rule)];
    // minOccurs="1" (required, the IDS default), "0" (optional), maxOccurs="0" (prohibited)
    let min = app.attribute("minOccurs").or_else(|| spec.attribute("minOccurs")).unwrap_or("1");
    let max = app.attribute("maxOccurs").or_else(|| spec.attribute("maxOccurs")).unwrap_or("unbounded");
    if max == "0" && child(spec, "requirements").is_some_and(|r| r.children().any(|c| c.is_element())) {
        return Err("a prohibited specification (maxOccurs=\"0\") cannot have requirements: no element may match it".into());
    }
    let (test, what) = match (min, max) {
        (_, "0") => ("== 0", "no element may match it"),
        ("0", _) => return Ok((out, notes)),
        _ => ("> 0", "an element must match it"),
    };
    let count = applicability.count_formula();
    out.push(json!({
        "id": format!("{id}-applies"),
        "name": format!("{name}: {what}"),
        "scope": "model",
        "check": format!("{count} {test}"),
        "message": format!("{{{count}}} element(s) match"),
        "tags": ["ids"],
    }));
    Ok((out, notes))
}

/// The elements a specification is about.
struct Applicability {
    /// The entity facet.
    entity: Option<EntitySpec>,
    facets: Vec<Facet>,
    types: Vec<String>,
    /// Formula of what the types leave to check; may be empty.
    condition: String,
}

impl Applicability {
    /// The formula that counts the elements.
    fn count_formula(&self) -> String {
        let types = if self.types.is_empty() { "*".to_string() } else { self.types.join(", ") };
        let test = if self.condition.is_empty() { String::new() } else { format!(", {}", self.condition) };
        format!("count(elements({}{test}))", text_literal(&types))
    }
}

fn applicability(app: Node) -> Result<Applicability, String> {
    let mut types: Vec<String> = Vec::new();
    let mut conditions: Vec<String> = Vec::new();
    let facets: Vec<Facet> = app.children().filter(Node::is_element).map(facet).collect::<Result<_, _>>()?;
    let entity = facets.iter().find_map(|f| match f {
        Facet::Entity(e) => Some(e.clone()),
        _ => None,
    });
    for facet in &facets {
        valid::facet(facet, entity.as_ref())?;
        if let Facet::Entity(e) = facet {
            types = entity_types(e);
            // the class itself is the rule's types; the facet checks the rest
            // (predefined type, the IFC2X3 type mapping, patterns)
            let plain = e.predefined.is_none() && !types.is_empty() && types.iter().all(|t| check::occurrence_2x3(t).is_none());
            if plain {
                continue;
            }
            types.extend(types.clone().iter().filter_map(|t| check::occurrence_2x3(t)).map(str::to_string));
            types.dedup();
        }
        conditions.push(formula(&Check { facet: facet.clone(), card: Card::Required }));
    }
    Ok(Applicability { entity, facets, types, condition: conditions.join(" and ") })
}

/// What the elements must have.
struct Requirements {
    checks: Vec<Check>,
    check: String,
    /// What failed, in words, with the element's value.
    message: Option<String>,
}

fn requirements(spec: Node, classes: Option<&EntitySpec>) -> Result<Requirements, String> {
    let mut checks = Vec::new();
    let mut formulas = Vec::new();
    let mut says = Vec::new();
    let mut texts = Vec::new();
    for f in child(spec, "requirements").iter().flat_map(|r| r.children()).filter(Node::is_element) {
        let card = card(f)?;
        let c = Check { facet: facet(f)?, card };
        valid::facet(&c.facet, classes)?;
        let check = formula(&c);
        let (text, shown) = describe(&c);
        let text = shortened(&text);
        let said = match shown {
            Some(v) => format!("{} & {v}", text_literal(&text)),
            None => text_literal(&text),
        };
        says.push(format!("if(coalesce({check}, false), '', {said} & '; ')"));
        formulas.push(check);
        texts.push(text);
        checks.push(c);
    }
    if checks.is_empty() {
        return Ok(Requirements { checks, check: "true".to_string(), message: None });
    }
    Ok(Requirements { checks, check: formulas.join(" and "), message: Some(message_template(&says, &texts)) })
}

fn card(f: Node) -> Result<Card, String> {
    match f.attribute("cardinality").unwrap_or("required") {
        "required" => Ok(Card::Required),
        "optional" => Ok(Card::Optional),
        "prohibited" => Ok(Card::Prohibited),
        x => Err(format!("cardinality {x:?} is not required, optional or prohibited")),
    }
}

/// The classes an entity facet names, for a rule's types: none for a pattern.
fn entity_types(e: &EntitySpec) -> Vec<String> {
    match &e.name {
        Val::Simple(s) => vec![s.clone()],
        Val::Restriction(r) if r.patterns.is_empty() && !r.enumeration.is_empty() => r.enumeration.clone(),
        Val::Restriction(_) => Vec::new(),
    }
}

/// Every class of IFC2X3, IFC4 and IFC4X3 and the IFC4 names of the IFC2X3 mapping table.
fn known_class(n: &str) -> bool {
    tables::all().iter().any(|t| t.has(n)) || check::occurrence_2x3(n).is_some()
}

fn class_hint(n: &str) -> String {
    let up = n.to_ascii_uppercase();
    if up != n && known_class(&up) {
        return format!(": IDS writes classes in upper case, {up}");
    }
    let s = tables::ifc4x3();
    let mut best: Option<(usize, &str)> = None;
    for cand in s.names() {
        let d = crate::compile::distance(&up, cand);
        if d <= 3 && best.is_none_or(|b| d < b.0) {
            best = Some((d, cand));
        }
    }
    match best {
        Some((_, c)) => format!(" (did you mean {c}?)"),
        None => String::new(),
    }
}

/// An entity facet (applicability, requirement, or the whole of a partOf).
fn entity(f: Node) -> Result<EntitySpec, String> {
    let n = child(f, "name").ok_or("an entity facet without <name>")?;
    let name = values(n)?;
    let names: Vec<&String> = match &name {
        Val::Simple(s) => vec![s],
        Val::Restriction(r) => r.enumeration.iter().collect(),
    };
    for s in names {
        if !known_class(s) {
            return Err(format!("{s} is not an IFC class{}", class_hint(s)));
        }
    }
    let predefined = child(f, "predefinedType").map(values).transpose()?;
    Ok(EntitySpec { name, predefined })
}

/// One facet of an applicability or requirements.
fn facet(f: Node) -> Result<Facet, String> {
    let value = || child(f, "value").map(values).transpose();
    Ok(match f.tag_name().name() {
        "entity" => Facet::Entity(entity(f)?),
        "attribute" => Facet::Attribute { name: values(child(f, "name").ok_or("an attribute facet without <name>")?)?, value: value()? },
        "property" => Facet::Property {
            set: values(child(f, "propertySet").ok_or("a property facet without <propertySet>")?)?,
            name: values(child(f, "baseName").ok_or("a property facet without <baseName>")?)?,
            data_type: f.attribute("dataType").map(str::to_ascii_uppercase),
            value: value()?,
        },
        "classification" => Facet::Classification { system: child(f, "system").map(values).transpose()?, value: value()? },
        "material" => Facet::Material { value: value()? },
        "partOf" => {
            let relation = f.attribute("relation").map(str::to_ascii_uppercase).filter(|r| !r.is_empty());
            if let Some(r) = &relation {
                if !check::RELATIONS.contains(&r.as_str()) {
                    return Err(format!("partOf relation {r} is not one of {}", check::RELATIONS[..5].join(", ")));
                }
            }
            Facet::PartOf { relation, entity: entity(child(f, "entity").ok_or("a partOf facet without <entity>")?)? }
        }
        other => return Err(format!("unknown facet <{other}> (entity, attribute, property, classification, material, partOf)")),
    })
}

/// A requirement in words ("Pset_DoorCommon.FireRating is required") and,
/// for attributes and properties named exactly, a formula showing the
/// element's value.
fn describe(c: &Check) -> (String, Option<String>) {
    let FacetWords { what, value, wanted, unit } = facet_words(&c.facet);
    let wanted = wanted.map(|v| say_value(v, unit.map(|u| u.0))).filter(|v| !v.is_empty());
    let text = match (c.card, wanted) {
        (Card::Required, None) => format!("{what} is required"),
        (Card::Required, Some(v)) => format!("{what} must be {v}"),
        (Card::Optional, None) => format!("{what} (optional)"),
        (Card::Optional, Some(v)) => format!("{what}, when given, must be {v}"),
        (Card::Prohibited, None) => format!("{what} is not allowed"),
        (Card::Prohibited, Some(v)) => format!("{what} must not be {v}"),
    };
    let shown = value.map(|x| {
        let v = match unit {
            Some((si, _)) if crate::units::unit(si).is_some() => format!("text(round(convert({x}, '{si}'), 6)) & ' {si}'"),
            // no convert() for this kind: in the project's unit
            Some((_, unit_type)) => format!("text({x}) & if(unit('{unit_type}') is null, '', ' ' & unit('{unit_type}'))"),
            None => format!("text({x})"),
        };
        format!("iferror(if(exists({x}), ' (is ' & {v} & ')', ' (missing)'), '')")
    });
    (text, shown)
}

/// The parts of a facet, for its description.
struct FacetWords<'a> {
    /// What it asks for (`attribute Name`).
    what: String,
    /// The formula of the element's value, when it has one name.
    value: Option<String>,
    /// The value it asks for.
    wanted: Option<&'a Val>,
    /// The SI unit of the value, and its unit type.
    unit: Option<(&'static str, &'static str)>,
}

fn facet_words(facet: &Facet) -> FacetWords<'_> {
    match facet {
        Facet::Entity(e) => {
            let mut what = format!("the class {}", say_names(&e.name));
            if let Some(p) = &e.predefined {
                what.push_str(&format!(" with PredefinedType {}", say_value(p, None)));
            }
            FacetWords { what, value: None, wanted: None, unit: None }
        }
        Facet::Attribute { name, value } => FacetWords {
            what: format!("attribute {}", say_names(name)),
            value: name.simple().map(|n| format!("attr({})", text_literal(n))),
            wanted: value.as_ref(),
            unit: name.simple().and_then(attr_unit),
        },
        Facet::Property { set, name, data_type, value } => {
            let names = set.simple().zip(name.simple());
            FacetWords {
                what: format!("{}.{}{}", say_names(set), say_names(name), data_type.as_ref().map(|d| format!(" ({d})")).unwrap_or_default()),
                value: names.map(|(s, n)| format!("prop({}, {})", text_literal(s), text_literal(n))),
                wanted: value.as_ref(),
                unit: data_type.as_deref().and_then(si_unit),
            }
        }
        Facet::Classification { system, value } => {
            let from = system.as_ref().map(|s| format!(" from {}", say_value(s, None))).unwrap_or_default();
            FacetWords { what: format!("a classification{from}"), value: None, wanted: value.as_ref(), unit: None }
        }
        Facet::Material { value } => FacetWords { what: "a material".to_string(), value: None, wanted: value.as_ref(), unit: None },
        Facet::PartOf { relation, entity } => {
            let predefined = entity.predefined.as_ref().map(|p| format!(" {}", say_value(p, None))).unwrap_or_default();
            let relation = relation.as_ref().map(|r| format!(" ({r})")).unwrap_or_default();
            FacetWords { what: format!("part of {}{predefined}{relation}", say_names(&entity.name)), value: None, wanted: None, unit: None }
        }
    }
}

/// Names in words: `Name`, `one of A, B`, `matching Foo.*`.
fn say_names(v: &Val) -> String {
    match v {
        Val::Simple(s) => s.clone(),
        v => say_value(v, None),
    }
}

/// An IDS value in words: "'NR'", "one of A, B", "matching ...", ">= 0.813 m".
fn say_value(v: &Val, unit: Option<&str>) -> String {
    let u = unit.map(|u| format!(" {u}")).unwrap_or_default();
    match v {
        Val::Simple(s) => format!("'{s}'"),
        Val::Restriction(r) => {
            let mut parts = Vec::new();
            if !r.enumeration.is_empty() {
                parts.push(format!("one of {}", r.enumeration.join(", ")));
            }
            for p in &r.patterns {
                parts.push(format!("matching {p}"));
            }
            for (op, b) in &r.bounds {
                parts.push(format!("{op} {b}{u}"));
            }
            for (op, n) in &r.lengths {
                parts.push(format!("{} characters long", if *op == "==" { n.clone() } else { format!("{op} {n}") }));
            }
            parts.join(" and ")
        }
    }
}

/// The SI unit of an IFC measure type, and its unit type.
fn si_unit(ty: &str) -> Option<(&'static str, &'static str)> {
    check::measure_unit(&ty.to_ascii_uppercase())
}

/// The SI unit of the length attributes, to show values in it.
fn attr_unit(name: &str) -> Option<(&'static str, &'static str)> {
    matches!(name.to_ascii_lowercase().as_str(), "overallwidth" | "overallheight" | "elevation" | "refelevation" | "elevationofrefheight" | "elevationofterrain" | "elevationwithflooring").then_some(("m", "LENGTHUNIT"))
}

/// A value: `simpleValue` or `xs:restriction`.
fn values(n: Node) -> Result<Val, String> {
    if let Some(s) = child(n, "simpleValue") {
        return Ok(Val::Simple(s.text().unwrap_or("").to_string()));
    }
    let Some(r) = child(n, "restriction") else {
        // a bare text value (some writers leave the simpleValue out)
        return match n.text().map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => Ok(Val::Simple(t.to_string())),
            None => Err(format!("<{}> holds no simpleValue or xs:restriction", n.tag_name().name())),
        };
    };
    let mut out = Restriction { base: r.attribute("base").unwrap_or("xs:string").to_string(), ..Restriction::default() };
    for c in r.children().filter(Node::is_element) {
        let v = c.attribute("value").unwrap_or("").to_string();
        match c.tag_name().name() {
            "enumeration" => out.enumeration.push(v),
            "pattern" => {
                out.regexes.push(pattern::xsd_regex(&v)?);
                out.patterns.push(v);
            }
            "minInclusive" => out.bounds.push((">=", v)),
            "maxInclusive" => out.bounds.push(("<=", v)),
            "minExclusive" => out.bounds.push((">", v)),
            "maxExclusive" => out.bounds.push(("<", v)),
            "length" => out.lengths.push(("==", v)),
            "minLength" => out.lengths.push((">=", v)),
            "maxLength" => out.lengths.push(("<=", v)),
            // a note for people, and facets IDS leaves out
            "annotation" | "totalDigits" | "fractionDigits" | "whiteSpace" => {}
            other => return Err(format!("xs:{other} in a restriction is not supported")),
        }
    }
    for (_, b) in &out.bounds {
        match out.temporal() {
            Some(ty) if !ty.is_valid(b) => return Err(format!("the bound {b:?} is not {}", ty.example())),
            None if !value::is_number(b) => return Err(format!("the bound {b:?} is not a number (write 4.2, not 4,2)")),
            _ => {}
        }
    }
    Ok(Val::Restriction(out))
}
