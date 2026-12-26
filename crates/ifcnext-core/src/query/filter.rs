//! [`Filter`]: parsing and matching `FIELD OP VALUE`.

use super::record::{parse_num, Record, FieldValue, CODE_SEPARATOR};
use crate::{bail, Result};

/// Order of two field values compared as numbers: exactly when both are
/// integers, otherwise as reals that are equal within a few ULPs (so that
/// `0.1+0.2` written by an exporter still equals `0.3`).
fn num_cmp(v: &FieldValue, rhs: &Rhs) -> Option<Option<std::cmp::Ordering>> {
    if let (Some(a), Some(b)) = (v.as_int(), rhs.int) {
        return Some(Some(a.cmp(&b)));
    }
    let (a, b) = (v.as_num()?, rhs.num?);
    if a.is_finite() && (a - b).abs() <= 4.0 * f64::EPSILON * a.abs().max(b.abs()) {
        return Some(Some(std::cmp::Ordering::Equal));
    }
    Some(a.partial_cmp(&b))
}

/// Comparison operator of a [`Filter`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilterOp {
    /// `=`: equal (with `*` / `?` wildcards for text).
    Eq,
    /// `!=`: not equal.
    Ne,
    /// case-insensitive substring
    Contains,
    /// `>`: greater than.
    Gt,
    /// `>=`: greater than or equal.
    Ge,
    /// `<`: less than.
    Lt,
    /// `<=`: less than or equal.
    Le,
    /// `field?`: the field has a non-null value.
    Exists,
    /// `!field?`: the field is null or absent.
    Missing,
}

/// `field OP value`: `=`, `!=`, `~` (contains, case-insensitive), `>`, `>=`,
/// `<`, `<=`; `field?` (exists) and `!field?` (missing). Values compare as
/// numbers when both sides are numeric, otherwise as case-insensitive text,
/// but a blank or other text is never more or less than a number;
/// `*` in a `=`/`!=` value is a wildcard. An object with several
/// classifications equals each of its codes.
#[derive(Clone, Debug)]
pub struct Filter {
    /// Built-in field or `Pset.Property`.
    pub field: String,
    /// Comparison operator.
    pub op: FilterOp,
    /// Value to compare with (quotes stripped; empty for exists / missing).
    pub value: String,
    /// `value` pre-parsed by [`Filter::parse`].
    rhs: Rhs,
}

/// The right-hand side of a filter in the forms the comparisons need.
#[derive(Clone, Debug)]
struct Rhs {
    /// The value these forms were made from.
    src: String,
    /// Lower case, for text comparisons.
    lower: String,
    /// As an exact integer.
    int: Option<i128>,
    /// As a finite number.
    num: Option<f64>,
}

impl Rhs {
    fn new(value: &str) -> Rhs {
        Rhs { src: value.into(), lower: value.to_lowercase(), int: value.trim().parse().ok(), num: parse_num(value) }
    }
}

impl Filter {
    /// Parse `field OP value`, `field?` or `!field?`.
    pub fn parse(s: &str) -> Result<Filter> {
        let s = s.trim();
        // earliest operator position wins; longer operators first at a position
        const OPS: [(&str, FilterOp); 7] = [("!=", FilterOp::Ne), (">=", FilterOp::Ge), ("<=", FilterOp::Le), ("=", FilterOp::Eq), ("~", FilterOp::Contains), (">", FilterOp::Gt), ("<", FilterOp::Lt)];
        let mut best: Option<(usize, &str, FilterOp)> = None;
        for (t, op) in OPS {
            if let Some(p) = s.find(t) {
                if best.is_none_or(|b| p < b.0) {
                    best = Some((p, t, op));
                }
            }
        }
        // `field?` / `!field?` only without an operator: in `name=W?` the
        // `?` is a single-character wildcard
        if best.is_none() {
            if let Some(f) = s.strip_suffix('?') {
                let (f, op) = match f.strip_prefix('!') {
                    Some(f) => (f, FilterOp::Missing),
                    None => (f, FilterOp::Exists),
                };
                if f.trim().is_empty() {
                    bail!("filter {s:?}: missing field name");
                }
                return Ok(Filter { field: f.trim().into(), op, value: String::new(), rhs: Rhs::new("") });
            }
        }
        let Some((p, t, op)) = best else { bail!("filter {s:?}: expected FIELD OP VALUE (=, !=, ~, >, >=, <, <=) or FIELD? / !FIELD?") };
        let field = s[..p].trim();
        if field.is_empty() {
            bail!("filter {s:?}: missing field name");
        }
        let v = s[p + t.len()..].trim();
        let v = v.strip_prefix('"').and_then(|x| x.strip_suffix('"')).or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\''))).unwrap_or(v);
        Ok(Filter { field: field.into(), op, value: v.into(), rhs: Rhs::new(v) })
    }

    /// Whether a record passes this filter.
    pub fn matches(&self, r: &Record) -> bool {
        self.matches_value(r.get(&self.field))
    }

    /// Whether a record passes whose field has the value `v`.
    pub(super) fn matches_value(&self, v: Option<&FieldValue>) -> bool {
        // `value` is a public field: re-parse it if it was changed after `parse`
        let fresh;
        let rhs = if self.rhs.src == self.value {
            &self.rhs
        } else {
            fresh = Rhs::new(&self.value);
            &fresh
        };
        let Some(v) = v.filter(|v| **v != FieldValue::Null) else {
            // null or absent: only "missing" and "not equal" hold
            return matches!(self.op, FilterOp::Missing | FilterOp::Ne);
        };
        let text = || v.to_text().to_lowercase();
        // codes are text ("21.10" is not "21.1"), and any of them may be the one
        let is_code = self.field.eq_ignore_ascii_case("classification");
        let eq = || match num_cmp(v, rhs).filter(|_| !is_code) {
            Some(o) => o.is_some_and(|o| o.is_eq()),
            None => wildcard(&text(), &rhs.lower) || is_code && text().split(CODE_SEPARATOR).any(|code| wildcard(code, &rhs.lower)),
        };
        let ord = || match num_cmp(v, rhs) {
            Some(o) => o,
            // blank or "n/a" is neither below 5 nor above it
            None if rhs.num.is_some() => None,
            None => Some(text().cmp(&rhs.lower)),
        };
        match self.op {
            FilterOp::Exists => true,
            FilterOp::Missing => false,
            FilterOp::Contains => text().contains(&rhs.lower),
            FilterOp::Eq => eq(),
            FilterOp::Ne => !eq(),
            FilterOp::Gt => ord().is_some_and(|o| o.is_gt()),
            FilterOp::Ge => ord().is_some_and(|o| o.is_ge()),
            FilterOp::Lt => ord().is_some_and(|o| o.is_lt()),
            FilterOp::Le => ord().is_some_and(|o| o.is_le()),
        }
    }
}

/// Glob with `*` (any run) and `?` (one char).
pub fn wildcard(text: &str, pat: &str) -> bool {
    let (t, p): (Vec<char>, Vec<char>) = (text.chars().collect(), pat.chars().collect());
    let (mut ti, mut pi, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        // `*` first: a `*` in the text is a literal for `?` or itself, never a star
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::tests::{ids, model};
    use crate::query::{RecordBuilder, NeededFields, Query};

    #[test]
    fn filters() {
        let m = model();
        let q = |types: &[&str], w: &[&str]| Query { types: types.iter().map(|s| s.to_string()).collect(), filters: w.iter().map(|f| Filter::parse(f).unwrap()).collect(), ..Query::default() };
        assert_eq!(ids(&m, &q(&["IfcWall"], &[])), vec![10, 11]);
        assert_eq!(ids(&m, &q(&["ifcw*"], &[])), vec![10, 11, 30]);
        assert_eq!(ids(&m, &q(&[], &["storey=level 2"])), vec![11]);
        assert_eq!(ids(&m, &q(&[], &["Pset_WallCommon.IsExternal=true"])), vec![10]);
        assert_eq!(ids(&m, &q(&[], &["Qto_WallBaseQuantities.NetVolume>=2"])), vec![10, 11]); // the quantity set is shared
        assert_eq!(ids(&m, &q(&[], &["Qto_WallBaseQuantities.NetVolume<2"])), Vec::<u64>::new());
        assert_eq!(ids(&m, &q(&["IfcWall"], &["Pset_WallCommon.FireRating?"])), vec![10]);
        assert_eq!(ids(&m, &q(&["IfcWall"], &["!Pset_WallCommon.FireRating?"])), vec![11]);
        assert_eq!(ids(&m, &q(&[], &["name~w"])), vec![10, 11]);
        assert_eq!(ids(&m, &q(&[], &["name=w*", "storey!=Level 2"])), vec![10]);
        assert_eq!(ids(&m, &q(&[], &["material~plaster"])), vec![10]);
        assert_eq!(ids(&m, &q(&["IfcWall"], &["material=Steel"])), vec![11], "the material of its type");
        // the type's code, one of two codes, a name where there is no code
        assert_eq!(ids(&m, &q(&["IfcWall"], &["classification=21.10"])), vec![10, 11]);
        assert_eq!(ids(&m, &q(&["IfcWall"], &["classification!=ss_*"])), vec![10]);
        assert_eq!(ids(&m, &q(&["IfcWall"], &["classification=21.1"])), Vec::<u64>::new());
        assert_eq!(ids(&m, &q(&[], &["Classification=Doors"])), vec![12]);
        // objects only: no relationships, property sets or materials
        let all = ids(&m, &q(&[], &[]));
        assert_eq!(all, vec![1, 2, 3, 10, 11, 12, 30]);
        assert!(Filter::parse("nonsense").is_err());
        let lim = Query { limit: Some(2), ..q(&[], &[]) };
        assert_eq!(ids(&m, &lim), vec![1, 2]);
    }

    #[test]
    fn filter_value_changed_after_parse_is_used() {
        let m = model();
        let r = RecordBuilder::new(&m, NeededFields::all()).record(&m.get(10).unwrap());
        let mut f = Filter::parse("name=W2").unwrap();
        assert!(!f.matches(&r));
        f.value = "w1".into();
        assert!(f.matches(&r));
        f.op = FilterOp::Le;
        assert!(f.matches(&r));
        f.op = FilterOp::Lt;
        assert!(!f.matches(&r));
    }

    /// IFClite issue 12128: a property left blank passed `<5`.
    #[test]
    fn text_is_not_more_or_less_than_a_number() {
        let passes = |filter: &str, v: &FieldValue| Filter::parse(&format!("P.T{filter}")).unwrap().matches_value(Some(v));
        let text = |s: &str| FieldValue::Str(s.into());
        for filter in ["<5", "<=5", ">5", ">=5", ">-1", "<'5'"] {
            for v in [text(""), text("  "), text("n/a"), text("5 m"), FieldValue::Json("[1,2]".into())] {
                assert!(!passes(filter, &v), "{v:?} {filter}");
            }
        }
        assert!(passes("<5", &text("4.5")) && passes("<5", &FieldValue::Num(4.0)) && !passes("<5", &text("10")));
        // equality and an order of texts are as before
        assert!(passes("!=5", &text("")) && passes("=5*", &text("5 m")));
        assert!(passes("<b", &text("A")) && passes(">=2024-05-01", &text("2024-06-30")) && passes("<EI30", &text("")));
    }

    #[test]
    fn globs() {
        assert!(wildcard("ifcwallstandardcase", "ifcwall*"));
        assert!(wildcard("abc", "a?c"));
        assert!(!wildcard("abc", "a?d"));
        assert!(wildcard("", "*"));
    }
}
