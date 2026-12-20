$HubVersion='0.6.12'
$ExpectedPackHash = '184ad5cb9bb752a135736653dab2b03c06908777b14e4a199fe79e7c27aa8268'
$ExpectedSidecarHash = '2ae711f59eb9b856b749f9a4c2a446d3de7a8f8484755001de3558ce4ddb4e1a'
$Live = $true
$Case = 'pack'
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_REPOSITORY -cne 'native-rs/pack' -or
    $env:GITHUB_REF -cne 'refs/heads/qa/pack-035-live-hub-r2') { throw 'Disposable hosted GUI QA only.' }
# Verify anonymous public GitHub Latest, both independent asset hashes and the published sidecar.
$latest = Invoke-RestMethod 'https://api.github.com/repos/native-rs/pack/releases/latest'
if ($latest.tag_name -cne 'v0.3.5' -or $latest.draft -or $latest.prerelease) {throw 'Expected normal stable Pack v0.3.5'}
$names=@($latest.assets | ForEach-Object name | Sort-Object)
if (($names -join ',') -cne 'Pack-Preview-Setup-0.3.5-x64.exe,Pack-Preview-Setup-0.3.5-x64.exe.sha256') {throw 'Unexpected public Pack attachments'}
$out=(New-Item -ItemType Directory -Force 'hub-gui-evidence').FullName
$work=(New-Item -ItemType Directory -Path "$env:RUNNER_TEMP/Pack live update").FullName
$published=Join-Path $work 'public-check.exe'
$side=Join-Path $work 'public-check.sha256'
Invoke-WebRequest -Uri 'https://github.com/native-rs/pack/releases/download/v0.3.5/Pack-Preview-Setup-0.3.5-x64.exe' -OutFile $published -TimeoutSec 60
Invoke-WebRequest -Uri 'https://github.com/native-rs/pack/releases/download/v0.3.5/Pack-Preview-Setup-0.3.5-x64.exe.sha256' -OutFile $side -TimeoutSec 60
if ((Get-Item $published).Length -ne 8008014 -or (Get-FileHash $published).Hash -ine $ExpectedPackHash -or
    (Get-FileHash $side).Hash -ine $ExpectedSidecarHash -or
    (Get-Content $side -Raw).Trim() -cne "$ExpectedPackHash  Pack-Preview-Setup-0.3.5-x64.exe") {throw 'Public executable or checksum mismatch'}
Write-Host "Public Latest v0.3.5 bytes and SHA sidecar verified: $ExpectedPackHash"
$uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$native = Join-Path $env:LOCALAPPDATA 'native'
if (Test-Path -LiteralPath $native) { throw 'Expected no native profile on the clean hosted runner.' }
function Run-Setup([string]$Exe,[string[]]$Options) {
    $info = [Diagnostics.ProcessStartInfo]::new($Exe)
    $info.UseShellExecute = $false
    foreach ($arg in $Options) { $info.ArgumentList.Add($arg) }
    $p=[Diagnostics.Process]::Start($info)
    try {
        if (!$p.WaitForExit(90000)) { $p.Kill(); throw "Timed out: $Exe" }
        if ($p.ExitCode -ne 0) { throw "Setup exit $($p.ExitCode): $Exe" }
    } finally { $p.Dispose() }
}

function Fetch-Verified($Url,$File,$Sha) {
    Invoke-WebRequest -Uri $Url -OutFile $File
    if ((Get-FileHash -LiteralPath $File).Hash -ine $Sha) { throw "Wrong public fixture at $Url" }
}
$expectedHub = @{
    '0.6.11' = '0ba116c8273eb082ea1cdebb487d9f84528bd2417a8a86d1f354c46f5595b5f0'
    '0.6.12' = '6d344fdf4e2a6282259adf38635ceacb6fec0620db46bb1ebff2cefc536f5bc3'
}
$hubSetupName = "Hub-Setup-$HubVersion-x64.exe"
$hubSetup=Join-Path $work $hubSetupName
Fetch-Verified "https://github.com/native-rs/hub/releases/download/v$HubVersion/$hubSetupName" $hubSetup $expectedHub[$HubVersion]
Run-Setup $hubSetup @('/VERYSILENT','/NORESTART','/SUPPRESSMSGBOXES')
$hubKey = Get-ItemProperty -LiteralPath "$uninstall\native.Hub_is1"
$hubExe = Join-Path $hubKey.InstallLocation 'Hub.exe'
if ($hubKey.DisplayVersion -ne $HubVersion -or !(Test-Path $hubExe)) { throw "Expected shipping stable Hub $HubVersion." }
$key="$uninstall\native.Pack.Preview_is1"
if (Test-Path $key) { throw 'Pack is already installed in clean runner' }
$prefs=Join-Path $native 'native.hub/catalog.json'
$null=New-Item -ItemType Directory -Force (Split-Path $prefs)
'{"automatic":false,"alphabetical":false,"list":true,"theme":"light"}' | Set-Content -LiteralPath $prefs -Encoding utf8NoBOM
$fixture=Join-Path $work 'Pack-Preview-Setup-0.3.4-x64.exe'
Fetch-Verified 'https://github.com/native-rs/pack/releases/download/v0.3.4/Pack-Preview-Setup-0.3.4-x64.exe' $fixture 'd83aa632864b503f84b52d7180ed5d9b5c93e38bf77ad87d3d1532074d1ecee7'

Run-Setup $fixture @('/silent',('/dir='+(Join-Path $work 'Pack custom folder')))
$arp=Get-ItemProperty -LiteralPath $key
$dir=$arp.InstallLocation
$exe=Join-Path $dir 'Pack.exe'
if ($arp.DisplayVersion -cne '0.3.4' -or (Get-Item $exe).VersionInfo.ProductVersion -cne '0.3.4') { throw 'Expected installed public Pack 0.3.4' }
$marker=Join-Path $native 'components/native.pack.path'
if ((Get-Content $marker -Raw).Trim() -ine $exe) {throw 'Pack SDK marker identifies wrong EXE'}
$userSettings=Join-Path $dir 'keep-me.txt'
[IO.File]::WriteAllText($userSettings,'Preserved QA sentinel')
$settingsHash=(Get-FileHash -LiteralPath $userSettings).Hash
if (-not ('PackInstallerWindow' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class PackInstallerWindow {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr hwnd,int id);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr hwnd,uint msg,IntPtr wp,IntPtr lp,uint flags,uint timeout,out IntPtr result);
    public static string Text(IntPtr hwnd,int id) { var h=GetDlgItem(hwnd,id); if(h==IntPtr.Zero)return ""; var buf=Marshal.AllocHGlobal(4096);
        try { IntPtr result; if(SendMessageTimeout(h,0x000D,(IntPtr)2048,buf,2,2000,out result)==IntPtr.Zero)return ""; return Marshal.PtrToStringUni(buf,result.ToInt32()); }
        finally { Marshal.FreeHGlobal(buf); } }
    public static int Check(IntPtr h) { IntPtr result; if(h==IntPtr.Zero||SendMessageTimeout(h,0xF0,IntPtr.Zero,IntPtr.Zero,2,2000,out result)==IntPtr.Zero)return -1; return result.ToInt32(); }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd,out Rect r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd,IntPtr hdc,uint flags);
    public static bool Click(IntPtr hwnd) { IntPtr r; return SendMessageTimeout(hwnd,0xF5,IntPtr.Zero,IntPtr.Zero,2,2000,out r)!=IntPtr.Zero; }
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd,uint msg,IntPtr w,IntPtr l);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd,uint attr,out int value,uint bytes);
}
'@
}
Add-Type -AssemblyName System.Drawing,System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class HubUi {
  [StructLayout(LayoutKind.Sequential)] public struct Point {public int X; public int Y;}
  [StructLayout(LayoutKind.Sequential)] public struct Rect {public int Left; public int Top; public int Right; public int Bottom;}
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern IntPtr GetShellWindow();
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd,int cmd);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint x,uint y,uint data,UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out Rect r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hwnd, ref Point p);
}
'@
[void][HubUi]::SetProcessDPIAware()
$start=[Environment]::GetFolderPath('Programs')
$link = @(Get-ChildItem -LiteralPath $start -Filter 'Hub.lnk' -File -Recurse)
$shell=New-Object -ComObject WScript.Shell
if ($link.Count -ne 1 -or $shell.CreateShortcut($link[0].FullName).TargetPath -ne $hubExe) { throw 'Unexpected Start menu Hub entry.' }
Start-Process -FilePath $link[0].FullName
$app=$null
$end=[DateTime]::UtcNow.AddSeconds(35)
do {
    Start-Sleep -Milliseconds 500
    $apps=@(Get-Process Hub -ErrorAction SilentlyContinue | Where-Object {
        $_.Path -eq $hubExe -and $_.MainWindowHandle -and $_.MainWindowTitle -eq 'native. / Hub' -and $_.Responding
    })
    if ($apps.Count -eq 1) { $app=$apps[0]; break }
} until([DateTime]::UtcNow -gt $end)
if (!$app) { throw 'Hub did not launch into its actual UI.' }
$hwnd=$app.MainWindowHandle
[void][HubUi]::ShowWindow($hwnd,3)
function Focus-Hub {
    [void]$shell.AppActivate($app.Id); [void][HubUi]::SetForegroundWindow($hwnd)
    Start-Sleep -Milliseconds 400
    if ([HubUi]::GetForegroundWindow() -ne $hwnd) { throw 'Hub is not in the foreground.' }
}
function Screenshot([string]$Name) {
    $r=New-Object HubUi+Rect; $origin=New-Object HubUi+Point
    if (![HubUi]::GetClientRect($hwnd,[ref]$r) -or ![HubUi]::ClientToScreen($hwnd,[ref]$origin) -or $r.Right -lt 400) {
        throw 'Hub client area is not available.'
    }
    $bitmap=[Drawing.Bitmap]::new($r.Right,$r.Bottom)
    $g=[Drawing.Graphics]::FromImage($bitmap)
    try {
        $g.CopyFromScreen($origin.X,$origin.Y,0,0,$bitmap.Size)
        $bitmap.Save((Join-Path $out "$Name.png"),[Drawing.Imaging.ImageFormat]::Png)
    } finally { $g.Dispose(); $bitmap.Dispose() }
}
function Click-Action([int]$X=908,[int]$Y=229) {
    Focus-Hub
    $rect=New-Object HubUi+Rect; $origin=New-Object HubUi+Point
    if (![HubUi]::GetClientRect($hwnd,[ref]$rect) -or ![HubUi]::ClientToScreen($hwnd,[ref]$origin) -or
        $rect.Right -ne 1024 -or $rect.Bottom -ne 720) { throw 'Cannot locate the filtered installed-app row safely.' }
    [void][HubUi]::SetCursorPos($origin.X+$X,$origin.Y+$Y)
    Start-Sleep -Milliseconds 180
    [HubUi]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
    [HubUi]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
}

function Stock {
    $desktop=[HubUi]::GetShellWindow()
    [uint32]$owner=0
    [void][HubUi]::GetWindowThreadProcessId($desktop,[ref]$owner)
    if (!$owner -or (Get-Process -Id $owner).ProcessName -ne 'explorer') { throw 'Expected Explorer on hosted Windows' }
    return "$desktop/$owner"
}
function Hub-Key([string]$Key) {
    if ([HubUi]::GetForegroundWindow() -ne $hwnd) { throw 'Hub lost focus' }
    $shell.SendKeys($Key); Start-Sleep -Milliseconds 600
}
$original=Stock
try {
    Focus-Hub
    if ($Live) { Hub-Key '{F5}' }
    Hub-Key '^f'
    Hub-Key 'native.pack'
    Screenshot '00-pack-filter'
    if ($Live) {
        Start-Sleep -Seconds 40
        Screenshot '01-pack-offered'
        Click-Action
        $downloads=Join-Path $native 'native.hub/updates'
        $end=[DateTime]::UtcNow.AddSeconds(130)
        $staged=$false
        do {
            Start-Sleep -Seconds 1
            $asset=@(Get-ChildItem -LiteralPath $downloads -Recurse -Filter 'Pack-Preview-Setup-0.3.5-x64.exe' -ErrorAction SilentlyContinue)
            if ($asset.Count -eq 1) {
                try { $staged=(Get-FileHash -LiteralPath $asset[0].FullName).Hash -ieq $ExpectedPackHash } catch {}
            }
        } until($staged -or [DateTime]::UtcNow -gt $end)
        if (!$staged) { throw 'Hub did not stage the approved stable Pack' }
        Start-Sleep -Seconds 1
        Screenshot '02-pack-verified'
        Click-Action
        Start-Sleep -Milliseconds 700
        Screenshot '03-pack-confirm'
        Hub-Key '{ENTER}'
        $end=[DateTime]::UtcNow.AddSeconds(20)
        do {
            Start-Sleep -Milliseconds 500
            $wizard=Get-Process -Name 'Pack-Preview-Setup-0.3.5-x64' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $asset[0].FullName -and $_.MainWindowHandle }
        } until ($wizard -or [DateTime]::UtcNow -gt $end)
        if (!$wizard) { throw 'No verified real Pack wizard' }
        [void]$shell.AppActivate($wizard.Id)
        Start-Sleep -Milliseconds 600
        if ([HubUi]::GetForegroundWindow() -ne $wizard.MainWindowHandle) { throw 'Wrong foreground setup.' }
        Screenshot '04-wizard'
        $wh=$wizard.MainWindowHandle
        if ([PackInstallerWindow]::Text($wh,111) -cne 'Обновить Pack?' -or [PackInstallerWindow]::Text($wh,121) -cne '0.3.4 → 0.3.5') {throw 'Unexpected upgrade prompt'}
        $btn=[PackInstallerWindow]::GetDlgItem($wh,1)
        if ($btn -eq [IntPtr]::Zero -or ![PackInstallerWindow]::Click($btn)) {throw 'Could not press verified upgrade button in actual interactive setup'}
        $end=[DateTime]::UtcNow.AddSeconds(50)
        do { Start-Sleep -Milliseconds 300; $v=(Get-ItemProperty $key).DisplayVersion } until ($v -ceq '0.3.5' -or [DateTime]::UtcNow -gt $end)
        if ($v -cne '0.3.5') {throw 'Install never completed the upgrade'}
        Start-Sleep -Seconds 1
        Screenshot '05-done'
        if (!$wizard.HasExited) {
            [void][PackInstallerWindow]::PostMessage($wh,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
        }
        if (!$wizard.WaitForExit(10000) -or $wizard.ExitCode) {throw 'Setup did not finish normally'}
    }
    $rows=@(Get-ItemProperty "$uninstall\*" | Where-Object {$_.DisplayName -in @('Pack','Pack Preview') -or $_.PSChildName -in @('native.Pack.Preview_is1','native.Pack_is1')})
    if ($rows.Count -ne 1 -or $rows[0].InstallLocation -cne $dir -or $rows[0].DisplayVersion -cne '0.3.5' -or
        (Get-Item $exe).VersionInfo.ProductVersion -cne '0.3.5' -or (Get-FileHash $userSettings).Hash -cne $settingsHash) {throw 'Pack did not update in place with retained settings'}
    if ((Stock) -ne $original -or (Get-Content $marker -Raw).Trim() -ine $exe -or
        (Get-FileHash $exe).Hash -ine '6f667684cf4f15f81e6006a60a84914ede0cbdee29c905266e0e578a668094c0') {throw 'Explorer session or official Pack payload/marker changed unexpectedly'}
    # Close only a Pack window left by the verified setup before checking Hub's Open action.
    foreach($running in @(Get-Process -Name Pack -ErrorAction SilentlyContinue | Where-Object Path -IEQ $exe)){
        [void]$running.CloseMainWindow()
        if(!$running.WaitForExit(10000)){throw 'Installer-started Pack did not close'}
    }
    $shortcut=Join-Path $env:APPDATA 'Microsoft/Windows/Start Menu/Programs/native./Pack Preview.lnk'
    if (!(Test-Path $shortcut) -or $shell.CreateShortcut($shortcut).TargetPath -ine $exe) {throw 'Pack shortcut not retained'}
    Write-Host "Public Hub $HubVersion downloaded exact $ExpectedPackHash, opened confirmed 0.3.4 -> 0.3.5 wizard, upgraded the single prior registration, retained user fixture and Explorer session."
    @{hub_version=$HubVersion;tag=$latest.tag_name;asset=$ExpectedPackHash;installed=(Get-Item $exe).VersionInfo.ProductVersion;old='0.3.4';single_arp=$true;settings_preserved=$true;explorer_session_preserved=$true} | ConvertTo-Json | Set-Content (Join-Path $out 'upgraded.json')
    Focus-Hub
    Hub-Key '{F5}'
    Start-Sleep -Seconds 40
    Screenshot '06-updated-card'
    Click-Action
    $end=[DateTime]::UtcNow.AddSeconds(30)
    do {
        Start-Sleep -Milliseconds 400
        $actual=@(Get-Process -Name Pack -ErrorAction SilentlyContinue | Where-Object { $_.Path -ieq $exe -and $_.MainWindowHandle -and $_.Responding })
    } until ($actual.Count -eq 1 -or [DateTime]::UtcNow -gt $end)
    if ($actual.Count -ne 1) {throw 'Updated card did not open the actual installed Pack'}
    # GPUI creates an HWND before its first frame. Capture the actual Pack
    # client area after paint, not the Hub area during Pack boot.
    $packApp=$actual[0]
    [void]$shell.AppActivate($packApp.Id)
    $packApp.Refresh()
    $packHwnd=$packApp.MainWindowHandle
    [void][HubUi]::SetForegroundWindow($packHwnd)
    $deadline=[DateTime]::UtcNow.AddSeconds(12)
    $drawn=$false
    do {
        Start-Sleep -Milliseconds 450
        $r=New-Object HubUi+Rect; $origin=New-Object HubUi+Point
        if ([HubUi]::GetForegroundWindow() -ne $packHwnd -or ![HubUi]::GetClientRect($packHwnd,[ref]$r) -or
            ![HubUi]::ClientToScreen($packHwnd,[ref]$origin) -or $r.Right -lt 560 -or $r.Bottom -lt 360) { continue }
        $b=[Drawing.Bitmap]::new($r.Right,$r.Bottom)
        $gfx=[Drawing.Graphics]::FromImage($b)
        try {
            $gfx.CopyFromScreen($origin.X,$origin.Y,0,0,$b.Size)
            $colors=[Collections.Generic.HashSet[int]]::new()
            for ($y=22;$y -lt $r.Bottom-18;$y+=7) {
                for ($x=18;$x -lt $r.Right-18;$x+=7) { [void]$colors.Add($b.GetPixel($x,$y).ToArgb()) }
            }
            if ($colors.Count -ge 30) {
                $b.Save((Join-Path $out '07-opened-installed-pack.png'),[Drawing.Imaging.ImageFormat]::Png)
                $drawn=$true
            }
        } finally { $gfx.Dispose(); $b.Dispose() }
    } until ($drawn -or [DateTime]::UtcNow -gt $deadline)
    if (!$drawn) {throw 'Pack started but its rendered foreground UI could not be verified'}
    Write-Host "Actual installed foreground Pack rendered: PID $($packApp.Id), HWND $packHwnd."

    @{public_feed=$latest.html_url;hub_version=$HubVersion;public_installer=$ExpectedPackHash;installed_exe=(Get-FileHash $exe).Hash;from='0.3.4';to='0.3.5';settings_preserved=$true;registered_count=$rows.Count;open_pack_pid=$actual[0].Id;foreground_drawn=$drawn;explorer_session_preserved=$true} |
        ConvertTo-Json | Set-Content (Join-Path $out 'proof.json')
} catch {
    Screenshot 'failure'; throw
} finally {
    if (!$app.HasExited) { [void]$app.CloseMainWindow() }
}
