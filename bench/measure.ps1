# Run a command and report wall time, peak private memory (heap/commit,
# what the process really owns) and peak working set (includes file pages
# that are memory-mapped and reclaimable by the OS).
# Usage: bench/measure.ps1 <exe> <args...>
param([Parameter(Mandatory)] [string] $Exe, [Parameter(ValueFromRemainingArguments)] [string[]] $Rest)
$psi = New-Object System.Diagnostics.ProcessStartInfo $Exe
$psi.Arguments = ($Rest | ForEach-Object { if ($_ -match "[\s']") { "`"$_`"" } else { $_ } }) -join " "
$psi.RedirectStandardOutput = $true
$psi.UseShellExecute = $false
$sw = [Diagnostics.Stopwatch]::StartNew()
$p = [Diagnostics.Process]::Start($psi)
$out = $p.StandardOutput.ReadToEndAsync()
$priv = 0; $ws = 0
while (-not $p.HasExited) {
    try { $p.Refresh(); $priv = [math]::Max($priv, $p.PeakPagedMemorySize64); $ws = [math]::Max($ws, $p.PeakWorkingSet64) } catch {}
    Start-Sleep -Milliseconds 50
}
$p.WaitForExit()
$sw.Stop()
$text = $out.Result
[pscustomobject]@{
    seconds        = [math]::Round($sw.Elapsed.TotalSeconds, 2)
    peak_private_MB = [math]::Round($priv / 1MB)
    peak_ws_MB     = [math]::Round($ws / 1MB)
    exit           = $p.ExitCode
    out_lines      = ([string]$text).Split([char]10).Count - 1
    out_head       = ($text -split "`n" | Select-Object -First 3) -join ' | '
} | ConvertTo-Json -Compress
