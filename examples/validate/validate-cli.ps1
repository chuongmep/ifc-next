# Validate an IFC model with the ifcnext CLI: an IDS file, a check table and a rule set.
#
#   ./validate-cli.ps1                       # the sample apartment
#   ./validate-cli.ps1 path\to\model.ifc     # your model
#
# Prints the report, writes out\<model>.report.{txt,json,csv,html} and exits with 1
# when a rule of severity "error" fails. Each step is one plain ifcnext command:
# copy the one you need into your own scripts or CI.
param(
    [string]$Model = "$PSScriptRoot\..\web-embed\apartment.ifc",
    [string]$Out = "$PSScriptRoot\out"
)
$ErrorActionPreference = 'Stop'
# read ifcnext's output as UTF-8 (Windows PowerShell 5.1 uses the console code page)
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)

# the build of this repository (cargo build --release -p ifcnext-cli), else ifcnext on the PATH
$ifcnext = "$PSScriptRoot\..\..\target\release\ifcnext.exe"
if (-not (Test-Path $ifcnext)) { $ifcnext = (Get-Command ifcnext -ErrorAction SilentlyContinue).Source }
if (-not $ifcnext) { throw "ifcnext not found: install it, or run cargo build --release -p ifcnext-cli" }

$ids = "$PSScriptRoot\handover.ids"
$checks = "$PSScriptRoot\checks.csv"
$health = "$PSScriptRoot\revit-health.json"
New-Item -ItemType Directory -Force $Out | Out-Null
if (-not (Test-Path $Model)) { throw "no such model: $Model" }
$stem = [IO.Path]::GetFileNameWithoutExtension($Model)

# 1. Check that a formula compiles, without a model: it prints the fields it reads
#    (a mistake exits with 2 and a caret under it; so does a rule file that does not compile)
& $ifcnext validate --check "[Pset_DoorCommon.FireRating] =~ '^\d+ MIN$' and convert([OverallWidth], 'mm') >= 813"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# 2. Try a formula on a few elements before writing a rule
& $ifcnext validate $Model --eval "[Storey] & ' | ' & [Host].[Name] & ' | ' & round(convert([OverallWidth], 'mm'))" -t IfcDoor | Select-Object -First 5

# 3. The IDS file alone, as text (the --max 3 lists three failures per rule)
& $ifcnext validate $Model --rules $ids --max 3

# 3b. The check table (one condition per row), as CSV; the same rules as an Excel
#     workbook (checks.xlsx) and as JSON conditions (checks.json) give the same report
& $ifcnext validate $Model --rules $checks --max 2
& $ifcnext validate $Model --rules "$PSScriptRoot\checks.xlsx" | Select-Object -Last 1

# 3c. Check rule files without a model: their rules, or every mistake with its row and column
& $ifcnext validate --rules "$PSScriptRoot\checks.xlsx" --rules "$PSScriptRoot\checks.json"
& $ifcnext validate --rules "$PSScriptRoot\mistakes.csv"
if ($LASTEXITCODE -ne 2) { Write-Error "mistakes.csv should exit with 2"; exit 1 }

# 4. The three rule sets, as the reports a team or a CI job keeps
& $ifcnext validate $Model --rules $ids --rules $checks --rules $health | Out-File -Encoding utf8 "$Out\$stem.report.txt"
& $ifcnext -f csv validate $Model --rules $ids --rules $checks --rules $health | Out-File -Encoding utf8 "$Out\$stem.report.csv"
& $ifcnext -f json validate $Model --rules $ids --rules $checks --rules $health | Out-File -Encoding utf8 "$Out\$stem.report.json"
$failed = $LASTEXITCODE   # 0: every "error" rule passed, 1: one failed

# 5. Only the errors of the health checks, and a single rule
& $ifcnext validate $Model --rules $health --severity error --max 2
& $ifcnext validate $Model --rules $health --only RH-12 --max 5

# 6. An HTML page from the JSON report (optional: needs Python)
$py = Get-Command py, python -ErrorAction SilentlyContinue | Select-Object -First 1
if ($py) { & $py.Source "$PSScriptRoot\html_report.py" "$Out\$stem.report.json" "$Out\$stem.report.html" | Out-Null }

Write-Host "reports: $Out\$stem.report.* (txt, csv, json$(if ($py) { ', html' }))"
exit $failed
