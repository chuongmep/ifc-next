//! The four tables of the data formats, produced row by row from the model.
//!
//! `elements` and `properties` come from the element query of the core
//! ([`ifcnext::query`]): records are built in parallel batches, in id order,
//! so memory stays bounded on large files. The property columns of the wide
//! layout and the unit of each property are found in a first pass over the
//! same records.

use crate::unique::UniqueNames;
use crate::{Error, Options, Result, Table};
use ifcnext::query::{Query, Record, FieldValue, FIELDS};
use ifcnext::{meta, units::Units, FxMap, Model};
use rayon::prelude::*;
use std::sync::OnceLock;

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
    let mut names = UniqueNames::ignoring_case();
    for c in cols.iter_mut() {
        c.name = names.claim(c.name.clone(), &c.name, |n| format!("{}_{n}", c.name));
    }
}

/// The value of a `Set.Property` field: the set and property joined by a dot
/// at any place (set names may contain dots), exact first, then ignoring case.
fn prop_value<'r>(r: &'r Record, field: &str) -> Option<&'r FieldValue> {
    let splits = |set: &str, p: &str, ci: bool| {
        set.len() + 1 + p.len() == field.len()
            && field.as_bytes().get(set.len()) == Some(&b'.')
            && field.get(..set.len()).is_some_and(|a| if ci { a.eq_ignore_ascii_case(set) } else { a == set })
            && field.get(set.len() + 1..).is_some_and(|b| if ci { b.eq_ignore_ascii_case(p) } else { b == p })
    };
    r.props.iter().find(|(s, p, _)| splits(s, p, false)).or_else(|| r.props.iter().find(|(s, p, _)| splits(s, p, true))).map(|x| &x.2)
}

/// What the values of one property were across all records: the column type is
/// boolean or real when every value was (and a real holds it), text otherwise.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    bools: bool,
    nums: bool,
    texts: bool,
}

impl Seen {
    fn add(&mut self, v: &FieldValue) {
        match v {
            FieldValue::Null => {}
            FieldValue::Bool(_) => self.bools = true,
            FieldValue::Num(_) => self.nums = true,
            // a column of reals would round it
            FieldValue::Int(_) | FieldValue::Str(_) | FieldValue::Json(_) => self.texts = true,
        }
    }
    fn merge(&mut self, other: Seen) {
        self.bools |= other.bools;
        self.nums |= other.nums;
        self.texts |= other.texts;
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
    /// The columns of `elements` that show a property: by set, then by property.
    property_columns: FxMap<String, FxMap<String, usize>>,
    /// The fields that may have a unit.
    unit_fields: Vec<String>,
    /// Unit of each `Pset.Property` field that has one: found when a format first asks.
    units: OnceLock<FxMap<String, String>>,
    /// The property sets of each object, when a value may be in a unit that cannot be
    /// converted to the one of its field.
    sets_apart: Option<(Units, FxMap<u64, Vec<u64>>)>,
    source: Option<String>,
    /// The columns of `elements` were chosen (`select`).
    selected: bool,
    /// Numbers and booleans stay what they are in a column of text, for a format whose cells have
    /// a type each (Excel); elsewhere a column has one type.
    pub typed_cells: bool,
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

/// The fields of `select`: built-ins by their own name, a field asked for twice once.
fn canonical_fields(select: &[String]) -> Vec<String> {
    let mut fields: Vec<String> = Vec::new();
    for f in select {
        let f = builtin(f).map(str::to_string).unwrap_or_else(|| f.clone());
        if !fields.contains(&f) {
            fields.push(f);
        }
    }
    fields
}

/// What a first pass over the records found about the properties.
#[derive(Default)]
struct PropertyScan {
    /// By (set, property) as written in the model: `Pset.X` and `pset.x` are two columns.
    by_property: FxMap<(String, String), Seen>,
    /// By `Set.Property` field the options select.
    by_field: FxMap<String, Seen>,
}

impl PropertyScan {
    /// Look at the `fields` of each record and, with `every_property`, at all its properties.
    fn run(m: &Model, query: &Query, every_property: bool, fields: &[String]) -> Result<PropertyScan> {
        // names are borrowed until the end: most are met thousands of times
        type Found<'r> = (FxMap<(&'r str, &'r str), Seen>, FxMap<&'r str, Seen>);
        let look = |records: &[Record], scan: &mut PropertyScan| {
            let found: Vec<Found> = records
                .par_chunks(1 << 9)
                .map(|records| {
                    let mut found = Found::default();
                    for r in records {
                        if every_property {
                            r.props.iter().for_each(|(set, name, v)| found.0.entry((set, name)).or_default().add(v));
                        }
                        for f in fields {
                            if let Some(v) = prop_value(r, f) {
                                found.1.entry(f).or_default().add(v);
                            }
                        }
                    }
                    found
                })
                .collect();
            for (properties, fields) in found {
                properties.into_iter().for_each(|((set, name), seen)| scan.by_property.entry((set.to_string(), name.to_string())).or_default().merge(seen));
                fields.into_iter().for_each(|(f, seen)| scan.by_field.entry(f.to_string()).or_default().merge(seen));
            }
        };
        let mut scan = PropertyScan::default();
        query.run_batches(m, 1 << 14, |records| {
            look(records, &mut scan);
            true
        })?;
        Ok(scan)
    }

    /// A column per property, sorted by name.
    fn property_columns(&self) -> Vec<Column> {
        let mut found: Vec<(String, &(String, String), ColType)> = self.by_property.iter().map(|(k, seen)| (format!("{}.{}", k.0, k.1).to_ascii_lowercase(), k, seen.ty())).collect();
        found.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
        found.into_iter().map(|(_, (set, name), ty)| Column::prop(set, name, ty)).collect()
    }

    /// The column of a selected field.
    fn selected_column(&self, field: &str) -> Column {
        let ty = match builtin(field) {
            Some(b) => builtin_type(b),
            None => self.by_field.get(field).map_or(ColType::Text, |seen| seen.ty()),
        };
        Column::new(field, ty)
    }
}

impl<'m> Dataset<'m> {
    /// The rows `o` selects. `wide`: one column per property in `elements`;
    /// `tables`: the tables that will be written (a first pass over the records
    /// runs only when property columns or units are needed).
    pub fn new(m: &'m Model, o: &Options, wide: bool, tables: &[Table]) -> Result<Dataset<'m>> {
        let props = o.properties;
        let select = o.select.as_deref().map(canonical_fields);
        let selected_props: Vec<String> = select.iter().flatten().filter(|f| builtin(f).is_none()).cloned().collect();
        let has_elements = tables.contains(&Table::Elements);
        let has_property_columns = props && wide && select.is_none();
        let needs_every_property = (props && tables.contains(&Table::Properties)) || (has_property_columns && has_elements);

        // the query: all fields when every property is needed, else only the built-ins and the selected ones
        let query_fields = || FIELDS.iter().map(|f| f.to_string()).chain(selected_props.iter().cloned()).collect();
        let query = Query { types: o.types.clone(), filters: o.parsed_filters()?, select: if needs_every_property { None } else { Some(query_fields()) }, limit: None };
        let scan = if needs_every_property || (has_elements && !selected_props.is_empty()) {
            PropertyScan::run(m, &query, needs_every_property, &selected_props)?
        } else {
            PropertyScan::default()
        };

        let property_columns = scan.property_columns();
        let unit_fields: Vec<String> = if props { property_columns.iter().map(Column::field).chain(selected_props.iter().cloned()).collect() } else { Vec::new() };
        let units = Units::of(m);
        let sets_apart = (props && tables.contains(&Table::Properties) && meta::has_units_apart(m, &units)).then(|| (units, meta::pset_index(m)));
        let mut elements: Vec<Column> = match &select {
            Some(fields) => fields.iter().filter(|f| props || builtin(f).is_some()).map(|f| scan.selected_column(f)).collect(),
            None => FIELDS.iter().map(|f| Column::new(f, builtin_type(f))).collect(),
        };
        if has_property_columns {
            elements.extend(property_columns);
        }
        unique_names(&mut elements);
        if elements.is_empty() {
            return Err(Error::option("select lists only property columns, and properties are off"));
        }
        let mut property_columns: FxMap<String, FxMap<String, usize>> = FxMap::default();
        for (i, c) in elements.iter().enumerate() {
            if let Src::Prop(set, name) = &c.src {
                property_columns.entry(set.clone()).or_default().insert(name.clone(), i);
            }
        }
        Ok(Dataset { m, query, props, elements, property_columns, unit_fields, units: OnceLock::new(), sets_apart, source: o.source.clone(), selected: select.is_some(), typed_cells: false })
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
        self.units().get(&c.field()).map(String::as_str)
    }

    /// The unit of each field that has one, found the first time.
    ///
    /// Found before it is set, not in `get_or_init`: `field_units` reads the sets in
    /// parallel, and a thread that waits for them may meanwhile take up other rows,
    /// which need the units too: it would wait for itself forever (two threads may
    /// then both find them; they get the same units).
    pub fn units(&self) -> &FxMap<String, String> {
        if let Some(units) = self.units.get() {
            return units;
        }
        let units = if self.unit_fields.is_empty() { FxMap::default() } else { meta::field_units(self.m, &Units::of(self.m), &self.unit_fields).into_iter().collect() };
        self.units.get_or_init(|| units)
    }

    /// Each row of `table`, in order; `f` returns an error to stop.
    pub fn rows(&self, table: Table, mut f: impl FnMut(&[Cell]) -> Result<()>) -> Result<()> {
        match table {
            Table::Elements => self.batches(|records| {
                // about as many cells at a time, however many columns there are
                const CELLS: usize = 1 << 19;
                records.chunks((CELLS / self.elements.len().max(1)).max(1)).try_for_each(|records| {
                    let rows: Vec<Vec<Cell>> = records.par_iter().map(|r| self.element_cells(r)).collect();
                    rows.iter().try_for_each(|cells| f(cells))
                })
            }),
            Table::Properties => self.batches(|records| {
                let mut res = Ok(());
                for r in records {
                    self.rows_of(table, r, &mut |cells| {
                        if res.is_ok() {
                            res = f(cells);
                        }
                    });
                }
                res
            }),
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

    /// The matching records, many at a time: fewer when each has properties.
    pub fn batches(&self, mut f: impl FnMut(&[Record]) -> Result<()>) -> Result<()> {
        let mut res = Ok(());
        self.query.run_batches(self.m, 64 * self.stretch(), |records| {
            res = f(records);
            res.is_ok()
        })?;
        res
    }

    /// Records worth a task of their own.
    pub fn stretch(&self) -> usize {
        if self.props {
            1 << 8
        } else {
            1 << 10
        }
    }

    /// The rows of `table` (`elements` or `properties`) that `r` has.
    pub fn rows_of(&self, table: Table, r: &Record, f: &mut dyn FnMut(&[Cell])) {
        if table == Table::Elements {
            return f(&self.element_cells(r));
        }
        if !self.props {
            return;
        }
        let units = self.units();
        // values that cannot be converted to the unit of their field: each in its own
        let own = self.sets_apart.as_ref().map(|(units, sets)| meta::given_units(self.m, sets, units, r.id));
        for (set, name, v) in &r.props {
            let number = match v {
                FieldValue::Num(n) if n.is_finite() => Cell::Real(*n),
                FieldValue::Int(i) => Cell::Real(*i as f64),
                _ => Cell::Null,
            };
            let value = if *v == FieldValue::Null { Cell::Null } else { Cell::Text(v.to_text()) };
            let unit = match (&own, v) {
                // a text has none, whatever the others are in
                (_, FieldValue::Null | FieldValue::Str(_) | FieldValue::Bool(_)) => None,
                (Some(own), _) => own.iter().find(|u| u.0 == *set && u.1 == *name).map(|u| &u.2),
                (None, _) => units.get(&format!("{set}.{name}")),
            };
            let unit = unit.map_or(Cell::Null, |u| Cell::Text(u.clone()));
            f(&[Cell::Int(r.id as i64), Cell::Text(set.clone()), Cell::Text(name.clone()), value, number, unit]);
        }
    }

    /// How many rows [`Dataset::rows_of`] gives.
    pub fn count_of(&self, table: Table, r: &Record) -> u64 {
        match table {
            Table::Elements => 1,
            _ if self.props => r.props.len() as u64,
            _ => 0,
        }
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
        let cell = |c: &Column, v: Option<&FieldValue>| match v {
            None | Some(FieldValue::Null) => Cell::Null,
            Some(v) => match (c.ty, v) {
                (ColType::Int, FieldValue::Num(n)) => Cell::Int(*n as i64),
                (ColType::Real, FieldValue::Num(n)) if n.is_finite() => Cell::Real(*n),
                (ColType::Real, FieldValue::Num(_)) => Cell::Null,
                (ColType::Bool, FieldValue::Bool(b)) => Cell::Bool(*b),
                // numbers and text in one column: a spreadsheet can add up the numbers all the same
                (_, FieldValue::Num(n)) if self.typed_cells && n.is_finite() => Cell::Real(*n),
                (_, FieldValue::Bool(b)) if self.typed_cells => Cell::Bool(*b),
                (_, v) => Cell::Text(v.to_text()),
            },
        };
        let mut cells: Vec<Cell> = self
            .elements
            .iter()
            .map(|c| match &c.src {
                // the id as it is: the record's field is an f64, inexact past 2^53
                Src::Field(f) if f == "id" => Cell::Int(r.id as i64),
                Src::Field(f) if builtin(f).is_some() => cell(c, r.get(f)),
                Src::Field(f) => cell(c, prop_value(r, f)),
                Src::Prop(..) => Cell::Null,
            })
            .collect();
        // each property to its column; backwards, so that the first of two stays
        if !self.property_columns.is_empty() {
            for (set, name, v) in r.props.iter().rev() {
                if let Some(&i) = self.property_columns.get(set).and_then(|names| names.get(name)) {
                    cells[i] = cell(&self.elements[i], Some(v));
                }
            }
        }
        cells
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
