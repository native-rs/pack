#Requires -Version 7.3
param([Parameter(Mandatory)][string]$Candidate,[Parameter(Mandatory)][string]$ExpectedPayloadSha,[Parameter(Mandatory)][string]$BridgeClient)
$ErrorActionPreference='Stop'
if(!$IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
   $env:GITHUB_REF -cne 'refs/heads/qa/pack-035-release-candidate-r2') {throw 'Isolated comparison only.'}
if(@(Get-Process 'Pack','native-host','native-shell','Shell' -ErrorAction SilentlyContinue).Count){throw 'Unexpected application state.'}
$qa=(New-Item -ItemType Directory -Path "$env:RUNNER_TEMP/Pack version 0.3.5 upgrade").FullName
$out=(New-Item -ItemType Directory -Path "$pwd/previews/pack-035-upgrade").FullName
$dir=Join-Path $qa 'Programmes\Pack'
$exe=Join-Path $dir 'Pack.exe'
$uninstall=Join-Path $dir 'Uninstall.exe'
$arp='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\native.Pack.Preview_is1'
if(Test-Path -LiteralPath $arp){throw 'Unexpected existing Pack ARP.'}
$public=Join-Path $qa 'stable-0.3.4.exe'
$url='https://github.com/native-rs/pack/releases/download/v0.3.4/Pack-Preview-Setup-0.3.4-x64.exe'
Invoke-WebRequest -Uri $url -OutFile $public -TimeoutSec 60
if((Get-FileHash -LiteralPath $public).Hash -cne 'D83AA632864B503F84B52D7180ED5D9B5C93E38BF77AD87D3D1532074D1ECEE7'){throw 'Stable setup digest mismatch.'}
$previous=$env:LOCALAPPDATA
$env:LOCALAPPDATA=$qa
$results=[Collections.Generic.List[object]]::new()
function Install([string]$Setup,[int]$Exit) {
  $p=Start-Process -FilePath $Setup -ArgumentList @('/silent',('/dir="{0}"' -f $dir)) -Wait -PassThru
  if($p.ExitCode -ne $Exit){throw "Setup returned $($p.ExitCode) instead of ${Exit}: $Setup"}
}
function Snapshot {
  $files=@(Get-ChildItem -LiteralPath $dir -File -Recurse | Sort-Object FullName | ForEach-Object {
    [ordered]@{name=$_.FullName;sha=(Get-FileHash -LiteralPath $_.FullName).Hash;length=$_.Length}
  })
  $key=Get-Item -LiteralPath $arp
  $values=[ordered]@{}
  foreach($name in ($key.GetValueNames() | Sort-Object)){$values[$name]=@($key.GetValueKind($name).ToString(),$key.GetValue($name))}
  $marker=Join-Path $qa 'native\components\native.pack.path'
  $off=Join-Path $qa 'native\components\native.pack.off'
  $shortcut=Join-Path ([Environment]::GetFolderPath('Programs')) 'native.\Pack Preview.lnk'
  if(!(Test-Path -LiteralPath $shortcut)){throw 'Missing Pack shortcut.'}
  ConvertTo-Json -Compress -Depth 7 ([ordered]@{files=$files;arp=$values;marker=(Get-FileHash -LiteralPath $marker).Hash;
      off=(Get-FileHash -LiteralPath $off).Hash;shortcut=(Get-FileHash -LiteralPath $shortcut).Hash})
}
try {
  Install $public 0
  if((Get-FileHash -LiteralPath $exe).Hash -cne '9FB80F7C60D9A8A8294CB4DEA666F02011546D858F5470349DB30AD0F3B3BB1F' -or
     (Get-ItemProperty -LiteralPath $arp).DisplayVersion -cne '0.3.4'){
    throw 'Baseline package did not install the exact old product.'
  }
  $markerParent=Join-Path $qa 'native\components'
  if(!(Test-Path -LiteralPath (Join-Path $markerParent 'native.pack.path'))){throw 'Old version did not register the proper Bridge catalog identity.'}
  [IO.File]::WriteAllText((Join-Path $markerParent 'native.pack.off'),'qa preserve')
  $userData=Join-Path $dir 'user-fixture-preserved.txt'
  [IO.File]::WriteAllText($userData,'pack non-SDK preserve')
  $snapshot=Snapshot
  $lock=[IO.File]::Open($uninstall,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
  try {
    Install $Candidate 1
    if((Snapshot) -cne $snapshot){throw 'Partial upgrade changed the previous version, path marker, user data or shortcut.'}
  } finally {$lock.Dispose()}
  $results.Add(@{phase='locked-official-0.3.4-atomic-rollback';result='PASS'})
  Install $Candidate 0
  $v=(Get-Item -LiteralPath $exe).VersionInfo
  if((Get-FileHash -LiteralPath $exe).Hash -cne $ExpectedPayloadSha -or
     (Get-ItemProperty -LiteralPath $arp).DisplayVersion -cne '0.3.5' -or $v.ProductVersion -cne '0.3.5' -or $v.ProductName -cne 'Pack' -or
     [IO.File]::ReadAllText($userData) -cne 'pack non-SDK preserve' -or
     [IO.File]::ReadAllText((Join-Path $markerParent 'native.pack.off')) -cne 'qa preserve'){
    throw 'Upgrade lost version, install identity or user preference.'
  }
  $verb='HKCU:\Software\Classes\SystemFileAssociations\.zip\shell\native-rs.pack.Open'
  if(Test-Path -LiteralPath $verb){throw 'Upgrade enabled the Windows menu without consent.'}
  $results.Add(@{phase='official-0.3.4-to-0.3.5-in-place';result='PASS'})
  powershell -NoLogo -NoProfile -File ./scripts/verify-redesign.ps1 -Executable $exe -Output "$out/candidate"
  if($LASTEXITCODE){throw 'Candidate package interaction failed.'}
  powershell -NoLogo -NoProfile -File ./scripts/preview-window.ps1 -Executable $exe -Output "$out/bridge" -BridgeClient $BridgeClient
  if($LASTEXITCODE){throw 'Typed OpenArchive from the same package failed.'}
  $smoke=Get-Content -Raw -LiteralPath "$out/candidate/redesign-smoke.json" | ConvertFrom-Json
  if(@($smoke.Runs).Count -ne 2 -or @($smoke.Runs | Where-Object { !$_.CreatedThroughWindow }).Count){throw 'No installed Ctrl+N ZIP proof for both themes'}
  $results.Add(@{phase='installed-window-and-typed-archive';result='PASS';created_via_ctrl_n=$true})
} finally {
  if(Test-Path -LiteralPath $uninstall){
    $p=Start-Process -FilePath $uninstall -ArgumentList '/silent' -Wait -PassThru
    if($p.ExitCode -ne 0){$results.Add(@{phase='cleanup';exit=$p.ExitCode})}
    for($i=0;$i -lt 100 -and (Test-Path -LiteralPath $uninstall);$i++){Start-Sleep -Milliseconds 100}
  }
  $env:LOCALAPPDATA=$previous
  @{source=$env:GITHUB_SHA;run=$env:GITHUB_RUN_ID;checks=$results} | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath "$out/upgrade.json" -Encoding utf8NoBOM
}
if((Test-Path -LiteralPath $arp) -or (Test-Path -LiteralPath $exe) -or (Test-Path -LiteralPath $uninstall)){throw 'Pack upgrade scenario did not finish removing its installed package.'}
