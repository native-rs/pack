param(
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][string]$Candidate,
    [Parameter(Mandatory)][string]$Evidence
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_REPOSITORY -cne 'native-rs/pack' -or $env:GITHUB_REF -cne 'refs/heads/pack/ui-heavy-pilot') {
    throw 'Only run on the isolated Pack heavy-desktop Windows pilot.'
}
$root = (New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP ('pack-ui-' + [guid]::NewGuid()))).FullName
$Evidence = (New-Item -ItemType Directory -Force $Evidence).FullName
$archive = Join-Path $root 'pack-40000.zip'
@'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w", compression=zipfile.ZIP_STORED) as archive:
    for index in range(40000):
        n = (7291 * index) % 40000
        label = f"{n:05d}-archive-report.txt"
        info = zipfile.ZipInfo(label, (2026, 12, 15, 12, 0, 0))
        archive.writestr(info, (label + "\n").encode() * (1 + n % 8))
'@ | python - $archive
if ($LASTEXITCODE -ne 0) { throw 'Fixture creation failed.' }

Add-Type -AssemblyName System.Drawing,System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class PackUiProbe {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; public Point(int x,int y){ X=x;Y=y; } }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] private static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] private static extern IntPtr GetAncestor(IntPtr hwnd,uint flag);
    [DllImport("user32.dll")] private static extern void mouse_event(uint flags,int x,int y,int data,UIntPtr extra);
    public static void Mouse(IntPtr hwnd, int x, int y, int wheel) {
        if (GetForegroundWindow()!=hwnd || GetAncestor(WindowFromPoint(new Point(x,y)),2)!=hwnd || !SetCursorPos(x,y))
            throw new InvalidOperationException("Pack must own the physical input target");
        if(wheel!=0) { mouse_event(0x0800,0,0,wheel,UIntPtr.Zero); return; }
        mouse_event(2,0,0,0,UIntPtr.Zero); mouse_event(4,0,0,0,UIntPtr.Zero);
    }
}
'@
[void][PackUiProbe]::SetProcessDPIAware()

function Viewport-Hash($Rect,[string]$Image='') {
    $width=$Rect.Right-$Rect.Left; $height=$Rect.Bottom-$Rect.Top
    # Row text and backgrounds only: no controls/caret, notice, edges or scrollbar.
    $region=[Drawing.Rectangle]::new([int]($width*.07),[int]($height*.35),[int]($width*.54),[int]($height*.43))
    $bmp=[Drawing.Bitmap]::new($width,$height)
    $graphics=[Drawing.Graphics]::FromImage($bmp)
    try {
        $graphics.CopyFromScreen($Rect.Left,$Rect.Top,0,0,$bmp.Size)
        if ($Image) { $bmp.Save($Image,[Drawing.Imaging.ImageFormat]::Png) }
        $crop=$bmp.Clone($region,[Drawing.Imaging.PixelFormat]::Format24bppRgb)
        $memory=[IO.MemoryStream]::new()
        try {
            $crop.Save($memory,[Drawing.Imaging.ImageFormat]::Bmp)
            [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($memory.ToArray()))
        } finally { $crop.Dispose(); $memory.Dispose() }
    } finally { $graphics.Dispose(); $bmp.Dispose() }
}
function Send-Pack([IntPtr]$Hwnd,[string]$Keys) {
    if ([PackUiProbe]::GetForegroundWindow() -ne $Hwnd) { throw 'Pack lost focus before keyboard check.' }
    [Windows.Forms.SendKeys]::SendWait($Keys)
}
function Stable-Viewport($Rect) {
    $previous=''; $equal=0
    for ($i=0; $i -lt 100; $i++) {
        $hash=Viewport-Hash $Rect
        if ($hash -ceq $previous) { $equal++ } else { $equal=0; $previous=$hash }
        if ($equal -ge 2) { return $hash }
        Start-Sleep -Milliseconds 110
    }
    throw 'List viewport did not become stable.'
}

function Measure-Ui([string]$label,[string]$Executable,[int]$iteration) {
    $Executable=(Resolve-Path -LiteralPath $Executable).Path
    $clock=[Diagnostics.Stopwatch]::StartNew()
    $proc=Start-Process -FilePath $Executable -ArgumentList ('"' + $archive + '"') -PassThru
    try {
        $deadline=[DateTime]::UtcNow.AddSeconds(40)
        do {
            $proc.Refresh()
            if ($proc.HasExited) { throw "$label stopped before rendering ($($proc.ExitCode))." }
            $h=$proc.MainWindowHandle
            if ($h -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 75
        } while ([DateTime]::UtcNow -lt $deadline)
        if ($h -eq [IntPtr]::Zero -or $proc.MainWindowTitle -notlike '*Pack*') { throw 'Pack HWND missing.' }
        $hwndMs=$clock.Elapsed.TotalMilliseconds
        [void][PackUiProbe]::SetForegroundWindow($h)
        $bounds=[PackUiProbe+Rect]::new()
        if (![PackUiProbe]::GetWindowRect($h,[ref]$bounds) -or $bounds.Right-$bounds.Left -lt 420) {
            throw 'Pack window too narrow for physical viewport check.'
        }
        $w=$bounds.Right-$bounds.Left; $height=$bounds.Bottom-$bounds.Top
        $x=$bounds.Left+[int]($w*.38); $y=$bounds.Top+[int]($height*.44)
        do {
            # An HWND (or a loading screen) by itself is not a successful listing.
            [PackUiProbe]::Mouse($h,$x,$y,2400)
            Start-Sleep -Milliseconds 100
            $a=Viewport-Hash $bounds
            [PackUiProbe]::Mouse($h,$x,$y,-600)
            Start-Sleep -Milliseconds 140
            $b=Viewport-Hash $bounds
            [PackUiProbe]::Mouse($h,$x,$y,2400)
            Start-Sleep -Milliseconds 140
            $back=Viewport-Hash $bounds
            if ($a -cne $b -and $a -ceq $back) { break }
        } while ([DateTime]::UtcNow -lt $deadline)
        if ($a -ceq $b -or $a -cne $back) { throw 'No changed scrolled rows and recovery to the same viewport.' }
        $verifiedRowsMs=$clock.Elapsed.TotalMilliseconds
        $cpuRows=$proc.TotalProcessorTime.TotalMilliseconds
        $proc.Refresh(); $private=$proc.PrivateMemorySize64; $working=$proc.WorkingSet64
        [PackUiProbe]::Mouse($h,$x,$y,0)
        Send-Pack $h '{HOME}'
        $top=Stable-Viewport $bounds
        Send-Pack $h '{END}'
        $last=Stable-Viewport $bounds
        if ($last -ceq $top) { throw 'End did not move the focused list to the last row.' }
        if ($iteration -eq 1) { $null=Viewport-Hash $bounds (Join-Path $Evidence "$label-last.png") }
        Send-Pack $h '{HOME}'
        if ((Stable-Viewport $bounds) -cne $top) { throw 'Home did not restore the top keyboard selection.' }

        Send-Pack $h '^f'
        Send-Pack $h '39999'
        $found=Stable-Viewport $bounds
        if ($found -ceq $top -or $found -ceq $last) { throw 'The search did not replace the viewport.' }
        if ($iteration -eq 1) { $null=Viewport-Hash $bounds (Join-Path $Evidence "$label-found.png") }
        Send-Pack $h '^a'
        Send-Pack $h 'no-such-pack-entry'
        $missing=Stable-Viewport $bounds
        if ($missing -ceq $found) { throw 'No-results state did not replace found files.' }
        Send-Pack $h '{ESC}'
        $cleared=Stable-Viewport $bounds
        if ($cleared -ceq $missing -or $cleared -ceq $found) { throw 'Escape did not restore the full list.' }
        [pscustomobject]@{
            Build=$label; Run=$iteration; BinarySHA256=(Get-FileHash -LiteralPath $Executable).Hash
            WindowObservedMs=$hwndMs; ConfirmedScrolledRowsMs=$verifiedRowsMs; CpuMsAtVerifiedRow=$cpuRows
            PrivateBytesAtVerifiedRow=$private; WorkingSetAtVerifiedRow=$working
            LastHash=$last; FoundHash=$found; MissingHash=$missing; ClearedHash=$cleared
        }
    } finally {
        if (!$proc.HasExited) {
            [void]$proc.CloseMainWindow()
            if (!$proc.WaitForExit(6000)) { throw "$label did not close the test window normally." }
        }
        $proc.Dispose()
    }
}

$results=@(
    for ($i=0; $i -le 3; $i++) {
        if ($i % 2 -eq 0) {
            $ref=Measure-Ui 'baseline' $Baseline $i
            $new=Measure-Ui 'candidate' $Candidate $i
        } else {
            $new=Measure-Ui 'candidate' $Candidate $i
            $ref=Measure-Ui 'baseline' $Baseline $i
        }
        foreach ($state in 'LastHash','FoundHash','MissingHash','ClearedHash') {
            if ($ref.$state -cne $new.$state) { throw "Matched renders differ at $state (pair $i)." }
        }
        if ($i -gt 0) { $ref; $new }
    }
)
if (Test-Path -LiteralPath (Join-Path $root 'pack-40000')) { throw 'Browsing must never extract files.' }
$results | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $Evidence 'desktop-samples.json') -Encoding UTF8
[pscustomobject]@{
    Entries=40000; ArchiveSHA256=(Get-FileHash -LiteralPath $archive).Hash
    Scope='Same archive and renderer, verified mouse/keyboard rows and search'
    Timing='Observed window/confirmed scrolled rows; fixed 500ms-class interaction cadence, not exact first-paint time'
} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $Evidence 'result.json') -Encoding UTF8
