# PowerShell 7, Windows x64. Build only from a clean, committed checkout.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Push-Location (Join-Path $PSScriptRoot '../..')
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
try {
    $revision = git rev-parse HEAD
    if ($LASTEXITCODE -or (git status --porcelain)) { throw 'Commit release sources before packaging' }
    $env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$env:USERPROFILE=/user", "--remap-path-prefix=$PWD=/src") -join [char]31
    cargo build --locked --release -p zhouzhou-native
    if ($LASTEXITCODE) { throw 'Release build failed' }
    $metadata = cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-gnu | ConvertFrom-Json -Depth 100
    if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
    $version = ($metadata.packages | Where-Object name -eq 'zhouzhou-native').version
    $name = "zhouzhou-native-v$version-windows-x64"
    $root = Join-Path $PWD "dist/$name"
    if ((Test-Path $root) -or (Test-Path "$root.zip")) { throw 'Output exists. Choose a fresh staging directory.' }
    $legal = Join-Path $root 'legal'
    New-Item -ItemType Directory -Path $legal,"$root/assets/fonts" -Force | Out-Null
    Copy-Item target/release/zhouzhou-radio.exe $root
    Copy-Item LICENSE,THIRD_PARTY_NOTICES.md $legal
    Copy-Item README.md,快速上手.md $root
    New-Item -ItemType Directory "$root/docs" | Out-Null
    Copy-Item docs/USER_GUIDE.md,docs/KNOWN_ISSUES.md "$root/docs"
    Copy-Item LICENSE,THIRD_PARTY_NOTICES.md $root
    Copy-Item crates/desktop-ui/src/icons/LICENSE "$legal/Lucide-LICENSE.txt"
    Copy-Item assets/licenses "$root/assets/" -Recurse
    Copy-Item assets/fonts/manifest.json "$root/assets/fonts/"
    foreach ($font in (Get-Content assets/fonts/manifest.json -Raw | ConvertFrom-Json)) {
        Copy-Item -LiteralPath (Join-Path 'assets/fonts' $font.file) -Destination "$root/assets/fonts/"
    }
    # Restrict notices to resolved Windows runtime dependencies, excluding dev/build-only packages.
    $packages = cargo tree --locked -p zhouzhou-native -e normal --prefix none --format '{p}' | ForEach-Object { ($_ -split ' ')[0..1] -join ' ' } | Sort-Object -Unique
    if ($LASTEXITCODE -or !$packages) { throw 'Missing dependency tree' }
    $notices = [Text.StringBuilder]::new()
    foreach ($pkg in $metadata.packages) {
        $key = "$($pkg.name) v$($pkg.version)"
        if (!$pkg.source -or $key -notin $packages) { continue }
        $dir = Split-Path $pkg.manifest_path
        $files = @(Get-ChildItem $dir -File | Where-Object Name -Match '^(licen[cs]e|copying|notice|copyright|unlicense)')
        if ($pkg.license_file) { $files += Get-Item (Join-Path $dir $pkg.license_file) }
        if (Test-Path "$dir/LICENSES" -PathType Container) { $files += Get-ChildItem "$dir/LICENSES" -File }
        if (!$files) {
            $fallback = $pkg.name -replace '^lyon_.*$', 'lyon'
            $files = @(Get-Item "$PSScriptRoot/licenses/$fallback.txt")
        }
        if ($pkg.name -eq 'slint') { Copy-Item "$dir/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md" $legal }
        if ($pkg.name -eq 'douyin-live-sdk') { Copy-Item $files[0].FullName "$legal/douyin-live-sdk-LICENSE.txt" }
        [void]$notices.AppendLine("=== $key | $($pkg.license) | $($pkg.repository) ===")
        [void]$notices.AppendLine("Source: $($pkg.source)")
        foreach ($file in ($files | Sort-Object FullName -Unique)) {
            [void]$notices.AppendLine($file.Name).AppendLine([IO.File]::ReadAllText($file.FullName))
        }
    }
    Set-Content "$legal/Rust-notices.txt" $notices.ToString() -Encoding utf8
    Set-Content "$root/VERSION.txt" "Zhouzhou Radio $version / Windows x64 / unsigned / $revision" -Encoding utf8
    foreach ($file in Get-ChildItem $root -File -Recurse) {
        $raw = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($file.FullName)).Replace([string][char]0,'')
        if ($raw.Contains($env:USERPROFILE) -or $raw.Contains($PWD.Path)) { throw "Local path in $($file.Name)" }
    }
    Compress-Archive -LiteralPath $root -DestinationPath "$root.zip"
    $sha = (Get-FileHash "$root.zip" -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content "$root.zip.sha256" "$sha  $name.zip" -Encoding ascii
    Write-Output "$root.zip ($sha)"
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    Pop-Location
}
