# Install the ifcnext command line on Windows from the GitHub release.
#
#   irm https://ifcnext.org/install.ps1 | iex
#
# Options (environment variables):
#   IFCNEXT_VERSION   a version such as 0.2.1 (default: the latest release)
#   IFCNEXT_INSTALL   the folder for ifcnext.exe (default: %LOCALAPPDATA%\Programs\ifcnext)
#   IFCNEXT_DOWNLOAD  a mirror of the release files (default: the GitHub release of that version)
#   IFCNEXT_NO_MODIFY_PATH=1  leave the user PATH alone
#
# The archive is checked against the release's SHA256SUMS.txt before anything is installed.
# The folder is added to your user PATH (no administrator rights needed).
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$repo = 'chuongmep/ifc-next'
$dir = if ($env:IFCNEXT_INSTALL) { $env:IFCNEXT_INSTALL } else { Join-Path $env:LOCALAPPDATA 'Programs\ifcnext' }

$arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
$rid = switch ($arch) {
    'AMD64' { 'win-x64' }
    'ARM64' { 'win-arm64' }
    default { throw "ifcnext install: unsupported processor $arch" }
}

$ver = $env:IFCNEXT_VERSION
if (-not $ver) {
    # the latest release, from the redirect of /releases/latest (no API rate limit)
    $r = [System.Net.HttpWebRequest]::Create("https://github.com/$repo/releases/latest")
    $r.AllowAutoRedirect = $false
    $resp = $r.GetResponse()
    $ver = ($resp.Headers['Location'] -split '/tag/')[-1]
    $resp.Close()
}
$ver = $ver.TrimStart('v')
if (-not $ver) { throw "ifcnext install: could not find the latest release of $repo" }

$file = "ifcnext-cli-$ver-$rid.zip"
$base = if ($env:IFCNEXT_DOWNLOAD) { $env:IFCNEXT_DOWNLOAD.TrimEnd('/') } else { "https://github.com/$repo/releases/download/v$ver" }
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("ifcnext-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Write-Host "Downloading ifcnext $ver for $rid"
    Invoke-WebRequest "$base/$file" -OutFile (Join-Path $tmp $file) -UseBasicParsing
    Invoke-WebRequest "$base/SHA256SUMS.txt" -OutFile (Join-Path $tmp 'SHA256SUMS.txt') -UseBasicParsing

    $line = Get-Content (Join-Path $tmp 'SHA256SUMS.txt') | Where-Object { $_ -match " \*?$([regex]::Escape($file))$" }
    if (-not $line) { throw "ifcnext install: $file is not listed in SHA256SUMS.txt" }
    $want = ($line -split '\s+')[0].ToLower()
    $got = (Get-FileHash (Join-Path $tmp $file) -Algorithm SHA256).Hash.ToLower()
    if ($want -ne $got) { throw "ifcnext install: checksum mismatch for $file" }

    Expand-Archive (Join-Path $tmp $file) -DestinationPath (Join-Path $tmp 'x') -Force
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
    Copy-Item (Join-Path $tmp 'x\ifcnext.exe') (Join-Path $dir 'ifcnext.exe') -Force
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

if (-not $env:IFCNEXT_NO_MODIFY_PATH) {
    # Read and written as it is stored: [Environment] would replace variables
    # such as %USERPROFILE% in the other entries by the folders of today.
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    try {
        $userPath = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $entries = $userPath -split ';' | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') }
        if ($entries -notcontains $dir.TrimEnd('\')) {
            $kind = if ($key.GetValueNames() -contains 'Path') { $key.GetValueKind('Path') } else { 'ExpandString' }
            $key.SetValue('Path', ($(if ($userPath) { "$($userPath.TrimEnd(';'));" } else { '' }) + $dir), $kind)
            # tells running programs that the variables changed, which SetValue does not
            [Environment]::SetEnvironmentVariable('IFCNEXT_INSTALLED', $null, 'User')
            Write-Host "Added $dir to your user PATH (open a new terminal to use it)"
        }
    } finally {
        $key.Close()
    }
}
$env:Path = "$dir;$env:Path"
Write-Host "Installed $(& (Join-Path $dir 'ifcnext.exe') --version) to $dir\ifcnext.exe"
