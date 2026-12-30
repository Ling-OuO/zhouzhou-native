[CmdletBinding()]
param(
    [string]$DataDir = "",

    [string]$Executable = "",

    [ValidateRange(1, 65535)]
    [int]$Port = 8787,

    [string]$OutputDirectory = "",

    [switch]$IncludeRawLogs,

    [switch]$Fix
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

function Get-Field {
    param(
        $Object,
        [Parameter(Mandatory = $true)][string]$Path
    )
    $current = $Object
    foreach ($part in $Path.Split(".")) {
        if ($null -eq $current) {
            return $null
        }
        $property = $current.PSObject.Properties[$part]
        if ($null -eq $property) {
            return $null
        }
        $current = $property.Value
    }
    return $current
}

function Add-Check {
    param(
        [Parameter(Mandatory = $true)]$Checks,
        [Parameter(Mandatory = $true)][string]$Id,
        [Parameter(Mandatory = $true)][ValidateSet("ok", "warn", "error")][string]$Status,
        [Parameter(Mandatory = $true)][string]$Title,
        [string]$Detail = "",
        [string]$Fix = ""
    )
    $fixValue = if ([string]::IsNullOrWhiteSpace($Fix)) { $null } else { $Fix }
    $Checks.Add([pscustomobject][ordered]@{
        id = $Id
        status = $Status
        title = $Title
        detail = $Detail
        fix = $fixValue
    })
}

function Get-ServerChecks {
    param($Diagnostics)
    $checks = New-Object System.Collections.Generic.List[object]
    $rawChecks = Get-Field -Object $Diagnostics -Path "checks"
    if ($null -eq $rawChecks) {
        return @()
    }
    foreach ($raw in @($rawChecks)) {
        $id = [string](Get-Field -Object $raw -Path "id")
        $status = ([string](Get-Field -Object $raw -Path "status")).ToLowerInvariant()
        if ([string]::IsNullOrWhiteSpace($id) -or $status -notin @("ok", "warn", "error")) {
            continue
        }
        Add-Check -Checks $checks -Id $id -Status $status `
            -Title ([string](Get-Field -Object $raw -Path "title")) `
            -Detail ([string](Get-Field -Object $raw -Path "detail")) `
            -Fix ([string](Get-Field -Object $raw -Path "fix"))
    }
    return $checks.ToArray()
}

function Get-HealthFallbackChecks {
    param(
        $Health,
        [bool]$Reachable,
        [int]$Port,
        [bool]$RoomConfigured
    )
    $checks = New-Object System.Collections.Generic.List[object]
    if (-not $Reachable) {
        Add-Check -Checks $checks -Id "service.http" -Status "error" -Title "本地服务" `
            -Detail "无法连接 http://127.0.0.1:$Port 的本机服务。" `
            -Fix "确认舟粥电台已启动且 -Port 正确；启动后重新运行本脚本。"
        Add-Check -Checks $checks -Id "playback.confirmation" -Status "warn" -Title "真实播放确认" `
            -Detail "服务不可达，无法读取连接、队列或播放证据；真实播放已确认=false。" `
            -Fix "先恢复本地服务；不要将连接或入队当作已播放。"
        return $checks.ToArray()
    }

    Add-Check -Checks $checks -Id "service.http" -Status "ok" -Title "本地服务" `
        -Detail "本机 /health 可用；服务未提供 /diagnostics，已使用兼容摘要。"

    $sdkState = [string](Get-Field -Object $Health -Path "danmakuSdk.state")
    $sdkConnected = [bool](Get-Field -Object $Health -Path "danmakuSdk.connected")
    if ($sdkConnected -or $sdkState -eq "live") {
        Add-Check -Checks $checks -Id "connector.danmaku-sdk" -Status "ok" -Title "抖音原生 SDK" `
            -Detail "原生 SDK 已连接；这是采集连接，不代表真实播放已确认。"
    }
    elseif ($sdkState -eq "error") {
        Add-Check -Checks $checks -Id "connector.danmaku-sdk" -Status "error" -Title "抖音原生 SDK" `
            -Detail "原生 SDK 报告错误。" `
            -Fix "检查房间号、网络与代理设置；修正后重查，必要时重启应用。"
    }
    elseif (-not $RoomConfigured) {
        Add-Check -Checks $checks -Id "connector.danmaku-sdk" -Status "warn" -Title "抖音原生 SDK" `
            -Detail "未配置抖音房间号，原生 SDK 尚未开始监听。" `
            -Fix "在控制台直播设置中填写并保存网页房间号或直播间链接。"
    }
    else {
        Add-Check -Checks $checks -Id "connector.danmaku-sdk" -Status "warn" -Title "抖音原生 SDK" `
            -Detail "原生 SDK 尚未连接或正在重试。" `
            -Fix "确认房间号、网络与代理可用；SDK 会自动重试，稍后重查。"
    }

    $dyhubReachable = [bool](Get-Field -Object $Health -Path "dyhub.reachable")
    $dyhubStatus = [string](Get-Field -Object $Health -Path "dyhub.status")
    if ($dyhubReachable -and $dyhubStatus -eq "live") {
        Add-Check -Checks $checks -Id "connector.dyhub" -Status "ok" -Title "DyHub" `
            -Detail "DyHub 房间已连接并处于直播状态；这是采集连接，不代表真实播放已确认。"
    }
    else {
        Add-Check -Checks $checks -Id "connector.dyhub" -Status "warn" -Title "DyHub" `
            -Detail "DyHub 未运行、未配置或当前房间未连接（可选组件）。" `
            -Fix "如使用 DyHub，请启动并确认本地 API 与房间状态；不使用时忽略此项。"
    }

    $obsReachable = [bool](Get-Field -Object $Health -Path "obs.reachable")
    $obsOverlay = [bool](Get-Field -Object $Health -Path "obs.overlay")
    $obsProcessRunning = [bool](Get-Field -Object $Health -Path "obs.processRunning")
    if ($obsReachable -and $obsOverlay) {
        Add-Check -Checks $checks -Id "connector.obs" -Status "ok" -Title "OBS" `
            -Detail "OBS 已连接且叠层源存在。"
    }
    elseif ($obsReachable) {
        Add-Check -Checks $checks -Id "connector.obs" -Status "warn" -Title "OBS" `
            -Detail "OBS 已连接，但当前场景未找到“舟粥电台叠层”浏览器源。" `
            -Fix "在 OBS 当前场景添加浏览器源“舟粥电台叠层”，URL 指向本机 /overlay，或调用 POST /obs/sync-bounds。"
    }
    else {
        $processDetail = if ($obsProcessRunning) { "检测到 obs64 进程" } else { "未检测到 obs64 进程" }
        Add-Check -Checks $checks -Id "connector.obs" -Status "warn" -Title "OBS" `
            -Detail "无法连接 OBS WebSocket（$processDetail）。" `
            -Fix "启动 OBS 并在 工具 → WebSocket 服务器设置 中启用服务器，确认端口与密码后重查。"
    }

    Add-Check -Checks $checks -Id "connector.userscript" -Status "ok" -Title "油猴脚本入口" `
        -Detail "POST /ingest/danmaku 兼容入口可用；脚本需发送 source=userscript 与 badge 字段。"
    Add-Check -Checks $checks -Id "playback.confirmation" -Status "warn" -Title "真实播放确认" `
        -Detail "服务仅提供连接与队列状态；真实播放已确认=false。" `
        -Fix "请在 OBS/直播伴侣人工确认画面与声音，不要将“已连接”“已入队”或“开始计时”当作已播放。"
    return $checks.ToArray()
}

function Get-WorstStatus {
    param([object[]]$Checks)
    $worst = "ok"
    foreach ($check in @($Checks)) {
        $status = [string](Get-Field -Object $check -Path "status")
        if ($status -eq "error") {
            return "error"
        }
        if ($status -eq "warn") {
            $worst = "warn"
        }
    }
    return $worst
}

function Get-CheckSummary {
    param([object[]]$Checks)
    $okCount = 0
    $warnCount = 0
    $errorCount = 0
    foreach ($check in @($Checks)) {
        switch ([string](Get-Field -Object $check -Path "status")) {
            "ok" { $okCount += 1 }
            "warn" { $warnCount += 1 }
            "error" { $errorCount += 1 }
        }
    }
    return [ordered]@{
        status = Get-WorstStatus -Checks $Checks
        ok = $okCount
        warn = $warnCount
        error = $errorCount
    }
}

function Write-DiagnosticChecks {
    param(
        [object[]]$Checks,
        [string]$Heading = "Diagnostic checks:"
    )
    Write-Host ""
    Write-Host $Heading
    foreach ($check in @($Checks)) {
        $status = ([string](Get-Field -Object $check -Path "status")).ToUpperInvariant()
        $title = [string](Get-Field -Object $check -Path "title")
        $detail = [string](Get-Field -Object $check -Path "detail")
        Write-Host ("[{0}] {1}: {2}" -f $status, $title, $detail)
        $fix = [string](Get-Field -Object $check -Path "fix")
        if (-not [string]::IsNullOrWhiteSpace($fix)) {
            Write-Host ("       Fix: {0}" -f $fix)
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
$health = $null
try {
    $health = Invoke-RestMethod -Method Get -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 2
    $healthSummary["reachable"] = $true
    $healthSummary["ok"] = [bool]$health.ok
    $healthSummary["version"] = Get-Field -Object $health -Path "version"
    $healthSummary["platform"] = Get-Field -Object $health -Path "platform"
    $healthSummary["clients"] = $health.clients
    $healthSummary["ahk"] = $health.ahk
    $healthSummary["obsProcessRunning"] = [bool](Get-Field -Object $health -Path "obs.processRunning")
    $healthSummary["obsReachable"] = [bool](Get-Field -Object $health -Path "obs.reachable")
    $healthSummary["dyhubReachable"] = [bool](Get-Field -Object $health -Path "dyhub.reachable")
    $healthSummary["dyhubStatus"] = [string](Get-Field -Object $health -Path "dyhub.status")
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

$diagnosticsResponse = $null
$diagnosticsSource = "unavailable"
$serviceReachable = $null -ne $health
try {
    $diagnosticsResponse = Invoke-RestMethod -Method Get -Uri "http://127.0.0.1:$Port/diagnostics" -TimeoutSec 3
    $diagnosticsSource = "diagnostics"
    $serviceReachable = $true
}
catch {
    if ($null -ne $health) {
        $diagnosticsSource = "health-fallback"
    }
}

$roomConfigured = $settingsSummary.Contains("anchorRoomConfigured") -and [bool]$settingsSummary["anchorRoomConfigured"]
$dyhubSecretConfigured = $settingsSummary.Contains("dyhubSecretConfigured") -and [bool]$settingsSummary["dyhubSecretConfigured"]
$autoStartOnLive = $settingsSummary.Contains("autoStartOnLive") -and [bool]$settingsSummary["autoStartOnLive"]
$localChecks = New-Object System.Collections.Generic.List[object]

if (Test-Path -LiteralPath $DataDir -PathType Container) {
    Add-Check -Checks $localChecks -Id "local.data-directory" -Status "ok" -Title "数据目录" -Detail "数据目录存在。"
}
else {
    Add-Check -Checks $localChecks -Id "local.data-directory" -Status "warn" -Title "数据目录" -Detail "数据目录不存在。" -Fix "启动一次应用以创建数据目录，或确认 -DataDir 指向正确目录。"
}

$settingsPath = Join-Path $DataDir "settings.json"
if (-not (Test-Path -LiteralPath $settingsPath -PathType Leaf)) {
    Add-Check -Checks $localChecks -Id "local.settings" -Status "warn" -Title "设置文件" -Detail "尚未生成 settings.json。" -Fix "启动应用完成初始化；若应用已运行，请检查 -DataDir。"
}
elseif ($settingsSummary.Contains("parseError")) {
    Add-Check -Checks $localChecks -Id "local.settings" -Status "error" -Title "设置文件" -Detail "settings.json 无法解析为 JSON。" -Fix "先关闭应用并备份 settings.json，再修复 JSON 格式；脚本不会自动改写设置。"
}
else {
    Add-Check -Checks $localChecks -Id "local.settings" -Status "ok" -Title "设置文件" -Detail ("settings.json 可解析；房间已配置={0}，dyhubSecret 已配置={1}（不导出值）。" -f $roomConfigured, $dyhubSecretConfigured)
}

if (-not [string]::IsNullOrWhiteSpace($Executable)) {
    if (Test-Path -LiteralPath $Executable -PathType Leaf) {
        Add-Check -Checks $localChecks -Id "local.executable" -Status "ok" -Title "程序文件" -Detail "指定的可执行文件存在。"
    }
    else {
        Add-Check -Checks $localChecks -Id "local.executable" -Status "error" -Title "程序文件" -Detail "指定的可执行文件不存在。" -Fix "确认 -Executable 路径正确，或省略该参数。"
    }
}

if (-not $obsSummary["configPresent"]) {
    Add-Check -Checks $localChecks -Id "local.obs-websocket-config" -Status "warn" -Title "OBS WebSocket 配置" -Detail "未找到 OBS WebSocket 配置文件（OBS 为可选组件）。" -Fix "启动 OBS 并在 工具 → WebSocket 服务器设置 中启用服务器；不安装 OBS 可忽略。"
}
elseif ($obsSummary.Contains("parseError")) {
    Add-Check -Checks $localChecks -Id "local.obs-websocket-config" -Status "error" -Title "OBS WebSocket 配置" -Detail "OBS WebSocket 配置文件无法解析。" -Fix "检查 %APPDATA%\obs-studio\plugin_config\obs-websocket\config.json；修复后重启 OBS 与应用。"
}
elseif ([bool]$obsSummary["serverEnabled"]) {
    Add-Check -Checks $localChecks -Id "local.obs-websocket-config" -Status "ok" -Title "OBS WebSocket 配置" -Detail ("OBS WebSocket 已启用（端口 {0}，密码已配置={1}；不导出密码）。" -f $obsSummary["serverPort"], [bool]$obsSummary["authenticationConfigured"])
}
else {
    Add-Check -Checks $localChecks -Id "local.obs-websocket-config" -Status "warn" -Title "OBS WebSocket 配置" -Detail "OBS WebSocket 配置文件存在但服务器未启用。" -Fix "在 OBS 工具 → WebSocket 服务器设置 中启用服务器，确认端口与密码后重查。"
}

if ($diagnosticsSource -eq "diagnostics" -and $null -ne $diagnosticsResponse) {
    $serverChecks = @(Get-ServerChecks -Diagnostics $diagnosticsResponse)
    $diagnosticsData = $diagnosticsResponse
}
else {
    $serverChecks = @(Get-HealthFallbackChecks -Health $health -Reachable $serviceReachable -Port $Port -RoomConfigured $roomConfigured)
    $diagnosticsData = [pscustomobject][ordered]@{
        schemaVersion = 0
        generatedAt = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
        service = [pscustomobject][ordered]@{
            name = "zhouzhou-radio"
            version = Get-Field -Object $health -Path "version"
            platform = Get-Field -Object $health -Path "platform"
        }
        configuration = [pscustomobject][ordered]@{
            roomConfigured = $roomConfigured
            dyhubSecretConfigured = $dyhubSecretConfigured
            autoStartOnLive = $autoStartOnLive
        }
        danmakuSdk = [pscustomobject][ordered]@{
            state = [string](Get-Field -Object $health -Path "danmakuSdk.state")
            connected = [bool](Get-Field -Object $health -Path "danmakuSdk.connected")
            received = [int64](Get-Field -Object $health -Path "danmakuSdk.received")
            roomConfigured = $roomConfigured
        }
        dyhub = [pscustomobject][ordered]@{
            configured = $roomConfigured
            reachable = [bool](Get-Field -Object $health -Path "dyhub.reachable")
            status = [string](Get-Field -Object $health -Path "dyhub.status")
            msgs = [int64](Get-Field -Object $health -Path "dyhub.msgs")
        }
        obs = [pscustomobject][ordered]@{
            reachable = [bool](Get-Field -Object $health -Path "obs.reachable")
            processRunning = [bool](Get-Field -Object $health -Path "obs.processRunning")
            scene = Get-Field -Object $health -Path "obs.scene"
            overlay = [bool](Get-Field -Object $health -Path "obs.overlay")
            overlaySize = Get-Field -Object $health -Path "obs.overlaySize"
            vcam = [bool](Get-Field -Object $health -Path "obs.vcam")
            error = Get-Field -Object $health -Path "obs.error"
        }
        queue = [pscustomobject][ordered]@{
            queued = 0
            pending = 0
            suspended = 0
            current = $false
            status = "unknown"
        }
        playback = [pscustomobject][ordered]@{
            confirmed = $false
            confirmation = "unavailable"
            source = "none"
        }
        connectors = $null
        ingress = $null
    }
}

$allChecks = @($serverChecks) + $localChecks.ToArray()
$overallStatus = Get-WorstStatus -Checks $allChecks
$checkSummary = Get-CheckSummary -Checks $allChecks
$diagnosticsSummary = [pscustomobject][ordered]@{
    schemaVersion = Get-Field -Object $diagnosticsData -Path "schemaVersion"
    generatedAt = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    source = $diagnosticsSource
    reachable = $serviceReachable
    status = $overallStatus
    summary = [pscustomobject]$checkSummary
    service = Get-Field -Object $diagnosticsData -Path "service"
    configuration = Get-Field -Object $diagnosticsData -Path "configuration"
    danmaku = Get-Field -Object $diagnosticsData -Path "danmaku"
    danmakuSdk = Get-Field -Object $diagnosticsData -Path "danmakuSdk"
    dyhub = Get-Field -Object $diagnosticsData -Path "dyhub"
    obs = Get-Field -Object $diagnosticsData -Path "obs"
    queue = Get-Field -Object $diagnosticsData -Path "queue"
    playback = Get-Field -Object $diagnosticsData -Path "playback"
    connectors = Get-Field -Object $diagnosticsData -Path "connectors"
    ingress = Get-Field -Object $diagnosticsData -Path "ingress"
    checks = @($allChecks)
}
$diagnosticsSummary | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath (Join-Path $reportDir "diagnostics-summary.json") -Encoding UTF8
ConvertTo-Json -InputObject @($allChecks) -Depth 6 | Set-Content -LiteralPath (Join-Path $reportDir "checks.json") -Encoding UTF8
Write-DiagnosticChecks -Checks $allChecks -Heading "Diagnostic checks:"

$repairResults = New-Object System.Collections.Generic.List[object]
if ($Fix) {
    if (-not $serviceReachable) {
        $repairResults.Add([pscustomobject][ordered]@{
            action = "service"
            attempted = $false
            ok = $false
            detail = "本地服务不可达，未执行自动修复。"
        })
    }
    else {
        $dyhubConfigured = [bool](Get-Field -Object $diagnosticsData -Path "dyhub.configured")
        $dyhubReachable = [bool](Get-Field -Object $diagnosticsData -Path "dyhub.reachable")
        $dyhubNeedsRepair = @($allChecks | Where-Object {
            ([string]$_.id) -in @("connector.dyhub", "connector.dyhub-webhook") -and ([string]$_.status) -ne "ok"
        }).Count -gt 0
        if ($dyhubConfigured -and $dyhubReachable -and $dyhubNeedsRepair) {
            try {
                $response = Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$Port/fix/reconnect" -ContentType "application/json" -Body "{}" -TimeoutSec 5
                $repairResults.Add([pscustomobject][ordered]@{
                    action = "dyhub-reconnect"
                    attempted = $true
                    ok = [bool](Get-Field -Object $response -Path "ok")
                    detail = "已调用 POST /fix/reconnect。"
                })
            }
            catch {
                $repairResults.Add([pscustomobject][ordered]@{
                    action = "dyhub-reconnect"
                    attempted = $true
                    ok = $false
                    detail = "调用 POST /fix/reconnect 失败：$($_.Exception.GetType().Name)"
                })
            }
        }

        $obsReachable = [bool](Get-Field -Object $diagnosticsData -Path "obs.reachable")
        $obsNeedsRepair = @($allChecks | Where-Object {
            ([string]$_.id) -like "connector.obs*" -and ([string]$_.status) -ne "ok"
        }).Count -gt 0
        if ($obsReachable -and $obsNeedsRepair) {
            try {
                $response = Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$Port/obs/sync-bounds" -ContentType "application/json" -Body "{}" -TimeoutSec 5
                $repairResults.Add([pscustomobject][ordered]@{
                    action = "obs-sync-bounds"
                    attempted = $true
                    ok = [bool](Get-Field -Object $response -Path "ok")
                    detail = "已调用 POST /obs/sync-bounds。"
                })
            }
            catch {
                $repairResults.Add([pscustomobject][ordered]@{
                    action = "obs-sync-bounds"
                    attempted = $true
                    ok = $false
                    detail = "调用 POST /obs/sync-bounds 失败：$($_.Exception.GetType().Name)"
                })
            }
        }

        if ($repairResults.Count -eq 0) {
            $repairResults.Add([pscustomobject][ordered]@{
                action = "none"
                attempted = $false
                ok = $true
                detail = "没有匹配的安全自动修复；请按上方 Fix 建议处理。"
            })
        }
    }
    ConvertTo-Json -InputObject $repairResults.ToArray() -Depth 5 | Set-Content -LiteralPath (Join-Path $reportDir "repairs.json") -Encoding UTF8
    Write-Host ""
    Write-Host "Repair results:"
    foreach ($repair in $repairResults.ToArray()) {
        Write-Host ("[{0}] {1}: {2}" -f $(if ($repair.ok) { "OK" } else { "WARN" }), $repair.action, $repair.detail)
    }

    $attemptedRepairs = @($repairResults.ToArray() | Where-Object { [bool]$_.attempted }).Count -gt 0
    if ($attemptedRepairs -and $diagnosticsSource -eq "diagnostics") {
        Start-Sleep -Milliseconds 600
        try {
            $after = Invoke-RestMethod -Method Get -Uri "http://127.0.0.1:$Port/diagnostics" -TimeoutSec 3
            $afterChecks = @(Get-ServerChecks -Diagnostics $after) + $localChecks.ToArray()
            $afterSummary = Get-CheckSummary -Checks $afterChecks
            $afterSummaryObject = [pscustomobject][ordered]@{
                schemaVersion = Get-Field -Object $after -Path "schemaVersion"
                generatedAt = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
                source = "diagnostics-after-repair"
                reachable = $true
                status = Get-WorstStatus -Checks $afterChecks
                summary = [pscustomobject]$afterSummary
                service = Get-Field -Object $after -Path "service"
                configuration = Get-Field -Object $after -Path "configuration"
                danmaku = Get-Field -Object $after -Path "danmaku"
                danmakuSdk = Get-Field -Object $after -Path "danmakuSdk"
                dyhub = Get-Field -Object $after -Path "dyhub"
                obs = Get-Field -Object $after -Path "obs"
                queue = Get-Field -Object $after -Path "queue"
                playback = Get-Field -Object $after -Path "playback"
                connectors = Get-Field -Object $after -Path "connectors"
                ingress = Get-Field -Object $after -Path "ingress"
                checks = @($afterChecks)
            }
            $afterSummaryObject | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath (Join-Path $reportDir "diagnostics-after-summary.json") -Encoding UTF8
            Write-DiagnosticChecks -Checks $afterChecks -Heading "Recheck after repair:"
        }
        catch {
            Write-Warning "修复后重查失败：$($_.Exception.GetType().Name)"
        }
    }
    elseif ($attemptedRepairs) {
        Write-Host "当前服务未提供 /diagnostics，修复后请重新运行本脚本重查。"
    }
}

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

$scriptPath = if ([string]::IsNullOrWhiteSpace($PSCommandPath)) { ".\packaging\windows\diagnose.ps1" } else { $PSCommandPath }
$recheckArgs = "-Port $Port -DataDir `"$DataDir`""
if (-not [string]::IsNullOrWhiteSpace($Executable)) {
    $recheckArgs += " -Executable `"$Executable`""
}
if ($IncludeRawLogs) {
    $recheckArgs += " -IncludeRawLogs"
}
Write-Host ""
Write-Host ("Recheck: & `"{0}`" {1}" -f $scriptPath, $recheckArgs)
Write-Host ("Quick check: Invoke-RestMethod http://127.0.0.1:{0}/diagnostics" -f $Port)

$zipPath = "$reportDir.zip"
Compress-Archive -Path (Join-Path $reportDir "*") -DestinationPath $zipPath
Write-Host "Redacted diagnostic package: $zipPath"
if ($IncludeRawLogs) {
    Write-Warning "Raw logs were included. Review them before sharing."
}
