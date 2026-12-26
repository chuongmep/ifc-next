//! Names in a request that nothing in the model has: a class that does not exist,
//! a field no object carries. Alone, such a request answers 0 or an empty
//! column, which looks like a fact about the building.

use ifcnext::query::{object_types, wildcard, Filter, FilterOp, Query, FIELDS};
use ifcnext::Model;
use ifcnext_write::schema::tables;

/// Objects of each type that are read for the property names of a suggestion.
const SAMPLE: usize = 50;
/// Types that are sampled at most.
const SAMPLE_TYPES: usize = 60;

/// What the types and fields of `q` may have misspelt, as warnings. `fields`
/// are further ones the caller found without a value (a sum of 0, a column of
/// nulls). `found`: whether anything matched; a filter on a property is only looked
/// into when nothing did, or when a missing property passes it (`!SET.NAME?`,
/// `!=`), since that may read every object. Also the selected and filtered
/// properties whose values cannot be compared (see [`mixed_unit_warnings`]).
pub fn name_hints(m: &Model, q: &Query, fields: &[String], found: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut objects: Option<Vec<String>> = None;
    for t in &q.types {
        if of_type(m, t) == 0 {
            let have = objects.get_or_insert_with(|| object_types(m));
            out.extend(absent_type(t, have));
        }
    }
    let doubtful = q.filters.iter().filter(|f| !found || !f.field.contains('.') || matches!(f.op, FilterOp::Missing | FilterOp::Ne));
    let mut names: Vec<&str> = Vec::new();
    for f in doubtful.map(|f| f.field.as_str()).chain(fields.iter().map(String::as_str)) {
        if !names.contains(&f) {
            names.push(f);
        }
    }
    let all = Query { types: q.types.clone(), ..Query::default() };
    let total = if names.iter().any(|f| f.contains('.')) { all.count(m).unwrap_or(0) } else { 0 };
    let mut known: Option<Vec<String>> = None;
    for f in names {
        if !f.contains('.') {
            if !FIELDS.iter().chain(&["props"]).any(|k| k.eq_ignore_ascii_case(f)) {
                let like = similar(&f.to_ascii_uppercase(), FIELDS.iter().copied());
                let hint = if like.is_empty() { " A property is written SET.NAME, e.g. Pset_WallCommon.FireRating".to_string() } else { did_you_mean(&like) };
                out.push(format!("there is no field {f}.{hint}"));
            }
        } else if total > 0 && !is_on_any(m, &all, f) {
            let known = known.get_or_insert_with(|| property_names(m, &all));
            out.push(format!("none of the {total} objects of these types has {f}.{}", did_you_mean(&similar_property(f, known))));
        }
    }
    let read: Vec<String> = q.select.iter().flatten().chain(q.filters.iter().map(|f| &f.field)).cloned().collect();
    out.extend(mixed_unit_warnings(m, Some(&read)));
    out
}

/// The properties of `fields` (all: `None`) that are in several units which cannot be
/// converted to one, as warnings: 5 EUR and 5 USD are not 10 of anything.
pub fn mixed_unit_warnings(m: &Model, fields: Option<&[String]>) -> Vec<String> {
    let mixed = ifcnext::meta::mixed_units(m, &ifcnext::units::Units::of(m), fields);
    mixed.into_iter().map(|(field, units)| format!("the values of {field} are in {}, which cannot be converted: they are given, compared and added up as they are", units.join(" and "))).collect()
}

/// What to say about a type or glob that selects nothing in a model with the
/// types `have`. That a building has no `IfcChimney` is an answer, not a
/// mistake; that it has `IfcWallStandardCase` when asked for `IfcWall` is worth knowing.
fn absent_type(t: &str, have: &[String]) -> Option<String> {
    let asked = t.to_ascii_uppercase();
    if !tables::all().iter().any(|s| s.names().any(|n| wildcard(&n.to_ascii_uppercase(), &asked))) {
        return Some(format!("the model has no {t}.{}", did_you_mean(&similar(&asked, have.iter().map(String::as_str)))));
    }
    let related: Vec<&str> = have.iter().map(String::as_str).filter(|h| tables::all().iter().any(|s| s.is_a(h, &asked) || s.is_a(&asked, h))).collect();
    let more = if related.len() > 5 { ", ..." } else { "" };
    (!related.is_empty()).then(|| format!("the model has no {t}, but it has {}{more}: a class does not select its subtypes or supertypes", related[..related.len().min(5)].join(", ")))
}

/// Objects the type or glob `t` selects.
fn of_type(m: &Model, t: &str) -> usize {
    Query { types: vec![t.to_string()], ..Query::default() }.count(m).unwrap_or(0)
}

fn is_on_any(m: &Model, all: &Query, field: &str) -> bool {
    let Ok(has) = Filter::parse(&format!("{field}?")) else { return true };
    // (an error is not for a hint to report)
    Query { filters: vec![has], limit: Some(1), ..all.clone() }.count(m).map_or(true, |n| n > 0)
}

/// The properties of some objects of each type.
fn property_names(m: &Model, all: &Query) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for t in all.resolve_types(m).into_iter().take(SAMPLE_TYPES) {
        let some = Query { types: vec![t], limit: Some(SAMPLE), ..Query::default() };
        let _ = some.run(m, |r| {
            names.extend(r.props.iter().map(|(s, p, _)| format!("{s}.{p}")));
            true
        });
    }
    names.into_iter().collect()
}

/// Properties `field` is probably meant to be: a slip in the name or the set, or the right name in another set.
fn similar_property(field: &str, known: &[String]) -> String {
    let split = |f: &str| f.to_ascii_uppercase().rsplit_once('.').map(|(s, p)| (s.to_string(), p.to_string())).unwrap_or_default();
    let (set, name) = split(field);
    let slip = |a: &str, b: &str| Some(distance(a, b)).filter(|d| *d <= 1 + a.chars().count() / 5);
    let mut found: Vec<(usize, &str)> = known
        .iter()
        .filter_map(|k| {
            let (s, n) = split(k);
            let by_name = slip(&name, &n)?;
            let by_set = slip(&set, &s).or((by_name == 0).then_some(100))?;
            Some((by_name + by_set, k.as_str()))
        })
        .collect();
    found.sort_unstable();
    found.iter().take(3).map(|x| x.1).collect::<Vec<_>>().join(", ")
}

fn did_you_mean(like: &str) -> String {
    if like.is_empty() { String::new() } else { format!(" Did you mean {like}?") }
}

/// Up to three of `names` that `asked` (upper case) is probably meant to be, the closest first.
pub fn similar<'a>(asked: &str, names: impl Iterator<Item = &'a str>) -> String {
    let plain = asked.trim_start_matches("IFC").trim_matches('*');
    let score = |name: &str| {
        let name = name.to_ascii_uppercase();
        let rest = name.trim_start_matches("IFC");
        let d = distance(plain, rest);
        // a slip or two, or a longer name that starts the same
        if d <= 1 + plain.len() / 5 {
            Some(d)
        } else {
            (plain.len() >= 3 && rest.starts_with(plain)).then_some(10 + rest.len())
        }
    };
    let mut found: Vec<(usize, &str)> = names.filter_map(|n| Some((score(n)?, n))).collect();
    found.sort_unstable();
    found.iter().take(3).map(|x| x.1).collect::<Vec<_>>().join(", ")
}

/// How many letters to change, add or leave out to get from `a` to `b`.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let changed = corner + (x != *y) as usize;
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_meant() {
        let types = ["IFCWALL", "IFCWALLTYPE", "IFCDOOR", "IFCDOORTYPE", "IFCSLAB", "IFCCARTESIANPOINT"];
        for (asked, first) in [("WALL", "IFCWALL"), ("IFCWAL", "IFCWALL"), ("IFCWALLS", "IFCWALL"), ("DOR", "IFCDOOR"), ("IFCSLAP", "IFCSLAB")] {
            assert!(similar(asked, types.into_iter()).starts_with(first), "{asked}");
        }
        assert_eq!(similar("IFCROOF", types.into_iter()), "");
        assert_eq!(similar("NAM", FIELDS.iter().copied()), "name");
        assert_eq!((distance("", "AB"), distance("AB", "AB"), distance("ABC", "AC")), (2, 0, 1));
    }

    #[test]
    fn hints_of_a_request() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");
        let m = Model::from_bytes(std::fs::read(path).unwrap()).unwrap();
        let hints = |types: &[&str], filters: &[&str], fields: &[&str], found: bool| {
            let q = Query { types: types.iter().map(|t| t.to_string()).collect(), filters: filters.iter().map(|f| Filter::parse(f).unwrap()).collect(), ..Query::default() };
            name_hints(&m, &q, &fields.iter().map(|f| f.to_string()).collect::<Vec<_>>(), found)
        };
        assert_eq!(hints(&["Wall"], &[], &[], false), ["the model has no Wall. Did you mean IFCWALL?"]);
        assert_eq!(hints(&["IfcWal*"], &[], &[], true), [""; 0]);
        assert_eq!(hints(&["IfcFoobar*"], &[], &[], false), ["the model has no IfcFoobar*."]);
        // none of a real class is an answer, unless the model has its subtypes
        assert_eq!(hints(&["IfcChimney", "IfcDoor*"], &[], &[], false), [""; 0]);
        assert_eq!(hints(&["IfcWallStandardCase"], &[], &[], false), ["the model has no IfcWallStandardCase, but it has IFCWALL: a class does not select its subtypes or supertypes"]);
        assert_eq!(hints(&["IfcBuildingElement"], &[], &[], false), ["the model has no IfcBuildingElement, but it has IFCSLAB, IFCWALL: a class does not select its subtypes or supertypes"]);
        assert_eq!(hints(&["IfcWall"], &["Pset_WallCommon.IsExternl=true"], &[], false), ["none of the 1 objects of these types has Pset_WallCommon.IsExternl. Did you mean Pset_WallCommon.IsExternal?"]);
        assert_eq!(hints(&["IfcWall"], &[], &["WallCommon.IsExternal"], true).len(), 1, "the right name in another set");
        // everything passes a filter for a property that is missing
        assert!(hints(&["IfcWall"], &["!Pset_WallComon.IsExternal?"], &[], true)[0].contains("Did you mean Pset_WallCommon.IsExternal?"));
        assert!(hints(&[], &["storeyy=Level 1"], &["nam"], true).iter().all(|h| h.contains("Did you mean storey?") || h.contains("Did you mean name?")));
        assert!(hints(&[], &["FireRating=EI30"], &[], false)[0].contains("SET.NAME"));
        // nothing to say: the names are right, whatever the result
        assert!(hints(&["IfcWall*"], &["pset_wallcommon.isexternal=false", "name=x"], &["props", "Name"], false).is_empty());
    }
}
