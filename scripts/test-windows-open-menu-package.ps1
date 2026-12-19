#Requires -Version 7.3
param([Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Output)
$ErrorActionPreference='Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_REF -cne 'refs/heads/qa/archive-open-menu-package-20261219' -or !$env:RUNNER_TEMP) {
    throw 'Only the disposable hosted Windows runner may exercise registry and Explorer.'
}
if (@(Get-Process 'Pack','native-host','native-shell','Shell' -ErrorAction SilentlyContinue).Count) { throw 'Pack / native host / Shell not isolated.' }
$fixtures=(New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP 'native pack independent тест')).FullName
$install=Join-Path $fixtures 'Programs\Pack'
$exe=Join-Path $install 'Pack.exe'
$uninstall=Join-Path $install 'Uninstall.exe'
$arp='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\native.Pack.Preview_is1'
if(Test-Path -LiteralPath $arp){throw 'Pack ARP exists before isolated setup test.'}
$out=(New-Item -ItemType Directory -Path $Output).FullName
$oldAppData=$env:LOCALAPPDATA
$env:LOCALAPPDATA=$fixtures
$zip=Join-Path $fixtures 'Архив с пробелами & плюс.zip'
$data=Join-Path $fixtures 'читаемый.txt'
[IO.File]::WriteAllText($data,'synthetic archive')
Compress-Archive -LiteralPath $data -DestinationPath $zip
$exts='.zip','.7z','.rar','.tar','.tgz'
$keys=@($exts | ForEach-Object {"HKCU:\Software\Classes\SystemFileAssociations\$_\shell\native-rs.pack.Open"})
foreach($k in $keys){if(Test-Path -LiteralPath $k){throw "Unexpected preexisting Pack verb $k"}}
function Snapshot-ZipDefault {
    $choice='HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.zip\UserChoice'
    $user= if(Test-Path -LiteralPath $choice){Get-ItemProperty -LiteralPath $choice | Select-Object ProgId,Hash}else{$null}
    $ext=[Microsoft.Win32.Registry]::GetValue('HKEY_CLASSES_ROOT\.zip','',$null)
    ConvertTo-Json -Compress @{user=$user;ext=$ext}
}
$original=Snapshot-ZipDefault
function Invoke-Pack([string]$Mode,[int]$Expected=0) {
    $p=Start-Process -FilePath $exe -ArgumentList $Mode -PassThru -Wait
    try {if($p.ExitCode -ne $Expected){throw "$Mode exit $($p.ExitCode), expected $Expected"}}
    finally{$p.Dispose()}
}
function Verb([string]$File) {
    $shell=New-Object -ComObject Shell.Application
    $folder=$shell.NameSpace(([IO.Path]::GetDirectoryName($File)))
    $item=$folder.ParseName([IO.Path]::GetFileName($File))
    foreach($verb in $item.Verbs()){
        if(($verb.Name -replace '&','').Trim() -ceq 'Открыть в Pack'){return $verb}
    }
    return $null
}
$foreign=$keys[2];$ownedEnabled=$false;$canCleanForeign=$false;$p=$null
$rows=[Collections.Generic.List[object]]::new()
try {
    $setupProcess=Start-Process -FilePath $Setup -ArgumentList @('/silent',('/dir="{0}"' -f $install)) -Wait -PassThru
    if($setupProcess.ExitCode -ne 0){throw "Package install failed ($($setupProcess.ExitCode))."}
    if((Get-FileHash -LiteralPath $exe).Hash -cne '8009AA80DBE34C5DEAF67D7E4C25F992C7253C958D8722B4A14C3A755A6FDE96' -or
       (Get-ItemProperty -LiteralPath $arp).DisplayVersion -cne '0.3.3' -or
       !(Test-Path -LiteralPath $uninstall) -or
       !(Test-Path -LiteralPath "$fixtures\native\components\native.pack.path")){throw 'Wrong installed product/payload/registration.'}
    if(Verb $zip){throw 'Fresh Pack register must not enable the Explorer verb.'}
    [void](New-Item -Path $foreign -Force)
    $canCleanForeign=$true
    [void](New-ItemProperty -Path $foreign -Name 'UnrelatedFixture' -Value 'preserve' -PropertyType String)
    Invoke-Pack '--windows-open-menu-on' 1
    Invoke-Pack '--windows-open-menu-off'
    if((Get-ItemProperty -LiteralPath $foreign).UnrelatedFixture -cne 'preserve'){throw 'Foreign menu key changed.'}
    foreach($k in $keys){if($k -ne $foreign -and (Test-Path -LiteralPath $k)){throw 'Failed enable left a partial registration.'}}
    Remove-Item -LiteralPath $foreign
    $canCleanForeign=$false
    $rows.Add(@{phase='foreign-and-default-off';result='PASS'})
    Invoke-Pack '--windows-open-menu-on'
    $ownedEnabled=$true
    Invoke-Pack '--windows-open-menu-on'
    foreach($k in $keys){
      $v=(Get-Item -LiteralPath "$k\command").GetValue('')
      if($v -cne ('"{0}" "%1"' -f $exe)){throw "Wrong verb command: $k $v"}
    }
    $verb=Verb $zip
    if(!$verb){throw 'Explorer did not enumerate the registered archive action.'}
    $verb.DoIt()
    for($i=0;$i -lt 100;$i++){
        $p=Get-Process 'Pack' -ErrorAction SilentlyContinue | Where-Object Path -CEQ $exe | Select-Object -First 1
        if($p -and $p.MainWindowHandle){break}
        Start-Sleep -Milliseconds 100
    }
    if(!$p -or !$p.MainWindowHandle){throw 'Explorer verb did not open the installed Pack.'}
    # The direct Shell action must carry the single archive path, not split spaces or ampersand.
    $actual=(Get-CimInstance Win32_Process -Filter "ProcessId=$($p.Id)").CommandLine
    if(!$actual.Contains(('"{0}"' -f $zip))){throw 'The exact quoted Unicode ZIP path did not reach Pack.'}
    $rows.Add(@{phase='explorer-open';unicode_path_and_space=$true;result='PASS';pid=$p.Id})
    # The first HWND can appear before the background job finishes opening the archive.
    # Do not mistake the real close-during-job confirmation dialog for a stuck process.
    Start-Sleep -Seconds 3
    for($i=0;$i -lt 6 -and !$p.HasExited;$i++){
        $p.Refresh()
        [void]$p.CloseMainWindow()
        [void]$p.WaitForExit(1000)
    }
    if(!$p.HasExited){throw 'Pack stayed open even after the archive had time to load.'}
    $rows.Add(@{phase='close-after-archive';result='PASS'})
    Invoke-Pack '--windows-open-menu-off'
    if(Verb $zip){throw 'Explorer still exposes the disabled action.'}
    if((Snapshot-ZipDefault) -cne $original){throw 'Pack changed the default ZIP association.'}
    Invoke-Pack '--windows-open-menu-on'
    # Put an unrelated value under another handle and preserve the user's link preference.
    $preference=Join-Path $fixtures 'native\components\native.pack.off'
    [IO.File]::WriteAllText($preference,'unchanged')
    $foreign="HKCU:\Software\Classes\SystemFileAssociations\.zip\shell\native-rs.test.External"
    if(Test-Path -LiteralPath $foreign){throw 'Unexpected outside QA sentinel.'}
    [void](New-Item -Path $foreign -Force)
    $canCleanForeign=$true
    [void](New-ItemProperty -Path $foreign -Name 'UnrelatedFixture' -Value 'preserve' -PropertyType String)
    $done=Start-Process -FilePath $uninstall -ArgumentList '/silent' -Wait -PassThru
    if($done.ExitCode -ne 0){throw "Owned package uninstall failed ($($done.ExitCode))."}
    for($i=0;$i -lt 100 -and (Test-Path -LiteralPath $uninstall);$i++){Start-Sleep -Milliseconds 100}
    if((Test-Path -LiteralPath $exe) -or (Test-Path -LiteralPath $uninstall) -or
       (Test-Path -LiteralPath $arp)){throw 'Installer left owned EXE, uninstaller or ARP registration.'}
    if((Get-ItemProperty -LiteralPath $foreign).UnrelatedFixture -cne 'preserve' -or
       [IO.File]::ReadAllText($preference) -cne 'unchanged'){throw 'Uninstall touched unrelated setting.'}
    $ownedEnabled=$false
    foreach($k in $keys){if(Test-Path -LiteralPath $k){throw "Left owned registry verb $k"}}
    if(Verb $zip){throw 'Explorer still exposes an uninstalled action.'}
    if(Test-Path -LiteralPath "$fixtures\native\components\native.pack.path"){throw 'Owned SDK marker left behind.'}
    if((Snapshot-ZipDefault) -cne $original){throw 'Unregister changed the default ZIP association.'}
    $rows.Add(@{phase='disable-restore-unregister';result='PASS'})
} finally {
    if($p -and !$p.HasExited){[void]$p.CloseMainWindow()}
    if($ownedEnabled -and (Test-Path -LiteralPath $uninstall)){Start-Process -FilePath $uninstall -ArgumentList '/silent' -Wait}
    if($canCleanForeign -and (Test-Path -LiteralPath $foreign)){Remove-Item -LiteralPath $foreign}
    $env:LOCALAPPDATA=$oldAppData
    @{sha=$env:GITHUB_SHA;run=$env:GITHUB_RUN_ID;os=[Environment]::OSVersion.Version.ToString();checks=$rows} | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $out 'pack-explorer.json') -Encoding utf8NoBOM
}
