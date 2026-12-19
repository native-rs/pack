#Requires -Version 7.3
param([Parameter(Mandatory)][string]$Candidate,[Parameter(Mandatory)][string]$ExpectedPayloadSha,[Parameter(Mandatory)][string]$BridgeClient)
$ErrorActionPreference='Stop'
if(!$IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
   $env:GITHUB_REF -cne 'refs/heads/qa/pack-design-29-20261219') {throw 'Isolated comparison only.'}
if(@(Get-Process 'Pack','native-host','native-shell','Shell' -ErrorAction SilentlyContinue).Count){throw 'Unexpected application state.'}
$qa=(New-Item -ItemType Directory -Path "$env:RUNNER_TEMP/Pack Design compared").FullName
$out=(New-Item -ItemType Directory -Path "$pwd/previews/design-pair").FullName
$dir=Join-Path $qa 'Programme\Pack'
$exe=Join-Path $dir 'Pack.exe'
$uninstall=Join-Path $dir 'Uninstall.exe'
$arp='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\native.Pack.Preview_is1'
if(Test-Path -LiteralPath $arp){throw 'A real Pack ARP exists in the comparison environment.'}
$stable=Join-Path $qa 'stable-0.3.3.exe'
$url='https://github.com/native-rs/pack/releases/download/v0.3.3/Pack-Preview-Setup-0.3.3-x64.exe'
Invoke-WebRequest -Uri $url -OutFile $stable -TimeoutSec 60
if((Get-FileHash -LiteralPath $stable).Hash -cne 'E528A38EA638C616C8686BEFEC27C2B64707552396EBD7527EA4ACD3C60BA184'){throw 'Stable setup digest mismatch.'}
$previous=$env:LOCALAPPDATA
$env:LOCALAPPDATA=$qa
$results=[Collections.Generic.List[object]]::new()
function Install([string]$Setup,[string]$Sha) {
  $p=Start-Process -FilePath $Setup -ArgumentList @('/silent',('/dir="{0}"' -f $dir)) -Wait -PassThru
  if($p.ExitCode -ne 0){throw "Setup failed $($p.ExitCode): $Setup"}
  if((Get-FileHash -LiteralPath $exe).Hash -cne $Sha){throw 'Wrong EXE installed.'}
  if((Get-ItemProperty -LiteralPath $arp).DisplayVersion -cne '0.3.3'){throw 'Unexpected package identity / QA version.'}
  if(!(Test-Path -LiteralPath $uninstall)){throw 'Installer did not provide its uninstaller.'}
}
try {
  Install $stable '8548E6A27ABEF28F61F6F0070DC62ECF3533468E8B1A30330F56A70D84D09134'
  powershell -NoLogo -NoProfile -File ./scripts/verify-redesign.ps1 -Executable $exe -Output "$out/stable"
  if($LASTEXITCODE){throw 'Stable package regression harness failed.'}
  $a=Get-Content -LiteralPath "$out/stable/redesign-smoke.json" -Raw | ConvertFrom-Json
  $results.Add(@{phase='stable';payload=$a.BinarySha256;runs=$a.Runs})
  Install $Candidate $ExpectedPayloadSha
  powershell -NoLogo -NoProfile -File ./scripts/verify-redesign.ps1 -Executable $exe -Output "$out/candidate"
  if($LASTEXITCODE){throw 'Candidate package regression harness failed.'}
  powershell -NoLogo -NoProfile -File ./scripts/preview-window.ps1 -Executable $exe -Output "$out/bridge" -BridgeClient $BridgeClient
  if($LASTEXITCODE){throw 'Typed OpenArchive from the same package failed.'}
  $b=Get-Content -LiteralPath "$out/candidate/redesign-smoke.json" -Raw | ConvertFrom-Json
  $results.Add(@{phase='candidate';payload=$b.BinarySha256;runs=$b.Runs})
  foreach($mode in 'light','dark'){
    $x=$a.Runs | Where-Object Theme -CEQ $mode
    $y=$b.Runs | Where-Object Theme -CEQ $mode
    if(!$x -or !$y -or $x.Dpi -ne $y.Dpi -or $x.Width -ne $y.Width -or $x.Height -ne $y.Height -or
       !$y.Filtered -or !$y.NoClobber -or !$y.FolderAndBack -or $y.VerifiedFiles -ne $x.VerifiedFiles -or !$y.InvalidOpenTest){
      throw "Window geometry or archive interaction changed: $mode"
    }
  }
  $results.Add(@{phase='matching-frame-and-archive-interaction';result='PASS'})
} finally {
  if(Test-Path -LiteralPath $uninstall){
    $p=Start-Process -FilePath $uninstall -ArgumentList '/silent' -Wait -PassThru
    if($p.ExitCode -ne 0){$results.Add(@{phase='cleanup';exit=$p.ExitCode})}
  }
  $env:LOCALAPPDATA=$previous
  @{source=$env:GITHUB_SHA;run=$env:GITHUB_RUN_ID;checks=$results} | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath "$out/compare.json" -Encoding utf8NoBOM
}
