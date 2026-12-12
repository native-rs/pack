#requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [string[]]$Arguments = @(),
    [ValidateRange(1, 100)][int]$Samples = 10,
    [ValidateRange(1, 90)][int]$TimeoutSeconds = 20,
    [ValidateRange(1, 60)][int]$SettleSeconds = 3,
    [string]$Output = "measurements-$([DateTime]::UtcNow.ToString('yyyyMMdd-HHmmssfff')).json"
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Use PowerShell on Windows with an interactive desktop.' }
$binary = Get-Item -LiteralPath $Executable
if ($binary.Extension -ne '.exe') { throw 'Expected a Windows executable.' }
if (Test-Path -LiteralPath $Output) { throw "Output already exists: $Output" }
$hash = (Get-FileHash -LiteralPath $binary.FullName).Hash
$pollMs = 25

function Measure-WindowSample {
    param([int]$Index)
    $info = [Diagnostics.ProcessStartInfo]::new($binary.FullName)
    $info.UseShellExecute = $false
    $info.WorkingDirectory = $binary.DirectoryName
    foreach ($arg in $Arguments) { $info.ArgumentList.Add($arg) }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($info)
    try {
        do {
            $process.Refresh()
            if ($process.HasExited) { throw "Process exited before its window was ready ($($process.ExitCode))." }
            if ($watch.Elapsed.TotalSeconds -ge $TimeoutSeconds) { throw 'No responsive window before timeout.' }
            if ($process.MainWindowHandle -ne [IntPtr]::Zero -and $process.Responding) { break }
            [Threading.Thread]::Sleep($pollMs)
        } while ($true)
        $watch.Stop()
        [Threading.Thread]::Sleep(1000 * $SettleSeconds)
        $process.Refresh()
        if ($process.HasExited -or $process.MainWindowHandle -eq [IntPtr]::Zero -or !$process.Responding) {
            throw 'The window did not remain responsive.'
        }
        [pscustomobject]@{
            Index = $Index
            ResponsiveWindowMs = [math]::Round($watch.Elapsed.TotalMilliseconds, 2)
            WorkingSetBytes = $process.WorkingSet64
            PrivateBytes = $process.PrivateMemorySize64
        }
    } finally {
        try {
            if (!$process.HasExited) {
                if (!$process.CloseMainWindow() -or !$process.WaitForExit(5000)) {
                    throw 'Could not close the launched window normally. The process was left running.'
                }
            }
        } finally {
            $process.Dispose()
        }
    }
}

function Get-SampleSummary {
    param([double[]]$Values)
    $sorted = @($Values | Sort-Object)
    $n = $sorted.Count
    $median = ($sorted[[math]::Floor(($n-1)/2)] + $sorted[[math]::Floor($n/2)]) / 2
    [pscustomobject]@{
        Median = [math]::Round($median, 2)
        P95 = if ($n -ge 20) { $sorted[[math]::Ceiling($n * 0.95) - 1] } else { $null }
    }
}

$started = [DateTime]::UtcNow.ToString('o')
$rows = @(for ($i = 1; $i -le $Samples; $i++) {
    Measure-WindowSample -Index $i
})
if ((Get-FileHash -LiteralPath $binary.FullName).Hash -ne $hash) { throw 'Executable changed during the run.' }
$record = [ordered]@{
    Schema = 1
    StartedUtc = $started
    Executable = $binary.Name
    Sha256 = $hash
    OS = [Environment]::OSVersion.VersionString
    Processor = $env:PROCESSOR_IDENTIFIER
    LogicalCores = [Environment]::ProcessorCount
    PollMs = $pollMs
    SettleSeconds = $SettleSeconds
    SampleCount = $rows.Count
    ResponsiveWindowMs = Get-SampleSummary -Values $rows.ResponsiveWindowMs
    WorkingSetBytes = Get-SampleSummary -Values $rows.WorkingSetBytes
    PrivateBytes = Get-SampleSummary -Values $rows.PrivateBytes
    Samples = $rows
}
$record | ConvertTo-Json -Depth 5 | Out-File -LiteralPath $Output -Encoding utf8 -NoClobber
[pscustomobject]$record
