"""Validate an IFC model with the ifcnext Python SDK: an IDS file, a check table and a rule set.

    python validate.py                                   # the sample apartment
    python validate.py path/to/model.ifc                 # your model, the three rule sets
    python validate.py model.ifc --rules handover.ids    # one rule set (repeatable)
    python validate.py model.ifc --rules checks.csv      # a table saved from Excel
    python validate.py model.ifc --rules checks.xlsx     # or the Excel workbook itself
    python validate.py model.ifc --try "[Host].[Name]" --types IfcDoor

Writes out/<model>.report.json and out/<model>.report.html, prints a summary and
exits with 1 when a rule of severity "error" fails (handy in CI).
"""
from __future__ import annotations

import argparse
import csv
import json
import os
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent

try:
    import ifcnext
except ImportError:
    # not installed with pip: the SDK and the library built in this repository
    # (cargo build --release -p ifcnext-ffi)
    sys.path.insert(0, str(REPO / "bindings" / "python"))
    for name in ("ifcnext.dll", "libifcnext.so", "libifcnext.dylib"):
        lib = REPO / "target" / "release" / name
        if lib.exists() and "IFCNEXT_LIB" not in os.environ:
            os.environ["IFCNEXT_LIB"] = str(lib)
    import ifcnext

from html_report import render  # noqa: E402

DEFAULT_MODEL = REPO / "examples" / "web-embed" / "apartment.ifc"
DEFAULT_RULES = [HERE / "handover.ids", HERE / "checks.csv", HERE / "revit-health.json"]


def summary_line(r: dict) -> str:
    s = r["summary"]
    return f'{r.get("name") or "rules"}: {s["rules_passed"]}/{s["rules"]} rules passed, {s["issues"]} issues, {r["ms"]:.0f} ms'


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("model", nargs="?", default=str(DEFAULT_MODEL), help="the IFC file (default: the sample apartment)")
    ap.add_argument("--rules", action="append", help="an IDS file, a check table (CSV), a JSON rule set or one formula per line (repeatable)")
    ap.add_argument("--severity", choices=["error", "warning", "info"], help="the least severe rules to run")
    ap.add_argument("--max", type=int, default=1000, help="failures listed per rule (all are counted)")
    ap.add_argument("--out", default=str(HERE / "out"), help="folder for the reports")
    ap.add_argument("--try", dest="formula", help="print a formula's value on each element instead of validating")
    ap.add_argument("--types", help="with --try: the classes, comma separated (IfcDoor, IfcWall)")
    a = ap.parse_args()
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")  # names and messages may hold any character

    t = time.perf_counter()
    with ifcnext.open(a.model) as m:
        print(f"opened {a.model} in {time.perf_counter() - t:.2f} s")

        if a.formula:
            # try a formula before writing a rule
            for row in m.evaluate(a.formula, types=a.types, limit=20):
                print(f'#{row.get("id", "")} {row.get("type", "")} {row.get("name") or ""}: {row.get("value", row.get("error"))}')
            return 0

        options = {"max_failures": a.max}
        if a.severity:
            options["severity"] = a.severity
        reports = []
        for path in a.rules or DEFAULT_RULES:
            # an IDS file, a JSON rule set, a CSV or Excel check table or formulas:
            # ifcnext reads the file (any encoding Excel saves; a mistake names its row and column)
            try:
                report = m.validate(None, rules_file=str(Path(path).resolve()), **options)
            except ifcnext.Error as e:
                print(f"{path}: the rules have mistakes, fix them and run again:\n{e}", file=sys.stderr)
                return 2
            report["source"] = Path(path).name
            reports.append(report)
            print(summary_line(report))
            for rule in report["rules"]:
                if rule["status"] == "failed":
                    first = (rule.get("failures") or [{}])[0]
                    example = " ".join(x for x in (first.get("name"), first.get("message")) if x)
                    print(f'  {rule["severity"]:7} {rule["id"]:14} {rule.get("name", "")}: '
                          f'{rule["failed"] + rule["missing"]} issue(s){", e.g. " + example if example else ""}')
                for hint in rule.get("hints", []):
                    print(f'  note    {rule["id"]:14} {hint}')

    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    stem = Path(a.model).stem
    data = {"ok": all(r["ok"] for r in reports), "reports": reports}
    (out / f"{stem}.report.json").write_text(json.dumps(data, indent=2, ensure_ascii=False), encoding="utf-8")
    (out / f"{stem}.report.html").write_text(render(data, f"Validation report: {Path(a.model).name}"), encoding="utf-8")
    # one row per failing element, for Excel
    with open(out / f"{stem}.report.csv", "w", newline="", encoding="utf-8-sig") as f:
        w = csv.writer(f)
        w.writerow(["rule set", "rule", "severity", "id", "guid", "class", "name", "result", "message"])
        for r in reports:
            for rule in r["rules"]:
                for x in rule.get("failures") or []:
                    w.writerow([r["source"], rule["id"], rule["severity"], x.get("id"), x.get("guid"), x.get("type"), x.get("name"), x.get("result"), x.get("message")])
    print(f"reports: {out / (stem + '.report.html')} (and .json, .csv)")
    return 0 if data["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
