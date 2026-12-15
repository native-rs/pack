param([Parameter(Mandatory)][string]$Baseline, [Parameter(Mandatory)][string]$Candidate,
      [Parameter(Mandatory)][string]$Evidence)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or !$env:RUNNER_TEMP -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_REPOSITORY -cne 'native-rs/pack' -or
    $env:GITHUB_REF -cne 'refs/heads/bench/pack-7z-solid-memory') {
    throw 'Only run this pilot on the isolated Pack Windows runner.'
}
$slots = [Environment]::ProcessorCount
if ($slots -lt 2) { throw 'At least two processor slots are needed to exercise solid groups.' }
$volume = Get-Volume -DriveLetter (([IO.Path]::GetPathRoot($env:RUNNER_TEMP))[0])
if ($volume.FileSystem -ne 'NTFS') { throw 'Benchmark scratch must be on NTFS.' }
$paths = @{ baseline=(Resolve-Path -LiteralPath $Baseline).Path
            candidate=(Resolve-Path -LiteralPath $Candidate).Path }
$Evidence = (New-Item -ItemType Directory -Force -Path $Evidence).FullName
$root = (New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP ("pack-7z-solid-" + [Guid]::NewGuid()))).FullName
$fixtureTool = Join-Path $PSScriptRoot '7z-solid-memory-fixtures.py'
$pairCount = 12
function Sha([string]$File) { (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash }
function Median($Values) {
    $sorted = @($Values | Sort-Object)
    if (!$sorted.Count) { throw 'No measurements' }
    $mid = [int][Math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2 -eq 1) { return $sorted[$mid] }
    ($sorted[$mid - 1] + $sorted[$mid]) / 2
}
function Measure-Create([string]$Variant, [int]$Pair, [string]$Archive, [string]$Source) {
    $start = [Diagnostics.ProcessStartInfo]::new($paths[$Variant])
    foreach ($arg in @('create', $Archive, $Source)) { $start.ArgumentList.Add($arg) }
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $proc = [Diagnostics.Process]::Start($start)
    $private = 0L; $working = 0L; $samples = 0
    try {
        # Keep the process handle open across Exit to read accumulated CPU time.
        $null = $proc.Handle
        $copy = $proc.StandardOutput.BaseStream.CopyToAsync([IO.Stream]::Null)
        while (!$proc.WaitForExit(2)) {
            if ($clock.Elapsed.TotalSeconds -gt 120) { throw "$Variant 7z creation timed out." }
            $proc.Refresh()
            try {
                $private = [Math]::Max($private, $proc.PrivateMemorySize64)
                $working = [Math]::Max($working, $proc.PeakWorkingSet64)
                $samples++
            } catch [InvalidOperationException] { if (!$proc.HasExited) { throw } }
        }
        $clock.Stop()
        # Task's completion value is an implementation detail, not a sample row.
        $null = $copy.GetAwaiter().GetResult()
        if ($proc.ExitCode -ne 0) { throw "$Variant failed: exit $($proc.ExitCode)" }
        $cpu = $proc.TotalProcessorTime.TotalMilliseconds
        if (!$samples -or $private -le 0 -or $working -le 0 -or $cpu -le 0) {
            throw "$Variant has incomplete resource observations."
        }
        [pscustomobject]@{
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
function Verify-Decoded([string]$Source, [string]$Output) {
    $json = @(python $fixtureTool verify $Source $Output)
    if ($LASTEXITCODE) { throw 'Decoded paths, empty directories, sizes or SHA-256 differ.' }
    ($json -join "`n") | ConvertFrom-Json
}
$receipt = [ordered]@{
    result='not passed'; reference=$env:PACK_REFERENCE; candidate=(git rev-parse HEAD)
    os=[Environment]::OSVersion.VersionString; filesystem=$volume.FileSystem
    processor_slots=$slots; excluded_warmup_pairs=1; measured_pairs=$pairCount
    toolchain=(rustc --version)
    memory='peak Windows working set as observed during live 2ms polling; private is sampled, not OS peak'
    binaries=@{baseline=(Sha $paths.baseline); candidate=(Sha $paths.candidate)}
    verifier=@{source='Pack decoder and byte-identical archives'; official=$false}
    fixtures=@{}
}
$verifier = Join-Path $root '7zr.exe'
try {
    if ($receipt.binaries.baseline -ceq $receipt.binaries.candidate) {
        throw 'Invalid A/B comparison: baseline and candidate SHA-256 are identical.'
    }
    try {
        Invoke-WebRequest -Uri 'https://github.com/ip7z/7zip/releases/download/26.06/7zr.exe' `
            -OutFile $verifier -MaximumRetryCount 1 -TimeoutSec 30
    } catch {
        # A network error cannot waive correctness or make an unknown binary trusted.
        $receipt.verifier.unavailable = $_.Exception.Message
        $verifier = $null
    }
    if ($verifier) {
        $digest = 'e80db2dad715a6c5adabe292d31ed54e11f4e9b99ca349827b50573b175891bc'
        if ((Get-Item -LiteralPath $verifier).Length -ne 600064 -or (Sha $verifier) -ne $digest) {
            throw 'The downloaded official standalone 7-Zip verification executable does not match the reviewed bytes.'
        }
        $receipt.verifier = @{source='Pack plus independently downloaded 7-Zip 26.06 (7zr.exe)'; official=$true; sha256=$digest}
    }

    $gates = @()
    foreach ($case in @('tiny', 'cross4m', 'oversized')) {
        $scenario = (New-Item -ItemType Directory -Path (Join-Path $root $case)).FullName
        $source = Join-Path $scenario 'fixture'
        python $fixtureTool generate $source $case
        if ($LASTEXITCODE) { throw "Couldn't generate $case fixture." }
        $samples = [Collections.Generic.List[object]]::new()
        $knownHash = $null
        $record = [ordered]@{ verification=@{}; samples=$samples }
        $receipt.fixtures[$case] = $record
        for ($i=0; $i -le $pairCount; $i++) {
            $order = if ($i % 2) { 'baseline','candidate' } else { 'candidate','baseline' }
            foreach ($variant in $order) {
                $archive = Join-Path $scenario "$variant-$i.7z"
                $sample = Assert-Measurement @(Measure-Create $variant $i $archive $source) $variant $i
                $hash = Sha $archive
                if (!$knownHash) { $knownHash = $hash; $record.archive_bytes = (Get-Item -LiteralPath $archive).Length }
                if ($hash -cne $knownHash) { throw "$case archive bytes changed in pair ${i}: $variant" }
                if ($verifier) {
                    & $verifier t '-bso0' '-bsp0' '-bse2' $archive
                    if ($LASTEXITCODE) { throw "Official 7-Zip rejected $case/$variant pair $i." }
                }
                if ($i -eq 0 -or $i -eq $pairCount) {
                    $out = Join-Path $scenario "$variant-$i-out"
                    & $paths[$variant] extract $archive $out
                    if ($LASTEXITCODE) { throw "$variant cannot extract its own $case archive." }
                    $record.verification["$variant-$i-pack"] = Verify-Decoded $source $out
                    Remove-Item -LiteralPath $out -Force -Recurse
                    if ($verifier -and $i -eq $pairCount) {
                        & $verifier x '-y' '-bso0' '-bsp0' '-bse2' "-o$out" $archive
                        if ($LASTEXITCODE) { throw "Official 7-Zip cannot extract $case/$variant." }
                        $record.verification["$variant-$i-7zip"] = Verify-Decoded $source $out
                        Remove-Item -LiteralPath $out -Force -Recurse
                    }
                }
                if ($i) { $samples.Add($sample) }
                Remove-Item -LiteralPath $archive -Force
            }
        }
        $record.sha256 = $knownHash
        $record.medians = @{}
        $record.paired_candidate_minus_baseline = @{}
        $record.wins = @{}
        $record.p95 = @{}
        $refs = @($samples | Where-Object { $_.variant -ceq 'baseline' })
        $cands = @($samples | Where-Object { $_.variant -ceq 'candidate' })
        if ($samples.Count -ne (2 * $pairCount) -or $refs.Count -ne $pairCount -or $cands.Count -ne $pairCount) {
            throw "Expected $pairCount measured pairs, found $($refs.Count) baseline and $($cands.Count) candidate rows"
        }
        foreach ($metric in 'duration_ms','cpu_ms','peak_ws_sampled_bytes','max_private_sampled_bytes') {
            $record.medians[$metric] = @{ baseline=(Median @($refs.$metric)); candidate=(Median @($cands.$metric)) }
            $p95index = [int][Math]::Ceiling(.95 * $pairCount) - 1
            $record.p95[$metric] = @{
                baseline=@($refs.$metric | Sort-Object)[$p95index]
                candidate=@($cands.$metric | Sort-Object)[$p95index]
            }
            $deltas = @(
                for ($i=0; $i -lt $pairCount; $i++) {
                    if ($cands[$i].pair -ne ($i + 1) -or $refs[$i].pair -ne ($i + 1)) { throw 'Unexpected trial pair ordering' }
                    $cands[$i].$metric - $refs[$i].$metric
                }
            )
            $record.wins[$metric] = @($deltas | Where-Object { $_ -lt 0 }).Count
            $record.paired_candidate_minus_baseline[$metric] = Median $deltas
        }
        $deltaMem = $record.paired_candidate_minus_baseline.max_private_sampled_bytes
        $deltaWs = $record.paired_candidate_minus_baseline.peak_ws_sampled_bytes
        if ($case -ceq 'cross4m') {
            $privateMin = [Math]::Max(4MB, $record.medians.max_private_sampled_bytes.baseline * .15)
            if ($deltaMem -gt -$privateMin -or $deltaWs -gt -3MB -or
                $record.wins.max_private_sampled_bytes -lt 9) {
                $gates += "$case did not independently verify material private and working-set savings."
            }
        } elseif ($deltaMem -gt 2MB -or $deltaWs -gt 2MB) {
            $gates += "$case memory regression."
        }
        # Explicit non-regression heuristic, not evidence that the benchmark is faster.
        foreach ($metric in 'duration_ms','cpu_ms') {
            if ($record.paired_candidate_minus_baseline[$metric] -gt
                [Math]::Max(25, .15 * $record.medians[$metric].baseline)) {
                $gates += "$case $metric regression."
            }
        }
    }
    $receipt.gates = $gates
    if ($gates.Count) { throw ($gates -join ' ') }
    $receipt.result = 'passed memory-only gate'
} catch {
    $receipt.failure = $_.Exception.Message
    throw
} finally {
    $receipt | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $Evidence 'results.json') -Encoding utf8
    Remove-Item -LiteralPath $root -Force -Recurse
}
