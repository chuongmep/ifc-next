# Scaling benchmark: runs the main commands on one file and prints one JSON
# line per step (wall time, peak private memory, peak working set).
# Usage: bench/scale.ps1 <ifcnext.exe> <file.ifc> [-Index]
param([string] $Exe, [string] $File, [switch] $SkipValidate)
$m = Join-Path $PSScriptRoot "measure.ps1"
$size = [math]::Round((Get-Item $File).Length / 1GB, 2)
function Step($name, [string[]] $a) {
    $r = & $m $Exe @a | ConvertFrom-Json
    [pscustomobject]@{ file_gb = $size; step = $name; seconds = $r.seconds; peak_private_MB = $r.peak_private_MB; peak_ws_MB = $r.peak_ws_MB; exit = $r.exit; out = $r.out_head } | ConvertTo-Json -Compress
}
Remove-Item "$File.ifcx" -ErrorAction SilentlyContinue
Step "info (scan, no saved index)" @("-f", "json", "info", $File, "--top", "3")
Step "query #id (scan)" @("query", $File, "#1000001")
Step "index (scan + save .ifcx)" @("-f", "json", "index", $File)
Step "info (saved index)" @("-f", "json", "info", $File, "--top", "3")
Step "query #id (saved index)" @("query", $File, "#1000001")
Step "elements --type IfcWall --count" @("-f", "json", "elements", $File, "--type", "IfcWall", "--count")
Step "elements walls name filter, limit 5" @("-f", "ndjson", "elements", $File, "--type", "IfcWall", "-w", "name=Wall 12345*", "-s", "id,name,storey", "--limit", "5")
Step "elements group-by type (all objects)" @("-f", "json", "elements", $File, "-g", "type")
if (-not $SkipValidate) { Step "validate (decode every entity)" @("-f", "json", "validate", $File, "--max", "5") }
