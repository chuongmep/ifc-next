//! The four tables of the data formats, produced row by row from the model.
//!
//! `elements` and `properties` come from the element query of the core
//! ([`ifcnext::query`]): records are built in parallel batches, in id order,
//! so memory stays bounded on large files. The property columns of the wide
//! layout and the unit of each property are found in a first pass over the
//! same records.

use crate::{Error, Options, Result, Table};
use ifcnext::query::{Filter, Query, Record, Val, FIELDS};
use ifcnext::{meta, units::Units, FxMap, Model};

/// A cell value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Cell {
    Null,
    Int(i64),
    Real(f64),
    Bool(bool),
    Text(String),
}

impl Cell {
    /// Plain text (CSV, TSV, XER): empty for null.
    pub fn text(&self) -> String {
        match self {
            Cell::Null => String::new(),
            Cell::Int(i) => i.to_string(),
            Cell::Real(r) if r.is_finite() => real(*r),
            Cell::Real(_) => String::new(),
            Cell::Bool(b) => b.to_string(),
            Cell::Text(s) => s.clone(),
        }
    }

    /// JSON value.
    pub fn json(&self) -> String {
        match self {
            Cell::Null => "null".into(),
            Cell::Int(i) => i.to_string(),
            Cell::Real(r) if r.is_finite() => real(*r),
            Cell::Real(_) => "null".into(),
            Cell::Bool(b) => b.to_string(),
            Cell::Text(s) => meta::json_str(s),
        }
    }
}

/// A finite number as text, the shortest that reads back the same: with an
/// exponent when very large or small (`1e300`, not 301 digits), and `0` for `-0`.
pub(crate) fn real(r: f64) -> String {
    let a = r.abs();
    if a == 0.0 {
        "0".into()
    } else if !(1e-5..1e16).contains(&a) {
        format!("{r:e}")
    } else {
        format!("{r}")
    }
}

/// A column's type, the same in every format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColType {
    /// 64-bit integer.
    Int,
    /// 64-bit float.
    Real,
    /// Boolean.
    Bool,
    /// UTF-8 text.
    Text,
}

/// A column: name and type, and where its value comes from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Column {
    /// Unique in its table, also ignoring case (SQLite's names are case-insensitive).
    pub name: String,
    pub ty: ColType,
    src: Src,
}

/// Where a column's value comes from.
#[derive(Clone, Debug, PartialEq)]
enum Src {
    /// A built-in field, or a `Set.Property` the options selected.
    Field(String),
    /// One property set and property, matched exactly.
    Prop(String, String),
}

impl Column {
    fn new(name: &str, ty: ColType) -> Column {
        Column { name: name.to_string(), ty, src: Src::Field(name.to_string()) }
    }

    fn prop(set: &str, prop: &str, ty: ColType) -> Column {
        Column { name: format!("{set}.{prop}"), ty, src: Src::Prop(set.to_string(), prop.to_string()) }
    }

    /// The field it shows (`Pset_WallCommon.FireRating`), before any renaming.
    fn field(&self) -> String {
        match &self.src {
            Src::Field(f) => f.clone(),
            Src::Prop(set, p) => format!("{set}.{p}"),
        }
    }
}

/// Make column names unique, ignoring case: a repeat gets `_2`, `_3`, ...
fn unique_names(cols: &mut [Column]) {
    let mut used: FxMap<String, ()> = FxMap::default();
    for c in cols.iter_mut() {
        if used.contains_key(&c.name.to_lowercase()) {
            let mut n = 2;
            while used.contains_key(&format!("{}_{n}", c.name).to_lowercase()) {
                n += 1;
            }
            c.name = format!("{}_{n}", c.name);
        }
        used.insert(c.name.to_lowercase(), ());
    }
}

/// The value of a `Set.Property` field: the set and property joined by a dot
/// at any place (set names may contain dots), exact first, then ignoring case.
fn prop_value<'r>(r: &'r Record, field: &str) -> Option<&'r Val> {
    let splits = |set: &str, p: &str, ci: bool| {
        set.len() + 1 + p.len() == field.len()
            && field.as_bytes().get(set.len()) == Some(&b'.')
            && field.get(..set.len()).is_some_and(|a| if ci { a.eq_ignore_ascii_case(set) } else { a == set })
            && field.get(set.len() + 1..).is_some_and(|b| if ci { b.eq_ignore_ascii_case(p) } else { b == p })
    };
    r.props.iter().find(|(s, p, _)| splits(s, p, false)).or_else(|| r.props.iter().find(|(s, p, _)| splits(s, p, true))).map(|x| &x.2)
}

/// What the values of one property were across all records: the column type is
/// boolean or real when every value was, text otherwise.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    bools: bool,
    nums: bool,
    texts: bool,
}

impl Seen {
    fn add(&mut self, v: &Val) {
        match v {
            Val::Null => {}
            Val::Bool(_) => self.bools = true,
            Val::Num(_) => self.nums = true,
            Val::Str(_) | Val::Json(_) => self.texts = true,
        }
    }
    fn ty(self) -> ColType {
        match (self.bools, self.nums, self.texts) {
            (true, false, false) => ColType::Bool,
            (false, true, false) => ColType::Real,
            _ => ColType::Text,
        }
    }
}

/// The data of one model, as the options select it.
pub(crate) struct Dataset<'m> {
    m: &'m Model,
    query: Query,
    props: bool,
    /// Columns of `elements` and, for each, where its value comes from.
    elements: Vec<Column>,
    /// Unit of each `Pset.Property` field that has one.
    units: FxMap<String, String>,
    source: Option<String>,
    /// The columns of `elements` were chosen (`select`).
    selected: bool,
}

/// Every built-in field is text but `id`.
fn builtin_type(f: &str) -> ColType {
    if f == "id" {
        ColType::Int
    } else {
        ColType::Text
    }
}

/// The canonical name of a built-in field (`Name` → `name`), if `f` is one.
fn builtin(f: &str) -> Option<&'static str> {
    FIELDS.iter().copied().find(|b| b.eq_ignore_ascii_case(f))
}

impl<'m> Dataset<'m> {
    /// The rows `o` selects. `wide`: one column per property in `elements`;
    /// `tables`: the tables that will be written (a first pass over the records
    /// runs only when property columns or units are needed).
    pub fn new(m: &'m Model, o: &Options, wide: bool, tables: &[Table]) -> Result<Dataset<'m>> {
        let filters = o.filters.iter().map(|f| Filter::parse(f).map_err(|e| Error::option(format!("bad filter {f:?}: {e}")))).collect::<Result<Vec<_>>>()?;
        let props = o.properties;
        // built-ins by their own name; a field asked for twice once
        let select: Option<Vec<String>> = o.select.as_ref().map(|s| {
            let mut v: Vec<String> = Vec::new();
            for f in s {
                let f = builtin(f).map(str::to_string).unwrap_or_else(|| f.clone());
                if !v.contains(&f) {
                    v.push(f);
                }
            }
            v
        });
        let want_props_table = props && tables.contains(&Table::Properties);
        let want_elements = tables.contains(&Table::Elements);
        // the query: all fields when properties are needed, else only the built-ins
        let mut fields: Vec<String> = FIELDS.iter().map(|s| s.to_string()).collect();
        if let Some(sel) = &select {
            for f in sel {
                if !fields.contains(f) {
                    fields.push(f.clone());
                }
            }
        }
        let need_all = want_props_table || (props && wide && want_elements && select.is_none());
        let query = Query { types: o.types.clone(), filters, select: if need_all { None } else { Some(fields) }, limit: None };

        // first pass: property columns and their types
        let sel_props: Vec<String> = select.iter().flatten().filter(|f| builtin(f).is_none()).cloned().collect();
        let scan_all = props && ((wide && want_elements && select.is_none()) || want_props_table);
        // (set, property) as written in the model: `Pset.X` and `pset.x` are two columns
        let mut seen: FxMap<(String, String), Seen> = FxMap::default();
        let mut order: Vec<(String, String)> = Vec::new();
        let mut seen_sel: FxMap<String, Seen> = FxMap::default();
        if scan_all || (want_elements && !sel_props.is_empty()) {
            query.run(m, |r| {
                if scan_all {
                    for (set, name, v) in &r.props {
                        let k = (set.clone(), name.clone());
                        match seen.get_mut(&k) {
                            Some(s) => s.add(v),
                            None => {
                                let mut s = Seen::default();
                                s.add(v);
                                order.push(k.clone());
                                seen.insert(k, s);
                            }
                        }
                    }
                }
                for f in &sel_props {
                    if let Some(v) = prop_value(r, f) {
                        seen_sel.entry(f.clone()).or_default().add(v);
                    }
                }
                true
            })?;
        }
        let joined = |k: &(String, String)| format!("{}.{}", k.0, k.1);
        order.sort_by(|a, b| joined(a).to_ascii_lowercase().cmp(&joined(b).to_ascii_lowercase()).then_with(|| a.cmp(b)));
        let sel_ty = |f: &str| seen_sel.get(f).map(|s| s.ty()).unwrap_or(ColType::Text);
        let mut elements: Vec<Column> = match &select {
            Some(sel) => sel.iter().filter(|f| props || builtin(f).is_some()).map(|f| Column::new(f, builtin(f).map(builtin_type).unwrap_or_else(|| sel_ty(f)))).collect(),
            None => {
                let mut c: Vec<Column> = FIELDS.iter().map(|f| Column::new(f, builtin_type(f))).collect();
                if props && wide {
                    c.extend(order.iter().map(|k| Column::prop(&k.0, &k.1, seen[k].ty())));
                }
                c
            }
        };
        unique_names(&mut elements);
        let unit_fields: Vec<String> = if props { order.iter().map(joined).chain(sel_props.iter().cloned()).collect() } else { Vec::new() };
        let units = if unit_fields.is_empty() { FxMap::default() } else { meta::field_units(m, &Units::of(m), &unit_fields).into_iter().collect() };
        if elements.is_empty() {
            return Err(Error::option("select lists only property columns, and properties are off"));
        }
        Ok(Dataset { m, query, props, elements, units, source: o.source.clone(), selected: select.is_some() })
    }

    /// The model.
    pub fn model(&self) -> &'m Model {
        self.m
    }

    /// The columns of `table`.
    pub fn columns(&self, table: Table) -> Vec<Column> {
        match table {
            Table::Elements => self.elements.clone(),
            Table::Properties => vec![
                Column::new("element_id", ColType::Int),
                Column::new("pset", ColType::Text),
                Column::new("name", ColType::Text),
                Column::new("value", ColType::Text),
                Column::new("number", ColType::Real),
                Column::new("unit", ColType::Text),
            ],
            Table::Tree => vec![
                Column::new("id", ColType::Int),
                Column::new("parent_id", ColType::Int),
                Column::new("depth", ColType::Int),
                Column::new("type", ColType::Text),
                Column::new("name", ColType::Text),
                Column::new("guid", ColType::Text),
            ],
            Table::Model => vec![Column::new("key", ColType::Text), Column::new("value", ColType::Text)],
        }
    }

    /// The unit of a property column (`Qto_WallBaseQuantities.Length` → `mm`).
    pub fn unit(&self, c: &Column) -> Option<&str> {
        self.units.get(&c.field()).map(String::as_str)
    }

    /// Each row of `table`, in order; `f` returns an error to stop.
    pub fn rows(&self, table: Table, mut f: impl FnMut(&[Cell]) -> Result<()>) -> Result<()> {
        match table {
            Table::Elements => self.records(|r| f(&self.element_cells(r))),
            Table::Properties => {
                if !self.props {
                    return Ok(());
                }
                let mut row = Vec::with_capacity(6);
                self.records(|r| {
                    for (set, name, v) in &r.props {
                        row.clear();
                        row.push(Cell::Int(r.id as i64));
                        row.push(Cell::Text(set.clone()));
                        row.push(Cell::Text(name.clone()));
                        row.push(if *v == Val::Null { Cell::Null } else { Cell::Text(v.to_text()) });
                        row.push(match v {
                            Val::Num(n) if n.is_finite() => Cell::Real(*n),
                            _ => Cell::Null,
                        });
                        let unit = self.units.get(&format!("{set}.{name}"));
                        row.push(unit.map(|u| Cell::Text(u.clone())).unwrap_or(Cell::Null));
                        f(&row)?;
                    }
                    Ok(())
                })
            }
            Table::Tree => {
                fn walk(n: &meta::Node, parent: Option<u64>, depth: i64, f: &mut dyn FnMut(&[Cell]) -> Result<()>) -> Result<()> {
                    let text = |s: &str| if s.is_empty() { Cell::Null } else { Cell::Text(s.to_string()) };
                    f(&[Cell::Int(n.id as i64), parent.map(|p| Cell::Int(p as i64)).unwrap_or(Cell::Null), Cell::Int(depth), Cell::Text(n.ty.clone()), text(&n.name), text(&n.guid)])?;
                    for c in &n.children {
                        walk(c, Some(n.id), depth + 1, f)?;
                    }
                    Ok(())
                }
                for root in self.m.tree() {
                    walk(&root, None, 0, &mut f)?;
                }
                Ok(())
            }
            Table::Model => {
                for (k, v) in self.facts() {
                    f(&[Cell::Text(k), Cell::Text(v)])?;
                }
                Ok(())
            }
        }
    }

    /// Each matching record (for JSON, which writes the record as it is).
    pub fn records(&self, mut f: impl FnMut(&Record) -> Result<()>) -> Result<()> {
        let mut err = None;
        self.query.run(self.m, |r| match f(r) {
            Ok(()) => true,
            Err(e) => {
                err = Some(e);
                false
            }
        })?;
        err.map_or(Ok(()), Err)
    }

    /// The fields JSON writes for an element: `None` for the whole record
    /// (built-in fields and the property sets nested under `props`).
    pub fn json_select(&self) -> Option<Vec<String>> {
        if !self.selected && self.props {
            return None;
        }
        Some(self.elements.iter().map(|c| c.field()).collect())
    }

    fn element_cells(&self, r: &Record) -> Vec<Cell> {
        // the record's properties by (set, property), once per record: no scan per column
        let by_prop: FxMap<(&str, &str), &Val> = if self.elements.iter().any(|c| matches!(c.src, Src::Prop(..))) {
            let mut m = FxMap::default();
            for (set, p, v) in &r.props {
                m.entry((set.as_str(), p.as_str())).or_insert(v);
            }
            m
        } else {
            FxMap::default()
        };
        self.elements
            .iter()
            .map(|c| {
                let v = match &c.src {
                    Src::Prop(set, p) => by_prop.get(&(set.as_str(), p.as_str())).copied(),
                    Src::Field(f) if builtin(f).is_some() => r.get(f),
                    Src::Field(f) => prop_value(r, f),
                };
                (c, v)
            })
            .map(|(c, v)| match v {
                // the id as it is: the record's field is an f64, inexact past 2^53
                _ if matches!(&c.src, Src::Field(f) if f == "id") => Cell::Int(r.id as i64),
                None | Some(Val::Null) => Cell::Null,
                Some(v) => match (c.ty, v) {
                    (ColType::Int, Val::Num(n)) => Cell::Int(*n as i64),
                    (ColType::Real, Val::Num(n)) if n.is_finite() => Cell::Real(*n),
                    (ColType::Real, Val::Num(_)) => Cell::Null,
                    (ColType::Bool, Val::Bool(b)) => Cell::Bool(*b),
                    (_, v) => Cell::Text(v.to_text()),
                },
            })
            .collect()
    }

    /// The `model` table: facts about the file.
    fn facts(&self) -> Vec<(String, String)> {
        let m = self.m;
        let h = &m.header;
        let mut v: Vec<(String, String)> = Vec::new();
        let mut put = |k: &str, s: String| {
            if !s.is_empty() {
                v.push((k.to_string(), s));
            }
        };
        put("generator", format!("ifcnext-convert {}", env!("CARGO_PKG_VERSION")));
        put("source", self.source.clone().unwrap_or_default());
        put("schema", m.schema());
        put("entities", m.len().to_string());
        put("file_size", m.file_size().to_string());
        let project = m.by_type("IFCPROJECT").next().and_then(|p| p.args().ok()).and_then(|a| a.get(2).and_then(|v| v.as_str()).map(|s| s.into_owned()));
        put("project", project.unwrap_or_default());
        put("file_name", h.name.clone());
        put("time_stamp", h.time_stamp.clone());
        put("author", h.author.iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join("; "));
        put("organization", h.organization.iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join("; "));
        put("originating_system", h.originating_system.clone());
        put("preprocessor_version", h.preprocessor_version.clone());
        put("description", h.description.iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join("; "));
        let mut units: Vec<(String, String)> = Units::of(m).all().map(|(t, s)| (t.to_string(), s.to_string())).collect();
        units.sort();
        for (t, s) in units {
            put(&format!("unit.{}", t.to_ascii_lowercase()), s);
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_text() {
        for (v, s) in [(1e300, "1e300"), (-2.5e-7, "-2.5e-7"), (-0.0, "0"), (0.1, "0.1"), (4000.0, "4000"), (123456.789, "123456.789"), (1e16, "1e16"), (9.5e15, "9500000000000000")] {
            assert_eq!(real(v), s);
            assert_eq!(real(v).parse::<f64>().unwrap(), if v == 0.0 { 0.0 } else { v });
        }
    }
}
