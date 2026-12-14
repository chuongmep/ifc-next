#!/usr/bin/env bash
# Validate an IFC model with the ifcnext CLI: an IDS file, a check table and a rule set.
#
#   ./validate-cli.sh                    # the sample apartment
#   ./validate-cli.sh path/to/model.ifc  # your model
#
# Prints the report, writes out/<model>.report.{txt,json,csv,html} and exits with 1
# when a rule of severity "error" fails. Each step is one plain ifcnext command:
# copy the one you need into your own scripts or CI.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
model="${1:-$here/../web-embed/apartment.ifc}"
out="${2:-$here/out}"

# the build of this repository (cargo build --release -p ifcnext-cli), else ifcnext on the PATH
ifcnext="$here/../../target/release/ifcnext"
[ -x "$ifcnext" ] || [ -x "$ifcnext.exe" ] || ifcnext="$(command -v ifcnext || true)"
[ -x "$ifcnext" ] || { echo "ifcnext not found: install it, or run cargo build --release -p ifcnext-cli" >&2; exit 2; }

ids="$here/handover.ids"
checks="$here/checks.csv"
health="$here/revit-health.json"
mkdir -p "$out"
[ -f "$model" ] || { echo "no such model: $model" >&2; exit 2; }
stem="$(basename "${model%.*}")"

# 1. Check that a formula compiles, without a model: it prints the fields it reads
#    (a mistake exits with 2 and a caret under it; so does a rule file that does not compile)
"$ifcnext" validate --check "[Pset_DoorCommon.FireRating] =~ '^\d+ MIN$' and convert([OverallWidth], 'mm') >= 813" || exit $?

# 2. Try a formula on a few elements before writing a rule
"$ifcnext" validate "$model" --eval "[Storey] & ' | ' & [Host].[Name] & ' | ' & round(convert([OverallWidth], 'mm'))" -t IfcDoor | head -5

# 3. The IDS file alone, as text (the --max 3 lists three failures per rule)
"$ifcnext" validate "$model" --rules "$ids" --max 3

# 3b. The check table (one condition per row), as CSV; the same rules as an Excel
#     workbook (checks.xlsx) and as JSON conditions (checks.json) give the same report
"$ifcnext" validate "$model" --rules "$checks" --max 2
"$ifcnext" validate "$model" --rules "$here/checks.xlsx" | tail -1

# 3c. Check rule files without a model: their rules, or every mistake with its row and column
"$ifcnext" validate --rules "$here/checks.xlsx" --rules "$here/checks.json"
status=0; "$ifcnext" validate --rules "$here/mistakes.csv" || status=$?
[ "$status" -eq 2 ] || { echo "mistakes.csv should exit with 2" >&2; exit 1; }

# 4. The three rule sets, as the reports a team or a CI job keeps
"$ifcnext" validate "$model" --rules "$ids" --rules "$checks" --rules "$health" > "$out/$stem.report.txt"
"$ifcnext" -f csv validate "$model" --rules "$ids" --rules "$checks" --rules "$health" > "$out/$stem.report.csv"
"$ifcnext" -f json validate "$model" --rules "$ids" --rules "$checks" --rules "$health" > "$out/$stem.report.json"
failed=$?   # 0: every "error" rule passed, 1: one failed

# 5. Only the errors of the health checks, and a single rule
"$ifcnext" validate "$model" --rules "$health" --severity error --max 2
"$ifcnext" validate "$model" --rules "$health" --only RH-12 --max 5

# 6. An HTML page from the JSON report (optional: needs Python)
py=""
for p in python3 python py; do
    if "$p" -c "" > /dev/null 2>&1; then py="$p"; break; fi
done
[ -n "$py" ] && "$py" "$here/html_report.py" "$out/$stem.report.json" "$out/$stem.report.html" > /dev/null

echo "reports: $out/$stem.report.* (txt, csv, json${py:+, html})"
exit $failed
