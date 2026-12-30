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

function Get-OptionalProperty {
    param(
        [Parameter(Mandatory = $true)]
        [object]$InputObject,

        [Parameter(Mandatory = $true)]
        [string]$Name
    )

    $property = $InputObject.PSObject.Properties[$Name]
    if ($null -eq $property) {
        return $null
    }
    return $property.Value
}

function Assert-RequiredFile {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path,

        [Parameter(Mandatory = $true)]
        [string]$Label
    )

    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "Required $Label is missing: $Path"
    }
}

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

    $metadataOutput = @(& $cargoPath metadata --locked --no-deps --format-version 1)
    if ($LASTEXITCODE -ne 0 -or $metadataOutput.Count -eq 0) {
        throw "Cargo metadata failed with exit code $LASTEXITCODE."
    }
    try {
        $metadata = ($metadataOutput -join "`n") | ConvertFrom-Json -Depth 100 -ErrorAction Stop
    }
    catch {
        throw "Cargo metadata returned invalid JSON: $($_.Exception.Message)"
    }
    $appPackages = @($metadata.packages | Where-Object { $_.name -eq "zhouzhou-native" })
    if ($appPackages.Count -ne 1) {
        throw "Expected exactly one zhouzhou-native package, found $($appPackages.Count)."
    }
    $version = [string]$appPackages[0].version
    if ([string]::IsNullOrWhiteSpace($version)) {
        throw "zhouzhou-native package version is missing."
    }

    $targetDirectory = [System.IO.Path]::GetFullPath([string]$metadata.target_directory)
    if (-not [string]::IsNullOrWhiteSpace($env:CARGO_BUILD_TARGET)) {
        $targetDirectory = Join-Path $targetDirectory $env:CARGO_BUILD_TARGET.Trim()
    }
    $targetProfile = if ($Configuration -eq "Release") { "release" } else { "debug" }
    $builtRadio = Join-Path $targetDirectory "$targetProfile\zhouzhou-radio.exe"
    $builtDesktop = Join-Path $targetDirectory "$targetProfile\zhouzhou-desktop.exe"

    $timestamp = [DateTime]::UtcNow.ToString("yyyyMMdd-HHmmss")
    if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
        $stageRoot = Join-Path $repoRoot "dist\dev-build-$timestamp"
    }
    elseif ([System.IO.Path]::IsPathRooted($OutputDirectory)) {
        $stageRoot = [System.IO.Path]::GetFullPath($OutputDirectory)
    }
    else {
        $stageRoot = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $OutputDirectory))
    }
    if (Test-Path -LiteralPath $stageRoot) {
        throw "Output directory already exists: $stageRoot. Choose a new directory."
    }

    if (-not (Test-Path -LiteralPath $builtRadio -PathType Leaf)) {
        throw "Expected application binary was not built: $builtRadio. If Cargo build.target is configured, set CARGO_BUILD_TARGET to that target or build with the default host target."
    }
    if (-not $MainOnly -and -not (Test-Path -LiteralPath $builtDesktop -PathType Leaf)) {
        throw "Expected desktop preview binary was not built: $builtDesktop. Build the workspace or use -MainOnly."
    }

    $fontRoot = Join-Path $repoRoot "assets\fonts"
    $fontManifest = Join-Path $fontRoot "manifest.json"
    Assert-RequiredFile -Path $fontManifest -Label "overlay font manifest"
    try {
        $fontEntries = @(Get-Content -LiteralPath $fontManifest -Raw -Encoding UTF8 |
                ConvertFrom-Json -Depth 10 -ErrorAction Stop)
    }
    catch {
        throw "Invalid overlay font manifest '$fontManifest': $($_.Exception.Message)"
    }
    if ($fontEntries.Count -eq 0) {
        throw "Overlay font manifest is empty: $fontManifest"
    }
    $seenFonts = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($entry in $fontEntries) {
        if ($null -eq $entry) {
            throw "Overlay font manifest contains an empty entry: $fontManifest"
        }
        $fontFile = [string](Get-OptionalProperty -InputObject $entry -Name "file")
        if ([string]::IsNullOrWhiteSpace($fontFile) -or
            $fontFile -cne [System.IO.Path]::GetFileName($fontFile) -or
            $fontFile -in @(".", "..")) {
            throw "Invalid font file entry '$fontFile' in $fontManifest"
        }
        if (-not $seenFonts.Add($fontFile)) {
            throw "Duplicate font file entry '$fontFile' in $fontManifest"
        }
        Assert-RequiredFile -Path (Join-Path $fontRoot $fontFile) -Label "overlay font '$fontFile'"
    }

    $assetRootSource = Join-Path $repoRoot "assets"
    if (-not (Test-Path -LiteralPath $assetRootSource -PathType Container)) {
        throw "Required assets directory is missing: $assetRootSource"
    }
    if ($MainOnly -and $Configuration -eq "Release") {
        $assetLicenses = Join-Path $repoRoot "assets\licenses"
        if (-not (Test-Path -LiteralPath $assetLicenses -PathType Container)) {
            throw "Required asset license directory is missing: $assetLicenses"
        }
        if (@(Get-ChildItem -LiteralPath $assetLicenses -File -Recurse).Count -eq 0) {
            throw "Required asset license directory is empty: $assetLicenses"
        }
    }
    foreach ($requiredInput in @(
            @{ Path = (Join-Path $repoRoot "crates\desktop-ui\src\icons\LICENSE"); Label = "Lucide license" },
            @{ Path = (Join-Path $repoRoot "LICENSE"); Label = "project license" },
            @{ Path = (Join-Path $repoRoot "THIRD_PARTY_NOTICES.md"); Label = "third-party notices" },
            @{ Path = (Join-Path $repoRoot "docs\KNOWN_ISSUES.md"); Label = "known issues" })) {
        Assert-RequiredFile -Path $requiredInput.Path -Label $requiredInput.Label
    }

    Write-Host "[3/3] Creating a development-only bundle..."
    $binRoot = Join-Path $stageRoot "bin"
    $assetRoot = Join-Path $stageRoot "assets"
    $legalRoot = Join-Path $stageRoot "legal"
    New-Item -ItemType Directory -Path $binRoot, $assetRoot, $legalRoot -Force | Out-Null

    Copy-Item -LiteralPath $builtRadio -Destination (Join-Path $binRoot "zhouzhou-radio.exe")
    if (-not $MainOnly) {
        Copy-Item -LiteralPath $builtDesktop -Destination (Join-Path $binRoot "zhouzhou-desktop.exe")
    }

    if ($MainOnly -and $Configuration -eq "Release") {
        # The web UI and Inter are compiled into the release binary.
        $fonts = New-Item -ItemType Directory -Path (Join-Path $assetRoot "fonts")
        Copy-Item -LiteralPath $fontManifest -Destination $fonts.FullName
        foreach ($entry in $fontEntries) {
            $fontFile = [string]$entry.file
            Copy-Item -LiteralPath (Join-Path $fontRoot $fontFile) -Destination $fonts.FullName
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
        "Version: $version",
        "Created (UTC): $timestamp",
        "Configuration: $Configuration",
        "Source revision: $sourceRevision",
        "",
        "This bundle has not passed the release gates in docs/KNOWN_ISSUES.md.",
        "Third-party notices and asset licenses are incomplete.",
        "Do not copy user data, diagnostics, databases, or uploaded media into this bundle."
    ) -join [Environment]::NewLine
    Set-Content -LiteralPath (Join-Path $stageRoot "DEV_BUILD_NOT_FOR_REDISTRIBUTION.txt") -Value $notice -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $stageRoot "VERSION.txt") -Value "Zhouzhou Radio $version / Windows x64 / development / $sourceRevision" -Encoding UTF8

    Write-Host "Development bundle: $stageRoot"
}
finally {
    Pop-Location
}
