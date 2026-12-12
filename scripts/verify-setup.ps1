# Run only on an isolated GitHub Windows runner. The previous installer is pinned by digest.
param([Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Binary)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Use an isolated hosted runner.' }
$folder = Join-Path $env:RUNNER_TEMP 'native pack setup test'
$exe = Join-Path $folder 'Pack.exe'
$start = Join-Path ([Environment]::GetFolderPath('Programs')) 'native\Pack.lnk'
$desktop = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Pack.lnk'
$expected = (Get-FileHash -LiteralPath $Binary).Hash
$shell = New-Object -ComObject WScript.Shell
function Invoke-Wizard([string]$File, [string[]]$Options) {
    $flags = @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART') + $Options
    $process = Start-Process -FilePath $File -ArgumentList $flags -Wait -PassThru
    if ($process.ExitCode) { throw "$File failed with $($process.ExitCode)" }
}
function Test-Shortcut([string]$Link) {
    if (!(Test-Path -LiteralPath $Link) -or $shell.CreateShortcut($Link).TargetPath -ne $exe) {
        throw "Shortcut missing or points to a different file: $Link"
    }
}
function Test-Install {
    if ((Get-FileHash -LiteralPath $exe).Hash -ne $expected) { throw 'Installed binary mismatch' }
    Test-Shortcut $start
    if (!(Test-Path -LiteralPath (Join-Path $folder 'Pack.ico'))) { throw 'Missing icon' }
}
function Remove-Installation {
    Invoke-Wizard (Join-Path $folder 'unins000.exe') @()
    foreach ($item in $exe, $start, $desktop) {
        if (Test-Path -LiteralPath $item) { throw "Still installed: $item" }
    }
}
$location = '/DIR="' + $folder + '"'
Invoke-Wizard $Setup @($location, '/MERGETASKS="!desktopicon"')
Test-Install
if (Test-Path -LiteralPath $desktop) { throw 'Unexpected desktop icon' }
Remove-Installation
Write-Host 'Fresh install, shortcut and removal passed.'
$previous = Join-Path $env:RUNNER_TEMP 'previous.exe'
gh release download v0.1.0-preview --pattern Pack-Setup-0.1.0-x64.exe --output $previous
if ($LASTEXITCODE -or (Get-FileHash $previous).Hash -ne '8ed4c540ba998e13ad9d3286c3467ba8fc749285f43805256c897b09236c6c2a') {
    throw 'Old installer unavailable or changed'
}
Invoke-Wizard $previous @($location, '/MERGETASKS="desktopicon"')
Test-Shortcut $desktop
$old = (Get-FileHash $exe).Hash
$sentinel = Join-Path $folder 'user data.txt'
Set-Content -LiteralPath $sentinel 'Keep this file'
$original = (Get-FileHash $sentinel).Hash
Invoke-Wizard $Setup @()
Test-Install
Test-Shortcut $desktop
if ($old -eq $expected) { throw 'Executable did not change' }
powershell.exe -NoProfile -File ./scripts/preview-window.ps1 -Executable $exe -Output "$pwd/installed"
if ($LASTEXITCODE) { throw 'Installed ZIP smoke test failed' }
Remove-Installation
if ((Get-FileHash $sentinel).Hash -ne $original) { throw 'Unrelated file changed' }
Write-Host 'Upgrade preserved location, shortcuts and user file. Installed ZIP extraction passed.'
