# Build ifcnext.wasm (one thread) and ifcnext-mt.wasm (threads) next to ifcnext.js.
# Needs Rust with the wasm32-unknown-unknown and wasm32-wasip1-threads targets.
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..\..')
try {
    # through cmd: Windows PowerShell 5.1 turns redirected native stderr into errors under Stop
    cmd /c "rustup target add wasm32-unknown-unknown wasm32-wasip1-threads >nul 2>&1"
    foreach ($b in @(@('wasm32-unknown-unknown', 'ifcnext.wasm'), @('wasm32-wasip1-threads', 'ifcnext-mt.wasm'))) {
        # through cmd too: cargo prints its progress on stderr
        cmd /c "cargo build -p ifcnext-wasm --target $($b[0]) --release 2>&1"
        if ($LASTEXITCODE) { throw "cargo build failed ($($b[0]))" }
        Copy-Item "target\$($b[0])\release\ifcnext_wasm.wasm" "bindings\web\$($b[1])"
        # optional: smaller and faster with binaryen's wasm-opt
        if (Get-Command wasm-opt -ErrorAction SilentlyContinue) {
            wasm-opt -O3 --enable-threads --enable-bulk-memory "bindings\web\$($b[1])" -o "bindings\web\$($b[1])"
        }
        Get-Item "bindings\web\$($b[1])" | Select-Object Name, Length
    }
} finally { Pop-Location }
