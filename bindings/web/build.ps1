# Build ifcnext.wasm next to ifcnext.js (needs Rust: rustup target add wasm32-unknown-unknown)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..\..')
try {
    # through cmd: Windows PowerShell 5.1 turns redirected native stderr into errors under Stop
    cmd /c "rustup target add wasm32-unknown-unknown >nul 2>&1"
    cargo build -p ifcnext-wasm --target wasm32-unknown-unknown --release
    if ($LASTEXITCODE) { throw "cargo build failed" }
    Copy-Item target\wasm32-unknown-unknown\release\ifcnext_wasm.wasm bindings\web\ifcnext.wasm
    # optional: smaller and faster with binaryen's wasm-opt
    if (Get-Command wasm-opt -ErrorAction SilentlyContinue) { wasm-opt -O3 bindings\web\ifcnext.wasm -o bindings\web\ifcnext.wasm }
    Get-Item bindings\web\ifcnext.wasm | Select-Object Name, Length
} finally { Pop-Location }
