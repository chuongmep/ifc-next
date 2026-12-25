# Used by build.yml on Windows, with the variables of the install step (IFCNEXT_DOWNLOAD, ..):
# install.ps1 adds its folder to the user PATH once, and leaves the other entries as they are stored.
$ErrorActionPreference = 'Stop'
$env:IFCNEXT_NO_MODIFY_PATH = ''
$before = '%USERPROFILE%\mine;C:\other'
$environment = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
$environment.SetValue('Path', $before, 'ExpandString')
foreach ($run in 1, 2) {
    Get-Content -Raw (Join-Path $PSScriptRoot '..\install.ps1') | Invoke-Expression
    $path = $environment.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    if ($path -ne "$before;$env:IFCNEXT_INSTALL") { throw "user PATH after run ${run}: $path" }
    if ($environment.GetValueKind('Path') -ne 'ExpandString') { throw 'the user PATH no longer expands its variables' }
}
