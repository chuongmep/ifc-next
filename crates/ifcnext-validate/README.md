# ifcnext-validate

Rule-based data checks for IFC models, part of [ifc-open-next](https://github.com/chuongmep/ifc-open-next).
A rule is a formula over an element's attributes, properties and relations; the
engine runs a whole rule set in one pass over the model, in parallel.

```rust
use ifcnext::Model;
use ifcnext_validate::{validate, Options, RuleSet};

let m = Model::open("model.ifc")?;
let rules = RuleSet::parse(r#"[
  "IfcDoor, IfcWindow: exists([Identity Data].[Mark])",
  {"id": "D-02", "types": "IfcDoor", "if": "exists([Host])",
   "check": "rank([Pset_DoorCommon.FireRating], 'EI30,EI60,EI90') >= rank([Host].[Pset_WallCommon.FireRating], 'EI30,EI60,EI90')",
   "message": "{[Name]} is {[Pset_DoorCommon.FireRating]} in a {[Host].[Pset_WallCommon.FireRating]} wall"},
  {"types": "IfcDoor", "check": "is_unique([Tag])", "severity": "warning"}
]"#)?;
let report = validate(&m, &rules, &Options::default());
println!("{}", report.to_text(10));
std::process::exit(if report.ok() { 0 } else { 1 });
```

The same rules run from the command line (`ifcnext validate model.ifc --rules rules.json`),
the HTTP server, the MCP server, the browser package and every SDK.

## The IFC schema

`check_schema(&model, &options)` checks a model against the standard itself, with the same report:
entities, attribute types, list sizes, inverse and unique constraints, and the WHERE rules with
the functions they call (`ifcnext validate model.ifc --schema`). The rules in `src/schema/*.txt` are
translated from the EXPRESS files of buildingSMART (IFC4 ADD2 TC1, IFC4X3 ADD2) by
`tools/gen_rules.py`; `src/schema/eval.rs` evaluates them. The EXPRESS file of IFC2X3 reserves all rights, so its rules
are not included: for IFC2X3 the WHERE rules, inverse attributes and list sizes are not checked, and
the report says so.

`check_quality(&model, &options)` finds what is valid IFC and may be wrong all the same (`--quality`): stated volumes
against the shapes, shapes that cannot be built, elements far away, units that are not declared, types of another
class, geometry that nothing uses and the heaviest elements.

Sets with a standard name (`Pset_*`, `Qto_*`) are compared with the definitions of buildingSMART:
1,590 sets in the three schemas, written to `src/schema/psets/*.txt` by `tools/gen_psets.py` and
public as `schema::psets::templates(schema)`. A difference is a warning.

## Formulas

| | |
|---|---|
| Fields | `[Name]`, `[Tag]`, `[GlobalId]`, `[Class]`, `[OverallWidth]`, `[#8]` (attribute 8) |
| Properties | `[Pset_WallCommon.FireRating]`, `[Identity Data].[Mark]`, `[Mark]` (any set), `prop('Set.With.Dots', 'P')` |
| Relations | `[Type]`, `[Host]`, `[Openings]`, `[Fillings]`, `[Storey]`, `[Space]`, `[System]`, `[Ports]`, `[ConnectedTo]`, `[Materials]`, `[Classification]`, `[Parent]`, `[Parts]`, ... and their fields: `[Host].[Name]`, `[Type][Type Mark]` |
| Operators | `+ - * / % ^`, `&` (join text), `== != < <= > >=`, `=~ !~` (regex), `and or xor not implies`, `in`, `between`, `is null`, `is empty` |
| Regex | `matches(x, pat, 'imsx')`, `capture`, `captures`, `regex_replace`, `regex_split`, `regex_count`, `regex_findall`, `regex_escape`; `Regex()` / `IsMatch()` ignore case |
| Lists | `count`, `any`, `all`, `none`, `first`, `filter`, `map`, `sum`, `avg`, `minby`, `maxby` with a test on `it` (or the fields of each element), `outer` for the element checked |
| Over the scope | `count_of`, `is_unique`, `distinct_of`, `sum_of`, `min_of`, `max_of`, `avg_of` |
| Model | `elements('IfcSpace', test)`, `schema()`, `unit('length')`, `convert(x, 'm')` |

A missing value is `null`: comparisons with it are `null`, `and`/`or` follow
three-valued logic, and an element whose check is `null` is reported as
*missing*, not as passed. `function_names()` lists every function; misspelt
names and fields get a suggestion and a caret under the mistake.

Rules can also be written without formulas, as a table with one condition per row (CSV or
TSV, as Excel saves it):

```text
Rule ID,Rule name,Severity,Logic,Property,Predicate,Value,Unit
D-01,Doors are wide enough,error,WHERE,Class,equals,IfcDoor,
,,,CHECK,OverallWidth,at least,813,mm
```

or as the same conditions in JSON: `"check": {"property": "OverallWidth", "op": "at least",
"value": 813, "unit": "mm"}`.

Sample rule sets, run on real Revit exports, are in [`rules/`](rules/); a check table is in
[`examples/validate/checks.csv`](../../examples/validate/checks.csv).

## License

LGPL-3.0-or-later.
