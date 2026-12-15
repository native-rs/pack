param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$Output,
    [switch]$Folder,
    [switch]$NativeRequest,
    [string]$BridgeClient
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class NativePreview {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out Rect r, int size);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
}
'@
[void][NativePreview]::SetProcessDPIAware()
$work = Join-Path $env:RUNNER_TEMP ("native-ui-" + [guid]::NewGuid())
$source = Join-Path $work 'Вложения'
New-Item -ItemType Directory -Force $source, $Output | Out-Null
New-Item -ItemType Directory (Join-Path $source 'Исходники') | Out-Null
Set-Content (Join-Path $source 'Смета.csv') "Название,Количество"
Set-Content (Join-Path $source 'Описание проекта.txt') "Демонстрационные данные"
Set-Content (Join-Path $source 'Задачи на неделю.md') ('Текст ' * 600)
$target = $source
if (!$Folder) {
    $target = Join-Path $work 'Проект.zip'
    if ($NativeRequest -or $BridgeClient) {
        $long = ('Бюджет на следующий квартал ' * 4) + '2027.xlsx'
        Set-Content -LiteralPath (Join-Path $source $long) 'test'
        for ($i = 0; $i -lt 100; $i++) {
            Set-Content -LiteralPath (Join-Path $source ("Файл {0:D3}.txt" -f $i)) $i
        }
    }
    Compress-Archive -Path (Join-Path $source '*') -DestinationPath $target
}
function Send-PackKey([byte]$Key) {
    if ([NativePreview]::GetForegroundWindow() -ne $handle) { throw 'Pack lost focus' }
    [NativePreview]::keybd_event($Key, 0, 0, [UIntPtr]::Zero)
    try { Start-Sleep -Milliseconds 70 } finally {
        [NativePreview]::keybd_event($Key, 0, 2, [UIntPtr]::Zero)
    }
    Start-Sleep -Milliseconds 350
}
$timer = [Diagnostics.Stopwatch]::StartNew()
if ($BridgeClient) {
    Write-Host "Sending ZIP through native-contracts"
    $client = New-Object Diagnostics.Process
    $client.StartInfo.FileName = $BridgeClient
    $client.StartInfo.Arguments = ('"{0}" "{1}"' -f $Executable, $target)
    $client.StartInfo.UseShellExecute = $false
    $client.StartInfo.RedirectStandardOutput = $true
    if (!$client.Start()) { throw 'Bridge client did not start' }
    try {
        $line = $client.StandardOutput.ReadLineAsync()
        if (!$client.WaitForExit(12000)) { $client.Kill(); throw 'Bridge client timeout' }
        if ($client.ExitCode -ne 0 -or !$line.Wait(1500)) { throw "Bridge client exit: $($client.ExitCode)" }
        $appId = [int]$line.Result
        Write-Host "Confirmed ZIP request in Pack PID $appId"
        $process = Get-Process -Id $appId
    } finally { $client.Dispose() }
} elseif ($NativeRequest) {
    $payload = @{
        protocol = @{ major = 1; minor = 0 }
        action_version = 1
        sender = 'native.test'
        request_id = [guid]::NewGuid().ToString()
        action = 'pack.archive.open'
        arguments = @{ archive = $target }
    } | ConvertTo-Json -Compress -Depth 4
    $bytes = [Text.Encoding]::UTF8.GetBytes($payload)
    $process = New-Object Diagnostics.Process
    $process.StartInfo.FileName = $Executable
    $process.StartInfo.Arguments = '--native-request'
    $process.StartInfo.UseShellExecute = $false
    $process.StartInfo.RedirectStandardInput = $true
    $process.StartInfo.RedirectStandardOutput = $true
    $process.StartInfo.StandardInputEncoding = New-Object System.Text.UTF8Encoding($false)
    if (!$process.Start()) { throw 'Pack did not start' }
    $stream = $process.StandardInput.BaseStream
    $stream.Write([BitConverter]::GetBytes([int]$bytes.Length), 0, 4)
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Close()
    if (($process.StandardOutput.ReadLine() | ConvertFrom-Json).status -ne 'accepted') { throw 'Pack rejected the request' }
} else {
    $process = Start-Process -FilePath $Executable -ArgumentList ('"' + $target + '"') -PassThru
}
try {
    do {
        $process.Refresh()
        if ($process.HasExited) { throw "Early exit: $($process.ExitCode)" }
        $handle = $process.MainWindowHandle
        if ($handle -ne [IntPtr]::Zero -and $process.Responding) { break }
        if ($timer.Elapsed.TotalSeconds -gt 30) { throw 'No responsive window in 30 seconds' }
        Start-Sleep -Milliseconds 50
    } while ($true)
    $startup = $timer.ElapsedMilliseconds
    [void][NativePreview]::SetForegroundWindow($handle)
    Start-Sleep -Seconds 3
    $process.Refresh()
    if ($process.HasExited -or !$process.Responding) { throw 'Window closed or stopped responding' }
    $rect = New-Object NativePreview+Rect
    # DWM excludes the invisible resize margins where the desktop shows through.
    if ([NativePreview]::DwmGetWindowAttribute($handle, 9, [ref]$rect, 16) -ne 0) {
        if (![NativePreview]::GetWindowRect($handle, [ref]$rect)) { throw 'Cannot get window bounds' }
    }
    $width = $rect.Right - $rect.Left
    $height = $rect.Bottom - $rect.Top
    if ($width -lt 320 -or $height -lt 200) { throw 'Unexpected window dimensions' }
    $bitmap = New-Object System.Drawing.Bitmap($width, $height)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
        $bitmap.Save((Join-Path $Output 'window.png'), [Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $graphics.Dispose()
        $bitmap.Dispose()
    }
    [pscustomobject]@{
        ResponsiveWindowMs = $startup
        WorkingSetBytesAfter3s = $process.WorkingSet64
        Width = $width
        Height = $height
        BinarySha256 = (Get-FileHash -LiteralPath $Executable).Hash
    } | ConvertTo-Json | Set-Content (Join-Path $Output 'sample.json')
    if (!$Folder) {
        $destination = Join-Path $work 'Проект'
        if (Test-Path -LiteralPath $destination) { throw 'Opening must not extract files' }
        if ($NativeRequest -or $BridgeClient) {
            New-Item -ItemType Directory -Path $destination | Out-Null
            $existing = Join-Path $destination 'Смета.csv'
            Set-Content -LiteralPath $existing 'Keep this file'
            $before = (Get-FileHash -LiteralPath $existing).Hash
            $destination = Join-Path $work 'Проект (2)'
        }
        # Pack retains a keyboard action for the main extraction command.
        [NativePreview]::keybd_event(17, 0, 0, [UIntPtr]::Zero)
        try { Send-PackKey 69 } finally {
            [NativePreview]::keybd_event(17, 0, 2, [UIntPtr]::Zero)
        }
        $files = @(Get-ChildItem -LiteralPath $source -File)
        for ($i = 0; $i -lt 100; $i++) {
            if (@(Get-ChildItem $destination -File -ErrorAction SilentlyContinue).Count -eq $files.Count) { break }
            Start-Sleep -Milliseconds 100
        }
        foreach ($file in $files) {
            $copy = Join-Path $destination $file.Name
            if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne (Get-FileHash -LiteralPath $copy).Hash) {
                throw 'Extracted file mismatch'
            }
        }
        if (($NativeRequest -or $BridgeClient) -and (Get-FileHash -LiteralPath $existing).Hash -ne $before) {
            throw 'The original destination changed'
        }
        Write-Host "Extracted and verified $($files.Count) files via Tab, Tab, Tab, Enter."
    }
} finally {
    if (!$process.HasExited) {
        [void]$process.CloseMainWindow()
        if (!$process.WaitForExit(5000)) { $process.Kill() }
    }
    $process.Dispose()
    Remove-Item -LiteralPath $work -Recurse -Force
}
