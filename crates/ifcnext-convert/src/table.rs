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
            Cell::Real(r) if r.is_finite() => format!("{r}"),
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
            Cell::Real(r) if r.is_finite() => format!("{r}"),
            Cell::Real(_) => "null".into(),
            Cell::Bool(b) => b.to_string(),
            Cell::Text(s) => meta::json_str(s),
        }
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

/// A column: name and type.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Column {
    pub name: String,
    pub ty: ColType,
}

impl Column {
    fn new(name: &str, ty: ColType) -> Column {
        Column { name: name.to_string(), ty }
    }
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
        let select: Option<Vec<String>> = o.select.as_ref().map(|s| s.iter().map(|f| builtin(f).map(str::to_string).unwrap_or_else(|| f.clone())).collect());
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
        let mut seen: FxMap<String, Seen> = FxMap::default();
        let mut order: Vec<String> = Vec::new();
        if scan_all || (want_elements && !sel_props.is_empty()) {
            query.run(m, |r| {
                if scan_all {
                    for (set, name, v) in &r.props {
                        let k = format!("{set}.{name}");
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
                    if let Some(v) = r.get(f) {
                        seen.entry(f.clone()).or_default().add(v);
                    }
                }
                true
            })?;
        }
        order.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()).then_with(|| a.cmp(b)));
        let ty_of = |f: &str| seen.get(f).map(|s| s.ty()).unwrap_or(ColType::Text);
        let elements: Vec<Column> = match &select {
            Some(sel) => sel.iter().filter(|f| props || builtin(f).is_some()).map(|f| Column::new(f, builtin(f).map(builtin_type).unwrap_or_else(|| ty_of(f)))).collect(),
            None => {
                let mut c: Vec<Column> = FIELDS.iter().map(|f| Column::new(f, builtin_type(f))).collect();
                if props && wide {
                    c.extend(order.iter().map(|f| Column::new(f, ty_of(f))));
                }
                c
            }
        };
        let unit_fields: Vec<String> = if props { order.iter().chain(sel_props.iter()).cloned().collect() } else { Vec::new() };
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
    pub fn unit(&self, field: &str) -> Option<&str> {
        self.units.get(field).map(String::as_str)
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
        Some(self.elements.iter().map(|c| c.name.clone()).collect())
    }

    fn element_cells(&self, r: &Record) -> Vec<Cell> {
        self.elements
            .iter()
            .map(|c| match r.get(&c.name) {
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
