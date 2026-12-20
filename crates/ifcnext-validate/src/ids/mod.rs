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
//! expression, an unknown facet) is a problem of the import, reported with
//! the specification, never silently dropped.

pub mod check;
pub(crate) mod schema;
pub mod value;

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
    let json = to_json(text)?;
    RuleSet::from_json(&json)
}

/// The rule set of an IDS document as JSON (what `RuleSet::from_json`
/// reads), to see or keep the rules an IDS turns into.
pub fn to_json(text: &str) -> Result<J, RuleError> {
    let doc = Document::parse(text.trim_start_matches('\u{feff}')).map_err(|e| one(None, format!("not an IDS file: {e}")))?;
    let root = doc.root_element();
    if root.tag_name().name() != "ids" {
        return Err(one(None, format!("not an IDS file: the root element is <{}>, not <ids>", root.tag_name().name())));
    }
    let title = child(root, "info").and_then(|i| child(i, "title")).and_then(|t| t.text()).map(|t| t.trim().to_string()).unwrap_or_else(|| "IDS".into());
    let mut rules = Vec::new();
    let mut problems = Vec::new();
    let specs: Vec<Node> = child(root, "specifications").map(|s| elements(s, "specification").collect()).unwrap_or_default();
    if specs.is_empty() {
        return Err(one(None, "the IDS has no <specification>".into()));
    }
    for (i, spec) in specs.iter().enumerate() {
        let id = spec.attribute("identifier").map(str::to_string).unwrap_or_else(|| format!("S{:02}", i + 1));
        match specification(*spec, &id) {
            Ok(mut r) => rules.append(&mut r),
            Err(msg) => problems.push(Problem::plain(Some(&id), None, msg)),
        }
    }
    if !problems.is_empty() {
        return Err(RuleError { problems });
    }
    Ok(json!({"schema_version": 1, "name": title, "rules": rules}))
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

/// A specification's rules: the rule, and a model rule for its cardinality.
fn specification(spec: Node, id: &str) -> Result<Vec<J>, String> {
    let name = spec.attribute("name").unwrap_or(id).to_string();
    let app = child(spec, "applicability").ok_or("no <applicability>")?;
    let mut types: Vec<String> = Vec::new();
    let mut conds: Vec<String> = Vec::new();
    for f in app.children().filter(Node::is_element) {
        let facet = facet(f)?;
        if let Facet::Entity(e) = &facet {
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
        conds.push(formula(&Check { facet, card: Card::Required }));
    }
    let mut checks = Vec::new();
    // per requirement: what failed, in words, with the element's value
    let mut says = Vec::new();
    let mut texts = Vec::new();
    if let Some(req) = child(spec, "requirements") {
        for f in req.children().filter(Node::is_element) {
            let card = card(f)?;
            let c = Check { facet: facet(f)?, card };
            let check = formula(&c);
            let (text, shown) = describe(&c);
            let text = shortened(&text);
            let said = match shown {
                Some(v) => format!("{} & {v}", text_literal(&text)),
                None => text_literal(&text),
            };
            says.push(format!("if(coalesce({check}, false), '', {said} & '; ')"));
            checks.push(check);
            texts.push(text);
        }
    }
    let mut rule = Map::new();
    rule.insert("id".into(), J::from(id));
    rule.insert("name".into(), J::from(name.as_str()));
    if let Some(d) = spec.attribute("description").or_else(|| spec.attribute("instructions")) {
        rule.insert("description".into(), J::from(d));
    }
    if !types.is_empty() {
        rule.insert("types".into(), J::from(types.clone()));
    }
    let cond = conds.join(" and ");
    if !conds.is_empty() {
        rule.insert("if".into(), J::from(cond.as_str()));
    }
    rule.insert("check".into(), J::from(if checks.is_empty() { "true".to_string() } else { checks.join(" and ") }));
    if !says.is_empty() {
        rule.insert("message".into(), J::from(message_template(&says, &texts)));
    }
    rule.insert("tags".into(), json!(["ids"]));
    let mut out = vec![J::Object(rule)];
    // cardinality of the specification: minOccurs="1" (required, the IDS
    // default), "0" (optional), maxOccurs="0" (prohibited)
    let min = app.attribute("minOccurs").or_else(|| spec.attribute("minOccurs")).unwrap_or("1");
    let max = app.attribute("maxOccurs").or_else(|| spec.attribute("maxOccurs")).unwrap_or("unbounded");
    let count = format!("count(elements({}{}))", text_literal(&if types.is_empty() { "*".to_string() } else { types.join(", ") }), if cond.is_empty() { String::new() } else { format!(", {cond}") });
    let card = match (min, max) {
        (_, "0") => Some((format!("{count} == 0"), "no element may match it")),
        ("0", _) => None,
        _ => Some((format!("{count} > 0"), "an element must match it")),
    };
    if let Some((check, what)) = card {
        out.push(json!({
            "id": format!("{id}-applies"),
            "name": format!("{name}: {what}"),
            "scope": "model",
            "check": check,
            "message": format!("{} element(s) match", "{".to_string() + &count + "}"),
            "tags": ["ids"],
        }));
    }
    Ok(out)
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
    ["IFC2X3", "IFC4", "IFC4X3"].iter().any(|s| schema::of(s).has(n)) || check::occurrence_2x3(n).is_some()
}

fn class_hint(n: &str) -> String {
    let up = n.to_ascii_uppercase();
    if up != n && known_class(&up) {
        return format!(": IDS writes classes in upper case, {up}");
    }
    let s = schema::of("IFC4X3");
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
    let (what, x, value, unit): (String, Option<String>, Option<&Val>, Option<&str>) = match &c.facet {
        Facet::Entity(e) => {
            let mut s = format!("the class {}", say_names(&e.name));
            if let Some(p) = &e.predefined {
                s.push_str(&format!(" with PredefinedType {}", say_value(p, None)));
            }
            (s, None, None, None)
        }
        Facet::Attribute { name, value } => {
            let x = name.simple().map(|n| format!("attr({})", text_literal(n)));
            (format!("attribute {}", say_names(name)), x, value.as_ref(), name.simple().and_then(attr_unit))
        }
        Facet::Property { set, name, data_type, value } => {
            let x = match (set.simple(), name.simple()) {
                (Some(s), Some(n)) => Some(format!("prop({}, {})", text_literal(s), text_literal(n))),
                _ => None,
            };
            let mut w = format!("{}.{}", say_names(set), say_names(name));
            if let Some(d) = data_type {
                w.push_str(&format!(" ({d})"));
            }
            (w, x, value.as_ref(), data_type.as_deref().and_then(si_unit))
        }
        Facet::Classification { system, value } => {
            let mut s = "a classification".to_string();
            if let Some(sys) = system {
                s.push_str(&format!(" from {}", say_value(sys, None)));
            }
            (s, None, value.as_ref(), None)
        }
        Facet::Material { value } => ("a material".to_string(), None, value.as_ref(), None),
        Facet::PartOf { relation, entity } => {
            let mut of = say_names(&entity.name);
            if let Some(p) = &entity.predefined {
                of.push_str(&format!(" {}", say_value(p, None)));
            }
            (format!("part of {of}{}", relation.as_ref().map(|r| format!(" ({r})")).unwrap_or_default()), None, None, None)
        }
    };
    let cond = value.map(|v| say_value(v, unit)).filter(|v| !v.is_empty());
    let text = match (c.card, cond) {
        (Card::Required, None) => format!("{what} is required"),
        (Card::Required, Some(c)) => format!("{what} must be {c}"),
        (Card::Optional, None) => format!("{what} (optional)"),
        (Card::Optional, Some(c)) => format!("{what}, when given, must be {c}"),
        (Card::Prohibited, None) => format!("{what} is not allowed"),
        (Card::Prohibited, Some(c)) => format!("{what} must not be {c}"),
    };
    let shown = x.map(|x| {
        let v = match unit {
            Some(u) => format!("text(round(convert({x}, '{u}'), 6)) & ' {u}'"),
            None => format!("text({x})"),
        };
        format!("iferror(if(exists({x}), ' (is ' & {v} & ')', ' (missing)'), '')")
    });
    (text, shown)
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

/// The SI unit of an IFC measure type, for those whose project unit can
/// differ from SI (lengths in mm, angles in degrees, ...).
fn si_unit(t: &str) -> Option<&'static str> {
    Some(match t.to_ascii_uppercase().as_str() {
        "IFCLENGTHMEASURE" | "IFCPOSITIVELENGTHMEASURE" | "IFCNONNEGATIVELENGTHMEASURE" => "m",
        "IFCAREAMEASURE" => "m2",
        "IFCVOLUMEMEASURE" => "m3",
        "IFCPLANEANGLEMEASURE" | "IFCPOSITIVEPLANEANGLEMEASURE" => "rad",
        "IFCMASSMEASURE" => "kg",
        "IFCTIMEMEASURE" => "s",
        _ => return None,
    })
}

/// The SI unit of the length attributes, to show values in it.
fn attr_unit(name: &str) -> Option<&'static str> {
    matches!(name.to_ascii_lowercase().as_str(), "overallwidth" | "overallheight" | "elevation" | "refelevation" | "elevationofrefheight" | "elevationofterrain" | "elevationwithflooring").then_some("m")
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
                out.regexes.push(value::xsd_regex(&v)?);
                out.patterns.push(v);
            }
            "minInclusive" => out.bounds.push((">=", v)),
            "maxInclusive" => out.bounds.push(("<=", v)),
            "minExclusive" => out.bounds.push((">", v)),
            "maxExclusive" => out.bounds.push(("<", v)),
            "length" => out.lengths.push(("==", v)),
            "minLength" => out.lengths.push((">=", v)),
            "maxLength" => out.lengths.push(("<=", v)),
            "totalDigits" | "fractionDigits" | "whiteSpace" => {}
            other => return Err(format!("xs:{other} in a restriction is not supported")),
        }
    }
    for (_, b) in &out.bounds {
        if !value::is_number(b) {
            return Err(format!("the bound {b:?} is not a number (write 4.2, not 4,2)"));
        }
    }
    Ok(Val::Restriction(out))
}
