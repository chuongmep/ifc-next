# Validate a model: an IDS file, a check table and a Revit health check

Three rule sets, run on any IFC model, from Python or from the command line:

| File | What it checks | Format |
|---|---|---|
| [`handover.ids`](handover.ids) | What an architectural model must carry at handover: elements on a storey, door fire ratings and widths, walls internal or external with materials, wall fire rating format, spaces with names and areas, no proxies | [IDS 1.0](https://github.com/buildingSMART/IDS) (buildingSMART), readable by other IDS tools |
| [`revit-health.json`](revit-health.json) | The health of a model exported from Revit: valid and unique GlobalIds, project structure, storeys, types, materials, U-values, a door rated for its wall, door widths, hosted doors and windows, unique space numbers, proxies, classification | ifcnext rules: formulas over attributes, properties and relations |
| [`checks.csv`](checks.csv) | Door widths, door width + height, window heights, door fire ratings, unique room numbers, U-values of external walls, wall materials, doors on a storey | A table, one condition per row, no formulas: open it in Excel, save as CSV |
| [`checks.xlsx`](checks.xlsx) | The same checks | The same table as an Excel workbook, read as it is: drop-down lists for Logic, Predicate, Unit and Severity, and a "How to" sheet |
| [`checks.json`](checks.json) | The same checks | JSON with named conditions (`{"property": "OverallWidth", "op": "at least", "value": 813, "unit": "mm"}`), for programs that write rules |
| [`mistakes.csv`](mistakes.csv) | Nothing: it shows the error messages | A table with ten common mistakes, each reported with its row, its column and how to fix it |

IDS covers one element at a time. The rule set does what IDS cannot: compare a door with
the wall it sits in (`[Host].[Pset_WallCommon.FireRating]`), find duplicates
(`is_unique([Name])`), count over the model, and give a severity and a message per rule.
All three run on the same engine, in one pass over the model.

## Checks as a table

`checks.csv` writes rules the way a spreadsheet would: one row per condition, the rows of a
rule one after the other. `WHERE` and `AND` rows choose the elements, `CHECK` rows (and `AND`
rows after one) are what they must have:

| Rule ID | Rule name | Severity | Logic | Property | Predicate | Value | Unit | Tolerance |
|---|---|---|---|---|---|---|---|---|
| CK-01 | Doors are wide enough | error | WHERE | Class | equals | IfcDoor | | |
| | | | CHECK | OverallWidth | at least | 813 | mm | |
| CK-06 | External walls have a U-value | warning | WHERE | Class | like | IfcWall* | | |
| | | | AND | Pset_WallCommon.IsExternal | equals | true | | |
| | | | CHECK | Pset_WallCommon.ThermalTransmittance | exists | | | |

- **Predicates:** exists, not exists, equals, not equals, greater than, at least, less than,
  at most, between (`2000..2400`), in list (`A; B`), not in list, contains, not contains,
  starts with, ends with, matches (a regular expression, written as is), like (`D-*`),
  equals property, unique, formula. Text compares without case, except `matches`.
- **Property:** an attribute (`OverallWidth`), `Set.Property` (`Identity Data.Mark`), a related
  element's (`@host.Pset_WallCommon.FireRating`, `@storey.Name`; `@materials.Name` passes when
  one material matches), or a formula (`[OverallWidth] + [OverallHeight]`).
- **Unit:** values are converted from the model's units first, so `813 mm` works on a model in
  feet. `Tolerance` is in the same unit.
- A failure says what was asked and what the element has:
  `OverallWidth must be at least 813 mm (is 723.9 mm)`. A `Message` column replaces it.
- The file can be tab-separated, or use `;` (then `0,8` is a decimal number), as Excel saves
  it in each locale, in UTF-8, UTF-16 ("Unicode text") or Windows-1252 ("CSV"). Lines starting
  with `#` are comments; `# name: ...` names the rule set.

### Three ways to write the same rules

The three files give the same report; pick the one your team edits best:

- **Excel** ([`checks.xlsx`](checks.xlsx)): `ifcnext validate model.ifc --rules checks.xlsx`.
  Every sheet whose first row names the columns (Property and Predicate at least) is a rule
  table; other sheets (instructions, lists) are left out. Dates, formulas and formatting in
  other cells do not matter: ifcnext reads the values Excel saved. `make_excel.py` builds a
  workbook from any CSV table (`python make_excel.py my.csv my.xlsx`, needs openpyxl).
- **CSV** ([`checks.csv`](checks.csv)): the same table as text, easy to diff and review in git.
- **JSON** ([`checks.json`](checks.json)): `"if"` and `"check"` take a condition or a list of
  them, with the same predicates; a `"check"` may also be a formula (see `revit-health.json`).

### When a rule file has a mistake

Run `ifcnext validate --rules FILE` without a model: it lists the rules it read, or every
mistake at once, each with where it is and how to fix it, and exits with 2. Nothing runs
until the file is right, so a typo never passes as "no issues":

```text
$ ifcnext validate --rules mistakes.csv
error: mistakes.csv:
row 2: unknown column "Mesage" (did you mean "Message"?) (columns: Rule ID, Rule name, ...)
rule M-01, row 3, Severity: "high": use error, warning or info
rule M-01, row 3, Value: "Door" is not an IFC class name (IfcDoor, IfcWall*, ...) (did you mean "IfcDoor"?)
rule M-01, row 4, Predicate: unknown predicate "at leest" (did you mean "at least"?): use exists, ...
rule M-02, row 6, Value: at least needs a number, not "wide"
rule M-03, row 8, Unit: unknown unit "milimeter" (did you mean "mm"?) (use mm, cm, m, ...)
rule M-03, row 9, Property: unknown relation @hots (did you mean "@host"?) (use @host, @type, ...)
rule M-04, row 11, Property: the formula does not compile: 1:1: unknown function "lenn" (did you mean "len"?)
  lenn([Name]) + 1
  ^^^^
rule M-05, row 12, Logic: "CHEK" (did you mean "CHECK"?): use WHERE (choose the elements), ...
rule M-05, row 13, Value: pattern 'D-(\d+' is not a valid regular expression: unclosed group
```

In an Excel workbook the place is `sheet "Rules", row 6, Predicate`; in JSON it is
`rule J2, check: condition 2, value`. A file that is empty, binary, an old `.xls` or has no
rule says so. When the rules are right but a name matches nothing in the model, the report
adds a note: `note: the model has no IFCDOR (did you mean "IFCDOOR"?)`, or
`note: [OverallWidht]: did you mean [OverallWidth]?`.

## From Python (the SDK)

```sh
python validate.py                                    # the sample apartment
python validate.py path/to/model.ifc                  # your model, the three rule sets
python validate.py model.ifc --rules handover.ids     # one rule set (repeatable)
python validate.py model.ifc --rules checks.csv       # a table saved from Excel
python validate.py model.ifc --rules checks.xlsx      # or the workbook itself
python validate.py model.ifc --severity error         # errors only
python validate.py model.ifc --try "[Host].[Name]" --types IfcDoor   # try a formula first
```

It prints a summary and writes `out/<model>.report.html` (one page, works offline),
`.json` and `.csv` (one row per failing element, for Excel). The exit code is 1 when a rule
of severity `error` fails, so the script can gate a CI job. The SDK calls it uses:

```python
import ifcnext

with ifcnext.open("model.ifc") as m:
    report = m.validate(None, rules_file="checks.xlsx")    # IDS, CSV, Excel, JSON or formulas
    for rule in report["rules"]:
        print(rule["id"], rule["status"], rule["passed"], "/", rule["applicable"])
        for f in rule["failures"]:
            print("  ", f["id"], f["name"], f["message"], f.get("values"))
    m.evaluate("convert([OverallWidth], 'mm')", types=["IfcDoor"])        # a formula's value per element
```

Until ifcnext with `validate` is on PyPI, `validate.py` uses the build of this repository:
`cargo build --release -p ifcnext-ffi` (it finds `target/release/ifcnext.dll`, `.so` or
`.dylib`, and `bindings/python`).

## From the command line (the CLI)

```sh
./validate-cli.sh path/to/model.ifc          # Linux, macOS, Git Bash
./validate-cli.ps1 path\to\model.ifc         # Windows PowerShell
```

Each step of the script is one plain `ifcnext` command, to copy into your own scripts:

```sh
ifcnext validate --check "convert([OverallWidth], 'mm') >= 813"       # does a formula compile?
ifcnext validate model.ifc --eval "[Host].[Name]" -t IfcDoor            # its value per element
ifcnext validate model.ifc --rules handover.ids                          # an IDS file
ifcnext validate model.ifc --rules checks.csv                            # a check table
ifcnext validate model.ifc --rules checks.xlsx                           # ... as an Excel workbook
ifcnext validate --rules checks.xlsx --rules checks.json                 # no model: check the files
ifcnext validate model.ifc --rules handover.ids --rules revit-health.json --max 5
ifcnext validate model.ifc --rules revit-health.json --severity error   # errors only
ifcnext validate model.ifc --rules revit-health.json --only RH-12       # one rule
ifcnext -f json validate model.ifc --rules handover.ids > report.json   # also -f csv
python html_report.py report.json                                        # the HTML page
```

`cargo build --release -p ifcnext-cli` builds the CLI; the scripts use
`target/release/ifcnext` when it is there, else `ifcnext` on the PATH.

## What the report says

```
FAIL error   HO-03  Doors are at least 0.813 m wide  (132/133 passed)
       #189734 IFCDOOR "Door-Passage-Single-Flush:26\" x 84\":1250146": attribute OverallWidth must be >= 0.813 m (is 0.7239 m)
FAIL error   RH-12  Spaces have a unique number, a name and a floor area  (94/146 passed)
       #287 IFCSPACE "13": space 13 'Retail 1' on L1 - Block 35: number used 2 time(s), area 165.2 m² — [Name] = 13; ...
```

- `PASS` / `FAIL` per rule, with how many of the elements it applies to passed.
- Each failing element: its STEP id, class and name, the message, and the values the check read.
- A check that reads a missing value counts as *missing*, not as passed.
- `note: no element in scope has a value for [...]` points at a misspelt field, or one the
  export left out (Revit's Reference View exports no `Identity Data`, for example).
- IDS values are in SI units: a model in feet or millimetres is converted before the
  comparison (`0.7239 m` above is a 2.375 ft door).

On Autodesk's Snowdon Towers sample (117 MB, 1.1 million entities, exported from Revit in
feet), the three rule sets run in about 0.2 s and find, among others, 26 room numbers used twice,
44 doors rated lower than the wall they sit in, 19 doors without a fire rating and 1451
generic proxies. On the sample apartment (`../web-embed/apartment.ifc`) they find two doors
narrower than 813 mm, windows higher than 900 mm and doors without fire ratings.

The rule language (functions, regular expressions, relations, aggregates) is described in
[Validate](https://ifcnext.org/docs/validate.html); the IDS facets it reads, in the same page.
