"""Build checks.xlsx from checks.csv: the same rules as an Excel workbook, with
drop-down lists for Logic, Predicate, Unit and Severity, and a sheet that
explains the columns. Needs openpyxl (pip install openpyxl).

    python make_excel.py                    # checks.csv -> checks.xlsx
    python make_excel.py my.csv my.xlsx     # your own table

ifcnext reads the workbook as it is (ifcnext validate model.ifc --rules checks.xlsx):
every sheet whose first row names the columns is a rule table; others are left out.
"""
from __future__ import annotations

import csv
import sys
from pathlib import Path

from openpyxl import Workbook
from openpyxl.styles import Alignment, Font, PatternFill
from openpyxl.worksheet.datavalidation import DataValidation

HERE = Path(__file__).resolve().parent
LOGIC = ["WHERE", "AND", "CHECK"]
PREDICATES = ["exists", "not exists", "equals", "not equals", "greater than", "at least", "less than", "at most",
              "between", "in list", "not in list", "contains", "not contains", "starts with", "ends with",
              "matches", "like", "equals property", "unique", "formula"]
UNITS = ["mm", "cm", "m", "in", "ft", "m2", "ft2", "m3", "ft3", "deg"]
SEVERITY = ["error", "warning", "info"]
HELP = [
    ("Column", "What to write"),
    ("Rule ID", "A short id (CK-01). The rows of a rule follow one another; an empty id continues the rule above."),
    ("Rule name", "What the rule asks, shown in the report."),
    ("Severity", "error (fails the run), warning or info."),
    ("Logic", "WHERE / AND rows choose the elements (WHERE Class equals IfcDoor); CHECK rows, and AND rows after one, are what they must have."),
    ("Property", "An attribute (OverallWidth), Set.Property (Pset_DoorCommon.FireRating, Identity Data.Mark), a related element's (@host.Name, @storey.Name, @materials.Name) or a formula ([OverallWidth] + [OverallHeight])."),
    ("Predicate", ", ".join(PREDICATES)),
    ("Value", "A number, text or true/false; between: 2000..2400; in list: A; B; C; matches: a regular expression (D-\\d{3}); like: D-*."),
    ("Unit", "The unit of the value (mm, m, ft, m2, ...): the model's values are converted first."),
    ("Tolerance", "How far a number may be off, in the same unit."),
    ("Message", "Optional: the text of a failure, with {[Name]} parts. Left empty, the report says what was asked and what the element has."),
    ("", ""),
    ("Check the file", "ifcnext validate --rules checks.xlsx      (no model: lists the rules, or every mistake with its sheet, row and column)"),
    ("Run it", "ifcnext validate model.ifc --rules checks.xlsx"),
]


def main() -> None:
    src = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "checks.csv"
    dst = Path(sys.argv[2]) if len(sys.argv) > 2 else src.with_suffix(".xlsx")
    rows = list(csv.reader(src.read_text(encoding="utf-8-sig").splitlines()))
    meta = [r for r in rows if r and r[0].startswith("#")]
    table = [r for r in rows if r and not r[0].startswith("#")]

    wb = Workbook()
    ws = wb.active
    ws.title = "Rules"
    for m in meta:                      # "# name: ..." lines name the rule set
        ws.append([",".join(m).rstrip(",")])
    ws.append(table[0])
    head = ws.max_row
    for r in table[1:]:
        ws.append([float(c) if c.replace(".", "", 1).isdigit() else c for c in r])
    bold, fill = Font(bold=True, color="FFFFFF"), PatternFill("solid", fgColor="305496")
    for c in ws[head]:
        c.font, c.fill = bold, fill
    ws.freeze_panes = ws.cell(row=head + 1, column=1)
    widths = {"Rule ID": 9, "Rule name": 34, "Severity": 10, "Logic": 8, "Property": 38, "Predicate": 16, "Value": 14, "Unit": 7, "Tolerance": 10, "Message": 30}
    names = [c.value for c in ws[head]]
    for i, n in enumerate(names):
        ws.column_dimensions[ws.cell(row=head, column=i + 1).column_letter].width = widths.get(n, 12)

    lists = wb.create_sheet("Lists")
    for col, (title, values) in enumerate([("Logic", LOGIC), ("Predicate", PREDICATES), ("Unit", UNITS), ("Severity", SEVERITY)], start=1):
        lists.cell(row=1, column=col, value=title).font = Font(bold=True)
        for i, v in enumerate(values, start=2):
            lists.cell(row=i, column=col, value=v)
        if title in names:
            letter = ws.cell(row=head, column=names.index(title) + 1).column_letter
            ref = lists.cell(row=1, column=col).column_letter
            dv = DataValidation(type="list", formula1=f"=Lists!${ref}$2:${ref}${len(values) + 1}", allow_blank=True)
            dv.error, dv.errorTitle, dv.showErrorMessage = f"Pick one of the list ({', '.join(values[:6])}, ...)", title, True
            ws.add_data_validation(dv)
            dv.add(f"{letter}{head + 1}:{letter}1000")

    how = wb.create_sheet("How to")
    for r in HELP:
        how.append(list(r))
    how["A1"].font = how["B1"].font = Font(bold=True)
    how.column_dimensions["A"].width = 16
    how.column_dimensions["B"].width = 110
    for row in how.iter_rows():
        for c in row:
            c.alignment = Alignment(wrap_text=True, vertical="top")
    wb.save(dst)
    print(f"{dst}: {len(table) - 1} rows")


if __name__ == "__main__":
    main()
