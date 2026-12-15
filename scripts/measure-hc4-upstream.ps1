param([Parameter(Mandatory)][string]$Baseline, [Parameter(Mandatory)][string]$Candidate,
      [Parameter(Mandatory)][string]$RefSource, [Parameter(Mandatory)][string]$Evidence)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or !$env:RUNNER_TEMP -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_REPOSITORY -cne 'native-rs/pack' -or
    $env:GITHUB_REF -cne 'refs/heads/bench/pack-7z-hc4-upstream') {
    throw 'Only run this pilot on the isolated Pack Windows runner.'
}
$slots = [Environment]::ProcessorCount
if ($slots -lt 2) { throw 'At least two processor slots are needed to exercise solid groups.' }
$volume = Get-Volume -DriveLetter (([IO.Path]::GetPathRoot($env:RUNNER_TEMP))[0])
if ($volume.FileSystem -ne 'NTFS') { throw 'Benchmark scratch must be on NTFS.' }
$paths = @{ baseline=(Resolve-Path -LiteralPath $Baseline).Path
            candidate=(Resolve-Path -LiteralPath $Candidate).Path }
$Evidence = (New-Item -ItemType Directory -Force -Path $Evidence).FullName
$root = (New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP ("pack-hc4-upstream-" + [Guid]::NewGuid()))).FullName
$fixtureTool = Join-Path $PSScriptRoot 'hc4-pilot-fixtures.py'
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
    $argsForTool = if ($Variant -ceq 'official') {
        @('a','-t7z','-mx=1','-m0=LZMA2:d=1m:mf=hc4:fb=128:mc=8','-ms=off','-mmt=1',
          '-bso0','-bsp0','-bse2', $Archive, $Source)
    } else { @('create', $Archive, $Source) }
    foreach ($arg in $argsForTool) { $start.ArgumentList.Add($arg) }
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
    result='not passed'; reference=$env:PACK_REFERENCE; pilot_commit=(git rev-parse HEAD)
    os=[Environment]::OSVersion.VersionString; filesystem=$volume.FileSystem
    processor_slots=$slots; excluded_warmup_pairs=1; measured_pairs=$pairCount
    rust_toolchain=(rustc --version)
    memory='peak Windows working set as observed during live 2ms polling; private is sampled, not OS peak'
    binaries=@{baseline=(Sha $paths.baseline); candidate=(Sha $paths.candidate)}
    codec=@{crate_sha256=$env:LZMA_CRATE_SHA256; batch_patch_sha256=$env:HC4_PATCH_SHA256}
    fixtures=@{}
}
function Receive-Reviewed([string]$Url, [string]$Path, [string]$Expected) {
    Invoke-WebRequest -Uri $Url -OutFile $Path -MaximumRetryCount 1 -TimeoutSec 60
    if ((Sha $Path) -ne $Expected) { throw "Pinned download digest mismatch: $Url" }
}
try {
    $ProgressPreference = 'SilentlyContinue'
    $stable = 'https://github.com/ip7z/7zip/releases/download/26.06'
    $bootstrap = Join-Path $root '7zr.exe'
    $extra = Join-Path $root '7z2606-extra.7z'
    $sdk = Join-Path $root 'lzma2606.7z'
    Receive-Reviewed "$stable/7zr.exe" $bootstrap 'e80db2dad715a6c5adabe292d31ed54e11f4e9b99ca349827b50573b175891bc'
    Receive-Reviewed "$stable/7z2606-extra.7z" $extra '396c180f12d2247c24b0b1fcd482c6fc2a2700f61211ffede1061dd971f5e104'
    Receive-Reviewed "$stable/lzma2606.7z" $sdk $env:SDK_7Z_SHA256
    & $bootstrap x '-bso0' '-bsp0' '-bse2' "-o$root" $extra 'x64/7za.exe'
    if ($LASTEXITCODE) { throw 'Could not extract the official x64 standalone executable.' }
    $paths.official = Join-Path $root 'x64/7za.exe'
    if ((Get-Item -LiteralPath $paths.official).Length -ne 1328640 -or
        (Sha $paths.official) -ne 'dd3757f31c97e33776f2590317d4fb12f2da075db3dbb1e3f94d0f2a01d84ffa') {
        throw 'Official 7-Zip x64 executable does not match reviewed bytes.'
    }
    $receipt.binaries.official = Sha $paths.official
    if (@($receipt.binaries.Values | Sort-Object -Unique).Count -ne 3) {
        throw 'Invalid A/B comparison: three binary identities must differ.'
    }
    $sourceRoot = Join-Path $root 'fixtures'
    python $fixtureTool generate $sourceRoot $RefSource $sdk $paths.official
    if ($LASTEXITCODE) { throw 'Unable to create the benchmark fixtures.' }
    $gates = @()
    foreach ($sourceItem in (Get-ChildItem -LiteralPath $sourceRoot | Sort-Object Name)) {
        $case = $sourceItem.Name
        $source = $sourceItem.FullName
        $scenario = (New-Item -ItemType Directory -Path (Join-Path $root ("run-" + $case))).FullName
        $samples = [Collections.Generic.List[object]]::new()
        $expectedHash = $null
        $record = [ordered]@{ verification=@{}; samples=$samples; archive_bytes=@{} }
        $receipt.fixtures[$case] = $record
        $receipt.competitor = 'Official 7-Zip 26.06 x64, matching preset controls on single files. Folders are context only: Pack uses separate prepared groups, official runs single thread and no solid; not meaningfully equal tuning/CPU parallelism.'
        for ($i=0; $i -le $pairCount; $i++) {
            # Balanced positions, reverse the Pack pair and rotate the independent oracle.
            $order = switch ($i % 6) {
                0 { 'candidate','baseline','official' }
                1 { 'official','baseline','candidate' }
                2 { 'candidate','official','baseline' }
                3 { 'baseline','official','candidate' }
                4 { 'official','candidate','baseline' }
                5 { 'baseline','candidate','official' }
            }
            foreach ($variant in $order) {
                $archive = Join-Path $scenario "$variant-$i.7z"
                $sample = Assert-Measurement @(Measure-Create $variant $i $archive $source) $variant $i
                $hash = Sha $archive
                $archiveBytes = (Get-Item -LiteralPath $archive).Length
                if ($archiveBytes -isnot [long] -or $archiveBytes -le 0 -or $hash -cnotmatch '^[A-Fa-f0-9]{64}$') {
                    throw "$case/$variant pair $i has invalid archive evidence."
                }
                $record.archive_bytes[$variant] = $archiveBytes
                if ($variant -cne 'official') {
                    if (!$expectedHash) { $expectedHash = $hash }
                    if ($hash -cne $expectedHash) { throw "$case bytes changed in pair ${i}: $variant" }
                }
                & $paths.official t '-bso0' '-bsp0' '-bse2' $archive
                if ($LASTEXITCODE) { throw "Official 7-Zip rejected $case/$variant pair $i." }
                if ($i -eq 0 -or $i -eq $pairCount) {
                    $out = Join-Path $scenario "$variant-$i-out"
                    foreach ($decoder in @('baseline','candidate','official')) {
                        if ($decoder -ceq 'official') {
                            & $paths.official x '-y' '-bso0' '-bsp0' '-bse2' "-o$out" $archive
                        } else { & $paths[$decoder] extract $archive $out | Out-Null }
                        if ($LASTEXITCODE) { throw "$decoder cannot extract $case/$variant." }
                        $record.verification["$variant-$i-$decoder"] = Verify-Decoded $source $out
                        Remove-Item -LiteralPath $out -Force -Recurse
                    }
                }
                $sample | Add-Member -NotePropertyName archive_bytes -NotePropertyValue $record.archive_bytes[$variant]
                $sample | Add-Member -NotePropertyName archive_sha256 -NotePropertyValue $hash
                if ($i) { $samples.Add($sample) }
                Remove-Item -LiteralPath $archive -Force
            }
        }
        $record.pack_archive_sha256 = $expectedHash
        $record.medians = @{}
        $record.paired_candidate_minus_baseline = @{}
        $record.wins = @{}
        $record.p95 = @{}
        $refs = @($samples | Where-Object { $_.variant -ceq 'baseline' })
        $cands = @($samples | Where-Object { $_.variant -ceq 'candidate' })
        $official = @($samples | Where-Object { $_.variant -ceq 'official' })
        if ($samples.Count -ne (3 * $pairCount) -or $refs.Count -ne $pairCount -or
            $cands.Count -ne $pairCount -or $official.Count -ne $pairCount) {
            throw "$case expected $pairCount measured triples, found $($refs.Count) baseline, $($cands.Count) candidate and $($official.Count) official rows."
        }
        for ($i=0; $i -lt $pairCount; $i++) {
            $expectedPair = $i + 1
            if ($refs[$i].pair -ne $expectedPair -or $cands[$i].pair -ne $expectedPair -or
                $official[$i].pair -ne $expectedPair) { throw "$case has missing, duplicated or out-of-order trials." }
        }
        foreach ($metric in 'duration_ms','cpu_ms','peak_ws_sampled_bytes','max_private_sampled_bytes') {
            $record.medians[$metric] = @{ baseline=(Median @($refs.$metric)); candidate=(Median @($cands.$metric)); official=(Median @($official.$metric)) }
            $at = [int][Math]::Ceiling(.95 * $pairCount) - 1
            $record.p95[$metric] = @{
                baseline=@($refs.$metric | Sort-Object)[$at]
                candidate=@($cands.$metric | Sort-Object)[$at]
                official=@($official.$metric | Sort-Object)[$at]
            }
            $deltas = @(
                for ($i=0; $i -lt $pairCount; $i++) {
                    $cands[$i].$metric - $refs[$i].$metric
                }
            )
            $record.wins[$metric] = @($deltas | Where-Object { $_ -lt 0 }).Count
            $record.paired_candidate_minus_baseline[$metric] = Median $deltas
        }
        foreach ($metric in 'duration_ms','cpu_ms') {
            if ($record.paired_candidate_minus_baseline[$metric] -gt [Math]::Max(30, .1 * $record.medians[$metric].baseline)) {
                $gates += "$case $metric regression."
            }
        }
        foreach ($metric in 'peak_ws_sampled_bytes','max_private_sampled_bytes') {
            if ($record.paired_candidate_minus_baseline[$metric] -gt 2MB) { $gates += "$case $metric regression." }
        }
        if ($case.StartsWith('01-') -and ($record.wins.cpu_ms -lt 9 -or
            $record.paired_candidate_minus_baseline.cpu_ms -gt -[Math]::Max(12, .15 * $record.medians.cpu_ms.baseline))) {
            $gates += "$case did not repeat the narrow CPU saving."
        }
    }
    $receipt.gates = $gates
    if ($gates.Count) { throw ($gates -join ' ') }
    $receipt.result = 'passed narrow HC4 pilot only'
} catch {
    $receipt.failure = $_.Exception.Message
    throw
} finally {
    $receipt | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $Evidence 'results.json') -Encoding utf8
    Remove-Item -LiteralPath $root -Force -Recurse
}
