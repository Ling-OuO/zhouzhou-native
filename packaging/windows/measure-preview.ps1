# Run from the repository root in PowerShell 7 after building the release binary.
param(
    [string]$Exe = 'target/release/zhouzhou-radio.exe',
    [ValidateRange(1024, 65535)][int]$Port = 18891,
    [ValidateRange(3, 120)][int]$Seconds = 5
)
$ErrorActionPreference = 'Stop'
if (-not ('PreviewBenchWindow' -as [type])) {
    Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class PreviewBenchWindow {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(IntPtr cls, string title);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hwnd, int cmd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
}
"@
}

function Measure-PreviewCpu([string]$State, [int]$Command) {
    [void][PreviewBenchWindow]::ShowWindowAsync($handle, $Command)
    Start-Sleep -Milliseconds 1000
    $process.Refresh()
    $previous = $process.TotalProcessorTime
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $Seconds
    $process.Refresh()
    $cpu = ($process.TotalProcessorTime - $previous).TotalSeconds * 100 / $clock.Elapsed.TotalSeconds
    if ($process.HasExited -or [PreviewBenchWindow]::IsIconic($handle) -ne ($Command -eq 6)) {
        throw "Unexpected window state during $State"
    }
    [pscustomobject]@{
        State = $State
        SingleCorePercent = [Math]::Round($cpu, 2)
        WorkingSetMiB = [Math]::Round($process.WorkingSet64 / 1MB, 1)
    }
}

$base = "http://127.0.0.1:$Port"
$data = 'target/preview-perf-' + [Guid]::NewGuid().ToString('N')
$argsList = @('--editor-preview', '--data-dir', $data, '--port', $Port)
$process = Start-Process -FilePath $Exe -ArgumentList $argsList -WindowStyle Hidden -PassThru
$owned = $false
try {
    for ($i = 0; $i -lt 80; $i++) {
        Start-Sleep -Milliseconds 200
        $process.Refresh()
        if ($process.HasExited) { throw 'Preview exited. Check the port and close other editor previews.' }
        # MainWindowHandle can point to an untitled helper created during startup.
        $handle = [PreviewBenchWindow]::FindWindow([IntPtr]::Zero, '舟粥电台 · 原生控制台 · 叠层预览')
        [uint32]$windowOwner = 0
        [void][PreviewBenchWindow]::GetWindowThreadProcessId($handle, [ref]$windowOwner)
        if ($windowOwner -eq $process.Id) { break }
    }
    $ownerId = (Get-NetTCPConnection -LocalAddress 127.0.0.1 -LocalPort $Port -State Listen).OwningProcess
    if ($ownerId -ne $process.Id) { throw 'Preview does not own this port' }
    $owned = $true
    if ($windowOwner -ne $process.Id) { throw 'Preview window unavailable' }
    $body = '{"layout":{"panel":{"form":"walkman"},"ambient":{"on":true,"density":40},"renderFps":60}}'
    $settings = Invoke-RestMethod "$base/settings" -Method Post -ContentType application/json -Body $body
    if ($settings.layout.renderFps -ne 60 -or !$settings.layout.ambient.on) { throw 'Animation unavailable' }
    Measure-PreviewCpu visible 9
    Measure-PreviewCpu minimized 6
    $a = (Invoke-WebRequest "$base/render/walkman.svg").Content
    Start-Sleep -Milliseconds 400
    $b = (Invoke-WebRequest "$base/render/walkman.svg").Content
    if (!$a -or !$b -or [string]$a -eq [string]$b) { throw 'OBS frames did not advance' }
    Measure-PreviewCpu restored 9
} finally {
    if ($owned -and !$process.HasExited) {
        Invoke-RestMethod "$base/shutdown" -Method Post | Out-Null
        if (!$process.WaitForExit(5000)) { throw 'Preview shutdown timed out' }
    }
}
