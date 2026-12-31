# PowerShell 7. Verifies a portable package directory or ZIP without extracting it.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$PackagePath,

    [string]$SidecarPath = "",

    [switch]$RequireZipChecksum
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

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

function Get-RequiredProperty {
    param(
        [Parameter(Mandatory = $true)]
        [object]$InputObject,

        [Parameter(Mandatory = $true)]
        [string]$Name,

        [Parameter(Mandatory = $true)]
        [string]$Context
    )

    $property = $InputObject.PSObject.Properties[$Name]
    if ($null -eq $property) {
        throw "$Context is missing required property '$Name'."
    }
    return ,$property.Value
}

function Assert-SafeRelativePath {
    param(
        [AllowNull()]
        [string]$Path,

        [Parameter(Mandatory = $true)]
        [string]$Context
    )

    if ([string]::IsNullOrWhiteSpace($Path)) {
        throw "$Context contains an empty path."
    }
    if ($Path.StartsWith('/') -or $Path.Contains('\') -or
        $Path -match '[<>:"|?*\x00-\x1f]') {
        throw "$Context contains an unsafe path: '$Path'"
    }
    foreach ($segment in $Path.Split('/')) {
        if ([string]::IsNullOrEmpty($segment) -or $segment -eq '.' -or $segment -eq '..') {
            throw "$Context contains an unsafe path: '$Path'"
        }
    }
}

function Assert-SafePackageRoot {
    param(
        [AllowNull()]
        [string]$Name,

        [Parameter(Mandatory = $true)]
        [string]$Context
    )

    if ([string]::IsNullOrWhiteSpace($Name) -or $Name.Contains('/') -or $Name.Contains('\') -or
        $Name -in @('.', '..') -or $Name -match '[<>:"|?*\x00-\x1f]') {
        throw "$Context contains an unsafe package root: '$Name'"
    }
}

function Get-Sha256Hex {
    param(
        [Parameter(Mandatory = $true)]
        [byte[]]$Bytes
    )

    return [BitConverter]::ToString([Security.Cryptography.SHA256]::HashData($Bytes)).Replace('-', '').ToLowerInvariant()
}

function Get-StreamSha256Hex {
    param(
        [Parameter(Mandatory = $true)]
        [IO.Stream]$Stream
    )

    return [BitConverter]::ToString([Security.Cryptography.SHA256]::HashData($Stream)).Replace('-', '').ToLowerInvariant()
}

function Get-FileSha256Hex {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path
    )

    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Add-ActualFile {
    param(
        [Parameter(Mandatory = $true)]
        [Collections.Generic.Dictionary[string, object]]$ActualFiles,

        [Parameter(Mandatory = $true)]
        [Collections.Generic.Dictionary[string, string]]$TextFiles,

        [Parameter(Mandatory = $true)]
        [string]$RelativePath,

        [Parameter(Mandatory = $true)]
        [int64]$Size,

        [Parameter(Mandatory = $true)]
        [string]$Sha256,

        [AllowNull()]
        [string]$Text
    )

    Assert-SafeRelativePath -Path $RelativePath -Context 'Package contents'
    if ($ActualFiles.ContainsKey($RelativePath)) {
        throw "Package contains a duplicate entry: $RelativePath"
    }
    $ActualFiles.Add($RelativePath, [pscustomobject]@{
            Size   = $Size
            Sha256 = $Sha256
        })
    if ($null -ne $Text) {
        $TextFiles[$RelativePath] = $Text.TrimStart([char]0xFEFF)
    }
}

function Read-DirectoryPackage {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Root,

        [Parameter(Mandatory = $true)]
        [Collections.Generic.Dictionary[string, object]]$ActualFiles,

        [Parameter(Mandatory = $true)]
        [Collections.Generic.Dictionary[string, string]]$TextFiles
    )

    $textRelativePaths = @(
        'manifest.json',
        'SHA256SUMS.txt',
        'VERSION.txt',
        'assets/fonts/manifest.json'
    )
    foreach ($file in @(Get-ChildItem -LiteralPath $Root -File -Recurse)) {
        $relative = [IO.Path]::GetRelativePath($Root, $file.FullName).Replace('\', '/')
        $sha256 = Get-FileSha256Hex -Path $file.FullName
        $text = if ($relative -cin $textRelativePaths) {
            [IO.File]::ReadAllText($file.FullName, [Text.Encoding]::UTF8)
        }
        else {
            $null
        }
        Add-ActualFile -ActualFiles $ActualFiles -TextFiles $TextFiles `
            -RelativePath $relative -Size ([int64]$file.Length) -Sha256 $sha256 -Text $text
    }
}

function Read-ZipPackage {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ZipPath,

        [Parameter(Mandatory = $true)]
        [Collections.Generic.Dictionary[string, object]]$ActualFiles,

        [Parameter(Mandatory = $true)]
        [Collections.Generic.Dictionary[string, string]]$TextFiles,

        [Parameter(Mandatory = $true)]
        [AllowEmptyCollection()]
        [Collections.Generic.List[string]]$EntryNames,

        [Parameter(Mandatory = $true)]
        [ref]$TopLevelRoot
    )

    $textRelativePaths = @(
        'manifest.json',
        'SHA256SUMS.txt',
        'VERSION.txt',
        'assets/fonts/manifest.json'
    )
    $archive = [IO.Compression.ZipFile]::OpenRead($ZipPath)
    try {
        if ($archive.Entries.Count -eq 0) {
            throw 'ZIP archive is empty.'
        }
        $rootName = $null
        foreach ($entry in $archive.Entries) {
            $EntryNames.Add($entry.FullName)
            if ($entry.FullName.EndsWith('/') -or [string]::IsNullOrEmpty($entry.Name)) {
                throw "ZIP archive contains an unexpected directory entry: $($entry.FullName)"
            }
            $segments = $entry.FullName.Split('/')
            if ($segments.Count -lt 2) {
                throw "ZIP entry is not inside a package root directory: $($entry.FullName)"
            }
            $entryRoot = $segments[0]
            Assert-SafePackageRoot -Name $entryRoot -Context 'ZIP entry'
            if ($null -eq $rootName) {
                $rootName = $entryRoot
            }
            elseif ($entryRoot -cne $rootName) {
                throw "ZIP archive contains multiple top-level directories: '$rootName' and '$entryRoot'."
            }
        }
        if ($null -eq $rootName) {
            throw 'ZIP archive has no top-level package directory.'
        }
        $TopLevelRoot.Value = $rootName

        foreach ($entry in $archive.Entries) {
            $relative = $entry.FullName.Substring($rootName.Length + 1)
            Assert-SafeRelativePath -Path $relative -Context 'ZIP entry'
            if ($relative -cin $textRelativePaths) {
                $memory = [IO.MemoryStream]::new()
                $entryStream = $entry.Open()
                try {
                    $entryStream.CopyTo($memory)
                }
                finally {
                    $entryStream.Dispose()
                }
                $bytes = $memory.ToArray()
                $memory.Dispose()
                $sha256 = Get-Sha256Hex -Bytes $bytes
                $text = [Text.Encoding]::UTF8.GetString($bytes)
                Add-ActualFile -ActualFiles $ActualFiles -TextFiles $TextFiles `
                    -RelativePath $relative -Size ([int64]$bytes.LongLength) `
                    -Sha256 $sha256 -Text $text
            }
            else {
                $entryStream = $entry.Open()
                try {
                    $sha256 = Get-StreamSha256Hex -Stream $entryStream
                }
                finally {
                    $entryStream.Dispose()
                }
                Add-ActualFile -ActualFiles $ActualFiles -TextFiles $TextFiles `
                    -RelativePath $relative -Size ([int64]$entry.Length) `
                    -Sha256 $sha256 -Text $null
            }
        }
    }
    finally {
        $archive.Dispose()
    }
}

function Get-StringArray {
    param(
        [AllowNull()]
        [object]$Value,

        [Parameter(Mandatory = $true)]
        [string]$Context
    )

    if ($null -eq $Value) {
        throw "$Context is missing."
    }
    $items = [Collections.Generic.List[string]]::new()
    foreach ($item in @($Value)) {
        if ($item -isnot [string]) {
            throw "$Context must contain only strings."
        }
        $items.Add([string]$item)
    }
    return $items.ToArray()
}

$resolvedPackagePath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($PackagePath)
if (-not (Test-Path -LiteralPath $resolvedPackagePath)) {
    throw "Package path does not exist: $resolvedPackagePath"
}
$packageItem = Get-Item -LiteralPath $resolvedPackagePath
$isDirectory = $packageItem.PSIsContainer
$isZip = (-not $isDirectory) -and ($packageItem.Extension -ieq '.zip')
if (-not $isDirectory -and -not $isZip) {
    throw "Package path must be an extracted directory or a .zip archive: $resolvedPackagePath"
}
if ($isDirectory -and $RequireZipChecksum) {
    throw '-RequireZipChecksum applies only to .zip package paths.'
}

$actualFiles = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
$textFiles = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
$zipEntryNames = [Collections.Generic.List[string]]::new()
$zipTopLevelRoot = $null

if ($isDirectory) {
    Read-DirectoryPackage -Root $resolvedPackagePath -ActualFiles $actualFiles -TextFiles $textFiles
}
else {
    Read-ZipPackage -ZipPath $resolvedPackagePath -ActualFiles $actualFiles -TextFiles $textFiles `
        -EntryNames $zipEntryNames -TopLevelRoot ([ref]$zipTopLevelRoot)
}

if (-not $textFiles.ContainsKey('manifest.json')) {
    throw 'Package is missing manifest.json.'
}
try {
    $manifestJsonParams = @{ Depth = 20; ErrorAction = 'Stop' }
    if ((Get-Command ConvertFrom-Json).Parameters.ContainsKey('DateKind')) {
        $manifestJsonParams['DateKind'] = 'String'
    }
    $manifest = $textFiles['manifest.json'] | ConvertFrom-Json @manifestJsonParams
}
catch {
    throw "manifest.json is not valid JSON: $($_.Exception.Message)"
}
if ($null -eq $manifest -or $manifest -isnot [pscustomobject]) {
    throw 'manifest.json must contain a JSON object.'
}

$schemaVersion = Get-RequiredProperty -InputObject $manifest -Name 'schemaVersion' -Context 'manifest.json'
if ("$schemaVersion" -cne '1') {
    throw "Unsupported manifest schemaVersion: '$schemaVersion'."
}
$version = [string](Get-RequiredProperty -InputObject $manifest -Name 'version' -Context 'manifest.json')
if ([string]::IsNullOrWhiteSpace($version) -or $version -notmatch '^[0-9A-Za-z][0-9A-Za-z.+-]*$') {
    throw "Invalid manifest version: '$version'."
}
$buildTimeUtc = [string](Get-RequiredProperty -InputObject $manifest -Name 'buildTimeUtc' -Context 'manifest.json')
if ($buildTimeUtc -notmatch '^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$') {
    throw "Invalid manifest buildTimeUtc: '$buildTimeUtc'."
}
try {
    [void][DateTime]::ParseExact(
        $buildTimeUtc,
        'yyyy-MM-ddTHH:mm:ssZ',
        [Globalization.CultureInfo]::InvariantCulture,
        [Globalization.DateTimeStyles]::AssumeUniversal -bor [Globalization.DateTimeStyles]::AdjustToUniversal)
}
catch {
    throw "Invalid manifest buildTimeUtc: '$buildTimeUtc'."
}
$sourceRevision = [string](Get-RequiredProperty -InputObject $manifest -Name 'sourceRevision' -Context 'manifest.json')
if ($sourceRevision -notmatch '^[0-9a-fA-F]{7,64}$') {
    throw "Invalid manifest sourceRevision: '$sourceRevision'."
}
$platform = [string](Get-RequiredProperty -InputObject $manifest -Name 'platform' -Context 'manifest.json')
if ($platform -cne 'windows-x64') {
    throw "Unexpected manifest platform: '$platform'."
}
$packageRoot = [string](Get-RequiredProperty -InputObject $manifest -Name 'packageRoot' -Context 'manifest.json')
Assert-SafePackageRoot -Name $packageRoot -Context 'manifest.json packageRoot'
$entryPoint = [string](Get-RequiredProperty -InputObject $manifest -Name 'entryPoint' -Context 'manifest.json')
Assert-SafeRelativePath -Path $entryPoint -Context 'manifest.json entryPoint'
if ([IO.Path]::GetExtension($entryPoint) -ine '.exe') {
    throw "Manifest entryPoint must be an .exe file: '$entryPoint'."
}
$hashAlgorithm = [string](Get-RequiredProperty -InputObject $manifest -Name 'hashAlgorithm' -Context 'manifest.json')
if ($hashAlgorithm -ine 'SHA256') {
    throw "Unsupported manifest hashAlgorithm: '$hashAlgorithm'."
}

$documents = Get-RequiredProperty -InputObject $manifest -Name 'documents' -Context 'manifest.json'
if ($null -eq $documents -or $documents -isnot [pscustomobject]) {
    throw 'manifest.json documents must be an object.'
}
$quickStartDocs = @(Get-StringArray -Value (Get-RequiredProperty -InputObject $documents -Name 'quickStart' -Context 'manifest documents') -Context 'manifest documents.quickStart')
$userGuideDocs = @(Get-StringArray -Value (Get-RequiredProperty -InputObject $documents -Name 'userGuide' -Context 'manifest documents') -Context 'manifest documents.userGuide')
$pdfDocs = @(Get-StringArray -Value (Get-RequiredProperty -InputObject $documents -Name 'pdf' -Context 'manifest documents') -Context 'manifest documents.pdf')

$manifestFilesValue = Get-RequiredProperty -InputObject $manifest -Name 'files' -Context 'manifest.json'
if ($manifestFilesValue -isnot [Array] -or @($manifestFilesValue).Count -eq 0) {
    throw 'manifest.json files must be a non-empty array.'
}

$expectedFiles = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
$manifestPaths = [Collections.Generic.List[string]]::new()
$lastManifestPath = $null
foreach ($fileRecord in @($manifestFilesValue)) {
    if ($null -eq $fileRecord -or $fileRecord -isnot [pscustomobject]) {
        throw 'manifest.json files must contain objects.'
    }
    $relative = [string](Get-RequiredProperty -InputObject $fileRecord -Name 'path' -Context 'manifest file entry')
    Assert-SafeRelativePath -Path $relative -Context 'manifest file entry'
    if ($relative -ieq 'manifest.json' -or $relative -ieq 'SHA256SUMS.txt') {
        throw "manifest.json files must not list self-referential files: $relative"
    }
    if ($expectedFiles.ContainsKey($relative)) {
        throw "manifest.json lists a duplicate file: $relative"
    }
    if ($null -ne $lastManifestPath -and
        [string]::CompareOrdinal([string]$lastManifestPath, $relative) -ge 0) {
        throw 'manifest.json files must be sorted by path using ordinal order.'
    }
    $lastManifestPath = $relative

    $sizeValue = Get-RequiredProperty -InputObject $fileRecord -Name 'size' -Context "manifest entry '$relative'"
    if ($null -eq $sizeValue -or $sizeValue -is [string] -or [double]$sizeValue -lt 0 -or
        [math]::Truncate([double]$sizeValue) -ne [double]$sizeValue) {
        throw "Invalid size for '$relative' in manifest.json."
    }
    $sha256 = [string](Get-RequiredProperty -InputObject $fileRecord -Name 'sha256' -Context "manifest entry '$relative'")
    if ($sha256 -cnotmatch '^[0-9a-f]{64}$') {
        throw "Invalid SHA-256 for '$relative' in manifest.json."
    }
    $expectedFiles.Add($relative, [pscustomobject]@{
            Size   = [int64]$sizeValue
            Sha256 = $sha256
        })
    $manifestPaths.Add($relative)
}

$expectedAllPaths = [Collections.Generic.List[string]]::new()
foreach ($path in $manifestPaths) {
    $expectedAllPaths.Add($path)
}
$expectedAllPaths.Add('manifest.json')
$expectedAllPaths.Add('SHA256SUMS.txt')
$expectedAllPaths.Sort([StringComparer]::Ordinal)

foreach ($expectedPath in $expectedAllPaths) {
    if (-not $actualFiles.ContainsKey($expectedPath)) {
        throw "Package is missing required file: $expectedPath"
    }
}
foreach ($actualPath in @($actualFiles.Keys)) {
    if (-not $expectedAllPaths.Contains($actualPath)) {
        throw "Package contains an unlisted file: $actualPath"
    }
}

foreach ($relative in $manifestPaths) {
    $expected = $expectedFiles[$relative]
    $actual = $actualFiles[$relative]
    if ([int64]$actual.Size -ne [int64]$expected.Size) {
        throw "Size mismatch for '$relative': manifest=$($expected.Size), actual=$($actual.Size)."
    }
    if ($actual.Sha256 -cne $expected.Sha256) {
        throw "SHA-256 mismatch for '$relative'."
    }
}

if (-not $textFiles.ContainsKey('SHA256SUMS.txt')) {
    throw 'Package is missing SHA256SUMS.txt.'
}
$checksumText = $textFiles['SHA256SUMS.txt'].Replace("`r`n", "`n")
if ($checksumText.EndsWith("`n", [StringComparison]::Ordinal)) {
    $checksumText = $checksumText.Substring(0, $checksumText.Length - 1)
}
$checksumLines = @($checksumText -split "`n")
$expectedChecksumPaths = [Collections.Generic.List[string]]::new()
foreach ($path in $manifestPaths) {
    $expectedChecksumPaths.Add($path)
}
$expectedChecksumPaths.Add('manifest.json')
$expectedChecksumPaths.Sort([StringComparer]::Ordinal)
if ($checksumLines.Count -ne $expectedChecksumPaths.Count) {
    throw "SHA256SUMS.txt must contain exactly $($expectedChecksumPaths.Count) entries."
}
for ($index = 0; $index -lt $checksumLines.Count; $index++) {
    $line = $checksumLines[$index]
    $match = [regex]::Match($line, '^([0-9a-fA-F]{64}) [ *](.+)$')
    if (-not $match.Success) {
        throw "Invalid SHA256SUMS.txt line $($index + 1): '$line'"
    }
    $relative = $match.Groups[2].Value
    Assert-SafeRelativePath -Path $relative -Context 'SHA256SUMS.txt'
    $expectedRelative = $expectedChecksumPaths[$index]
    if ($relative -cne $expectedRelative) {
        throw "SHA256SUMS.txt entries must be sorted and complete; expected '$expectedRelative', found '$relative'."
    }
    if (-not $actualFiles.ContainsKey($relative)) {
        throw "SHA256SUMS.txt lists a missing file: $relative"
    }
    $expectedHash = $match.Groups[1].Value.ToLowerInvariant()
    $actualHash = [string]$actualFiles[$relative].Sha256
    if ($actualHash -cne $expectedHash) {
        throw "SHA256SUMS.txt hash mismatch for '$relative'."
    }
}

$requiredPayload = @(
    $entryPoint,
    'VERSION.txt',
    'README.md',
    '快速上手.md',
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
    'assets/fonts/manifest.json'
)
foreach ($requiredPath in $requiredPayload) {
    if (-not $expectedFiles.ContainsKey($requiredPath)) {
        throw "Package manifest is missing required payload: $requiredPath"
    }
}
if ([int64]$actualFiles[$entryPoint].Size -le 0) {
    throw "Entry point is empty: $entryPoint"
}
if ([int64]$actualFiles['legal/Rust-notices.txt'].Size -le 0) {
    throw 'legal/Rust-notices.txt is empty.'
}

if ($quickStartDocs.Count -eq 0 -or $quickStartDocs -notcontains '快速上手.md') {
    throw 'manifest.json documents.quickStart must include 快速上手.md.'
}
if ($userGuideDocs.Count -eq 0 -or $userGuideDocs -notcontains 'docs/USER_GUIDE.md') {
    throw 'manifest.json documents.userGuide must include docs/USER_GUIDE.md.'
}
$documentPaths = [Collections.Generic.List[string]]::new()
foreach ($doc in @($quickStartDocs + $userGuideDocs + $pdfDocs)) {
    Assert-SafeRelativePath -Path $doc -Context 'manifest documents'
    if (-not $expectedFiles.ContainsKey($doc)) {
        throw "Document listed in manifest.json is not in package files: $doc"
    }
    if ($documentPaths.Contains($doc)) {
        throw "Document is listed more than once in manifest.json: $doc"
    }
    $documentPaths.Add($doc)
}
$pdfPathsInPackage = [Collections.Generic.List[string]]::new()
foreach ($path in $manifestPaths) {
    if ([IO.Path]::GetExtension($path) -ieq '.pdf') {
        $pdfPathsInPackage.Add($path)
    }
}
$declaredPdfPaths = [Collections.Generic.List[string]]::new()
foreach ($pdf in $pdfDocs) {
    Assert-SafeRelativePath -Path $pdf -Context 'manifest documents.pdf'
    if ([IO.Path]::GetExtension($pdf) -ine '.pdf') {
        throw "manifest documents.pdf contains a non-PDF path: $pdf"
    }
    if ($declaredPdfPaths.Contains($pdf)) {
        throw "manifest documents.pdf contains a duplicate path: $pdf"
    }
    $declaredPdfPaths.Add($pdf)
}
$declaredPdfPaths.Sort([StringComparer]::Ordinal)
if ($pdfPathsInPackage.Count -ne $declaredPdfPaths.Count) {
    throw 'manifest documents.pdf must list every included PDF and no missing PDFs.'
}
for ($index = 0; $index -lt $pdfPathsInPackage.Count; $index++) {
    if ($pdfPathsInPackage[$index] -cne $declaredPdfPaths[$index]) {
        throw 'manifest documents.pdf does not match the PDFs included in the package.'
    }
}

if (-not $textFiles.ContainsKey('VERSION.txt')) {
    throw 'Package is missing VERSION.txt.'
}
$versionLine = @($textFiles['VERSION.txt'] -split "`r?`n")[0]
$versionMatch = [regex]::Match(
    $versionLine,
    '^Zhouzhou Radio (?<version>\S+) / Windows x64 / unsigned / (?<revision>[0-9a-fA-F]+)$')
if (-not $versionMatch.Success) {
    throw "Invalid VERSION.txt format: '$versionLine'"
}
if ($versionMatch.Groups['version'].Value -cne $version) {
    throw "VERSION.txt version does not match manifest.json: '$($versionMatch.Groups['version'].Value)' vs '$version'."
}
if ($versionMatch.Groups['revision'].Value -ine $sourceRevision) {
    throw 'VERSION.txt revision does not match manifest.json.'
}

if (-not $textFiles.ContainsKey('assets/fonts/manifest.json')) {
    throw 'Package is missing assets/fonts/manifest.json.'
}
try {
    $fontEntries = @($textFiles['assets/fonts/manifest.json'] |
            ConvertFrom-Json -Depth 10 -ErrorAction Stop)
}
catch {
    throw "assets/fonts/manifest.json is not valid JSON: $($_.Exception.Message)"
}
if ($fontEntries.Count -eq 0) {
    throw 'assets/fonts/manifest.json is empty.'
}
$seenFonts = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
foreach ($fontEntry in $fontEntries) {
    if ($null -eq $fontEntry) {
        throw 'assets/fonts/manifest.json contains an empty entry.'
    }
    $fontFile = [string](Get-RequiredProperty -InputObject $fontEntry -Name 'file' -Context 'font manifest entry')
    if ([string]::IsNullOrWhiteSpace($fontFile) -or $fontFile -cne [IO.Path]::GetFileName($fontFile) -or
        $fontFile -in @('.', '..')) {
        throw "Invalid font file entry in assets/fonts/manifest.json: '$fontFile'"
    }
    if (-not $seenFonts.Add($fontFile)) {
        throw "Duplicate font file entry in assets/fonts/manifest.json: '$fontFile'"
    }
    $fontPath = "assets/fonts/$fontFile"
    if (-not $expectedFiles.ContainsKey($fontPath)) {
        throw "Font declared in assets/fonts/manifest.json is missing: $fontPath"
    }
    if ([int64]$actualFiles[$fontPath].Size -le 0) {
        throw "Packaged font is empty: $fontPath"
    }
}

$verifiedZipHash = $null
if ($isZip) {
    if ($zipTopLevelRoot -cne $packageRoot) {
        throw "ZIP top-level directory '$zipTopLevelRoot' does not match manifest packageRoot '$packageRoot'."
    }
    $expectedZipEntryNames = [Collections.Generic.List[string]]::new()
    foreach ($path in $expectedAllPaths) {
        $expectedZipEntryNames.Add("$packageRoot/$path")
    }
    if ($zipEntryNames.Count -ne $expectedZipEntryNames.Count) {
        throw 'ZIP archive entry count does not match manifest.json.'
    }
    for ($index = 0; $index -lt $expectedZipEntryNames.Count; $index++) {
        if ($zipEntryNames[$index] -cne $expectedZipEntryNames[$index]) {
            throw "ZIP entries are not in stable sorted order; expected '$($expectedZipEntryNames[$index])', found '$($zipEntryNames[$index])'."
        }
    }

    $resolvedSidecar = $null
    if (-not [string]::IsNullOrWhiteSpace($SidecarPath)) {
        $resolvedSidecar = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($SidecarPath)
        if (-not (Test-Path -LiteralPath $resolvedSidecar -PathType Leaf)) {
            throw "ZIP checksum sidecar does not exist: $resolvedSidecar"
        }
    }
    else {
        $defaultSidecar = "$resolvedPackagePath.sha256"
        if (Test-Path -LiteralPath $defaultSidecar -PathType Leaf) {
            $resolvedSidecar = $defaultSidecar
        }
        elseif ($RequireZipChecksum) {
            throw "ZIP checksum sidecar was not found: $defaultSidecar"
        }
        else {
            Write-Warning "ZIP checksum sidecar was not found: $defaultSidecar. Internal package checksums were still verified."
        }
    }

    if ($null -ne $resolvedSidecar) {
        $sidecarText = [IO.File]::ReadAllText($resolvedSidecar, [Text.Encoding]::UTF8).TrimStart([char]0xFEFF)
        $sidecarText = $sidecarText.Replace("`r`n", "`n")
        if ($sidecarText.EndsWith("`n", [StringComparison]::Ordinal)) {
            $sidecarText = $sidecarText.Substring(0, $sidecarText.Length - 1)
        }
        $sidecarLines = @($sidecarText -split "`n")
        if ($sidecarLines.Count -ne 1) {
            throw "ZIP checksum sidecar must contain exactly one entry: $resolvedSidecar"
        }
        $sidecarMatch = [regex]::Match($sidecarLines[0], '^([0-9a-fA-F]{64}) [ *](.+)$')
        if (-not $sidecarMatch.Success) {
            throw "Invalid ZIP checksum sidecar format: $resolvedSidecar"
        }
        $expectedZipHash = $sidecarMatch.Groups[1].Value.ToLowerInvariant()
        $sidecarFileName = $sidecarMatch.Groups[2].Value
        $actualZipFileName = [IO.Path]::GetFileName($resolvedPackagePath)
        if ($sidecarFileName -ine $actualZipFileName) {
            throw "ZIP checksum sidecar names '$sidecarFileName', but the archive is '$actualZipFileName'."
        }
        $verifiedZipHash = Get-FileSha256Hex -Path $resolvedPackagePath
        if ($verifiedZipHash -cne $expectedZipHash) {
            throw "ZIP SHA-256 mismatch: sidecar=$expectedZipHash, actual=$verifiedZipHash."
        }
    }
}

Write-Host "Verified package: $resolvedPackagePath"
Write-Host "Version: $version"
Write-Host "Entry point: $entryPoint"
Write-Host "Files verified: $($expectedAllPaths.Count)"
if ($null -ne $verifiedZipHash) {
    Write-Host "ZIP SHA-256: $verifiedZipHash"
}
