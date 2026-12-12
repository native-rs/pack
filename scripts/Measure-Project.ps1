#requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][ValidateSet("Pack", "Path")][string]$Application,
    [Parameter(Mandatory)][string]$Output,
    [ValidateRange(1,100)][int]$Samples = 20
)
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ("native-bench-" + [guid]::NewGuid())
$files = Join-Path $root 'Проект'
New-Item -ItemType Directory -Path $files -Force | Out-Null
try {
    for ($i = 1; $i -le 100; $i++) {
        $file = Join-Path $files ('Документ {0:D3}.txt' -f $i)
        [IO.File]::WriteAllText($file, ("Строка $i " * 120), [Text.UTF8Encoding]::new($false))
    }
    $target = $files
    if ($Application -eq 'Pack') {
        $target = Join-Path $root 'Проект.zip'
        [IO.Compression.ZipFile]::CreateFromDirectory($files, $target)
    }
    & "$PSScriptRoot/Measure-Window.ps1" -Executable $Executable -Arguments @($target) -Samples $Samples -Output $Output
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
