//! Rule-based data validation for IFC models.
//!
//! A rule is a **formula** that must be true for every element it applies
//! to, the way a checker writes it in a spreadsheet or a Revit formula:
//!
//! ```text
//! [Pset_WallCommon.FireRating] in ('EI60', 'EI90', 'EI120')
//! [Tag] =~ '^D-\d{3}$'
//! IF([Pset_DoorCommon.IsExternal], [Pset_DoorCommon.ThermalTransmittance] <= 1.8, true)
//! [Type].[Identity Data].[Type Mark] != ''
//! [Host].[Pset_WallCommon.FireRating] != '' implies [Pset_DoorCommon.FireRating] != ''
//! count([Ports], not exists([ConnectedTo])) == 0
//! is_unique([Identity Data].[Mark])
//! convert([Dimensions].[Width], 'mm') between 800 and 1200
//! ```
//!
//! * **Fields** in brackets: built-in fields (`[Name]`, `[GlobalId]`,
//!   `[Tag]`, `[Class]`), `[Pset.Property]` (dots in names are fine),
//!   `[Set].[Property]`, a property name in any set (`[Mark]`),
//!   `[#8]` (attribute by position), and named attributes
//!   (`[Storey].[Elevation]`, `[OverallWidth]`).
//! * **Relations** lead to other elements: `[Type]`, `[Host]`,
//!   `[Openings]`, `[Fillings]`, `[Storey]`, `[Space]`, `[Systems]`,
//!   `[Ports]`, `[ConnectedTo]`, `[Materials]`, `[Classifications]`,
//!   `[Parent]`, `[Parts]`, ... and are followed with `.`:
//!   `[Host].[Type].[Name]`. An element compares and prints as its name.
//! * **Regular expressions**: `=~` / `!~`, `matches`, `capture`,
//!   `regex_replace`, `regex_split`, `regex_count`, with flags `i m s x U`.
//!   They use the `regex` crate: linear time, no catastrophic
//!   backtracking. A constant pattern is compiled once per run.
//! * **Lists** of related elements: `any`, `all`, `none`, `count`,
//!   `filter`, `map`, `sum`, `avg`, `first`, with `it` and the item's fields.
//! * **Aggregates** over a rule's elements: `count_of`, `is_unique`,
//!   `distinct_of`, `sum_of`, `min_of`, `max_of`, `avg_of`.
//! * **Missing values** are `null`: comparisons with `null` are `null`, and
//!   a check that ends `null` fails as *missing*, never passes by accident.
//!
//! The run builds only the indices the rules read, checks every element
//! once against every rule of its type, in parallel, and reports per rule
//! the counts, the failing elements with the values the check read, the
//! rules whose scope was empty, and the fields no element had (a misspelt
//! property name).
//!
//! ```
//! use ifcnext::Model;
//! use ifcnext_validate::{validate, Options, RuleSet};
//!
//! let ifc = "ISO-10303-21;HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');\
//! FILE_SCHEMA(('IFC4'));ENDSEC;DATA;\
//! #1=IFCDOOR('0aS3BCk291UvhgP2a6eflL',$,'D1',$,$,$,$,'D-001',$,$,$,$,$);\
//! #2=IFCDOOR('1aS3BCk291UvhgP2a6eflL',$,'D2',$,$,$,$,'X9',$,$,$,$,$);\
//! ENDSEC;END-ISO-10303-21;";
//! let m = Model::from_bytes(ifc.as_bytes().to_vec()).unwrap();
//! let rules = RuleSet::parse(r"IfcDoor: [Tag] =~ '^D-\d{3}$'").unwrap();
//! let report = validate(&m, &rules, &Options::default());
//! assert_eq!(report.rules[0].failed, 1);
//! assert_eq!(report.rules[0].failures[0].name.as_deref(), Some("D2"));
//! ```

pub mod compile;
pub mod eval;
mod function;
pub mod graph;
pub mod ids;
pub mod only;
pub mod quality;
pub mod report;
pub mod rule;
pub mod run;
pub mod schema;
pub mod syntax;
pub mod table;
pub mod units;
pub mod value;
mod xlsx;

pub use compile::{function_names, Formula};
pub use eval::text::is_global_id;
pub use report::{csv_cell, Failure, Outcome, Report, RuleReport, Status};
pub use rule::{Problem, Rule, RuleError, RuleSet, Scope, Severity};
pub use run::{evaluate, validate, Evaluation, Options};
pub use quality::check_quality;
pub use schema::check_schema;
pub use syntax::SyntaxError;
pub use value::{Value, V};

use serde_json::Value as J;

impl Options {
    /// Options from JSON: `max_failures`, `values` (`false` to leave the
    /// values out), `ids`, `rules` (ids to run), `severity` (the least
    /// severe level to run).
    pub fn from_json(v: &J) -> Result<Options, String> {
        let mut o = Options::default();
        let Some(obj) = v.as_object() else { return Ok(o) };
        if let Some(x) = obj.get("max_failures").filter(|x| !x.is_null()) {
            o.max_failures = Some(x.as_u64().ok_or("max_failures is a whole number")? as usize);
        }
        if let Some(x) = obj.get("values").filter(|x| !x.is_null()) {
            o.no_values = !x.as_bool().ok_or("values is true or false")?;
        }
        if let Some(x) = obj.get("ids").filter(|x| !x.is_null()) {
            let a = x.as_array().ok_or("ids is a list of STEP ids")?;
            o.ids = Some(a.iter().map(|i| i.as_u64().or_else(|| i.as_str().and_then(|s| s.trim_start_matches('#').parse().ok())).ok_or("ids is a list of STEP ids")).collect::<Result<_, _>>()?);
        }
        if let Some(x) = obj.get("only").or(obj.get("rule_ids")).filter(|x| !x.is_null()) {
            let a = x.as_array().ok_or("only is a list of rule ids")?;
            o.only = Some(a.iter().map(|i| i.as_str().map(str::to_string).ok_or("only is a list of rule ids")).collect::<Result<_, _>>()?);
        }
        if let Some(x) = obj.get("severity").filter(|x| !x.is_null()) {
            o.min_severity = Some(x.as_str().and_then(Severity::parse).ok_or("severity is \"error\", \"warning\" or \"info\"")?);
        }
        Ok(o)
    }
}

/// Check a formula without a model: `Ok` with the fields it reads, or
/// every problem with its place.
pub fn check_formula(src: &str) -> Result<Vec<String>, Box<Problem>> {
    match Formula::compile(src) {
        Ok(f) => {
            let mut v: Vec<String> = Vec::new();
            for a in f.fields() {
                if !v.contains(a) {
                    v.push(a.clone());
                }
            }
            Ok(v)
        }
        Err(e) => {
            let (line, col) = e.line_col(src);
            let snippet = e.render(src).split_once('\n').map(|x| x.1.to_string());
            Err(Box::new(Problem { rule: None, field: None, message: e.message, line: Some(line), column: Some(col), snippet }))
        }
    }
}
