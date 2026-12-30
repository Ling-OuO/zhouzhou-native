# PowerShell 7, Windows x64. Build only from a clean, committed checkout.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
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

function Write-Utf8NoBom {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path,

        [Parameter(Mandatory = $true)]
        [AllowEmptyString()]
        [string]$Content
    )

    [IO.File]::WriteAllText($Path, $Content, [Text.UTF8Encoding]::new($false))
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

function Get-StagedRelativePaths {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Root
    )

    $paths = [Collections.Generic.List[string]]::new()
    foreach ($file in @(Get-ChildItem -LiteralPath $Root -File -Recurse)) {
        $paths.Add([IO.Path]::GetRelativePath($Root, $file.FullName).Replace('\', '/'))
    }
    $paths.Sort([StringComparer]::Ordinal)
    return $paths.ToArray()
}

function Read-FontManifest {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ManifestPath
    )

    Assert-RequiredFile -Path $ManifestPath -Label 'overlay font manifest'
    try {
        $entries = @(Get-Content -LiteralPath $ManifestPath -Raw -Encoding UTF8 |
                ConvertFrom-Json -Depth 10 -ErrorAction Stop)
    }
    catch {
        throw "Invalid overlay font manifest '$ManifestPath': $($_.Exception.Message)"
    }
    if ($entries.Count -eq 0) {
        throw "Overlay font manifest is empty: $ManifestPath"
    }

    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($entry in $entries) {
        if ($null -eq $entry) {
            throw "Overlay font manifest contains an empty entry: $ManifestPath"
        }
        $file = [string](Get-OptionalProperty -InputObject $entry -Name 'file')
        if ([string]::IsNullOrWhiteSpace($file) -or
            $file -cne [IO.Path]::GetFileName($file) -or
            $file -in @('.', '..')) {
            throw "Invalid font file entry '$file' in $ManifestPath"
        }
        if (-not $seen.Add($file)) {
            throw "Duplicate font file entry '$file' in $ManifestPath"
        }
    }
    return $entries
}

function Add-UniqueFile {
    param(
        [Parameter(Mandatory = $true)]
        [Collections.Generic.Dictionary[string, IO.FileInfo]]$Files,

        [Parameter(Mandatory = $true)]
        [IO.FileInfo]$File
    )

    if (-not $Files.ContainsKey($File.FullName)) {
        $Files.Add($File.FullName, $File)
    }
}

function Assert-NoLocalPaths {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Root,

        [Parameter(Mandatory = $true)]
        [object[]]$Patterns
    )

    foreach ($relative in @(Get-StagedRelativePaths -Root $Root)) {
        $fullPath = Join-Path $Root ($relative.Replace('/', '\'))
        $bytes = [IO.File]::ReadAllBytes($fullPath)
        $ascii = [Text.Encoding]::ASCII.GetString($bytes).Replace([string][char]0, '')
        $latin1 = [Text.Encoding]::Latin1.GetString($bytes)
        foreach ($pattern in $Patterns) {
            $found = $ascii.IndexOf([string]$pattern.Text, [StringComparison]::OrdinalIgnoreCase) -ge 0
            if (-not $found) {
                $found = $latin1.IndexOf([string]$pattern.Utf8Latin1, [StringComparison]::OrdinalIgnoreCase) -ge 0
            }
            if (-not $found) {
                $found = $latin1.IndexOf([string]$pattern.Utf16Latin1, [StringComparison]::OrdinalIgnoreCase) -ge 0
            }
            if ($found) {
                throw "A local absolute path was found in staged file: $relative"
            }
        }
    }
}

function Remove-CreatedPath {
    param(
        [AllowNull()]
        [string]$Path,

        [Parameter(Mandatory = $true)]
        [string]$AllowedRoot,

        [switch]$Recurse
    )

    if ([string]::IsNullOrWhiteSpace($Path)) {
        return
    }
    $fullPath = [IO.Path]::GetFullPath($Path)
    $allowedPrefix = [IO.Path]::GetFullPath($AllowedRoot).TrimEnd([char[]]@('\', '/')) +
        [IO.Path]::DirectorySeparatorChar
    if (-not $fullPath.StartsWith($allowedPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to remove path outside '$AllowedRoot': $fullPath"
    }
    if (Test-Path -LiteralPath $fullPath) {
        if ($Recurse) {
            Remove-Item -LiteralPath $fullPath -Recurse -Force
        }
        else {
            Remove-Item -LiteralPath $fullPath -Force
        }
    }
}

$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$distRoot = Join-Path $repoRoot 'dist'
$verifyScript = Join-Path $PSScriptRoot 'verify-package.ps1'

$cargoCommand = Get-Command cargo.exe -ErrorAction SilentlyContinue
if ($null -eq $cargoCommand) {
    $fallbackCargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    if (-not (Test-Path -LiteralPath $fallbackCargo -PathType Leaf)) {
        throw 'cargo.exe was not found. Install Rust or add %USERPROFILE%\.cargo\bin to PATH.'
    }
    $cargoPath = $fallbackCargo
}
else {
    $cargoPath = $cargoCommand.Source
}

$rustcCommand = Get-Command rustc.exe -ErrorAction SilentlyContinue
if ($null -eq $rustcCommand) {
    $fallbackRustc = Join-Path $env:USERPROFILE '.cargo\bin\rustc.exe'
    if (-not (Test-Path -LiteralPath $fallbackRustc -PathType Leaf)) {
        throw 'rustc.exe was not found. Install Rust or add %USERPROFILE%\.cargo\bin to PATH.'
    }
    $rustcPath = $fallbackRustc
}
else {
    $rustcPath = $rustcCommand.Source
}

$gitCommand = Get-Command git.exe -ErrorAction SilentlyContinue
if ($null -eq $gitCommand) {
    throw 'git.exe was not found. Packaging requires a clean, committed checkout.'
}
$gitPath = $gitCommand.Source

$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
$stagingRoot = $null
$tempZipPath = $null
$tempSidecarPath = $null
$root = $null
$zipPath = $null
$sidecarPath = $null
$publishedZip = $false
$publishedSidecar = $false
$completed = $false

Push-Location -LiteralPath $repoRoot
try {
    $revisionOutput = @(& $gitPath -C $repoRoot rev-parse HEAD)
    if ($LASTEXITCODE -ne 0 -or $revisionOutput.Count -eq 0) {
        throw 'Could not read the current Git revision.'
    }
    $revision = ([string]$revisionOutput[0]).Trim()

    $statusOutput = @(& $gitPath -C $repoRoot status --porcelain)
    if ($LASTEXITCODE -ne 0) {
        throw 'Could not check the Git worktree status.'
    }
    if ($statusOutput.Count -gt 0) {
        throw 'Commit release sources before packaging.'
    }

    $rustcOutput = @(& $rustcPath -vV)
    if ($LASTEXITCODE -ne 0) {
        throw 'Could not query the Rust host target.'
    }
    $hostLine = @($rustcOutput | Where-Object { ([string]$_).StartsWith('host:') }) |
        Select-Object -First 1
    if ($null -eq $hostLine) {
        throw 'Could not determine the Rust host target.'
    }
    $hostTarget = ([string]$hostLine).Substring('host:'.Length).Trim()
    $targetPlatform = if (-not [string]::IsNullOrWhiteSpace($env:CARGO_BUILD_TARGET)) {
        $env:CARGO_BUILD_TARGET.Trim()
    }
    else {
        $hostTarget
    }
    if ($targetPlatform -notmatch '^x86_64-pc-windows-(msvc|gnu)$') {
        throw "Portable packages require an x86_64 Windows target (msvc or gnu). Detected '$targetPlatform'."
    }

    Write-Host '[1/4] Reading package metadata...'
    $metadataOutput = @(& $cargoPath metadata --locked --format-version 1 --filter-platform $targetPlatform)
    if ($LASTEXITCODE -ne 0 -or $metadataOutput.Count -eq 0) {
        throw "Cargo metadata failed with exit code $LASTEXITCODE."
    }
    try {
        $metadata = ($metadataOutput -join "`n") | ConvertFrom-Json -Depth 100 -ErrorAction Stop
    }
    catch {
        throw "Cargo metadata returned invalid JSON: $($_.Exception.Message)"
    }

    $appPackages = @($metadata.packages | Where-Object { $_.name -eq 'zhouzhou-native' })
    if ($appPackages.Count -ne 1) {
        throw "Expected exactly one zhouzhou-native package, found $($appPackages.Count)."
    }
    $version = [string]$appPackages[0].version
    if ([string]::IsNullOrWhiteSpace($version) -or
        $version -notmatch '^[0-9A-Za-z][0-9A-Za-z.+-]*$') {
        throw "Invalid zhouzhou-native package version: '$version'"
    }

    $name = "zhouzhou-native-v$version-windows-x64"
    $root = Join-Path $distRoot $name
    $zipPath = "$root.zip"
    $sidecarPath = "$zipPath.sha256"
    foreach ($existingOutput in @($root, $zipPath, $sidecarPath)) {
        if (Test-Path -LiteralPath $existingOutput) {
            throw "Output exists: $existingOutput. Choose a fresh staging directory."
        }
    }

    $targetDirectory = [IO.Path]::GetFullPath([string]$metadata.target_directory)
    $profileRoot = $targetDirectory
    if (-not [string]::IsNullOrWhiteSpace($env:CARGO_BUILD_TARGET)) {
        $profileRoot = Join-Path $profileRoot $targetPlatform
    }
    $builtRadio = Join-Path $profileRoot 'release\zhouzhou-radio.exe'

    $fontRoot = Join-Path $repoRoot 'assets\fonts'
    $fontManifest = Join-Path $fontRoot 'manifest.json'
    $assetLicenseRoot = Join-Path $repoRoot 'assets\licenses'
    $requiredInputs = @(
        @{ Path = (Join-Path $repoRoot 'LICENSE'); Label = 'project license' },
        @{ Path = (Join-Path $repoRoot 'THIRD_PARTY_NOTICES.md'); Label = 'third-party notices' },
        @{ Path = (Join-Path $repoRoot 'README.md'); Label = 'README' },
        @{ Path = (Join-Path $repoRoot '快速上手.md'); Label = 'quick start guide' },
        @{ Path = (Join-Path $repoRoot 'docs\USER_GUIDE.md'); Label = 'user guide' },
        @{ Path = (Join-Path $repoRoot 'docs\KNOWN_ISSUES.md'); Label = 'known issues' },
        @{ Path = (Join-Path $repoRoot 'crates\desktop-ui\src\icons\LICENSE'); Label = 'Lucide license' },
        @{ Path = $fontManifest; Label = 'overlay font manifest' },
        @{ Path = $verifyScript; Label = 'package verifier' }
    )
    foreach ($input in $requiredInputs) {
        Assert-RequiredFile -Path $input.Path -Label $input.Label
    }
    if (-not (Test-Path -LiteralPath $assetLicenseRoot -PathType Container)) {
        throw "Required asset license directory is missing: $assetLicenseRoot"
    }
    if (@(Get-ChildItem -LiteralPath $assetLicenseRoot -File -Recurse).Count -eq 0) {
        throw "Required asset license directory is empty: $assetLicenseRoot"
    }

    $fontEntries = @(Read-FontManifest -ManifestPath $fontManifest)
    foreach ($font in $fontEntries) {
        $fontFile = [string]$font.file
        Assert-RequiredFile -Path (Join-Path $fontRoot $fontFile) -Label "overlay font '$fontFile'"
    }

    $pdfPaths = [Collections.Generic.List[string]]::new()
    foreach ($pdf in @(Get-ChildItem -LiteralPath $repoRoot -File -ErrorAction SilentlyContinue |
                Where-Object { $_.Extension -ieq '.pdf' })) {
        $pdfPaths.Add([IO.Path]::GetRelativePath($repoRoot, $pdf.FullName).Replace('\', '/'))
    }
    $docsRoot = Join-Path $repoRoot 'docs'
    if (Test-Path -LiteralPath $docsRoot -PathType Container) {
        foreach ($pdf in @(Get-ChildItem -LiteralPath $docsRoot -File -Recurse |
                    Where-Object { $_.Extension -ieq '.pdf' })) {
            $pdfPaths.Add([IO.Path]::GetRelativePath($repoRoot, $pdf.FullName).Replace('\', '/'))
        }
    }
    $pdfPaths.Sort([StringComparer]::Ordinal)
    $pdfPathArray = $pdfPaths.ToArray()

    Write-Host "[2/4] Building zhouzhou-native $version ($targetPlatform, release)..."
    $cargoFlags = [Collections.Generic.List[string]]::new()
    if (-not [string]::IsNullOrWhiteSpace($oldFlags)) {
        foreach ($flag in $oldFlags.Split([char[]]@([char]31))) {
            if (-not [string]::IsNullOrEmpty($flag)) {
                $cargoFlags.Add($flag)
            }
        }
    }
    foreach ($flag in @(
            "--remap-path-prefix=$env:USERPROFILE=/user",
            "--remap-path-prefix=$repoRoot=/src")) {
        if (-not $cargoFlags.Contains($flag)) {
            $cargoFlags.Add($flag)
        }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $cargoFlags -join [char]31

    & $cargoPath build --locked --release -p zhouzhou-native
    if ($LASTEXITCODE -ne 0) {
        throw "Release build failed with exit code $LASTEXITCODE."
    }
    Assert-RequiredFile -Path $builtRadio -Label 'release binary'
    if ((Get-Item -LiteralPath $builtRadio).Length -le 0) {
        throw "Release binary is empty: $builtRadio"
    }

    Write-Host '[3/4] Staging portable package...'
    New-Item -ItemType Directory -Path $distRoot -Force | Out-Null
    $runId = [Guid]::NewGuid().ToString('N')
    $stagingRoot = Join-Path $distRoot ".staging-$name-$runId"
    $tempZipPath = Join-Path $distRoot ".$name-$runId.zip"
    $tempSidecarPath = Join-Path $distRoot ".$name-$runId.zip.sha256"
    New-Item -ItemType Directory -Path $stagingRoot | Out-Null

    $legal = Join-Path $stagingRoot 'legal'
    $stagedDocs = Join-Path $stagingRoot 'docs'
    $assets = Join-Path $stagingRoot 'assets'
    $stagedFonts = Join-Path $assets 'fonts'
    New-Item -ItemType Directory -Path $legal, $stagedDocs, $stagedFonts -Force | Out-Null

    Copy-Item -LiteralPath $builtRadio -Destination (Join-Path $stagingRoot 'zhouzhou-radio.exe')
    Copy-Item -LiteralPath (Join-Path $repoRoot 'README.md'), (Join-Path $repoRoot '快速上手.md'),
        (Join-Path $repoRoot 'LICENSE'), (Join-Path $repoRoot 'THIRD_PARTY_NOTICES.md') -Destination $stagingRoot
    Copy-Item -LiteralPath (Join-Path $repoRoot 'docs\USER_GUIDE.md'),
        (Join-Path $repoRoot 'docs\KNOWN_ISSUES.md') -Destination $stagedDocs
    foreach ($pdfRelative in $pdfPathArray) {
        $pdfSource = Join-Path $repoRoot $pdfRelative.Replace('/', '\')
        $pdfDestination = Join-Path $stagingRoot $pdfRelative.Replace('/', '\')
        $pdfParent = Split-Path -Parent $pdfDestination
        if (-not (Test-Path -LiteralPath $pdfParent -PathType Container)) {
            New-Item -ItemType Directory -Path $pdfParent -Force | Out-Null
        }
        Copy-Item -LiteralPath $pdfSource -Destination $pdfDestination
    }
    Copy-Item -LiteralPath (Join-Path $repoRoot 'LICENSE'),
        (Join-Path $repoRoot 'THIRD_PARTY_NOTICES.md') -Destination $legal
    Copy-Item -LiteralPath (Join-Path $repoRoot 'crates\desktop-ui\src\icons\LICENSE') `
        -Destination (Join-Path $legal 'Lucide-LICENSE.txt')
    Copy-Item -LiteralPath $assetLicenseRoot -Destination $assets -Recurse
    Copy-Item -LiteralPath $fontManifest -Destination $stagedFonts
    foreach ($font in $fontEntries) {
        $fontFile = [string]$font.file
        Copy-Item -LiteralPath (Join-Path $fontRoot $fontFile) -Destination $stagedFonts
    }

    $treeOutput = @(& $cargoPath tree --locked -p zhouzhou-native -e normal `
            --target $targetPlatform --prefix none --format '{p}')
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo dependency tree failed with exit code $LASTEXITCODE."
    }
    $resolvedKeys = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($line in $treeOutput) {
        $text = ([string]$line).Trim()
        if ([string]::IsNullOrWhiteSpace($text)) {
            continue
        }
        $parts = $text -split '\s+'
        if ($parts.Count -lt 2 -or $parts[1] -notmatch '^v') {
            throw "Unexpected cargo tree entry: $text"
        }
        [void]$resolvedKeys.Add("$($parts[0]) $($parts[1])")
    }
    if ($resolvedKeys.Count -eq 0) {
        throw 'Resolved dependency tree is empty.'
    }

    $resolvedRecords = [Collections.Generic.List[object]]::new()
    foreach ($package in @($metadata.packages)) {
        $source = [string](Get-OptionalProperty -InputObject $package -Name 'source')
        if ([string]::IsNullOrWhiteSpace($source)) {
            continue
        }
        $key = "$($package.name) v$($package.version)"
        if (-not $resolvedKeys.Contains($key)) {
            continue
        }
        $resolvedRecords.Add([pscustomobject]@{
                SortKey = "$key|$source"
                Key     = $key
                Package = $package
                Source  = $source
            })
    }
    if ($resolvedRecords.Count -eq 0) {
        throw 'No resolved third-party packages were found in cargo metadata.'
    }
    $resolvedRecords.Sort([Comparison[object]] {
            param($Left, $Right)
            [string]::CompareOrdinal([string]$Left.SortKey, [string]$Right.SortKey)
        })

    $notices = [Text.StringBuilder]::new()
    $copiedSlintLicense = $false
    $copiedDouyinLicense = $false
    foreach ($record in $resolvedRecords) {
        $package = $record.Package
        $packageDir = Split-Path -Parent ([string]$package.manifest_path)
        if (-not (Test-Path -LiteralPath $packageDir -PathType Container)) {
            throw "Dependency source directory is missing for $($record.Key): $packageDir"
        }

        $licenseFiles = [Collections.Generic.Dictionary[string, IO.FileInfo]]::new(
            [StringComparer]::OrdinalIgnoreCase)
        foreach ($file in @(Get-ChildItem -LiteralPath $packageDir -File |
                    Where-Object { $_.Name -match '^(licen[cs]e|copying|notice|copyright|unlicense)' })) {
            Add-UniqueFile -Files $licenseFiles -File $file
        }
        $licenseFile = [string](Get-OptionalProperty -InputObject $package -Name 'license_file')
        if (-not [string]::IsNullOrWhiteSpace($licenseFile)) {
            $licensePath = Join-Path $packageDir $licenseFile
            if (-not (Test-Path -LiteralPath $licensePath -PathType Leaf)) {
                throw "Dependency $($record.Key) declares a missing license file: $licenseFile"
            }
            Add-UniqueFile -Files $licenseFiles -File (Get-Item -LiteralPath $licensePath)
        }
        $licensesDir = Join-Path $packageDir 'LICENSES'
        if (Test-Path -LiteralPath $licensesDir -PathType Container) {
            foreach ($file in @(Get-ChildItem -LiteralPath $licensesDir -File)) {
                Add-UniqueFile -Files $licenseFiles -File $file
            }
        }
        if ($licenseFiles.Count -eq 0) {
            $fallbackName = ([string]$package.name) -replace '^lyon_.*$', 'lyon'
            $fallbackPath = Join-Path (Join-Path $PSScriptRoot 'licenses') "$fallbackName.txt"
            if (-not (Test-Path -LiteralPath $fallbackPath -PathType Leaf)) {
                throw "No license text was found for dependency $($record.Key). " +
                    "Add $fallbackPath or include a license file in the crate."
            }
            Add-UniqueFile -Files $licenseFiles -File (Get-Item -LiteralPath $fallbackPath)
        }

        $files = @($licenseFiles.Values | Sort-Object FullName -Unique)
        if ($package.name -eq 'slint') {
            $slintLicense = Join-Path $packageDir 'LICENSES\LicenseRef-Slint-Royalty-free-2.0.md'
            if (-not (Test-Path -LiteralPath $slintLicense -PathType Leaf)) {
                throw "Slint license file is missing: $slintLicense"
            }
            Copy-Item -LiteralPath $slintLicense `
                -Destination (Join-Path $legal 'LicenseRef-Slint-Royalty-free-2.0.md')
            $copiedSlintLicense = $true
        }
        if ($package.name -eq 'douyin-live-sdk') {
            Copy-Item -LiteralPath $files[0].FullName `
                -Destination (Join-Path $legal 'douyin-live-sdk-LICENSE.txt')
            $copiedDouyinLicense = $true
        }

        $license = [string](Get-OptionalProperty -InputObject $package -Name 'license')
        $repository = [string](Get-OptionalProperty -InputObject $package -Name 'repository')
        [void]$notices.Append("=== $($record.Key) | $license | $repository ===`n")
        [void]$notices.Append("Source: $($record.Source)`n")
        foreach ($file in $files) {
            $licenseText = [IO.File]::ReadAllText($file.FullName)
            [void]$notices.Append("`n--- $($file.Name) ---`n")
            [void]$notices.Append($licenseText)
            if (-not $licenseText.EndsWith("`n", [StringComparison]::Ordinal)) {
                [void]$notices.Append("`n")
            }
        }
        [void]$notices.Append("`n")
    }
    if (-not $copiedSlintLicense) {
        throw 'Resolved dependencies do not include slint; the Slint license cannot be staged.'
    }
    if (-not $copiedDouyinLicense) {
        throw 'Resolved dependencies do not include douyin-live-sdk; the SDK license cannot be staged.'
    }
    if ($notices.Length -eq 0) {
        throw 'Dependency notice generation produced no content.'
    }
    Write-Utf8NoBom -Path (Join-Path $legal 'Rust-notices.txt') -Content $notices.ToString()

    $versionLine = "Zhouzhou Radio $version / Windows x64 / unsigned / $revision"
    Write-Utf8NoBom -Path (Join-Path $stagingRoot 'VERSION.txt') -Content ($versionLine + "`n")

    foreach ($requiredStaged in @(
            'zhouzhou-radio.exe',
            'README.md',
            '快速上手.md',
            'VERSION.txt',
            'docs/USER_GUIDE.md',
            'docs/KNOWN_ISSUES.md',
            'LICENSE',
            'THIRD_PARTY_NOTICES.md',
            'legal/LICENSE',
            'legal/THIRD_PARTY_NOTICES.md',
            'legal/Lucide-LICENSE.txt',
            'legal/LicenseRef-Slint-Royalty-free-2.0.md',
            'legal/douyin-live-sdk-LICENSE.txt',
            'legal/Rust-notices.txt',
            'assets/licenses/ASSET-SOURCES.md',
            'assets/fonts/manifest.json')) {
        Assert-RequiredFile -Path (Join-Path $stagingRoot $requiredStaged.Replace('/', '\')) `
            -Label "staged file '$requiredStaged'"
    }

    $buildTimeUtc = [DateTime]::UtcNow.ToString(
        'yyyy-MM-ddTHH:mm:ssZ', [Globalization.CultureInfo]::InvariantCulture)
    $payloadPaths = @(Get-StagedRelativePaths -Root $stagingRoot |
            Where-Object { $_ -cne 'manifest.json' -and $_ -cne 'SHA256SUMS.txt' })
    $fileRecords = [Collections.Generic.List[object]]::new()
    foreach ($relative in $payloadPaths) {
        $fullPath = Join-Path $stagingRoot $relative.Replace('/', '\')
        $file = Get-Item -LiteralPath $fullPath
        $sha256 = (Get-FileHash -LiteralPath $fullPath -Algorithm SHA256).Hash.ToLowerInvariant()
        $fileRecords.Add([ordered]@{
                path   = $relative
                size   = [int64]$file.Length
                sha256 = $sha256
            })
    }

    $manifest = [ordered]@{
        schemaVersion  = 1
        product        = 'Zhouzhou Radio'
        version        = $version
        buildTimeUtc   = $buildTimeUtc
        sourceRevision = $revision
        platform       = 'windows-x64'
        packageRoot    = $name
        entryPoint     = 'zhouzhou-radio.exe'
        hashAlgorithm  = 'SHA256'
        documents      = [ordered]@{
            quickStart = @('快速上手.md')
            userGuide  = @('docs/USER_GUIDE.md')
            pdf        = @($pdfPathArray)
        }
        files          = @($fileRecords.ToArray())
    }
    $manifestJson = (ConvertTo-Json -InputObject $manifest -Depth 10).Replace("`r`n", "`n")
    Write-Utf8NoBom -Path (Join-Path $stagingRoot 'manifest.json') `
        -Content ($manifestJson.TrimEnd("`n") + "`n")

    $checksumPaths = [Collections.Generic.List[string]]::new()
    foreach ($relative in $payloadPaths) {
        $checksumPaths.Add($relative)
    }
    $checksumPaths.Add('manifest.json')
    $checksumPaths.Sort([StringComparer]::Ordinal)
    $checksumLines = [Collections.Generic.List[string]]::new()
    foreach ($relative in $checksumPaths) {
        $fullPath = Join-Path $stagingRoot $relative.Replace('/', '\')
        $sha256 = (Get-FileHash -LiteralPath $fullPath -Algorithm SHA256).Hash.ToLowerInvariant()
        $checksumLines.Add("$sha256  $relative")
    }
    Write-Utf8NoBom -Path (Join-Path $stagingRoot 'SHA256SUMS.txt') `
        -Content (($checksumLines -join "`n") + "`n")

    $localPathPatterns = [Collections.Generic.List[string]]::new()
    foreach ($candidate in @($env:USERPROFILE, $repoRoot, $stagingRoot, $distRoot)) {
        if ([string]::IsNullOrWhiteSpace($candidate)) {
            continue
        }
        $fullCandidate = $candidate
        try {
            $fullCandidate = [IO.Path]::GetFullPath($candidate)
        }
        catch {
            $fullCandidate = $candidate
        }
        foreach ($variant in @($fullCandidate, $fullCandidate.Replace('\', '/'))) {
            if (-not [string]::IsNullOrWhiteSpace($variant) -and
                -not $localPathPatterns.Contains($variant)) {
                $localPathPatterns.Add($variant)
            }
        }
    }
    $localPathPatternRecords = [Collections.Generic.List[object]]::new()
    foreach ($pattern in $localPathPatterns) {
        $localPathPatternRecords.Add([pscustomobject]@{
                Text        = $pattern
                Utf8Latin1  = [Text.Encoding]::Latin1.GetString([Text.Encoding]::UTF8.GetBytes($pattern))
                Utf16Latin1 = [Text.Encoding]::Latin1.GetString([Text.Encoding]::Unicode.GetBytes($pattern))
            })
    }
    Assert-NoLocalPaths -Root $stagingRoot -Patterns $localPathPatternRecords.ToArray()

    Write-Host '[4/4] Writing and verifying portable archive...'
    $archivePaths = @(Get-StagedRelativePaths -Root $stagingRoot)
    Add-Type -AssemblyName System.IO.Compression
    $zipStream = [IO.File]::Open(
        $tempZipPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    try {
        $archive = [IO.Compression.ZipArchive]::new(
            $zipStream, [IO.Compression.ZipArchiveMode]::Create, $true, [Text.Encoding]::UTF8)
        try {
            foreach ($relative in $archivePaths) {
                $fullPath = Join-Path $stagingRoot $relative.Replace('/', '\')
                $file = Get-Item -LiteralPath $fullPath
                $entry = $archive.CreateEntry(
                    "$name/$relative", [IO.Compression.CompressionLevel]::Optimal)
                $stamp = $file.LastWriteTimeUtc
                if ($stamp.Year -lt 1980) {
                    $stamp = [DateTime]::SpecifyKind([DateTime]::new(1980, 1, 1), [DateTimeKind]::Utc)
                }
                elseif ($stamp.Year -gt 2107) {
                    $stamp = [DateTime]::SpecifyKind([DateTime]::new(2107, 12, 31, 23, 59, 58), [DateTimeKind]::Utc)
                }
                $entry.LastWriteTime = [DateTimeOffset]::new($stamp)
                $inputStream = [IO.File]::OpenRead($fullPath)
                try {
                    $outputStream = $entry.Open()
                    try {
                        $inputStream.CopyTo($outputStream)
                    }
                    finally {
                        $outputStream.Dispose()
                    }
                }
                finally {
                    $inputStream.Dispose()
                }
            }
        }
        finally {
            $archive.Dispose()
        }
    }
    finally {
        $zipStream.Dispose()
    }

    $zipHash = (Get-FileHash -LiteralPath $tempZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText(
        $tempSidecarPath, "$zipHash  $name.zip`n", [Text.Encoding]::ASCII)

    Move-Item -LiteralPath $tempZipPath -Destination $zipPath
    $publishedZip = $true
    Move-Item -LiteralPath $tempSidecarPath -Destination $sidecarPath
    $publishedSidecar = $true

    & $verifyScript -PackagePath $zipPath -SidecarPath $sidecarPath -RequireZipChecksum

    Move-Item -LiteralPath $stagingRoot -Destination $root
    $stagingRoot = $null
    $completed = $true
    Write-Output "$zipPath ($zipHash)"
}
finally {
    if ($null -eq $oldFlags) {
        Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
    }
    else {
        $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    }

    if (-not $completed) {
        foreach ($createdFile in @($tempZipPath, $tempSidecarPath)) {
            try {
                Remove-CreatedPath -Path $createdFile -AllowedRoot $distRoot
            }
            catch {
                Write-Warning "Could not clean temporary file '$createdFile': $($_.Exception.Message)"
            }
        }
        if ($publishedZip) {
            try {
                Remove-CreatedPath -Path $zipPath -AllowedRoot $distRoot
            }
            catch {
                Write-Warning "Could not clean failed archive '$zipPath': $($_.Exception.Message)"
            }
        }
        if ($publishedSidecar) {
            try {
                Remove-CreatedPath -Path $sidecarPath -AllowedRoot $distRoot
            }
            catch {
                Write-Warning "Could not clean failed checksum '$sidecarPath': $($_.Exception.Message)"
            }
        }
        try {
            Remove-CreatedPath -Path $stagingRoot -AllowedRoot $distRoot -Recurse
        }
        catch {
            Write-Warning "Could not clean staging directory '$stagingRoot': $($_.Exception.Message)"
        }
    }
    Pop-Location
}
