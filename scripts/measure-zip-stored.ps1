[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][string]$Candidate,
    [Parameter(Mandatory)][string]$Evidence
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:RUNNER_TEMP -or !$IsWindows) {
    throw 'Only run on a disposable hosted Windows machine.'
}
$physical = [Environment]::ProcessorCount
if ($physical -lt 2) { throw 'At least two processor slots are needed to exercise parallel batches' }
$volume = Get-Volume -DriveLetter (([IO.Path]::GetPathRoot($env:RUNNER_TEMP))[0])
if ($volume.FileSystem -ne 'NTFS') { throw 'Benchmark scratch must be on NTFS' }
$paths = @{
    baseline = (Resolve-Path -LiteralPath $Baseline).Path
    candidate = (Resolve-Path -LiteralPath $Candidate).Path
}
$null = New-Item -ItemType Directory -Force -Path $Evidence
$root = Join-Path $env:RUNNER_TEMP ("pack-zip-stored-" + [Guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $root
$python = Join-Path $PSScriptRoot 'zip-stored-fixtures.py'
$numPairs = 14
function Sha([string]$File) { (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash }
function Measure-Create([string]$Variant, [int]$Pair, [string]$Archive, [string]$Source) {
    $start = [Diagnostics.ProcessStartInfo]::new($paths[$Variant])
    foreach ($arg in @('create',$Archive,$Source)) { $start.ArgumentList.Add($arg) }
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $proc = [Diagnostics.Process]::Start($start)
    $private = 0L
    $working = 0L
    $samples = 0
    try {
        # Keep the process handle open across Exit to read its accumulated CPU time.
        $null = $proc.Handle
        $copy = $proc.StandardOutput.BaseStream.CopyToAsync([IO.Stream]::Null)
        while (!$proc.WaitForExit(2)) {
            if ($clock.Elapsed.TotalSeconds -gt 120) { throw "$Variant ZIP create timed out" }
            $proc.Refresh()
            try {
                $private = [Math]::Max($private,$proc.PrivateMemorySize64)
                $working = [Math]::Max($working,$proc.PeakWorkingSet64)
                $samples++
            } catch [InvalidOperationException] { if (!$proc.HasExited) { throw } }
        }
        $clock.Stop()
        # Task's completion value is an implementation detail, not a sample row.
        $null = $copy.GetAwaiter().GetResult()
        if ($proc.ExitCode -ne 0) { throw "$Variant exit $($proc.ExitCode)" }
        $cpu = $proc.TotalProcessorTime.TotalMilliseconds
        if (!$samples -or $working -le 0 -or $cpu -le 0) { throw "$Variant has incomplete resource observations" }
        return [pscustomobject]@{
            variant=$Variant; pair=$Pair; duration_ms=$clock.Elapsed.TotalMilliseconds
            cpu_ms=$cpu; peak_ws_sampled_bytes=$working
            max_private_sampled_bytes=$private; memory_samples=$samples
        }
    } finally { if (!$proc.HasExited) { $proc.Kill() }; $proc.Dispose() }
}
function Assert-Measurement([object[]]$Rows,[string]$Variant,[int]$Pair) {
    if ($Rows.Count -ne 1 -or $Rows[0] -isnot [pscustomobject]) {
        throw "$Variant pair $Pair must emit one measurement object, not $($Rows.Count) outputs"
    }
    $row = $Rows[0]
    $required = @('variant','pair','duration_ms','cpu_ms','peak_ws_sampled_bytes','max_private_sampled_bytes','memory_samples')
    if (Compare-Object @($required | Sort-Object) @($row.PSObject.Properties.Name | Sort-Object)) {
        throw "$Variant pair $Pair measurement schema differs"
    }
    if ($row.variant -isnot [string] -or $row.variant -cne $Variant -or
        $row.pair -isnot [int] -or $row.pair -ne $Pair -or
        $row.duration_ms -isnot [double] -or ![double]::IsFinite($row.duration_ms) -or $row.duration_ms -le 0 -or
        $row.cpu_ms -isnot [double] -or ![double]::IsFinite($row.cpu_ms) -or $row.cpu_ms -le 0 -or
        $row.peak_ws_sampled_bytes -isnot [long] -or $row.peak_ws_sampled_bytes -le 0 -or
        $row.max_private_sampled_bytes -isnot [long] -or $row.max_private_sampled_bytes -le 0 -or
        $row.memory_samples -isnot [int] -or $row.memory_samples -le 0) {
        throw "$Variant pair $Pair has invalid measurement types or values"
    }
    return $row
}
function Median($Values) {
    $v = @($Values | Sort-Object)
    if (!$v.Count) { throw 'No measurements' }
    $mid = [int][Math]::Floor($v.Count / 2)
    if ($v.Count % 2 -eq 1) { return $v[$mid] }
    return ($v[$mid - 1] + $v[$mid]) / 2
}
$receipt = [ordered]@{
    result='not passed'; reference=$env:PACK_REFERENCE; candidate=(git rev-parse HEAD)
    os=[Environment]::OSVersion.VersionString; filesystem=$volume.FileSystem
    processor_slots=$physical; excluded_warmup_pairs=1; measured_pairs=$numPairs
    memory='peak Windows working set as observed during live 2ms polling; private is sampled, not OS peak'
    binaries=@{baseline=(Sha $paths.baseline); candidate=(Sha $paths.candidate)}
    fixtures=@{}
}
try {
    foreach ($mode in @('stored','mixed')) {
        $scenario = Join-Path $root $mode
        $null = New-Item -ItemType Directory -Path $scenario
        $source = Join-Path $scenario 'fixture'
        python $python generate $source $mode
        if ($LASTEXITCODE) { throw "Couldn't generate $mode media fixtures" }
        $samples = [Collections.Generic.List[object]]::new()
        $knownHash = $null
        $record = [ordered]@{ verification=@{}; samples=$samples }
        $receipt.fixtures[$mode] = $record
        for ($i=0; $i -le $numPairs; $i++) {
            $order = if ($i % 2) { 'baseline','candidate' } else { 'candidate','baseline' }
            foreach ($variant in $order) {
                $zip = Join-Path $scenario "$variant-$i.zip"
                $sample = Assert-Measurement @(Measure-Create $variant $i $zip $source) $variant $i
                $hash = Sha $zip
                if (!$knownHash) { $knownHash = $hash }
                if ($hash -cne $knownHash) { throw "$mode archive bytes changed in pair ${i}: $variant" }
                if ($i -eq 0 -or $i -eq $numPairs) {
                    $out = Join-Path $scenario "$variant-$i-out"
                    & $paths[$variant] extract $zip $out
                    if ($LASTEXITCODE) { throw "$variant failed extracting its own exact archive" }
                    $verify = @(python $python verify $source $mode $zip (Join-Path $out 'fixture'))
                    if ($LASTEXITCODE) { throw "Independent CRC, hash and path verification failed for $mode/$variant" }
                    $record.verification["$variant-$i"] = ($verify -join "`n") | ConvertFrom-Json
                    Remove-Item -LiteralPath $out -Force -Recurse
                }
                if ($i) { $samples.Add($sample) }
                Remove-Item -LiteralPath $zip -Force
            }
        }
        $record.sha256 = $knownHash
        $record.medians = @{}
        $record.paired_candidate_minus_baseline = @{}
        $refs = @($samples | Where-Object { $_.variant -ceq 'baseline' })
        $cands = @($samples | Where-Object { $_.variant -ceq 'candidate' })
        if ($samples.Count -ne (2 * $numPairs) -or $refs.Count -ne $numPairs -or $cands.Count -ne $numPairs) {
            throw "Expected $numPairs measured pairs, found $($refs.Count) baseline and $($cands.Count) candidate rows"
        }
        foreach ($metric in 'duration_ms','cpu_ms','peak_ws_sampled_bytes','max_private_sampled_bytes') {
            $record.medians[$metric] = @{ baseline=(Median @($refs.$metric)); candidate=(Median @($cands.$metric)) }
            $record.paired_candidate_minus_baseline[$metric] = Median @(
                for ($i=0; $i -lt $numPairs; $i++) {
                    if ($cands[$i].pair -ne ($i + 1) -or $refs[$i].pair -ne ($i + 1)) { throw 'Unexpected trial pair ordering' }
                    $cands[$i].$metric - $refs[$i].$metric
                }
            )
        }
    }
    $receipt.result = 'passed'
} catch {
    $receipt.failure = $_.Exception.Message
    throw
} finally {
    $receipt | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $Evidence 'results.json') -Encoding utf8
    Remove-Item -LiteralPath $root -Force -Recurse
}
