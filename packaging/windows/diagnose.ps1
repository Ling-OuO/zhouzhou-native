[CmdletBinding()]
param(
    [string]$DataDir = "",

    [string]$Executable = "",

    [ValidateRange(1, 65535)]
    [int]$Port = 8787,

    [string]$OutputDirectory = "",

    [switch]$IncludeRawLogs
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

function Get-Sha256 {
    param([Parameter(Mandatory = $true)][string]$LiteralPath)
    return (Get-FileHash -LiteralPath $LiteralPath -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-FileInventory {
    param(
        [Parameter(Mandatory = $true)][string]$Root,
        [Parameter(Mandatory = $true)][string[]]$Names
    )
    foreach ($name in $Names) {
        $path = Join-Path $Root $name
        if (Test-Path -LiteralPath $path -PathType Leaf) {
            $item = Get-Item -LiteralPath $path
            [pscustomobject]@{
                name = $name
                bytes = $item.Length
                modifiedUtc = $item.LastWriteTimeUtc.ToString("o")
                sha256 = Get-Sha256 -LiteralPath $path
            }
        }
        else {
            [pscustomobject]@{
                name = $name
                present = $false
            }
        }
    }
}

if ([string]::IsNullOrWhiteSpace($DataDir)) {
    if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        $DataDir = Join-Path $env:LOCALAPPDATA "ZhouzhouRadio"
    }
    else {
        $DataDir = Join-Path (Get-Location) "data"
    }
}
$DataDir = [System.IO.Path]::GetFullPath($DataDir)

$timestamp = [DateTime]::UtcNow.ToString("yyyyMMdd-HHmmssfff")
if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $OutputDirectory = Join-Path ([System.IO.Path]::GetTempPath()) "zhouzhou-diagnostics-$timestamp"
}
$reportDir = [System.IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $reportDir) {
    throw "Diagnostic staging directory already exists: $reportDir"
}
New-Item -ItemType Directory -Path $reportDir | Out-Null

$systemLines = New-Object System.Collections.Generic.List[string]
$systemLines.Add("generatedUtc=$([DateTime]::UtcNow.ToString("o"))")
$systemLines.Add("psVersion=$($PSVersionTable.PSVersion)")
$systemLines.Add("dataDirPresent=$(Test-Path -LiteralPath $DataDir -PathType Container)")
try {
    $os = Get-CimInstance -ClassName Win32_OperatingSystem
    $systemLines.Add("os=$($os.Caption)")
    $systemLines.Add("osVersion=$($os.Version)")
    $systemLines.Add("osBuild=$($os.BuildNumber)")
    $systemLines.Add("architecture=$($os.OSArchitecture)")
    $systemLines.Add("totalMemoryBytes=$($os.TotalVisibleMemorySize * 1024)")
    $systemLines.Add("freeMemoryBytes=$($os.FreePhysicalMemory * 1024)")
}
catch {
    $systemLines.Add("systemQueryError=$($_.Exception.GetType().Name)")
}
try {
    $cpuNames = @(Get-CimInstance -ClassName Win32_Processor | Select-Object -ExpandProperty Name)
    $systemLines.Add("cpu=$($cpuNames -join '; ')")
}
catch {
    $systemLines.Add("cpuQueryError=$($_.Exception.GetType().Name)")
}
$radioProcesses = @(Get-Process -Name "zhouzhou-radio" -ErrorAction SilentlyContinue)
$systemLines.Add("zhouzhouRadioProcessCount=$($radioProcesses.Count)")
foreach ($process in $radioProcesses) {
    $systemLines.Add("processPid=$($process.Id);workingSetBytes=$($process.WorkingSet64);privateBytes=$($process.PrivateMemorySize64)")
}
$systemLines.Add("obsProcessRunning=$(@(Get-Process -Name 'obs64' -ErrorAction SilentlyContinue).Count -gt 0)")

if (-not [string]::IsNullOrWhiteSpace($Executable) -and (Test-Path -LiteralPath $Executable -PathType Leaf)) {
    $exeItem = Get-Item -LiteralPath $Executable
    $systemLines.Add("executableFile=$($exeItem.Name)")
    $systemLines.Add("executableVersion=$($exeItem.VersionInfo.FileVersion)")
    $systemLines.Add("executableSha256=$(Get-Sha256 -LiteralPath $exeItem.FullName)")
}
else {
    $systemLines.Add("executableHash=not-requested")
}
Set-Content -LiteralPath (Join-Path $reportDir "system-info.txt") -Value $systemLines -Encoding UTF8

$fileNames = @(
    "events.db",
    "settings.json",
    "settings.default.json",
    "library.json",
    "sessions\.last-dismissed",
    ".migration-v1.json",
    ".running",
    "app.log",
    "hotkey-errors.log",
    "crash-recovery.log"
)
$inventory = @(Get-FileInventory -Root $DataDir -Names $fileNames)
$inventory | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $reportDir "data-inventory.json") -Encoding UTF8

$settingsSummary = [ordered]@{
    dataDirPresent = Test-Path -LiteralPath $DataDir -PathType Container
    settingsPresent = Test-Path -LiteralPath (Join-Path $DataDir "settings.json") -PathType Leaf
}
$settingsPath = Join-Path $DataDir "settings.json"
if (Test-Path -LiteralPath $settingsPath -PathType Leaf) {
    try {
        $settings = Get-Content -LiteralPath $settingsPath -Raw -Encoding UTF8 | ConvertFrom-Json
        $settingsSummary["anchorRoomConfigured"] = $null -ne $settings.anchor -and -not [string]::IsNullOrWhiteSpace([string]$settings.anchor.roomId)
        $settingsSummary["dyhubSecretConfigured"] = -not [string]::IsNullOrWhiteSpace([string]$settings.dyhubSecret)
        $settingsSummary["autoApproveEnabled"] = [bool]$settings.autoApproveEnabled
        $settingsSummary["autoApproveLevel"] = [int]$settings.autoApproveLevel
        $settingsSummary["queueMax"] = [int]$settings.queueMax
        $settingsSummary["perUserQueueMax"] = [int]$settings.perUserQueueMax
        $settingsSummary["duplicatePolicy"] = [string]$settings.duplicatePolicy
        $settingsSummary["autoStartOnLive"] = [bool]$settings.autoStartOnLive
        $settingsSummary["undoLevels"] = [int]$settings.undoLevels
    }
    catch {
        $settingsSummary["parseError"] = $_.Exception.GetType().Name
    }
}
$settingsSummary | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $reportDir "settings-summary.json") -Encoding UTF8

$counts = [ordered]@{
    uploadedFrameFiles = 0
    sessionJsonlFiles = 0
    archivedSessionJsonlFiles = 0
    backupManifestFiles = 0
}
try {
    $framesDir = Join-Path $DataDir "frames"
    if (Test-Path -LiteralPath $framesDir -PathType Container) {
        $counts.uploadedFrameFiles = @(Get-ChildItem -LiteralPath $framesDir -File -ErrorAction SilentlyContinue).Count
    }
    $sessionsDir = Join-Path $DataDir "sessions"
    if (Test-Path -LiteralPath $sessionsDir -PathType Container) {
        $counts.sessionJsonlFiles = @(Get-ChildItem -LiteralPath $sessionsDir -File -Filter "*.jsonl" -ErrorAction SilentlyContinue).Count
    }
    $archiveDir = Join-Path $sessionsDir "archive"
    if (Test-Path -LiteralPath $archiveDir -PathType Container) {
        $counts.archivedSessionJsonlFiles = @(Get-ChildItem -LiteralPath $archiveDir -File -Filter "*.jsonl" -ErrorAction SilentlyContinue).Count
    }
    $backupsDir = Join-Path $DataDir "backups"
    if (Test-Path -LiteralPath $backupsDir -PathType Container) {
        $counts.backupManifestFiles = @(Get-ChildItem -LiteralPath $backupsDir -Recurse -File -Filter "manifest.json" -ErrorAction SilentlyContinue).Count
    }
}
catch {
    $counts["countError"] = $_.Exception.GetType().Name
}
$counts | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $reportDir "data-counts.json") -Encoding UTF8

$healthSummary = [ordered]@{ attempted = $true }
try {
    $health = Invoke-RestMethod -Method Get -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 2
    $healthSummary["ok"] = [bool]$health.ok
    $healthSummary["clients"] = $health.clients
    $healthSummary["ahk"] = $health.ahk
    $healthSummary["obsProcessRunning"] = [bool]$health.obs.processRunning
    $healthSummary["obsReachable"] = [bool]$health.obs.reachable
    $healthSummary["dyhubReachable"] = [bool]$health.dyhub.reachable
    $healthSummary["dyhubStatus"] = [string]$health.dyhub.status
    if ($null -ne $health.danmaku) {
        $healthSummary["danmaku"] = [ordered]@{
            accepted = $health.danmaku.accepted
            auto = $health.danmaku.auto
            pending = $health.danmaku.pending
            ignored = $health.danmaku.ignored
            duplicate = $health.danmaku.duplicate
        }
    }
}
catch {
    $healthSummary["attempted"] = $true
    $healthSummary["reachable"] = $false
    $healthSummary["errorType"] = $_.Exception.GetType().Name
}
$healthSummary | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $reportDir "health-summary.json") -Encoding UTF8

$obsSummary = [ordered]@{ configPresent = $false }
if (-not [string]::IsNullOrWhiteSpace($env:APPDATA)) {
    $obsConfigPath = Join-Path $env:APPDATA "obs-studio\plugin_config\obs-websocket\config.json"
    if (Test-Path -LiteralPath $obsConfigPath -PathType Leaf) {
        $obsSummary["configPresent"] = $true
        try {
            $obsConfig = Get-Content -LiteralPath $obsConfigPath -Raw -Encoding UTF8 | ConvertFrom-Json
            $obsSummary["serverEnabled"] = [bool]$obsConfig.server_enabled
            $obsSummary["serverPort"] = [int]$obsConfig.server_port
            $obsSummary["authenticationConfigured"] = -not [string]::IsNullOrEmpty([string]$obsConfig.server_password)
        }
        catch {
            $obsSummary["parseError"] = $_.Exception.GetType().Name
        }
    }
}
$obsSummary | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $reportDir "obs-summary.json") -Encoding UTF8

if ($IncludeRawLogs) {
    $warning = "Raw logs were explicitly included. Inspect them before sharing; they may contain room or viewer information."
    Set-Content -LiteralPath (Join-Path $reportDir "RAW_LOG_WARNING.txt") -Value $warning -Encoding UTF8
    foreach ($logName in @("app.log", "hotkey-errors.log", "crash-recovery.log")) {
        $logPath = Join-Path $DataDir $logName
        if (Test-Path -LiteralPath $logPath -PathType Leaf) {
            Copy-Item -LiteralPath $logPath -Destination (Join-Path $reportDir $logName)
        }
    }
}

$zipPath = "$reportDir.zip"
Compress-Archive -Path (Join-Path $reportDir "*") -DestinationPath $zipPath
Write-Host "Redacted diagnostic package: $zipPath"
if ($IncludeRawLogs) {
    Write-Warning "Raw logs were included. Review them before sharing."
}
