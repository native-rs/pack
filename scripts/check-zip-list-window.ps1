param([Parameter(Mandatory)][string]$Reference, [Parameter(Mandatory)][string]$Candidate,
      [Parameter(Mandatory)][string]$Evidence)

$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_REPOSITORY -cne 'native-rs/pack' -or
    $env:GITHUB_REF -cne 'refs/heads/pack/zip-list-windows-pilot') {
    throw 'Only run on the isolated Pack Windows pilot.'
}

$root = (New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP ("pack-list-" + [guid]::NewGuid()))).FullName
$Evidence = (New-Item -ItemType Directory -Force -Path $Evidence).FullName
$zip = Join-Path $root 'pack-40000.zip'
@'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w", compression=zipfile.ZIP_STORED) as archive:
    for index in range(40000):
        label = f"{index:05d}-archive-report.txt"
        info = zipfile.ZipInfo(label, (2026, 12, 15, 12, 0, 0))
        archive.writestr(info, (label + "\n").encode() * (1 + index % 8))
'@ | python - $zip
if ($LASTEXITCODE) { throw 'Failed to generate the deterministic ZIP.' }

Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class PackBrowsingTest {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int attr, out Rect rect, int size);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, int wheel, UIntPtr extra);
    public static void Scroll(IntPtr hwnd, int x, int y, int delta) {
        if (GetForegroundWindow() != hwnd || !SetCursorPos(x, y))
            throw new InvalidOperationException("Pack must own the foreground before scrolling");
        mouse_event(0x0800, 0, 0, delta, UIntPtr.Zero);
    }
}
'@
[void][PackBrowsingTest]::SetProcessDPIAware()

function Bounds([IntPtr] $Hwnd) {
    $rect = [PackBrowsingTest+Rect]::new()
    if ([PackBrowsingTest]::DwmGetWindowAttribute($Hwnd, 9, [ref]$rect, 16) -ne 0 -and
        ![PackBrowsingTest]::GetWindowRect($Hwnd, [ref]$rect)) { throw 'No Pack window bounds.' }
    if ($rect.Right - $rect.Left -lt 420 -or $rect.Bottom - $rect.Top -lt 300) {
        throw 'Pack viewport is too small to verify scrolling.'
    }
    $rect
}
function Viewport-Hash($Rect, [string] $Image = '') {
    $width = $Rect.Right - $Rect.Left
    $height = $Rect.Bottom - $Rect.Top
    # Crop only the scrolling rows. Excludes title, toolbar, footer and scrollbar.
    $x = [int]($width * .11); $y = [int]($height * .40)
    $w = [int]($width * .72); $h = [int]($height * .34)
    $bitmap = [Drawing.Bitmap]::new($width, $height)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.CopyFromScreen($Rect.Left, $Rect.Top, 0, 0, $bitmap.Size)
        if ($Image) { $bitmap.Save($Image, [Drawing.Imaging.ImageFormat]::Png) }
        $region = $bitmap.Clone([Drawing.Rectangle]::new($x,$y,$w,$h), [Drawing.Imaging.PixelFormat]::Format24bppRgb)
        $memory = [IO.MemoryStream]::new()
        try {
            $region.Save($memory, [Drawing.Imaging.ImageFormat]::Bmp)
            [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($memory.ToArray()))
        } finally { $memory.Dispose(); $region.Dispose() }
    } finally { $graphics.Dispose(); $bitmap.Dispose() }
}
function Browse-App([string] $Label, [string] $Executable) {
    $p = Start-Process -FilePath $Executable -ArgumentList ('"' + $zip + '"') -PassThru
    try {
        $null = $p.Handle
        $deadline = [DateTime]::UtcNow.AddSeconds(35)
        do {
            $p.Refresh()
            if ($p.HasExited) { throw "$Label exited early ($($p.ExitCode))." }
            if ($p.MainWindowHandle -ne [IntPtr]::Zero -and $p.Responding) { break }
            Start-Sleep -Milliseconds 100
        } while ([DateTime]::UtcNow -lt $deadline)
        $hwnd = $p.MainWindowHandle
        if ($hwnd -eq [IntPtr]::Zero -or $p.MainWindowTitle -notlike '*Pack*') { throw "$Label window missing." }
        [void][PackBrowsingTest]::SetForegroundWindow($hwnd)
        $r = Bounds $hwnd
        $x = $r.Left + [int](($r.Right - $r.Left) * .55)
        $y = $r.Top + [int](($r.Bottom - $r.Top) * .56)
        $before = ''; $after = ''
        do {
            # No success until scrolling the list viewport changes actual rendered rows.
            # Opening a responsive but empty/loading window does not pass.
            [PackBrowsingTest]::Scroll($hwnd, $x, $y, 2400)
            Start-Sleep -Milliseconds 180
            $before = Viewport-Hash $r (Join-Path $Evidence "$Label-top.png")
            [PackBrowsingTest]::Scroll($hwnd, $x, $y, -600)
            Start-Sleep -Milliseconds 230
            $after = Viewport-Hash $r (Join-Path $Evidence "$Label-scrolled.png")
            if ($before -cne $after) {
                [PackBrowsingTest]::Scroll($hwnd, $x, $y, 2400)
                Start-Sleep -Milliseconds 230
                if ((Viewport-Hash $r (Join-Path $Evidence "$Label-back.png")) -ceq $before) { return }
            }
        } while ([DateTime]::UtcNow -lt $deadline)
        throw "$Label did not render scrollable archive rows with a repeatable return to the start."
    } finally {
        if (!$p.HasExited -and !($p.CloseMainWindow() -and $p.WaitForExit(6000))) { $p.Kill() }
        $p.Dispose()
    }
}

function Measure-List([string] $Label, [string] $Executable, [int] $Pair) {
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    $start.ArgumentList.Add('list')
    $start.ArgumentList.Add($zip)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $p = [Diagnostics.Process]::Start($start)
    $private = 0L
    $working = 0L
    try {
        $null = $p.Handle
        $copy = $p.StandardOutput.BaseStream.CopyToAsync([IO.Stream]::Null)
        while (!$p.WaitForExit(5)) {
            if ($clock.Elapsed.TotalSeconds -gt 30) { $p.Kill(); throw "$Label listing timed out." }
            $p.Refresh()
            try {
                $private = [Math]::Max($private, $p.PrivateMemorySize64)
                $working = [Math]::Max($working, $p.PeakWorkingSet64)
            } catch [InvalidOperationException] {
                if (!$p.HasExited) { throw }
            }
        }
        $copy.GetAwaiter().GetResult()
        $clock.Stop()
        if ($p.ExitCode) { throw "$Label listing exited $($p.ExitCode)." }
        $cpu = try { $p.TotalProcessorTime.TotalMilliseconds } catch [InvalidOperationException] { $null }
        [pscustomobject]@{
            Variant = $Label; Pair = $Pair; WallMs = $clock.Elapsed.TotalMilliseconds
            CpuMs = $cpu
            PrivateBytesSampledAt5ms = $private; PeakWorkingSetSampledAt5ms = $working
        }
    } finally { $p.Dispose() }
}

$hashes = @{}
$paths = @{}
foreach ($variant in @(@{Label='baseline'; Dir=$Reference}, @{Label='candidate'; Dir=$Candidate})) {
    $label = $variant.Label
    $cli = (Resolve-Path -LiteralPath (Join-Path $variant.Dir 'native-pack.exe')).Path
    $app = (Resolve-Path -LiteralPath (Join-Path $variant.Dir 'pack-desktop.exe')).Path
    $paths[$label] = $cli
    $list = Join-Path $root "$label-list.txt"
    & $cli list $zip | Set-Content -LiteralPath $list -Encoding utf8
    if ($LASTEXITCODE -or (Get-Content -LiteralPath $list).Count -ne 40000) { throw "$label incomplete ZIP listing." }
    $hashes[$label] = (Get-FileHash -LiteralPath $list).Hash
    Browse-App $label $app
}
if ($hashes.baseline -cne $hashes.candidate) { throw 'List output differs between versions.' }
if (Test-Path -LiteralPath (Join-Path $root 'pack-40000')) { throw 'Browsing must not extract files.' }
# Same warm archive, separate child processes, order alternates in each pair.
$measured = @(
    for ($i = 0; $i -le 13; $i++) {
        $order = if ($i % 2 -eq 0) { @('baseline','candidate') } else { @('candidate','baseline') }
        foreach ($label in $order) {
            $sample = Measure-List $label $paths[$label] $i
            if ($i -gt 0) { $sample }
        }
    }
)
$measured | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $Evidence 'timings.json') -Encoding utf8
[pscustomobject]@{ Entries=40000; ZipSha256=(Get-FileHash -LiteralPath $zip).Hash
                    ListingSha256=$hashes.baseline; Browse='real window rendered rows, scrolled, returned' } |
    ConvertTo-Json | Set-Content -LiteralPath (Join-Path $Evidence 'result.json') -Encoding utf8
Write-Host 'Both Windows Pack builds browsed the same 40,000-entry ZIP.'
