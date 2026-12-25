<#
.SYNOPSIS
  Build ifcnext-ffi (debug) and run every language binding's smoke test.

.DESCRIPTION
  Each binding opens crates/ifcnext-core/tests/data/wall_opening.ifc and checks: the ABI
  version, the stateless "version" op, info, count, get, the "elements" stream, and
  that errors arrive as {"error":{"code",...}} (bad filter, missing file).
  Then each language's clash tests run on crates/ifcnext-core/tests/data/clash.ifc
  (bindings/<lang>/clash_test.* or the language's test folder; Go's are part of go test),
  and its conversion tests on wall_opening.ifc (bindings/<lang>/convert_test.* or the
  language's test folder: CSV, SQLite, GLB and XER files, bytes in memory, errors).
  Then its validation tests on wall_opening.ifc (bindings/<lang>/validate_test.* or the
  language's test folder: rules, evaluate, checkFormula, errors).
  Prints PASS / FAIL / SKIPPED (no toolchain) per language and a summary table.
  Build outputs go to target/bindings (inside the workspace target dir).

.PARAMETER Examples
  Run each language's documented example (bindings/<lang>/example.*, the code shown on
  ifcnext.org/docs/sdk-<lang>.html) instead of the smoke test, and compare its output with
  bindings/<lang>/example.out if present, else bindings/example_output.txt.

.PARAMETER Snippets
  Run the code snippets of the SDK pages (website/tools/snippets/<set>/<lang>.*: clash on
  clash.ifc, units on wall_opening.ifc), each wrapped in a small program that opens the model,
  and compare the output with <lang>.out if present, else output.txt; a <lang>.contains file
  instead lists text the output must contain.

.PARAMETER Require
  Languages that must not be SKIPPED: a skip (missing toolchain) counts as FAIL for them.
  Names as in the summary table; "bun" means "node (bun)"; "all" means every language
  that runs. CI passes the languages it installs. Default: none, so a local run only
  tests what is installed.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File bindings\test_all.ps1
  powershell -ExecutionPolicy Bypass -File bindings\test_all.ps1 -Examples
  powershell -ExecutionPolicy Bypass -File bindings\test_all.ps1 -Only python,node
  powershell -ExecutionPolicy Bypass -File bindings\test_all.ps1 -Snippets
  powershell -ExecutionPolicy Bypass -File bindings\test_all.ps1 -Require python,node,dotnet
#>
param(
    [string[]]$Only = @(),
    [switch]$NoBuild,
    [switch]$Examples,
    [switch]$Snippets,
    [string[]]$Require = @()
)

$ErrorActionPreference = 'Stop'
# Windows runners can put MSYS/Git `usr/bin` (coreutils `link.exe`) ahead of MSVC on PATH
# (e.g. Ruby's msys64); rustc would then call the wrong linker. Move those entries last.
if ($IsWindows -or $env:OS -eq 'Windows_NT') {
    $parts = $env:PATH -split ';' | Where-Object { $_ }
    $usrBin = '[\\/]usr[\\/]bin[\\/]?$'
    $msys = @($parts | Where-Object { $_ -match $usrBin })
    $env:PATH = ((@($parts | Where-Object { $_ -notmatch $usrBin }) + $msys) -join ';')
}
$Only = @($Only | ForEach-Object { $_ -split ',' } | Where-Object { $_ })  # -File passes "a,b" as one string
$Require = @($Require | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
# Paths below are written with '\'; on Linux/macOS pwsh, .NET calls and the native
# commands we build would take '\' literally, so make every joined path native.
function Join-Path([string]$Path, [string]$ChildPath) {
    (Microsoft.PowerShell.Management\Join-Path $Path $ChildPath).Replace('\', [IO.Path]::DirectorySeparatorChar)
}
$Root = Split-Path -Parent $PSScriptRoot
$B = Join-Path $Root 'bindings'
$Out = Join-Path $Root 'target\bindings'
$LibDir = Join-Path $Root 'target\debug'
$Fixture = Join-Path $Root 'crates\ifcnext-core\tests\data\wall_opening.ifc'
$ClashFixture = Join-Path $Root 'crates\ifcnext-core\tests\data\clash.ifc'
$Win = [System.Environment]::OSVersion.Platform -eq 'Win32NT'
$LibName = if ($Win) { 'ifcnext.dll' } elseif ($IsMacOS) { 'libifcnext.dylib' } else { 'libifcnext.so' }
$Lib = Join-Path $LibDir $LibName
New-Item -ItemType Directory -Force $Out | Out-Null

# Run a command line through the platform shell; returns @{Code; Text}. Never throws.
function Invoke-Line([string]$line, [string]$cwd = $Root) {
    Push-Location $cwd
    try {
        if ($Win) {
            # via a .cmd file: passing quoted command lines straight to cmd.exe is fragile
            $f = Join-Path $Out ('run_' + [guid]::NewGuid().ToString('N') + '.cmd')
            [IO.File]::WriteAllText($f, "@echo off`r`ncall :main 2>&1`r`nexit /b %ERRORLEVEL%`r`n:main`r`n$line`r`nexit /b %ERRORLEVEL%`r`n")
            try { $text = & cmd.exe /d /c (Q $f) } finally { Remove-Item $f -ErrorAction SilentlyContinue }
        } else { $text = & /bin/sh -c "$line 2>&1" }
        return @{ Code = $LASTEXITCODE; Text = ($text | Out-String).TrimEnd() }
    } finally { Pop-Location }
}
function Has([string]$exe) { [bool](Get-Command $exe -ErrorAction SilentlyContinue) }
function Q([string]$p) { '"' + $p + '"' }

# ---- build the library -------------------------------------------------------
if (-not $NoBuild) {
    Write-Host "== cargo build -p ifcnext-ffi (debug)"
    $r = Invoke-Line 'cargo build -p ifcnext-ffi'
    if ($r.Code -ne 0) { Write-Host $r.Text; throw "cargo build -p ifcnext-ffi failed" }
}
if (-not (Test-Path $Lib)) { throw "library not found: $Lib" }
$env:IFCNEXT_LIB = $Lib
$env:IFCNEXT_FIXTURE = $Fixture
$env:IFCNEXT_CLASH_FIXTURE = $ClashFixture
$env:PATH = "$LibDir$([IO.Path]::PathSeparator)$env:PATH"
if (-not $Win) { $env:LD_LIBRARY_PATH = "${LibDir}:$env:LD_LIBRARY_PATH"; $env:DYLD_LIBRARY_PATH = "${LibDir}:$env:DYLD_LIBRARY_PATH" }

$Inc = Join-Path $Root 'crates\ifcnext-ffi\include'
# smoke test or documented example: pick the name for the current mode
function S([string]$smoke, [string]$example) { if ($Examples) { $example } else { $smoke } }


# A C/C++ compiler: cl via vcvars (MSVC), else gcc/clang on PATH.
# $name: the program (default: the smoke test or the example); clash_test runs on clash.ifc
function Get-CCommand([string]$lang, [string]$name = '', [string]$src = '', [string]$fix = '') {
    $base = if ($name) { $name } else { S 'smoke' 'example' }
    if (-not $fix) { $fix = if ($name -eq 'clash_test') { $ClashFixture } else { $Fixture } }
    if (-not $src) { $src = Join-Path $B ("$lang\" + $base + $(if ($lang -eq 'c') { '.c' } else { '.cpp' })) }
    $dir = Split-Path -Parent $src
    if ($dir.StartsWith($B)) { $dir = Join-Path $Out $lang }
    New-Item -ItemType Directory -Force $dir | Out-Null
    $exe = Join-Path $dir ($base + $(if ($Win) { '.exe' } else { '' }))
    $cppInc = Join-Path $B 'cpp'
    if ($Win) {
        $vcvars = $null
        $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
        if (Has 'cl') { $pre = '' }
        elseif (Test-Path $vswhere) {
            $vcvars = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find 'VC\Auxiliary\Build\vcvars64.bat' | Select-Object -First 1
            # vcvars itself calls vswhere by name, so put the installer dir on PATH
            if ($vcvars) { $pre = "set `"PATH=%PATH%;$(Split-Path $vswhere)`" && call $(Q $vcvars) >nul && " }
        }
        if ($pre -ne $null -and ((Has 'cl') -or $vcvars)) {
            $std = if ($lang -eq 'cpp') { '/EHsc /std:c++17' } else { '' }
            $import = Join-Path $LibDir 'ifcnext.dll.lib'
            return "${pre}cl /nologo /W3 $std /I $(Q $Inc) /I $(Q $cppInc) /Fe:$(Q $exe) /Fo:$(Q ($exe + '.obj')) $(Q $src) $(Q $import) && $(Q $exe) $(Q $fix)"
        }
    }
    $cc = if ($lang -eq 'c') { @('gcc', 'clang', 'cc') } else { @('g++', 'clang++', 'c++') }
    foreach ($c in $cc) {
        if (Has $c) {
            $std = if ($lang -eq 'cpp') { '-std=c++17' } else { '' }
            return "$c $std -I $(Q $Inc) -I $(Q $cppInc) $(Q $src) -L $(Q $LibDir) -lifcnext -o $(Q $exe) && $(Q $exe) $(Q $fix)"
        }
    }
    return $null
}

function Get-JavaMajor {
    if (-not (Has 'java')) { return 0 }
    $r = Invoke-Line 'java -version'
    if ($r.Text -match 'version "(\d+)') { return [int]$Matches[1] }
    return 0
}

function Get-Python {
    foreach ($p in @('py -3', 'python3', 'python')) {
        $exe = $p.Split(' ')[0]
        if ((Has $exe) -and (Invoke-Line "$p --version").Code -eq 0) { return $p }
    }
    return $null
}

$sep = [IO.Path]::PathSeparator
$JOut = Join-Path $Out 'java'

# name -> scriptblock returning @{Skip = reason} or @{Line = command line; Cwd = dir}
$tests = [ordered]@{
    'rust'   = {
        # a standalone Cargo project (bindings/rust/Cargo.toml) sharing the workspace target dir
        @{ Line = "cargo run -q --manifest-path $(Q (Join-Path $B 'rust\Cargo.toml')) --target-dir $(Q (Join-Path $Root 'target')) --bin $(S 'smoke' 'example') -- $(Q $Fixture)" }
    }
    'c'      = { $l = Get-CCommand 'c'; if ($l) { @{ Line = $l; Cwd = (Join-Path $Out 'c') } } else { @{ Skip = 'no C compiler (MSVC cl / gcc / clang)' } } }
    'cpp'    = { $l = Get-CCommand 'cpp'; if ($l) { @{ Line = $l; Cwd = (Join-Path $Out 'cpp') } } else { @{ Skip = 'no C++ compiler (MSVC cl / g++ / clang++)' } } }
    'python' = { $py = Get-Python; if ($py) { @{ Line = "$py $(Q (Join-Path $B ('python\' + (S 'smoke_test' 'example') + '.py'))) $(Q $Fixture)" } } else { @{ Skip = 'no python' } } }
    'node'   = {
        if (-not (Has 'node')) { return @{ Skip = 'no node' } }
        $nd = Join-Path $B 'node'
        $install = if (Test-Path (Join-Path $nd 'node_modules\koffi')) { '' } else { 'npm install --no-audit --no-fund --silent && ' }
        @{ Line = "${install}node $(S 'smoke_test' 'example').js $(Q $Fixture)"; Cwd = $nd }
    }
    'node (bun)' = {
        if (-not (Has 'bun')) { return @{ Skip = 'no bun' } }
        if (-not (Test-Path (Join-Path $B 'node\node_modules\koffi'))) { return @{ Skip = 'koffi not installed (run the node test first)' } }
        @{ Line = "bun $(S 'smoke_test' 'example').js $(Q $Fixture)"; Cwd = (Join-Path $B 'node') }
    }
    'wasm'   = {
        $t = if (Has 'rustup') { (Invoke-Line 'rustup target list --installed').Text } else { '' }
        if ($t -notmatch 'wasm32-wasip1') { return @{ Skip = 'wasm32-wasip1 target not installed; also needs an ABI allocator export (see wasm/README.md)' } }
        @{ Skip = 'untested: needs an ifcnext_alloc export the ABI does not have yet (see wasm/README.md)' }
    }
    'dotnet' = {
        if (-not (Has 'dotnet')) { return @{ Skip = 'no dotnet SDK' } }
        $proj = S 'Smoke' 'Example'
        $dll = Join-Path $Out "dotnet\bin\$proj\debug\$proj.dll"
        @{ Line = "dotnet build $(Q (Join-Path $B "dotnet\$proj")) --artifacts-path $(Q (Join-Path $Out 'dotnet')) -v q -nologo && dotnet $(Q $dll) $(Q $Fixture)" }
    }
    'java'   = {
        $v = Get-JavaMajor
        if ($v -lt 22 -or -not (Has 'javac')) { return @{ Skip = $(if ($v) { "java $v found, FFM needs JDK 22+" } else { 'no JDK 22+ (java/javac)' }) } }
        @{ Line = "javac -d $(Q $JOut) $(Q (Join-Path $B 'java\src\dev\ifcnext\Ifcnext.java')) $(Q (Join-Path $B "java\src\$(S 'Smoke' 'Example').java")) && java --enable-native-access=ALL-UNNAMED -cp $(Q $JOut) $(S 'Smoke' 'Example') $(Q $Fixture)" }
    }
    'kotlin' = {
        $v = Get-JavaMajor
        if (-not (Has 'kotlinc')) { return @{ Skip = 'no kotlinc' } }
        if ($v -lt 22 -or -not (Has 'javac')) { return @{ Skip = 'no JDK 22+ (the Kotlin binding runs on the Java FFM binding)' } }
        $jar = Join-Path $Out "kotlin\$(S 'smoke' 'example').jar"
        New-Item -ItemType Directory -Force (Join-Path $Out 'kotlin') | Out-Null
        $kt = "$(Q (Join-Path $B 'kotlin\src\Ifcnext.kt')) $(Q (Join-Path $B "kotlin\src\$(S 'Smoke' 'Example').kt"))"
        @{ Line = "javac -d $(Q $JOut) $(Q (Join-Path $B 'java\src\dev\ifcnext\Ifcnext.java')) && kotlinc -cp $(Q $JOut) $kt -include-runtime -d $(Q $jar) && java --enable-native-access=ALL-UNNAMED -cp $(Q ($jar + $sep + $JOut)) $(S 'SmokeKt' 'ExampleKt') $(Q $Fixture)" }
    }
    'go'     = {
        if (-not (Has 'go')) { return @{ Skip = 'no go' } }
        if (-not ((Has 'gcc') -or (Has 'clang'))) { return @{ Skip = 'go found but cgo needs gcc/clang (MinGW on Windows)' } }
        $env:CGO_ENABLED = '1'
        $goLib = $LibDir
        if ($Win) {
            # MinGW's -lifcnext would pick the MSVC static library ifcnext.lib next to the DLL;
            # give it a folder holding only ifcnext.dll, which ld links directly
            $goLib = Join-Path ([IO.Path]::GetTempPath()) 'ifcnext-go-lib'
            New-Item -ItemType Directory -Force $goLib | Out-Null
            Copy-Item $Lib $goLib -Force
        }
        $env:CGO_LDFLAGS = "-L$($goLib -replace '\\', '/') -lifcnext"
        @{ Line = $(if ($Examples) { "go run ./example $(Q $Fixture)" } else { 'go test -v -count=1 .' }); Cwd = (Join-Path $B 'go') }
    }
    'swift'  = {
        if (-not (Has 'swift')) { return @{ Skip = 'no swift toolchain' } }
        @{ Line = "swift run --scratch-path $(Q (Join-Path $Out 'swift')) -Xlinker -L$(Q $LibDir) $(S 'Smoke' 'Example') $(Q $Fixture)"; Cwd = (Join-Path $B 'swift') }
    }
    'ruby'   = { if (Has 'ruby') { @{ Line = "ruby -I $(Q (Join-Path $B 'ruby')) $(Q (Join-Path $B ('ruby\' + (S 'smoke_test' 'example') + '.rb'))) $(Q $Fixture)" } } else { @{ Skip = 'no ruby' } } }
    'php'    = {
        if (-not (Has 'php')) { return @{ Skip = 'no php' } }
        if ((Invoke-Line 'php -d ffi.enable=1 -r "exit(extension_loaded(''ffi'') ? 0 : 1);"').Code -ne 0) { return @{ Skip = 'php found without the FFI extension' } }
        @{ Line = "php -d ffi.enable=1 $(Q (Join-Path $B ('php\' + (S 'smoke_test' 'example') + '.php'))) $(Q $Fixture)" }
    }
}

# Clash tests (not with -Examples), run after a language's smoke test passes; same plan shape.
$CF = Q $ClashFixture
$clashTests = @{
    'rust'   = { @{ Line = "cargo run -q --manifest-path $(Q (Join-Path $B 'rust\Cargo.toml')) --target-dir $(Q (Join-Path $Root 'target')) --bin clash_test -- $CF" } }
    'c'      = { @{ Line = (Get-CCommand 'c' 'clash_test'); Cwd = (Join-Path $Out 'c') } }
    'cpp'    = { @{ Line = (Get-CCommand 'cpp' 'clash_test'); Cwd = (Join-Path $Out 'cpp') } }
    'python' = { @{ Line = "$(Get-Python) -m unittest -v $(Q (Join-Path $B 'python\test_clash.py'))" } }
    'node'   = { @{ Line = 'node --test test/clash.test.js'; Cwd = (Join-Path $B 'node') } }
    'node (bun)' = { @{ Line = 'bun test ./test/clash.test.js'; Cwd = (Join-Path $B 'node') } }
    'dotnet' = { @{ Line = "dotnet test $(Q (Join-Path $B 'dotnet\Tests')) --filter FullyQualifiedName~Clash -v q -nologo" } }
    'java'   = { @{ Line = "javac -d $(Q $JOut) $(Q (Join-Path $B 'java\src\dev\ifcnext\Ifcnext.java')) $(Q (Join-Path $B 'java\src\ClashTest.java')) && java --enable-native-access=ALL-UNNAMED -cp $(Q $JOut) ClashTest $CF" } }
    'kotlin' = {
        $jar = Join-Path $Out 'kotlin\clash_test.jar'
        @{ Line = "javac -d $(Q $JOut) $(Q (Join-Path $B 'java\src\dev\ifcnext\Ifcnext.java')) && kotlinc -cp $(Q $JOut) $(Q (Join-Path $B 'kotlin\src\Ifcnext.kt')) $(Q (Join-Path $B 'kotlin\src\ClashTest.kt')) -include-runtime -d $(Q $jar) && java --enable-native-access=ALL-UNNAMED -cp $(Q ($jar + $sep + $JOut)) ClashTestKt $CF" }
    }
    'swift'  = { @{ Line = "swift run --scratch-path $(Q (Join-Path $Out 'swift')) -Xlinker -L$(Q $LibDir) ClashTest $CF"; Cwd = (Join-Path $B 'swift') } }
    'ruby'   = { @{ Line = "ruby -I $(Q (Join-Path $B 'ruby')) $(Q (Join-Path $B 'ruby\test\clash_test.rb'))" } }
    'php'    = { @{ Line = "php -d ffi.enable=1 $(Q (Join-Path $B 'php\clash_test.php')) $CF" } }
}

# Conversion tests (not with -Examples), run after the clash tests pass; same plan shape.
$FX = Q $Fixture
$convertTests = @{
    'rust'   = { @{ Line = "cargo run -q --manifest-path $(Q (Join-Path $B 'rust\Cargo.toml')) --target-dir $(Q (Join-Path $Root 'target')) --bin convert_test -- $FX" } }
    'c'      = { @{ Line = (Get-CCommand 'c' 'convert_test'); Cwd = (Join-Path $Out 'c') } }
    'cpp'    = { @{ Line = (Get-CCommand 'cpp' 'convert_test'); Cwd = (Join-Path $Out 'cpp') } }
    'python' = { @{ Line = "$(Get-Python) -m unittest -v $(Q (Join-Path $B 'python\test_convert.py'))" } }
    'node'   = { @{ Line = 'node --test test/convert.test.js'; Cwd = (Join-Path $B 'node') } }
    'node (bun)' = { @{ Line = 'bun test ./test/convert.test.js'; Cwd = (Join-Path $B 'node') } }
    'dotnet' = { @{ Line = "dotnet test $(Q (Join-Path $B 'dotnet\Tests')) --filter FullyQualifiedName~Convert -v q -nologo" } }
    'java'   = { @{ Line = "javac -d $(Q $JOut) $(Q (Join-Path $B 'java\src\dev\ifcnext\Ifcnext.java')) $(Q (Join-Path $B 'java\src\ConvertTest.java')) && java --enable-native-access=ALL-UNNAMED -cp $(Q $JOut) ConvertTest $FX" } }
    'kotlin' = {
        $jar = Join-Path $Out 'kotlin\convert_test.jar'
        @{ Line = "javac -d $(Q $JOut) $(Q (Join-Path $B 'java\src\dev\ifcnext\Ifcnext.java')) && kotlinc -cp $(Q $JOut) $(Q (Join-Path $B 'kotlin\src\Ifcnext.kt')) $(Q (Join-Path $B 'kotlin\src\ConvertTest.kt')) -include-runtime -d $(Q $jar) && java --enable-native-access=ALL-UNNAMED -cp $(Q ($jar + $sep + $JOut)) ConvertTestKt $FX" }
    }
    'swift'  = { @{ Line = "swift run --scratch-path $(Q (Join-Path $Out 'swift')) -Xlinker -L$(Q $LibDir) ConvertTest $FX"; Cwd = (Join-Path $B 'swift') } }
    'ruby'   = { @{ Line = "ruby -I $(Q (Join-Path $B 'ruby')) $(Q (Join-Path $B 'ruby\test\convert_test.rb'))" } }
    'php'    = { @{ Line = "php -d ffi.enable=1 $(Q (Join-Path $B 'php\convert_test.php')) $FX" } }
}

# Validation tests (not with -Examples), run after the convert tests pass; same plan shape.
$validateTests = @{
    'rust'   = { @{ Line = "cargo run -q --manifest-path $(Q (Join-Path $B 'rust\Cargo.toml')) --target-dir $(Q (Join-Path $Root 'target')) --bin validate_test -- $FX" } }
    'c'      = { @{ Line = (Get-CCommand 'c' 'validate_test'); Cwd = (Join-Path $Out 'c') } }
    'cpp'    = { @{ Line = (Get-CCommand 'cpp' 'validate_test'); Cwd = (Join-Path $Out 'cpp') } }
    'python' = { @{ Line = "$(Get-Python) -m unittest -v $(Q (Join-Path $B 'python\test_validate.py'))" } }
    'node'   = { @{ Line = 'node --test test/validate.test.js'; Cwd = (Join-Path $B 'node') } }
    'node (bun)' = { @{ Line = 'bun test ./test/validate.test.js'; Cwd = (Join-Path $B 'node') } }
    'dotnet' = { @{ Line = "dotnet test $(Q (Join-Path $B 'dotnet\Tests')) --filter FullyQualifiedName~Validate -v q -nologo" } }
    'java'   = { @{ Line = "javac -d $(Q $JOut) $(Q (Join-Path $B 'java\src\dev\ifcnext\Ifcnext.java')) $(Q (Join-Path $B 'java\src\ValidateTest.java')) && java --enable-native-access=ALL-UNNAMED -cp $(Q $JOut) ValidateTest $FX" } }
    'kotlin' = {
        $jar = Join-Path $Out 'kotlin\validate_test.jar'
        @{ Line = "javac -d $(Q $JOut) $(Q (Join-Path $B 'java\src\dev\ifcnext\Ifcnext.java')) && kotlinc -cp $(Q $JOut) $(Q (Join-Path $B 'kotlin\src\Ifcnext.kt')) $(Q (Join-Path $B 'kotlin\src\ValidateTest.kt')) -include-runtime -d $(Q $jar) && java --enable-native-access=ALL-UNNAMED -cp $(Q ($jar + $sep + $JOut)) ValidateTestKt $FX" }
    }
    'swift'  = { @{ Line = "swift run --scratch-path $(Q (Join-Path $Out 'swift')) -Xlinker -L$(Q $LibDir) ValidateTest $FX"; Cwd = (Join-Path $B 'swift') } }
    'ruby'   = { @{ Line = "ruby -I $(Q (Join-Path $B 'ruby')) $(Q (Join-Path $B 'ruby\test\validate_test.rb'))" } }
    'php'    = { @{ Line = "php -d ffi.enable=1 $(Q (Join-Path $B 'php\validate_test.php')) $FX" } }
}

# Snippets of the SDK pages (-Snippets): each set's code wrapped in a program that opens the model
# as `m` (`$m` in PHP); same plan shape. $code is the snippet, $dir a fresh folder for the program.
$Snip = Join-Path $Root 'website\tools\snippets'
function Write-File([string]$path, [string]$text) {
    New-Item -ItemType Directory -Force (Split-Path -Parent $path) | Out-Null
    [IO.File]::WriteAllText($path, $text.Replace("`r`n", "`n"))
}
function Fwd([string]$p) { $p.Replace('\', '/') }
function Indent([string]$code, [string]$pad) { ($code -split "`r?`n" | ForEach-Object { if ($_) { $pad + $_ } else { '' } }) -join "`n" }
$snippetRuns = @{
    'python' = { param($code, $dir, $fix)
        Write-File (Join-Path $dir 't.py') "import sys`nsys.path.insert(0, r`"$(Join-Path $B 'python')`")`nimport ifcnext`nm = ifcnext.open(sys.argv[1])`n$code`n"
        @{ Line = "$(Get-Python) $(Q (Join-Path $dir 't.py')) $(Q $fix)" } }
    'node' = { param($code, $dir, $fix)
        Write-File (Join-Path $dir 't.js') "const ifcnext = require($(ConvertTo-Json (Join-Path $B 'node\ifcnext.js')));`nconst m = ifcnext.open(process.argv[2]);`n$code`n"
        @{ Line = "node $(Q (Join-Path $dir 't.js')) $(Q $fix)" } }
    'dotnet' = { param($code, $dir, $fix)
        Write-File (Join-Path $dir 'Snippet.csproj') "<Project Sdk=`"Microsoft.NET.Sdk`"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework><AllowUnsafeBlocks>true</AllowUnsafeBlocks><Nullable>enable</Nullable><ImplicitUsings>enable</ImplicitUsings></PropertyGroup><ItemGroup><Compile Include=`"$(Join-Path $B 'dotnet\Ifcnext.cs')`" /></ItemGroup></Project>"
        Write-File (Join-Path $dir 'Program.cs') "using Ifcnext;`nusing var m = Model.Open(args[0]);`n$code`n"
        @{ Line = "dotnet build -v q -nologo -o $(Q (Join-Path $dir 'bin')) && dotnet $(Q (Join-Path $dir 'bin\Snippet.dll')) $(Q $fix)"; Cwd = $dir } }
    'java' = { param($code, $dir, $fix)
        Write-File (Join-Path $dir 'Snippet.java') "import dev.ifcnext.Ifcnext;`nimport java.util.*;`n`npublic class Snippet {`n    public static void main(String[] args) throws Exception {`n        try (Ifcnext.Model m = Ifcnext.open(args[0])) {`n$(Indent $code '            ')`n        }`n    }`n}`n"
        $cls = Join-Path $dir 'classes'
        @{ Line = "javac -d $(Q $cls) $(Q (Join-Path $B 'java\src\dev\ifcnext\Ifcnext.java')) $(Q (Join-Path $dir 'Snippet.java')) && java --enable-native-access=ALL-UNNAMED -cp $(Q $cls) Snippet $(Q $fix)" } }
    'kotlin' = { param($code, $dir, $fix)
        Write-File (Join-Path $dir 'Snippet.kt') "import dev.ifcnext.kotlin.*`n`nfun main(args: Array<String>) {`n    IfcModel.open(args[0]).use { m ->`n$(Indent $code '        ')`n    }`n}`n"
        $jar = Join-Path $dir 'snippet.jar'
        @{ Line = "javac -d $(Q $JOut) $(Q (Join-Path $B 'java\src\dev\ifcnext\Ifcnext.java')) && kotlinc -cp $(Q $JOut) $(Q (Join-Path $B 'kotlin\src\Ifcnext.kt')) $(Q (Join-Path $dir 'Snippet.kt')) -include-runtime -d $(Q $jar) && java --enable-native-access=ALL-UNNAMED -cp $(Q ($jar + $sep + $JOut)) SnippetKt $(Q $fix)" } }
    'go' = { param($code, $dir, $fix)
        $mod = 'github.com/chuongmep/ifc-next/bindings/go'
        Write-File (Join-Path $dir 'go.mod') "module snippet`n`ngo 1.21`n`nrequire $mod v0.0.0`n`nreplace $mod => $(Fwd (Join-Path $B 'go'))`n"
        Write-File (Join-Path $dir 'main.go') "package main`n`nimport (`n`t`"fmt`"`n`t`"os`"`n`t`"strings`"`n`n`tifcnext `"$mod`"`n)`n`nvar _ = strings.TrimSpace`n`nfunc main() {`n`tif err := run(); err != nil {`n`t`tfmt.Println(`"error:`", err)`n`t`tos.Exit(1)`n`t}`n}`n`nfunc run() error {`n`tm, err := ifcnext.Open(os.Args[1])`n`tif err != nil {`n`t`treturn err`n`t}`n`tdefer m.Close()`n$(Indent $code "`t")`n`treturn nil`n}`n"
        @{ Line = "go run . $(Q $fix)"; Cwd = $dir } }
    'swift' = { param($code, $dir, $fix)
        $dir = Join-Path $dir 'snippet'  # not named "swift": SwiftPM names a package after its folder, as the binding's
        Write-File (Join-Path $dir 'Package.swift') "// swift-tools-version:5.9`nimport PackageDescription`n`nlet package = Package(`n    name: `"Snippet`",`n    dependencies: [.package(path: `"$(Fwd (Join-Path $B 'swift'))`")],`n    targets: [.executableTarget(name: `"Snippet`", dependencies: [.product(name: `"Ifcnext`", package: `"swift`")])]`n)`n"
        Write-File (Join-Path $dir 'Sources\Snippet\main.swift') "import Foundation`nimport Ifcnext`n`nlet m = try Model(path: CommandLine.arguments[1])`n$code`n"
        @{ Line = "swift run --scratch-path $(Q (Join-Path $dir '.build')) -Xlinker -L$(Q $LibDir) Snippet $(Q $fix)"; Cwd = $dir } }
    'ruby' = { param($code, $dir, $fix)
        Write-File (Join-Path $dir 't.rb') "require `"ifcnext`"`n`nm = Ifcnext.open(ARGV.fetch(0))`n$code`n"
        @{ Line = "ruby -I $(Q (Join-Path $B 'ruby')) $(Q (Join-Path $dir 't.rb')) $(Q $fix)" } }
    'php' = { param($code, $dir, $fix)
        Write-File (Join-Path $dir 't.php') "<?php`nrequire $(ConvertTo-Json (Join-Path $B 'php\Ifcnext.php'));`n`nuse Ifcnext\Model;`n`n`$m = Model::open(`$argv[1]);`n$code`n"
        @{ Line = "php -d ffi.enable=1 $(Q (Join-Path $dir 't.php')) $(Q $fix)" } }
    'c' = { param($code, $dir, $fix)
        $src = Join-Path $dir 'snippet.c'
        Write-File $src ("#include <stdio.h>`n#include `"ifcnext.h`"`n`nint main(int argc, char **argv) {`n    char path[2048], open_req[4096];`n    size_t n = 0;`n    if (argc < 2) return 2;`n    for (const char *c = argv[1]; *c && n + 2 < sizeof path; c++) {`n        if (*c == '\\' || *c == '`"') path[n++] = '\\';`n        path[n++] = *c;`n    }`n    path[n] = '\0';`n    snprintf(open_req, sizeof open_req, `"{\`"op\`":\`"open\`",\`"path\`":\`"%s\`"}`", path);`n    ifcnext_handle *m = NULL;`n    ifcnext_bytes open_err = {0};`n    if (ifcnext_new(open_req, &m, &open_err) != IFCNEXT_OK) return 1;`n    ifcnext_free(open_err);`n    {`n" + (Indent $code '        ') + "`n    }`n    ifcnext_close(m);`n    return 0;`n}`n")
        $l = Get-CCommand 'c' 'snippet' $src $fix
        if ($l) { @{ Line = $l; Cwd = $dir } } else { @{ Skip = 'no C compiler' } } }
    'cpp' = { param($code, $dir, $fix)
        $src = Join-Path $dir 'snippet.cpp'
        Write-File $src "#include <iostream>`n#include <string>`n#include <vector>`n`n#include `"ifcnext.hpp`"`n`nint main(int, char** argv) {`n    ifcnext::Model m(argv[1]);`n$(Indent $code '    ')`n}`n"
        $l = Get-CCommand 'cpp' 'snippet' $src $fix
        if ($l) { @{ Line = $l; Cwd = $dir } } else { @{ Skip = 'no C++ compiler' } } }
    'rust' = { param($code, $dir, $fix)
        $uses = @($code -split "`r?`n" | Where-Object { $_ -match '^use ' })
        $body = (@($code -split "`r?`n" | Where-Object { $_ -notmatch '^use ' }) -join "`n").Trim()
        Write-File (Join-Path $dir 'Cargo.toml') "[package]`nname = `"snippet-$(Split-Path -Leaf (Split-Path -Parent $dir))`"`nversion = `"0.0.0`"`nedition = `"2021`"`npublish = false`n`n[dependencies]`nifcnext = { path = $(ConvertTo-Json (Join-Path $Root 'crates\ifcnext')) }`nserde_json = `"1`"`n`n[workspace]`n"
        Write-File (Join-Path $dir 'src\main.rs') (($uses -join "`n") + "`n`nfn main() -> Result<(), Box<dyn std::error::Error>> {`n    let m = ifcnext::Model::open(std::env::args().nth(1).ok_or(`"usage: snippet <model.ifc>`")?)?;`n" + (Indent $body '    ') + "`n    Ok(())`n}`n")
        @{ Line = "cargo run -q --manifest-path $(Q (Join-Path $dir 'Cargo.toml')) --target-dir $(Q (Join-Path $Root 'target')) -- $(Q $fix)" } }
}
$snippetFiles = @{ python = 'python.py'; node = 'javascript.js'; dotnet = 'csharp.cs'; java = 'java.java'; kotlin = 'kotlin.kt'; go = 'go.go'
    swift = 'swift.swift'; ruby = 'ruby.rb'; php = 'php.php'; c = 'c.c'; cpp = 'cpp.cpp'; rust = 'rust.rs' }
$snippetSets = [ordered]@{ clash = $ClashFixture; units = $Fixture }

# Runs every snippet set of one language; returns the result text.
function Invoke-Snippets([string]$name) {
    if (-not $snippetRuns.Contains($name)) { return 'PASS (no snippets: same code as another row)' }
    $bad = @()
    foreach ($set in $snippetSets.Keys) {
        $file = Join-Path $Snip "$set\$($snippetFiles[$name])"
        if (-not (Test-Path $file)) { continue }
        $base = $file -replace '\.[^.\\/]+$', ''
        $dir = Join-Path $Out "snippets\$set\$name"
        if (Test-Path $dir) { Get-ChildItem $dir -Exclude '.build', 'bin', 'obj', 'target' | Remove-Item -Recurse -Force }
        $plan = & $snippetRuns[$name] ([IO.File]::ReadAllText($file).TrimEnd()) $dir $snippetSets[$set]
        if ($plan.Skip) { $bad += "$set skipped: $($plan.Skip)"; continue }
        Write-Host "== $name snippet: $set"
        $r = Invoke-Line $plan.Line $(if ($plan.Cwd) { $plan.Cwd } else { $Root })
        if ($r.Text) { Write-Host $r.Text }
        $got = @(($r.Text -split "\r?\n") | ForEach-Object { $_.TrimEnd() } | Where-Object { $_ -ne '' })
        if (Test-Path "$base.contains") {
            $missing = @((Get-Content "$base.contains") | Where-Object { $_ -and -not $r.Text.Contains($_) })
            if ($r.Code -ne 0 -or $missing.Count) { $bad += "$set (exit $($r.Code); missing: $($missing -join ', '))" }
            continue
        }
        $f = if (Test-Path "$base.out") { "$base.out" } else { Join-Path (Split-Path -Parent $file) 'output.txt' }
        $want = @((Get-Content $f) | Where-Object { $_ -ne '' })
        $tail = if ($got.Count -ge $want.Count) { $got[($got.Count - $want.Count)..($got.Count - 1)] } else { $got }
        if ($r.Code -ne 0 -or (($tail -join "`n") -cne ($want -join "`n"))) { $bad += "$set (exit $($r.Code), output differs from $(Split-Path -Leaf $f))" }
    }
    if ($bad.Count) { "FAIL ($($bad -join '; '))" } else { "PASS (snippets: $(@($snippetSets.Keys) -join ', '))" }
}

# -Require: "bun" is the short name of "node (bun)"; unknown names are a usage error
function Get-ShortName([string]$name) { if ($name -match '\((\w+)\)$') { $Matches[1] } else { $name } }
$known = @($tests.Keys | ForEach-Object { Get-ShortName $_ }) + @($tests.Keys) + @('all')
$bad = @($Require | Where-Object { $known -notcontains $_ })
if ($bad.Count) { throw "-Require: unknown language(s) $($bad -join ', '); known: $((@($tests.Keys | ForEach-Object { Get-ShortName $_ }) + 'all') -join ', ')" }
function Test-Required([string]$name) {
    [bool]($Require | Where-Object { $_ -eq 'all' -or $_ -eq $name -or $_ -eq (Get-ShortName $name) })
}

$results = [ordered]@{}
foreach ($name in $tests.Keys) {
    if ($Only.Count -and -not ($Only | Where-Object { $name -eq $_ -or $name -like "$_ *" })) { continue }
    Write-Host "== $name"
    $plan = & $tests[$name]
    if ($plan.Skip) {
        $results[$name] = if (Test-Required $name) { "FAIL (required, but skipped: $($plan.Skip))" } else { "SKIPPED ($($plan.Skip))" }
    } else {
        if ($Snippets) {
            $results[$name] = Invoke-Snippets $name
            Write-Host "-> $($results[$name])"
            continue
        }
        $cwd = if ($plan.Cwd) { $plan.Cwd } else { $Root }
        $r = Invoke-Line $plan.Line $cwd
        if ($r.Text) { Write-Host $r.Text }
        if ($Examples) {
            # the example's output must end with the expected lines (build tools may print before it)
            $lang = ($name -split ' ')[0]
            $f = Join-Path $B "$lang\example.out"
            if (-not (Test-Path $f)) { $f = Join-Path $B 'example_output.txt' }
            $want = @((Get-Content $f) | Where-Object { $_ -ne '' })
            $got = @(($r.Text -split "\r?\n") | ForEach-Object { $_.TrimEnd() } | Where-Object { $_ -ne '' })
            $tail = if ($got.Count -ge $want.Count) { $got[($got.Count - $want.Count)..($got.Count - 1)] } else { $got }
            $same = $r.Code -eq 0 -and (($tail -join "`n") -ceq ($want -join "`n"))
            $results[$name] = if ($same) { 'PASS (output matches ' + (Split-Path -Leaf $f) + ')' } else { "FAIL (exit $($r.Code), output differs from $(Split-Path -Leaf $f))" }
        } else {
            $results[$name] = if ($r.Code -eq 0 -and $r.Text -match 'PASS') { 'PASS' } else { "FAIL (exit $($r.Code))" }
            if ($results[$name] -eq 'PASS' -and $clashTests.Contains($name)) {
                Write-Host "== $name clash tests"
                $cp = & $clashTests[$name]
                $c = Invoke-Line $cp.Line $(if ($cp.Cwd) { $cp.Cwd } else { $Root })
                if ($c.Text) { Write-Host $c.Text }
                $results[$name] = if ($c.Code -eq 0) { 'PASS (smoke + clash tests)' } else { "FAIL (clash tests, exit $($c.Code))" }
                if ($c.Code -eq 0 -and $convertTests.Contains($name)) {
                    Write-Host "== $name convert tests"
                    $vp = & $convertTests[$name]
                    $v = Invoke-Line $vp.Line $(if ($vp.Cwd) { $vp.Cwd } else { $Root })
                    if ($v.Text) { Write-Host $v.Text }
                    $results[$name] = if ($v.Code -eq 0) { 'PASS (smoke + clash + convert tests)' } else { "FAIL (convert tests, exit $($v.Code))" }
                    if ($v.Code -eq 0 -and $validateTests.Contains($name)) {
                        Write-Host "== $name validate tests"
                        $tp = & $validateTests[$name]
                        $t = Invoke-Line $tp.Line $(if ($tp.Cwd) { $tp.Cwd } else { $Root })
                        if ($t.Text) { Write-Host $t.Text }
                        $results[$name] = if ($t.Code -eq 0) { 'PASS (smoke + clash + convert + validate tests)' } else { "FAIL (validate tests, exit $($t.Code))" }
                    }
                }
            }
        }
    }
    Write-Host "-> $($results[$name])"
}

Write-Host ""
Write-Host "| Language | Result |"
Write-Host "|---|---|"
foreach ($k in $results.Keys) { Write-Host "| $k | $($results[$k]) |" }
$summary = ($results.Keys | ForEach-Object { "| $_ | $($results[$_]) |" }) -join "`n"
[IO.File]::WriteAllText((Join-Path $Out $(if ($Snippets) { 'snippets.md' } else { S 'results.md' 'examples.md' })), "| Language | Result |`n|---|---|`n$summary`n")
if ($results.Values | Where-Object { $_ -like 'FAIL*' }) { exit 1 }
exit 0
