[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$SourceRoot,

    [Parameter(Mandatory = $true)]
    [string]$TargetDataDir,

    [string]$Executable = "",

    [ValidateRange(1, 65535)]
    [int]$Port = 8790,

    [string]$ReportDirectory = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

function Test-IsWithin {
    param(
        [Parameter(Mandatory = $true)][string]$Candidate,
        [Parameter(Mandatory = $true)][string]$Parent
    )
    $candidateFull = [System.IO.Path]::GetFullPath($Candidate).TrimEnd("\") + "\"
    $parentFull = [System.IO.Path]::GetFullPath($Parent).TrimEnd("\") + "\"
    return $candidateFull.StartsWith($parentFull, [System.StringComparison]::OrdinalIgnoreCase)
}

function Get-TreeManifest {
    param([Parameter(Mandatory = $true)][string]$Root)
    $rootFull = [System.IO.Path]::GetFullPath($Root)
    $items = @(Get-ChildItem -LiteralPath $rootFull -Recurse -File | Sort-Object FullName | ForEach-Object {
        $relative = $_.FullName.Substring($rootFull.Length).TrimStart("\")
        [pscustomobject]@{
            relativePath = $relative
            bytes = $_.Length
            sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        }
    })
    return $items
}

$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot "..\.."))
$source = [System.IO.Path]::GetFullPath($SourceRoot)
$target = [System.IO.Path]::GetFullPath($TargetDataDir)
if (-not (Test-Path -LiteralPath $source -PathType Container)) {
    throw "Source root does not exist: $source"
}
if ((Test-IsWithin -Candidate $target -Parent $source) -or (Test-IsWithin -Candidate $source -Parent $target)) {
    throw "Target data directory and source root must not contain each other."
}

if ([string]::IsNullOrWhiteSpace($Executable)) {
    $releaseExe = Join-Path $repoRoot "target\release\zhouzhou-radio.exe"
    $debugExe = Join-Path $repoRoot "target\debug\zhouzhou-radio.exe"
    if (Test-Path -LiteralPath $releaseExe -PathType Leaf) {
        $Executable = $releaseExe
    }
    elseif (Test-Path -LiteralPath $debugExe -PathType Leaf) {
        $Executable = $debugExe
    }
    else {
        throw "zhouzhou-radio.exe was not found. Build the workspace or pass -Executable."
    }
}
$Executable = [System.IO.Path]::GetFullPath($Executable)
if (-not (Test-Path -LiteralPath $Executable -PathType Leaf)) {
    throw "Executable does not exist: $Executable"
}

$timestamp = [DateTime]::UtcNow.ToString("yyyyMMdd-HHmmss")
if ([string]::IsNullOrWhiteSpace($ReportDirectory)) {
    $ReportDirectory = Join-Path $PSScriptRoot "migration-reports\run-$timestamp"
}
$report = [System.IO.Path]::GetFullPath($ReportDirectory)
if (Test-IsWithin -Candidate $report -Parent $source) {
    throw "Report directory must not be inside the read-only source tree."
}
if (Test-Path -LiteralPath $report) {
    throw "Report directory already exists: $report"
}
New-Item -ItemType Directory -Path $report | Out-Null

Write-Host "Recording source hashes..."
$before = @(Get-TreeManifest -Root $source)
$before | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $report "source-before.json") -Encoding UTF8

$stdoutPath = Join-Path $report "native-stdout.log"
$stderrPath = Join-Path $report "native-stderr.log"
$arguments = @(
    "--headless",
    "--no-hotkeys",
    "--migrate-from", ('"' + $source + '"'),
    "--data-dir", ('"' + $target + '"'),
    "--port", $Port.ToString()
)

Write-Host "Starting isolated headless migration service on 127.0.0.1:$Port..."
$process = Start-Process -FilePath $Executable -ArgumentList $arguments -PassThru -WindowStyle Hidden `
    -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath

try {
    $healthy = $false
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    while ([DateTime]::UtcNow -lt $deadline) {
        if ($process.HasExited) {
            throw "Migration process exited early with code $($process.ExitCode). See $stderrPath"
        }
        try {
            $health = Invoke-RestMethod -Method Get -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 1
            if ([bool]$health.ok) {
                $healthy = $true
                break
            }
        }
        catch {
            Start-Sleep -Milliseconds 250
        }
    }
    if (-not $healthy) {
        throw "Migration service did not become healthy within 30 seconds."
    }

    Invoke-RestMethod -Method Post -ContentType "application/json" `
        -Uri "http://127.0.0.1:$Port/shutdown" -Body "{}" -TimeoutSec 5 | Out-Null
    if (-not $process.WaitForExit(15000)) {
        throw "Migration service did not exit after /shutdown."
    }
    if ($process.ExitCode -ne 0) {
        throw "Migration service exited with code $($process.ExitCode)."
    }
}
finally {
    if (-not $process.HasExited) {
        Stop-Process -Id $process.Id -Force
    }
}

$markerPath = Join-Path $target ".migration-v1.json"
if (-not (Test-Path -LiteralPath $markerPath -PathType Leaf)) {
    throw "Migration completed without .migration-v1.json; refusing to report success."
}
$marker = Get-Content -LiteralPath $markerPath -Raw -Encoding UTF8 | ConvertFrom-Json
$backupRoot = Join-Path $target ([string]$marker.backup_path)
$backupManifest = Join-Path $target ([string]$marker.backup_manifest)
if (-not (Test-Path -LiteralPath $backupRoot -PathType Container) -or
    -not (Test-Path -LiteralPath $backupManifest -PathType Leaf)) {
    throw "Migration marker exists but its verified backup artifacts are missing."
}

Write-Host "Rechecking source hashes..."
$after = @(Get-TreeManifest -Root $source)
$after | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $report "source-after.json") -Encoding UTF8
$beforeJson = $before | ConvertTo-Json -Depth 5 -Compress
$afterJson = $after | ConvertTo-Json -Depth 5 -Compress
if ($beforeJson -ne $afterJson) {
    throw "Source tree changed during migration. Backup is available at $backupRoot; inspect the report immediately."
}

$result = [ordered]@{
    completedUtc = [DateTime]::UtcNow.ToString("o")
    migrationId = [string]$marker.migration_id
    sourceFiles = $before.Count
    sourceUnchanged = $true
    targetRoot = $target
    backupRoot = $backupRoot
    backupManifest = $backupManifest
}
$result | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $report "result.json") -Encoding UTF8
Write-Host "Migration completed. Source hashes are unchanged."
Write-Host "Report: $report"
Write-Host "Backup: $backupRoot"
