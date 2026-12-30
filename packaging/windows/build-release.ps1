[CmdletBinding()]
param(
    [ValidateSet("Release", "Debug")]
    [string]$Configuration = "Release",

    [string]$OutputDirectory = "",

    [switch]$BuildOnly,

    [switch]$MainOnly,

    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot "..\.."))
$cargo = Get-Command cargo.exe -ErrorAction SilentlyContinue
if ($null -eq $cargo) {
    $fallback = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
    if (-not (Test-Path -LiteralPath $fallback -PathType Leaf)) {
        throw "cargo.exe was not found. Install Rust or add %USERPROFILE%\.cargo\bin to PATH."
    }
    $cargoPath = $fallback
}
else {
    $cargoPath = $cargo.Source
}

$profileArgs = @()
if ($Configuration -eq "Release") {
    $profileArgs += "--release"
}

Push-Location -LiteralPath $repoRoot
try {
    if (-not $SkipTests) {
        Write-Host "[1/3] Running workspace tests..."
        & $cargoPath test --locked --workspace --all-targets
        if ($LASTEXITCODE -ne 0) {
            throw "Workspace tests failed with exit code $LASTEXITCODE."
        }
    }

    Write-Host "[2/3] Building workspace ($Configuration)..."
    $buildTargets = if ($MainOnly) { @("-p", "zhouzhou-native") } else { @("--workspace") }
    & $cargoPath build --locked @buildTargets @profileArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Workspace build failed with exit code $LASTEXITCODE."
    }

    if ($BuildOnly) {
        Write-Host "Build completed without staging."
        exit 0
    }

    $timestamp = [DateTime]::UtcNow.ToString("yyyyMMdd-HHmmss")
    if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
        $OutputDirectory = Join-Path $repoRoot "dist\dev-build-$timestamp"
    }
    $stageRoot = [System.IO.Path]::GetFullPath($OutputDirectory)
    if (Test-Path -LiteralPath $stageRoot) {
        throw "Output directory already exists: $stageRoot. Choose a new directory."
    }

    Write-Host "[3/3] Creating a development-only bundle..."
    $binRoot = Join-Path $stageRoot "bin"
    $assetRoot = Join-Path $stageRoot "assets"
    $legalRoot = Join-Path $stageRoot "legal"
    New-Item -ItemType Directory -Path $binRoot, $assetRoot, $legalRoot -Force | Out-Null

    $targetProfile = if ($Configuration -eq "Release") { "release" } else { "debug" }
    $builtRadio = Join-Path $repoRoot "target\$targetProfile\zhouzhou-radio.exe"
    if (-not (Test-Path -LiteralPath $builtRadio -PathType Leaf)) {
        throw "Expected application binary was not built: $builtRadio"
    }
    Copy-Item -LiteralPath $builtRadio -Destination (Join-Path $binRoot "zhouzhou-radio.exe")

    $builtDesktop = Join-Path $repoRoot "target\$targetProfile\zhouzhou-desktop.exe"
    if (-not $MainOnly -and (Test-Path -LiteralPath $builtDesktop -PathType Leaf)) {
        Copy-Item -LiteralPath $builtDesktop -Destination (Join-Path $binRoot "zhouzhou-desktop.exe")
    }

    $fontRoot = Join-Path $repoRoot "assets\fonts"
    $manifest = Join-Path $fontRoot "manifest.json"
    $fontEntries = Get-Content -LiteralPath $manifest -Raw -Encoding UTF8 | ConvertFrom-Json
    foreach ($entry in $fontEntries) {
        if (-not (Test-Path -LiteralPath (Join-Path $fontRoot $entry.file) -PathType Leaf)) {
            throw "Missing overlay font: $($entry.file)"
        }
    }
    if ($MainOnly -and $Configuration -eq "Release") {
        # The web UI and Inter are compiled into the release binary.
        $fonts = New-Item -ItemType Directory -Path (Join-Path $assetRoot "fonts")
        Copy-Item -LiteralPath $manifest -Destination $fonts.FullName
        foreach ($entry in $fontEntries) {
            Copy-Item -LiteralPath (Join-Path $fontRoot $entry.file) -Destination $fonts.FullName
        }
        Copy-Item -LiteralPath (Join-Path $repoRoot "assets\licenses") -Destination $assetRoot -Recurse
    } else {
        Copy-Item -Path (Join-Path $repoRoot "assets\*") -Destination $assetRoot -Recurse
    }
    Copy-Item -LiteralPath (Join-Path $repoRoot "crates\desktop-ui\src\icons\LICENSE") -Destination (Join-Path $legalRoot "Lucide-LICENSE")
    Copy-Item -LiteralPath (Join-Path $repoRoot "LICENSE") -Destination $legalRoot
    Copy-Item -LiteralPath (Join-Path $repoRoot "THIRD_PARTY_NOTICES.md") -Destination $legalRoot
    Copy-Item -LiteralPath (Join-Path $repoRoot "docs\KNOWN_ISSUES.md") -Destination $legalRoot

    $sourceRevision = "unavailable"
    try {
        $revision = & git -C $repoRoot rev-parse HEAD 2>$null
        if ($LASTEXITCODE -eq 0 -and -not [string]::IsNullOrWhiteSpace($revision)) {
            $sourceRevision = $revision.Trim()
        }
    }
    catch {
        $sourceRevision = "unavailable"
    }

    $notice = @(
        "DEVELOPMENT BUILD - NOT FOR PUBLIC DISTRIBUTION",
        "Created (UTC): $timestamp",
        "Configuration: $Configuration",
        "Source revision: $sourceRevision",
        "",
        "This bundle has not passed the release gates in docs/KNOWN_ISSUES.md.",
        "Third-party notices and asset licenses are incomplete.",
        "Do not copy user data, diagnostics, databases, or uploaded media into this bundle."
    ) -join [Environment]::NewLine
    Set-Content -LiteralPath (Join-Path $stageRoot "DEV_BUILD_NOT_FOR_REDISTRIBUTION.txt") -Value $notice -Encoding UTF8

    Write-Host "Development bundle: $stageRoot"
}
finally {
    Pop-Location
}
