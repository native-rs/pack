param(
  [string]$Repository = (Get-Location).Path,
  [string]$Result = 'pack-seven-windows.json',
  [ValidateRange(1,20)][int]$Runs = 3,
  [switch]$Experimental
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$baseline = 'b448700dc366276c70436598a613c72d7d56208b'
$repo = (Resolve-Path $Repository).Path
$resultPath = [IO.Path]::GetFullPath($Result)
$tempRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$dir = Join-Path $tempRoot ('pack-seven-' + [Guid]::NewGuid().ToString('N'))
$previous = $env:CARGO_TARGET_DIR
$madeWorktree = $false
function Run([string]$Command, [string[]]$Arguments) {
  & $Command @Arguments
  if ($LASTEXITCODE -ne 0) { throw "$Command exited $LASTEXITCODE" }
}
try {
  $null = New-Item -ItemType Directory -Path $dir
  # The bootstrap 7z is only used for extraction. Exact hosted comparator bytes
  # independently verified before running the benchmark.
  $oldSeven = Join-Path $env:ProgramFiles '7-Zip\7z.exe'
  if (!(Test-Path $oldSeven)) { $oldSeven = (Get-Command 7z.exe).Source }
  $asset = Join-Path $dir '7z2606-extra.7z'
  Invoke-WebRequest 'https://github.com/ip7z/7zip/releases/download/26.06/7z2606-extra.7z' -OutFile $asset
  if ((Get-FileHash $asset -Algorithm SHA256).Hash -ne '396c180f12d2247c24b0b1fcd482c6fc2a2700f61211ffede1061dd971f5e104') {
    throw 'Wrong official 7-Zip archive digest'
  }
  Run $oldSeven @('x','-y',"-o$dir",$asset,'x64/7za.exe')
  $seven = Join-Path $dir 'x64\7za.exe'
  if ((Get-FileHash $seven -Algorithm SHA256).Hash -ne 'dd3757f31c97e33776f2590317d4fb12f2da075db3dbb1e3f94d0f2a01d84ffa') {
    throw 'Wrong extracted 7-Zip exe digest'
  }

  $base = Join-Path $dir 'baseline'
  Run git @('-C',$repo,'worktree','add','--detach',$base,$baseline)
  $madeWorktree = $true
  $target = Join-Path $dir 'cargo-target'
  $env:CARGO_TARGET_DIR = $target
  Run cargo @('build','--locked','--release','--bin','native-pack','--manifest-path',(Join-Path $base 'Cargo.toml'))
  $built = Join-Path $target 'release\native-pack.exe'
  $old = Join-Path $dir 'native-pack-base.exe'
  Copy-Item $built $old
  $build = @('build','--locked','--release','--bin','native-pack','--manifest-path',(Join-Path $repo 'Cargo.toml'))
  $profile = 'default'
  if ($Experimental) {
    $build += @('--features','experimental-7z-parallel')
    $profile = 'internal-experiment'
  }
  Run cargo $build
  $new = Join-Path $dir 'native-pack-candidate.exe'
  Copy-Item $built $new
  Run python @((Join-Path $PSScriptRoot 'pack-seven-acceptance.py'),'--baseline',$old,'--candidate',$new,'--seven',$seven,
    '--tmp',$dir,'--runs',"$Runs",'--warmups','1','--datasets','small,mixed,delta','--size-budget-percent','1',
    '--max-sustained-mixed-regression','1.25','--candidate-profile',$profile,'--output',$resultPath)
  if ($env:GITHUB_STEP_SUMMARY) {
    $measured = Get-Content -Raw -LiteralPath $resultPath | ConvertFrom-Json
    $summary = @('### Pack / 7-Zip: Windows runner', '', "Candidate profile: $profile", '',
      '| Dataset | Tool | Elapsed median, s | CPU median, s | Working set median, MiB | Archive bytes |',
      '|---|---|---:|---:|---:|---:|')
    foreach ($row in $measured.summary) {
      $summary += '| {0} | {1} | {2:F3} | {3:F3} | {4:F1} | {5} |' -f $row.dataset,$row.tool,
        ($row.median_ms/1000),($row.median_cpu_ms/1000),($row.median_max_rss_kb/1024),$row.median_archive_bytes
    }
    $summary += '', $measured.environment.memory_scope, 'This runner is not a consumer Windows 11 PC.'
    $summary | Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY -Encoding utf8
  }

} finally {
  $env:CARGO_TARGET_DIR = $previous
  if ($madeWorktree) { git -C $repo worktree remove --force (Join-Path $dir 'baseline') | Out-Null }
  if (Test-Path $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
}
