param([Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Binary,
      [Parameter(Mandatory)][string]$Evidence, [switch]$RehearseRenamedPublicAsset)

$ErrorActionPreference = 'Stop'
$renameRef = 'refs/heads/qa/pack-v032-rename'
$testRefs = @($renameRef,'refs/heads/qa/pack-0.3.2-v3-rc','refs/heads/release-build/pack-v0.3.2')
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_REPOSITORY -cne 'native-rs/pack' -or
    $env:GITHUB_REF -cnotin $testRefs -or $env:GITHUB_EVENT_NAME -cne 'push' -or
    $PSVersionTable.PSVersion -lt [version]'7.4') {
    throw 'Only the disposable hosted Windows Pack 0.3.2 verification jobs can use this script.'
}
if ($RehearseRenamedPublicAsset.IsPresent -ne ($env:GITHUB_REF -ceq $renameRef) -or
    ($RehearseRenamedPublicAsset -and !$env:RUNNER_TEMP)) {
    throw 'The renamed published asset rehearsal is reserved for its disposable Windows job.'
}

$repo = 'pack'
$f = @{ Name = 'Pack'; Old = '0.3.1'; New = '0.3.2'; Bytes = 17869107
        Hash = '02b8957660097fd72ac899449e30214612772496874e84cb2ff43652ffc79a81' }
$Setup = (Resolve-Path -LiteralPath $Setup).Path
$Binary = (Resolve-Path -LiteralPath $Binary).Path
$candidate = if ($RehearseRenamedPublicAsset) { 'PackInstaller.exe' } else { "$($f.Name)-Preview-Setup-$($f.New)-x64.exe" }
if ([IO.Path]::GetFileName($Setup) -cne $candidate) { throw 'Incorrect name for this installer test mode.' }
function Assert-RenamedPublicAsset {
    if (!$RehearseRenamedPublicAsset) { return }
    $item = Get-Item -LiteralPath $Setup
    if ($item.Length -ne 6417381 -or $item.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint) -or
        (Get-FileHash -LiteralPath $Setup -Algorithm SHA256).Hash.ToLowerInvariant() -cne
        'e04de2a32be7d714ed7dca974d6b81cbbf81728db570108d6be4ecc074a0a5a7') {
        throw 'Renamed copy does not match the pinned official Pack 0.3.2 bytes.'
    }
}
Assert-RenamedPublicAsset

$work = New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP ("$repo-v3-" + [guid]::NewGuid()))
$evidence = (New-Item -ItemType Directory -Force -Path $Evidence).FullName
# Pack reads native Core preferences and registers from LOCALAPPDATA.
# Use a private catalog; Windows ARP/Start menu still use this disposable runner's real HKCU.
$originalLocalAppData = $env:LOCALAPPDATA
$env:LOCALAPPDATA = (New-Item -ItemType Directory -Path (Join-Path $work.FullName 'Local')).FullName
$dir = Join-Path $work.FullName "$($f.Name) Preview пользователь"
$exe = Join-Path $dir "$($f.Name).exe"
$remove = Join-Path $dir 'Uninstall.exe'
$marker = Join-Path $env:LOCALAPPDATA "native\components\native.$repo.path"
$profile = Join-Path $env:LOCALAPPDATA 'native\core\settings.v1.json'
$userFile = Join-Path $dir 'мои данные.txt'
$arpPath = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$key = Join-Path $arpPath "native.$($f.Name).Preview_is1"
$other = Join-Path $arpPath "native.$($f.Name)_is1"
$programs = [Environment]::GetFolderPath('Programs')
if ([string]::IsNullOrWhiteSpace($programs)) { throw 'Windows Programs known folder is unavailable.' }
$sdkPrograms = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$links = @(
    (Join-Path $programs "native.\$($f.Name) Preview.lnk"),
    (Join-Path $programs "native\$($f.Name) Preview.lnk")
)
$sdkLink = Join-Path $sdkPrograms "native.\$($f.Name) Preview.lnk"
$sdkLog = Join-Path $env:LOCALAPPDATA "native\setup\native.$repo.log"
$script:installProofNumber = 0
if ((Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $other) -or
    @(@($links + $sdkLink) | Where-Object { Test-Path -LiteralPath $_ }).Count) {
    throw 'Expected no Preview or Inno install; this pilot never converts or replaces the Inno profile.'
}

function Invoke-Setup([string]$File, [string[]]$Switches) {
    if ($File -eq $Setup) { Assert-RenamedPublicAsset }
    $p = Start-Process -FilePath $File -ArgumentList $Switches -PassThru
    try {
        $null = $p.Handle
        if (!$p.WaitForExit(150000)) { $p.Kill(); throw "Timeout: $File $Switches" }
        if ($p.ExitCode) { throw "$File exited with $($p.ExitCode)" }
    } finally { $p.Dispose() }
}
function Assert-Footer([string]$File) {
    $s = [IO.File]::OpenRead($File)
    try {
        $bytes = [byte[]]::new(8)
        $null = $s.Seek(-8, [IO.SeekOrigin]::End)
        if ($s.Read($bytes, 0, 8) -ne 8 -or [Convert]::ToHexString($bytes) -cne '4E41544956450100') {
            throw "$File does not preserve the native package footer recognised by Hub."
        }
    } finally { $s.Dispose() }
}
function Assert-Install([string]$Version, [string]$ExpectedBinary = '') {
    $arp = Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue
    $expectedPath = [V3Preview]::FinalFile($exe)
    $diag = [ordered]@{
        expected_version = $Version; expected_exe = $exe; installed_exe_final = $expectedPath
        arp_version = $arp.DisplayVersion; arp_name = $arp.DisplayName; arp_path = $arp.InstallLocation
        arp_icon = $arp.DisplayIcon; arp_remove = $arp.UninstallString; arp_quiet_remove = $arp.QuietUninstallString
        other_arp_present = (Test-Path -LiteralPath $other)
        programs_known_folder = $programs; sdk_programs_from_appdata = $sdkPrograms
        marker_path = $marker; marker_present = (Test-Path -LiteralPath $marker -PathType Leaf)
        marker_target = $null; marker_final = $null; marker_error = $null; shortcuts = @()
        sdk_log = if (Test-Path -LiteralPath $sdkLog) { @(Get-Content -LiteralPath $sdkLog -Tail 30) } else { @() }
    }
    if ($diag.marker_present) {
        try {
            $diag.marker_target = (Get-Content -LiteralPath $marker -Raw -Encoding utf8).Trim()
            $diag.marker_final = [V3Preview]::FinalFile($diag.marker_target)
        } catch { $diag.marker_error = $_.Exception.Message }
    }
    $realLinks = @{}
    foreach ($probe in @($links + $sdkLink) | Sort-Object -Unique) {
        $row = [ordered]@{
            path = $probe; in_programs_known_folder = $probe -in $links
            final_link = [V3Preview]::FinalFile($probe); target = $null; target_final = $null; error = $null
        }
        if ($row.final_link) {
            try {
                # Load the existing shortcut read-only via the Unicode ShellLink interface.
                $row.target = [V3Preview]::ReadRawShortcutTarget($probe)
                $row.target_final = [V3Preview]::FinalFile($row.target)
            } catch { $row.error = $_.Exception.Message }
        }
        if ($row.in_programs_known_folder -and $row.final_link -and
            (!$realLinks.ContainsKey($row.final_link) -or $row.target_final)) { $realLinks[$row.final_link] = $row }
        $diag.shortcuts += $row
    }
    $script:installProofNumber++
    $proof = Join-Path $evidence ('{0:D2}-install-{1}.json' -f $script:installProofNumber,$Version)
    $diag | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath $proof -Encoding utf8NoBOM
    if (!$arp -or $arp.DisplayVersion -cne $Version -or $arp.DisplayName -cne "$($f.Name) Preview" -or
        $arp.InstallLocation -ne $dir -or $arp.DisplayIcon -ne $exe -or
        $arp.UninstallString -ne ('"' + $remove + '"') -or
        $arp.QuietUninstallString -ne ('"' + $remove + '" /silent') -or $diag.other_arp_present) {
        throw "$Version did not keep its existing Preview ARP identity and install path; see $proof."
    }
    if (!$expectedPath -or !$diag.marker_final -or $diag.marker_final -ne $expectedPath) {
        throw "$Version catalog marker is missing, unreadable or points to a different file; see $proof."
    }
    if ($realLinks.Count -ne 1) {
        throw "$Version did not create exactly one existing Pack Start shortcut in the real Windows Programs folder; see $proof."
    }
    $onlyLink = @($realLinks.Values)[0]
    if (![string]::Equals($onlyLink.target_final, $expectedPath, [StringComparison]::OrdinalIgnoreCase)) {
        throw "$Version Start shortcut is unreadable or has the wrong target; see $proof."
    }
    if ($ExpectedBinary -and (Get-FileHash -LiteralPath $exe).Hash -ne $ExpectedBinary) {
        throw 'The installed EXE is not the one built in the same CI job.'
    }
    Assert-Footer $remove
    $script:lastVerifiedMarker = $diag.marker_target
    $script:lastVerifiedShortcut = $onlyLink.path
}
function Remove-App([string]$Alias) {
    Invoke-Setup $remove @($Alias)
    for ($i = 0; $i -lt 100 -and (Test-Path -LiteralPath $remove); $i++) { Start-Sleep -Milliseconds 100 }
    foreach ($item in @($remove, $exe, $key, $other) + $links + $sdkLink) {
        if (Test-Path -LiteralPath $item) { throw "Still installed after removal: $item" }
    }
    # The old installer can leave an inert catalog marker. It must not point at a
    # surviving executable or silently switch to a different install.
    if (Test-Path -LiteralPath $marker) {
        $m = (Get-Content -LiteralPath $marker -Raw).Trim()
        if ($m -ne $script:lastVerifiedMarker -or [V3Preview]::FinalFile($m)) { throw 'Unexpected live or changed component marker after removal.' }
    }
}
function Assert-Profile {
    if ((Get-FileHash -LiteralPath $profile).Hash -ne $hashProfile -or
        (Get-FileHash -LiteralPath $userFile).Hash -ne $hashUser) { throw 'Profile or local user data changed.' }
}

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Text;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class V3Preview {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr hwnd, int id);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessageTimeout(
        IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp, uint flags, uint timeout, out IntPtr result);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern uint GetFinalPathNameByHandleW(SafeFileHandle file, StringBuilder path, uint length, uint flags);
    public static string FinalFile(string file) {
        if (String.IsNullOrWhiteSpace(file) || !Path.IsPathFullyQualified(file)) return null;
        try {
            using (var stream = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) {
                var path = new StringBuilder(32768);
                uint length = GetFinalPathNameByHandleW(stream.SafeFileHandle, path, (uint)path.Capacity, 0);
                return length > 0 && length < path.Capacity ? path.ToString() : null;
            }
        } catch (IOException) { return null; }
          catch (UnauthorizedAccessException) { return null; }
          catch (ArgumentException) { return null; }
    }
    // IShellLinkW::GetPath is the first method after IUnknown in this interface.
    [ComImport, Guid("000214F9-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IShellLinkW {
        [PreserveSig] int GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder path,
            int capacity, IntPtr findData, uint flags);
    }
    [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
    class ShellLink { }
    public static string ReadRawShortcutTarget(string file) {
        const int STGM_READ = 0;
        const uint SLGP_RAWPATH = 4;
        object link = new ShellLink();
        try {
            ((System.Runtime.InteropServices.ComTypes.IPersistFile)link).Load(file, STGM_READ);
            var path = new StringBuilder(260); // GetPath documents MAX_PATH, not a byte count.
            int result = ((IShellLinkW)link).GetPath(path, path.Capacity, IntPtr.Zero, SLGP_RAWPATH);
            if (result < 0) Marshal.ThrowExceptionForHR(result);
            if (result != 0 || path.Length == 0)
                throw new InvalidDataException("Shortcut contains no raw filesystem target.");
            return path.ToString();
        } finally { Marshal.ReleaseComObject(link); }
    }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    static extern bool QueryFullProcessImageNameW(SafeProcessHandle process, uint flags,
        StringBuilder path, ref uint length);
    public static string ProcessImage(SafeProcessHandle process) {
        var path = new StringBuilder(32768);
        uint length = (uint)path.Capacity;
        if (!QueryFullProcessImageNameW(process, 0, path, ref length))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        return path.ToString();
    }
    public static IntPtr Message(IntPtr hwnd, int id, uint msg, IntPtr wp, IntPtr lp) {
        IntPtr result, child = GetDlgItem(hwnd, id);
        if (child == IntPtr.Zero || !IsWindowVisible(child) ||
            SendMessageTimeout(child, msg, wp, lp, 2, 4000, out result) == IntPtr.Zero)
            throw new InvalidOperationException("Missing, invisible or unresponsive native control " + id);
        return result;
    }
    public static string Text(IntPtr hwnd, int id) {
        var mem = Marshal.AllocHGlobal(4096);
        try {
            var len = Message(hwnd, id, 0x000D, (IntPtr)2048, mem).ToInt32();
            return Marshal.PtrToStringUni(mem, len);
        } finally { Marshal.FreeHGlobal(mem); }
    }
}
'@
[void][V3Preview]::SetProcessDPIAware()
function Wait-Window($Process) {
    for ($i = 0; $i -lt 250; $i++) {
        $Process.Refresh()
        if ($Process.HasExited) { throw "Window process exited $($Process.ExitCode)" }
        if ($Process.MainWindowHandle -ne [IntPtr]::Zero -and $Process.Responding) { return $Process.MainWindowHandle }
        Start-Sleep -Milliseconds 100
    }
    throw 'No responsive native window.'
}
function Capture([IntPtr]$Hwnd, [string]$Image) {
    [void][V3Preview]::SetForegroundWindow($Hwnd)
    Start-Sleep -Milliseconds 250
    $rect = [V3Preview+Rect]::new()
    if (![V3Preview]::GetWindowRect($Hwnd, [ref]$rect)) { throw 'No visible window bounds.' }
    $bitmap = [Drawing.Bitmap]::new(($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top))
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
        $bitmap.Save((Join-Path $evidence "$Image.png"), [Drawing.Imaging.ImageFormat]::Png)
    } finally { $graphics.Dispose(); $bitmap.Dispose() }
}

# Exercise the exact Programs shortcut, not a second direct invocation of its target.
# Only a process returned by this invocation and proven to be the owned image can be stopped.
function Assert-ShortcutLaunch {
    $link = $script:lastVerifiedShortcut
    $expectedImage = [V3Preview]::FinalFile($exe)
    $diag = [ordered]@{
        link = $link; expected_image = $expectedImage; image = $null; image_final = $null
        process_id = $null; title = $null; owned_image = $false; window_ready = $false; stopped = $false
    }
    $p = $null
    try {
        if ($link -notin $links -or !$expectedImage) { throw 'No verified Programs shortcut to open.' }
        $targetNow = [V3Preview]::FinalFile([V3Preview]::ReadRawShortcutTarget($link))
        if (![string]::Equals($targetNow, $expectedImage, [StringComparison]::OrdinalIgnoreCase)) {
            throw 'The verified Programs shortcut changed before launch.'
        }
        $start = [Diagnostics.ProcessStartInfo]::new($link)
        $start.UseShellExecute = $true
        $start.Verb = 'open'
        $p = [Diagnostics.Process]::Start($start)
        if (!$p) { throw 'Opening the Programs shortcut returned no new process.' }
        $diag.process_id = $p.Id
        $diag.image = [V3Preview]::ProcessImage($p.SafeHandle)
        $diag.image_final = [V3Preview]::FinalFile($diag.image)
        $diag.owned_image = [string]::Equals($diag.image_final, $expectedImage, [StringComparison]::OrdinalIgnoreCase)
        if (!$diag.owned_image) { throw "Programs shortcut started the wrong process image: $($diag.image)" }
        $hwnd = Wait-Window $p
        $diag.title = $p.MainWindowTitle
        $diag.window_ready = $true
        Capture $hwnd '02-installed-pack-from-unicode-start-link'
    } catch {
        $diag.error = $_.Exception.Message
        throw
    } finally {
        try {
            if ($p -and $diag.owned_image) {
                if (!$p.HasExited -and !($p.CloseMainWindow() -and $p.WaitForExit(6000))) {
                    $p.Kill()
                    if (!$p.WaitForExit(6000)) { throw 'Owned shortcut process did not exit.' }
                }
                $diag.stopped = $true
            }
        } finally {
            if ($p) { $p.Dispose() }
            $diag | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $evidence '02-programs-shortcut-launch.json') -Encoding utf8NoBOM
        }
    }
}

# Check the actual V3 upgrade wizard from the same package Hub would use, then
# cancel and prove the currently installed package was untouched.
function Test-Wizard {
    Assert-RenamedPublicAsset
    $p = Start-Process -FilePath $Setup -PassThru
    try {
        $null = $p.Handle
        $hwnd = Wait-Window $p
        Capture $hwnd '01-preview-upgrade'
        if ([V3Preview]::Text($hwnd, 111) -cne "Обновить $($f.Name)?" -or
            [V3Preview]::Text($hwnd, 121) -cne "$($f.Old) → $($f.New)" -or
            [V3Preview]::Text($hwnd, 1) -cne 'Обновить' -or
            [V3Preview]::Message($hwnd, 101, 0x00F0, 0, 0).ToInt32() -ne 0) {
            throw 'Unexpected upgrade state, version or startup consent.'
        }
        $null = [V3Preview]::Message($hwnd, 2, 0x00F5, 0, 0)
        if (!$p.WaitForExit(10000) -or $p.ExitCode) { throw 'Cancel failed.' }
    } finally {
        if (!$p.HasExited) { $p.Kill() }
        $p.Dispose()
    }
}

$previousName = "$($f.Name)-Preview-Setup-$($f.Old)-x64.exe"
$previous = Join-Path $work.FullName $previousName
Invoke-WebRequest -Uri "https://github.com/native-rs/$repo/releases/download/v$($f.Old)/$previousName" -OutFile $previous
if ((Get-Item -LiteralPath $previous).Length -ne $f.Bytes -or
    (Get-FileHash -LiteralPath $previous).Hash -ne $f.Hash) { throw 'Previous published Preview asset differs.' }
Assert-Footer $previous
Assert-Footer $Setup
$digest = (Get-FileHash -LiteralPath $Setup).Hash.ToLowerInvariant()
if ($RehearseRenamedPublicAsset) {
    [ordered]@{
        local_file = $candidate; remote_asset_id = 886559727; release_id = 483703771
        published_name = 'Pack-Preview-Setup-0.3.2-x64.exe'; sha256 = $digest
        previous_name = $previousName; previous_sha256 = $f.Hash; previous_bytes = $f.Bytes
        test_scope = 'Direct setup handoff only; no live Hub feed or signing changes'
    } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $evidence '00-public-asset-identity.json') -Encoding utf8NoBOM
} else {
    Set-Content -LiteralPath "$Setup.sha256" -Value "$digest  $candidate" -Encoding ascii
}
$expected = (Get-FileHash -LiteralPath $Binary).Hash

try {
    Invoke-Setup $previous @('/silent', ('"/DIR=' + $dir + '"'))
    Assert-Install $f.Old
    $oldHash = (Get-FileHash -LiteralPath $exe).Hash
    New-Item -ItemType Directory -Force -Path (Split-Path $profile) | Out-Null
    Set-Content -LiteralPath $profile -Encoding utf8 -Value "{`"schema`":1,`"shared`":{`"theme`":`"dark`",`"notifications`":false},`"shortcuts`":{`"native.$repo`":`"F`"}}"
    Set-Content -LiteralPath $userFile -Encoding utf8 -Value 'Сохрани этот файл.'
    $hashProfile = (Get-FileHash -LiteralPath $profile).Hash
    $hashUser = (Get-FileHash -LiteralPath $userFile).Hash

    Test-Wizard
    Assert-Install $f.Old $oldHash
    Assert-Profile
    # Exact Hub quiet switches, no /DIR: keep the previously registered custom location.
    Invoke-Setup $Setup @('/silent','/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',
                         '/CLOSEAPPLICATIONS','/RESTARTAPPLICATIONS','/S')
    Assert-Install $f.New $expected
    Assert-ShortcutLaunch
    Assert-Profile
    # Open and extract a ZIP from the exact installed binary with no Path or Hub.
    powershell.exe -NoProfile -File "$PSScriptRoot/preview-window.ps1" -Executable $exe -Output (Join-Path $evidence 'installed')
    if ($LASTEXITCODE) { throw 'Installed Pack ZIP extraction failed.' }
    Remove-App '/silent'
    Assert-Profile
    # Fresh Preview uses the same identities/aliases and must not reset retained data.
    Invoke-Setup $Setup @('/VERYSILENT', ('"/DIR=' + $dir + '"'))
    Assert-Install $f.New $expected
    Remove-App '/S'
    Assert-Profile
    Assert-RenamedPublicAsset
    Write-Host "$($f.Name) $($f.Old) -> $($f.New) Preview: preserved appearance choice, profile, data, ARP, shortcut and custom location. Installed operation and removal passed."
} finally {
    $receipt = Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue
    if ($receipt -and $receipt.InstallLocation -eq $dir -and
        $receipt.DisplayVersion -in @($f.Old, $f.New) -and
        $receipt.UninstallString -eq ('"' + $remove + '"') -and (Test-Path -LiteralPath $remove)) {
        try {
            Assert-Footer $remove
            Invoke-Setup $remove @('/silent')
        } catch { Write-Warning "Owned recheck uninstall failed: $($_.Exception.Message)" }
    }
    if (Test-Path -LiteralPath $sdkLog) {
        Copy-Item -LiteralPath $sdkLog -Destination (Join-Path $evidence 'native-pack-setup.log')
    }
    if (!(Test-Path -LiteralPath $key) -and !(Test-Path -LiteralPath $exe)) {
        Remove-Item -LiteralPath $work.FullName -Recurse -Force -ErrorAction SilentlyContinue
    }
    $env:LOCALAPPDATA = $originalLocalAppData
}
