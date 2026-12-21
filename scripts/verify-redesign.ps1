param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$Output,
    [ValidateSet('light','dark')][string[]]$Theme = @('light','dark'),
    [switch]$SkipBrokenArchiveDialog,
    [int]$FirstRowY = 163,
    [int]$CommandY = 96,
    [int]$AddressY = 53,
    [int]$BackX = 25,
    [int]$ExtractFromRight = 116
)
# Physical UI automation, not a headless unit test. Run only on a disposable runner.
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or -not $env:RUNNER_TEMP) {
    throw 'Use an isolated, interactive Windows GitHub-hosted runner.'
}
$exe = (Resolve-Path -LiteralPath $Executable).Path
$out = (New-Item -ItemType Directory -Force -Path $Output).FullName
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class PackSmoke {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetDoubleClickTime();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out Rect r, int size);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder name, int capacity);
    [DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
}
'@
[void][PackSmoke]::SetProcessDpiAwarenessContext([IntPtr](-4))
$work = Join-Path $env:RUNNER_TEMP ('Pack UI ' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$pack = $null
$handle = [IntPtr]::Zero
function Wait-Until([string]$What, [scriptblock]$Condition, [int]$Seconds = 12) {
    $time = [Diagnostics.Stopwatch]::StartNew()
    do {
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 70
    } while ($time.Elapsed.TotalSeconds -lt $Seconds)
    throw "Timeout: $What"
}
function Get-PackRect {
    $r = New-Object PackSmoke+Rect
    if ([PackSmoke]::DwmGetWindowAttribute($script:handle, 9, [ref]$r, 16) -ne 0) {
        if (!([PackSmoke]::GetWindowRect($script:handle, [ref]$r))) { throw 'Cannot get Pack window bounds' }
    }
    return $r
}
function Use-Foreground([IntPtr]$Expected) {
    if ([PackSmoke]::GetForegroundWindow() -ne $Expected) {
        [void][PackSmoke]::SetForegroundWindow($Expected)
        Wait-Until 'Pack foreground' { [PackSmoke]::GetForegroundWindow() -eq $Expected } 3
    }
}
function Send-Key([byte]$Key, [byte]$Modifier = 0, [IntPtr]$Target = $script:handle) {
    Use-Foreground $Target
    if ($Modifier) { [PackSmoke]::keybd_event($Modifier, 0, 0, [UIntPtr]::Zero) }
    try {
        [PackSmoke]::keybd_event($Key, 0, 0, [UIntPtr]::Zero)
        try { Start-Sleep -Milliseconds 35 } finally {
            [PackSmoke]::keybd_event($Key, 0, 2, [UIntPtr]::Zero)
        }
    } finally {
        if ($Modifier) { [PackSmoke]::keybd_event($Modifier, 0, 2, [UIntPtr]::Zero) }
    }
    Start-Sleep -Milliseconds 120
}
function Paste-Text([string]$Text, [IntPtr]$Target = $script:handle) {
    # Never paste unless foreground belongs to the test process. Restores text afterward.
    Use-Foreground $Target
    $hasText = [Windows.Forms.Clipboard]::ContainsText()
    $previous = if ($hasText) { [Windows.Forms.Clipboard]::GetText() } else { '' }
    try {
        [Windows.Forms.Clipboard]::SetText($Text)
        Send-Key 0x56 0x11 $Target
    } finally {
        if ($hasText -and $previous) { [Windows.Forms.Clipboard]::SetText($previous) }
        else { [Windows.Forms.Clipboard]::Clear() }
    }
}
function Click-Pack([int]$X, [int]$Y, [switch]$FromRight, [switch]$Double) {
    Use-Foreground $script:handle
    $r = Get-PackRect
    $scale = [PackSmoke]::GetDpiForWindow($script:handle) / 96.0
    if (!$scale) { throw 'Cannot determine Pack DPI' }
    $px = if ($FromRight) { $r.Right - [int]($X * $scale) } else { $r.Left + [int]($X * $scale) }
    $py = $r.Top + [int]($Y * $scale)
    if ($px -le $r.Left -or $px -ge $r.Right -or $py -le $r.Top -or $py -ge $r.Bottom) { throw 'Click offset outside Pack' }
    if (!([PackSmoke]::SetCursorPos($px,$py))) { throw 'Cannot position pointer' }
    $count = if ($Double) { 2 } else { 1 }
    for ($i=0; $i -lt $count; $i++) {
        [PackSmoke]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
        [PackSmoke]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
        if ($Double -and $i -eq 0) { Start-Sleep -Milliseconds ([Math]::Min(60, [PackSmoke]::GetDoubleClickTime() / 4)) }
    }
    [void][PackSmoke]::SetCursorPos($r.Left + 4,$r.Bottom - 6)
    Start-Sleep -Milliseconds 240
}
function Save-Capture([string]$Name) {
    Use-Foreground $script:handle
    $r = Get-PackRect
    $w = $r.Right - $r.Left
    $h = $r.Bottom - $r.Top
    if ($w -lt 320 -or $h -lt 200) { throw "Unexpected window dimensions: ${w}x${h}" }
    $b = New-Object Drawing.Bitmap($w,$h)
    $g = [Drawing.Graphics]::FromImage($b)
    try {
        $g.CopyFromScreen($r.Left,$r.Top,0,0,$b.Size)
        $b.Save((Join-Path $out ($Name + '.png')), [Drawing.Imaging.ImageFormat]::Png)
        $sample = $b.GetPixel([int]($w * .68),[int]($h * .72))
        return [pscustomobject]@{ Width=$w; Height=$h; Dpi=[PackSmoke]::GetDpiForWindow($script:handle); Background=$sample.R + $sample.G + $sample.B }
    } finally { $g.Dispose(); $b.Dispose() }
}
function Row-Ink([string]$Name, [int]$Y, [int]$Dpi) {
    # Text-region contrast, not OCR; no fragile font RGB requirements.
    $image = New-Object Drawing.Bitmap((Join-Path $out ($Name + '.png')))
    try {
        $s = $Dpi / 96.0
        $ink = 0
        for ($dy=-8; $dy -le 8; $dy++) {
            $r = [int](($Y+$dy)*$s)
            $bg = $image.GetPixel([int](255*$s),$r)
            for ($x=38; $x -lt 208; $x++) {
                $c = $image.GetPixel([int]($x*$s),$r)
                if ([Math]::Abs(($c.R+$c.G+$c.B)-($bg.R+$bg.G+$bg.B)) -gt 120) { $ink++ }
            }
        }
        return $ink
    } finally { $image.Dispose() }
}
function Start-Pack([string]$CurrentTheme, [string]$Archive) {
    $profile = Join-Path $work ("profile-" + $CurrentTheme)
    $core = New-Item -ItemType Directory -Force -Path (Join-Path $profile 'native/core')
    @{schema=1; shared=@{theme=$CurrentTheme; notifications=$true}; shortcuts=@{}} |
        ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $core.FullName 'settings.v1.json') -Encoding Ascii
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $exe
    $info.UseShellExecute = $false
    $info.WorkingDirectory = $work
    $info.EnvironmentVariables['LOCALAPPDATA'] = $profile
    if ($Archive) { $info.Arguments = ('"{0}"' -f $Archive) }
    $script:pack = [Diagnostics.Process]::Start($info)
    Wait-Until 'responsive Pack window' {
        $script:pack.Refresh()
        if ($script:pack.HasExited) { throw "Pack exited early: $($script:pack.ExitCode)" }
        $script:handle = $script:pack.MainWindowHandle
        $script:handle -ne [IntPtr]::Zero -and $script:pack.Responding
    } 30
    Use-Foreground $script:handle
    Start-Sleep -Milliseconds 650
}
function Stop-Pack {
    if ($null -eq $script:pack) { return }
    try {
        if (!$script:pack.HasExited) {
            [void]$script:pack.CloseMainWindow()
            if (!$script:pack.WaitForExit(5000)) { $script:pack.Kill(); $script:pack.WaitForExit() }
        }
    } finally { $script:pack.Dispose(); $script:pack=$null; $script:handle=[IntPtr]::Zero }
}
function Add-ZipEntry($Zip,[string]$Path,[string]$Text) {
    $entry = $Zip.CreateEntry($Path)
    if ($Path.EndsWith('/')) { return }
    $bytes = [Text.Encoding]::UTF8.GetBytes($Text)
    $stream = $entry.Open()
    try { $stream.Write($bytes,0,$bytes.Length) } finally { $stream.Dispose() }
}
function Fill-OwnedFileDialog([string]$Path) {
    $picker = [IntPtr]::Zero
    Wait-Until 'owned Windows file dialog' {
        $f = [PackSmoke]::GetForegroundWindow()
        [uint32]$owner = 0
        [void][PackSmoke]::GetWindowThreadProcessId($f,[ref]$owner)
        $name = New-Object Text.StringBuilder 256
        [void][PackSmoke]::GetClassName($f,$name,$name.Capacity)
        if ($f -ne $script:handle -and $owner -eq $script:pack.Id -and $name.ToString() -eq '#32770') {
            # Scriptblock runs in a child scope; pass the handle without a script-global temp.
            return $true
        }
        return $false
    }
    $picker = [PackSmoke]::GetForegroundWindow()
    [uint32]$dialogOwner = 0
    [void][PackSmoke]::GetWindowThreadProcessId($picker,[ref]$dialogOwner)
    if ($dialogOwner -ne $script:pack.Id -or $picker -eq $script:handle) { throw 'Open dialog lost focus' }
    Send-Key 0x4E 0x12 $picker # Alt+N, file name on the English hosted runner
    Send-Key 0x41 0x11 $picker
    Paste-Text $Path $picker
    Send-Key 0x0D 0 $picker
    Wait-Until 'file dialog closed' { [PackSmoke]::GetForegroundWindow() -eq $script:handle }
    Start-Sleep -Milliseconds 500
}
$results = @()
try {
    foreach ($t in $Theme) {
        $fixture = New-Item -ItemType Directory -Path (Join-Path $work ('fixture-' + $t))
        $zipPath = Join-Path $fixture.FullName 'Документы.zip'
        $broken = Join-Path $fixture.FullName 'Damaged.zip'
        [IO.File]::WriteAllText($broken,'Not an archive')
        $fixtureFiles = [ordered]@{
            'Акты/Needle.txt' = 'Extracted nested payload'
            'B-Document.txt' = 'Extracted plain payload'
            'C-Table.csv' = "Name,Count`nSmoke,17"
        }
        $file = [IO.File]::Open($zipPath,[IO.FileMode]::CreateNew)
        try {
            $zip = New-Object IO.Compression.ZipArchive($file,[IO.Compression.ZipArchiveMode]::Create,$true)
            try {
                # Deliberately omit the folder entry: folder navigation must see its synthetic parent.
                foreach ($entry in $fixtureFiles.GetEnumerator()) { Add-ZipEntry $zip $entry.Key $entry.Value }
                Add-ZipEntry $zip 'Пусто/' ''
            } finally { $zip.Dispose() }
        } finally { $file.Dispose() }
        $existing = Join-Path $fixture.FullName 'Документы'
        New-Item -ItemType Directory -Path $existing | Out-Null
        $sentinel = Join-Path $existing 'B-Document.txt'
        [IO.File]::WriteAllText($sentinel,'Retain old file unmodified')
        $old = (Get-FileHash -LiteralPath $sentinel).Hash
        $zipHash = (Get-FileHash -LiteralPath $zipPath).Hash
        $dest = Join-Path $fixture.FullName 'Документы (2)'
        Start-Pack $t ''
        $null = Save-Capture "$t-standalone"
        # Create from the visible standalone window. Let the system file pickers
        # and Pack's name/format confirmation run just as for a user.
        $source = Join-Path $fixture.FullName 'source.txt'
        $created = Join-Path $fixture.FullName 'new-from-window.zip'
        $payload = "header backpatch sample $t"
        [IO.File]::WriteAllText($source,$payload)
        Send-Key 0x4E 0x11 # Ctrl+N, select source file
        Fill-OwnedFileDialog $source
        Send-Key 0x0D # confirm default ZIP format in Pack
        Fill-OwnedFileDialog $created
        Wait-Until 'new ZIP published' { Test-Path -LiteralPath $created -PathType Leaf } 15
        $readerFile = [IO.File]::OpenRead($created)
        try {
            $readerZip = New-Object IO.Compression.ZipArchive($readerFile,[IO.Compression.ZipArchiveMode]::Read)
            try {
                if ($readerZip.Entries.Count -ne 1 -or $readerZip.Entries[0].FullName -cne 'source.txt') { throw 'Incorrect created ZIP entries' }
                $reader = New-Object IO.StreamReader($readerZip.Entries[0].Open())
                try { if ($reader.ReadToEnd() -cne $payload) { throw 'Created ZIP payload mismatch' } } finally { $reader.Dispose() }
            } finally { $readerZip.Dispose() }
        } finally { $readerFile.Dispose() }
        $null = Save-Capture "$t-created"
        Stop-Pack
        Start-Pack $t $zipPath
        $view = Save-Capture "$t-archive"
        if (($t -eq 'light' -and $view.Background -lt 450) -or ($t -eq 'dark' -and $view.Background -gt 340)) {
            throw "Unexpected visible theme: $t"
        }
        if (Test-Path -LiteralPath $dest) { throw 'Opening must not extract files' }
        $rowY = $FirstRowY + 32
        $rootInk = Row-Ink "$t-archive" $rowY $view.Dpi
        if ($rootInk -lt 20) { throw 'Expected painted second row in the root list; verify row geometry' }
        # Actual Ctrl+F + text entry, not a forced selection of the search widget.
        Send-Key 0x46 0x11
        Paste-Text 'Needle'
        $null = Save-Capture "$t-filter"
        if ((Row-Ink "$t-filter" $FirstRowY $view.Dpi) -lt 12 -or
            (Row-Ink "$t-filter" $rowY $view.Dpi) -gt [Math]::Max(8,$rootInk / 4)) {
            throw 'Filtering did not reduce the root list to a single row'
        }
        Send-Key 0x41 0x11
        Send-Key 0x08
        Click-Pack 83 $FirstRowY -Double
        $null = Save-Capture "$t-folder"
        if ((Row-Ink "$t-folder" $FirstRowY $view.Dpi) -lt 12 -or
            (Row-Ink "$t-folder" $rowY $view.Dpi) -gt [Math]::Max(8,$rootInk / 4)) {
            throw 'Expected one nested file after opening the first folder'
        }
        if ($t -eq 'dark') { Send-Key 0x26 0x12 } # Alt+Up
        else { Click-Pack $BackX $AddressY }
        $null = Save-Capture "$t-back"
        if ((Row-Ink "$t-back" $rowY $view.Dpi) -lt 20) { throw 'Back did not restore root rows' }
        if (!$SkipBrokenArchiveDialog) {
            Send-Key 0x4F 0x11 # Ctrl+O
            Fill-OwnedFileDialog $broken
            $null = Save-Capture "$t-invalid-open"
        }
        # If invalid open lost the original archive, the following assertion must fail.
        Click-Pack $ExtractFromRight $CommandY -FromRight
        Wait-Until 'genuine extracted payload' {
            @(Get-ChildItem -LiteralPath $dest -Recurse -File -ErrorAction SilentlyContinue).Count -eq $fixtureFiles.Count
        } 30
        foreach ($entry in $fixtureFiles.GetEnumerator()) {
            $copy = Join-Path $dest $entry.Key
            if ([IO.File]::ReadAllText($copy) -cne $entry.Value) { throw "Extracted payload mismatch: $($entry.Key)" }
        }
        if (!(Test-Path -LiteralPath (Join-Path $dest 'Пусто') -PathType Container)) { throw 'Missing empty directory' }
        if ((Get-FileHash -LiteralPath $sentinel).Hash -ne $old) { throw 'Existing extraction was overwritten' }
        if ((Get-FileHash -LiteralPath $zipPath).Hash -ne $zipHash) { throw 'Original archive changed' }
        $null = Save-Capture "$t-extracted"
        # Pack's own colour: More > the fourth item > a point of the wheel.
        Click-Pack 28 $CommandY -FromRight
        1..4 | ForEach-Object { Send-Key 0x28 }
        Send-Key 0x0D
        $null = Save-Capture "$t-accent"
        $look = Join-Path $work "profile-$t/native/core/look.v1.txt"
        # Tab leaves «Закрыть» for the wheel, and an arrow turns the hue.
        Send-Key 0x09
        Send-Key 0x27
        $null = Save-Capture "$t-accent-keys"
        if (!(Test-Path -LiteralPath $look) -or (Get-Content -LiteralPath $look -Raw) -notmatch 'accent\.pack=#') {
            throw 'Tab and an arrow did not reach the colour wheel'
        }
        $byKeys = Get-Content -LiteralPath $look -Raw
        Click-Pack 171 202
        $null = Save-Capture "$t-accent-chosen"
        if ((Get-Content -LiteralPath $look -Raw) -ceq $byKeys) {
            throw 'A click on the colour wheel did not save the accent of Pack'
        }
        Send-Key 0x1B
        $null = Save-Capture "$t-accent-applied"
        $results += [pscustomobject]@{
            Theme=$t; Dpi=$view.Dpi; Width=$view.Width; Height=$view.Height
            Filtered=$true; FolderAndBack=$true; InvalidOpenTest=(-not $SkipBrokenArchiveDialog)
            VerifiedFiles=$fixtureFiles.Count; NoClobber=$true; CreatedThroughWindow=$true
        }
        Stop-Pack
    }
    [pscustomobject]@{ BinarySha256=(Get-FileHash -LiteralPath $exe).Hash; Runs=$results } |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $out 'redesign-smoke.json') -Encoding UTF8
} finally {
    Stop-Pack
    Remove-Item -LiteralPath $work -Recurse -Force
}
