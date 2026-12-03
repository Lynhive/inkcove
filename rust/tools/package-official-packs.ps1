param(
    [string]$TargetDir = (Join-Path $PSScriptRoot '../target'),
    [string]$OutputDir = (Join-Path $PSScriptRoot '../../release/official-packs'),
    [string]$Version,
    [string]$AppBinaryPath,
    [string]$PythonArchivePath,
    [string]$SdkOutputPath,
    [switch]$KeepStaging,
    [switch]$IncludePythonRuntime
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

$repoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$TargetDir = [IO.Path]::GetFullPath($TargetDir)
if (-not [IO.Path]::IsPathRooted($OutputDir)) {
    $OutputDir = Join-Path $repoRoot $OutputDir
}
$OutputDir = [IO.Path]::GetFullPath($OutputDir)
$obsoletePackFiles = @('mochi-ai', 'agenda', 'peers') | ForEach-Object {
    Join-Path $OutputDir "inkcove-pack-$_.zip"
    Join-Path $OutputDir "inkcove-pack-$_.zip.sha256"
}
$existingObsoletePackFiles = @($obsoletePackFiles | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf })
if ($existingObsoletePackFiles.Count -gt 0) {
    throw "Refusing to reuse an official-packs output directory containing retired artifacts: $($existingObsoletePackFiles -join ', ')"
}
if ([string]::IsNullOrWhiteSpace($SdkOutputPath)) {
    $SdkOutputPath = Join-Path (Split-Path -Parent $OutputDir) 'inkcove-sdk-tools.zip'
} elseif (-not [IO.Path]::IsPathRooted($SdkOutputPath)) {
    $SdkOutputPath = Join-Path $repoRoot $SdkOutputPath
}
$SdkOutputPath = [IO.Path]::GetFullPath($SdkOutputPath)

if ([string]::IsNullOrWhiteSpace($Version)) {
    $metadata = cargo metadata --manifest-path (Join-Path $repoRoot 'rust/Cargo.toml') --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the release version from Cargo metadata.' }
    $Version = $metadata.packages | Where-Object { $_.name -eq 'mochi-app' } | Select-Object -ExpandProperty version -First 1
}
if ($Version -notmatch '^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$') {
    throw "Version '$Version' is not a valid release version."
}

if ([string]::IsNullOrWhiteSpace($AppBinaryPath)) {
    $AppBinaryPath = Join-Path $TargetDir 'release/Inkcove.exe'
} elseif (-not [IO.Path]::IsPathRooted($AppBinaryPath)) {
    $AppBinaryPath = Join-Path $repoRoot $AppBinaryPath
}
$AppBinaryPath = [IO.Path]::GetFullPath($AppBinaryPath)
if (-not (Test-Path -LiteralPath $AppBinaryPath -PathType Leaf)) {
    throw "Application binary not found for pack version verification: $AppBinaryPath"
}

function Remove-VerifiedTempTree {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$ExpectedNamePattern
    )

    $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\', '/')
    $fullPath = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
    if ((Split-Path -Parent $fullPath).TrimEnd('\', '/') -ine $tempRoot -or
        (Split-Path -Leaf $fullPath) -notmatch $ExpectedNamePattern) {
        throw "Refusing to clean an unverified temporary directory: $fullPath"
    }

    $items = @(Get-ChildItem -LiteralPath $fullPath -Force -Recurse)
    if (@($items | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Count -gt 0) {
        throw "Refusing to clean a temporary directory containing links: $fullPath"
    }
    foreach ($file in @($items | Where-Object { -not $_.PSIsContainer } | Sort-Object FullName)) {
        Remove-Item -LiteralPath $file.FullName -ErrorAction Stop
    }
    foreach ($directory in @($items | Where-Object { $_.PSIsContainer } | Sort-Object { $_.FullName.Length } -Descending)) {
        Remove-Item -LiteralPath $directory.FullName -ErrorAction Stop
    }
    if (@(Get-ChildItem -LiteralPath $fullPath -Force).Count -ne 0) {
        throw "Temporary directory contains unexpected files; retained at $fullPath"
    }
    Remove-Item -LiteralPath $fullPath -ErrorAction Stop
    if (Test-Path -LiteralPath $fullPath) {
        throw "Temporary directory remains after cleanup: $fullPath"
    }
}

function Assert-StandaloneAppVersion {
    param(
        [Parameter(Mandatory = $true)][string]$AppPath,
        [Parameter(Mandatory = $true)][string]$ExpectedVersion
    )

    # Inkcove is a GUI-subsystem executable. Pipe stdout so PowerShell waits for it.
    $raw = (& $AppPath --distribution-info | Out-String).Trim()
    $exitCode = $LASTEXITCODE
    if ($exitCode -ne 0) {
        throw "Application --distribution-info failed with exit code $exitCode."
    }
    try {
        $info = $raw | ConvertFrom-Json
    } catch {
        throw "Application --distribution-info did not return valid JSON: $raw"
    }
    if ($info.version -ne $ExpectedVersion) {
        throw "Pack version $ExpectedVersion does not match application --distribution-info version '$($info.version)'."
    }
    if ($info.channel -ne 'standalone') {
        throw "Official standalone packs require a standalone app build; --distribution-info reported '$($info.channel)'."
    }
}

function Get-StagePayloadHashes {
    param([Parameter(Mandatory = $true)][string]$StageDir)

    $rootFull = (Resolve-Path -LiteralPath $StageDir).Path.TrimEnd('\', '/')
    $items = @(Get-ChildItem -LiteralPath $rootFull -Recurse -Force)
    if (@($items | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Count -gt 0) {
        throw "Pack stage contains a link or junction: $rootFull"
    }
    $files = @($items | Where-Object { -not $_.PSIsContainer } | Sort-Object FullName)
    if ($files.Count -eq 0) { throw "Pack stage contains no files: $rootFull" }

    $hashes = [ordered]@{}
    foreach ($file in $files) {
        $relativeName = $file.FullName.Substring($rootFull.Length + 1).Replace('\', '/')
        if ([string]::IsNullOrWhiteSpace($relativeName) -or $relativeName.StartsWith('/') -or $relativeName.Contains('../')) {
            throw "Invalid relative payload path in pack stage: $relativeName"
        }
        if ($hashes.Contains($relativeName)) { throw "Duplicate pack payload path: $relativeName" }
        $hashes.Add($relativeName, (Get-FileHash -Algorithm SHA256 -LiteralPath $file.FullName).Hash.ToLowerInvariant())
    }
    return ,$hashes
}

function Get-ZipPayloadHashes {
    param([Parameter(Mandatory = $true)][string]$ZipPath)

    $archive = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
    try {
        $hashes = [ordered]@{}
        $seen = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::Ordinal)
        foreach ($entry in $archive.Entries) {
            if ($entry.FullName.EndsWith('/')) { throw "Unexpected directory entry in official pack: $($entry.FullName)" }
            if (-not $seen.Add($entry.FullName)) { throw "Duplicate ZIP payload path: $($entry.FullName)" }
            $stream = $entry.Open()
            $sha = [Security.Cryptography.SHA256]::Create()
            try {
                $hash = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '').ToLowerInvariant()
            }
            finally {
                $stream.Dispose()
                $sha.Dispose()
            }
            $hashes.Add($entry.FullName, $hash)
        }
        return ,$hashes
    }
    finally {
        $archive.Dispose()
    }
}

function Assert-PayloadMapsEqual {
    param(
        [Parameter(Mandatory = $true)]$Expected,
        [Parameter(Mandatory = $true)]$Actual,
        [Parameter(Mandatory = $true)][string]$Description
    )

    $expectedNames = @($Expected.Keys | Sort-Object -CaseSensitive)
    $actualNames = @($Actual.Keys | Sort-Object -CaseSensitive)
    if ((Compare-Object -ReferenceObject $expectedNames -DifferenceObject $actualNames -CaseSensitive).Count -gt 0) {
        throw "$Description contains a different set of payload files."
    }
    foreach ($name in $expectedNames) {
        if ($Expected[$name] -cne $Actual[$name]) {
            throw "$Description payload hash mismatch for '$name'."
        }
    }
}

function New-CleanZipFromStage {
    param(
        [Parameter(Mandatory = $true)][string]$StageDir,
        [Parameter(Mandatory = $true)][string]$ZipPath
    )

    $rootFull = (Resolve-Path -LiteralPath $StageDir).Path.TrimEnd('\', '/')
    $stream = [System.IO.File]::Open($ZipPath, [System.IO.FileMode]::Create, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
    try {
        $archive = New-Object System.IO.Compression.ZipArchive($stream, [System.IO.Compression.ZipArchiveMode]::Create, $false)
        try {
            $files = @(Get-ChildItem -LiteralPath $rootFull -File -Recurse -Force | Sort-Object FullName)
            foreach ($file in $files) {
                $relativeName = $file.FullName.Substring($rootFull.Length + 1).Replace('\', '/')
                [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                    $archive,
                    $file.FullName,
                    $relativeName,
                    [System.IO.Compression.CompressionLevel]::Optimal
                ) | Out-Null
            }
        }
        finally {
            $archive.Dispose()
        }
    }
    finally {
        $stream.Dispose()
    }
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $ZipPath).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$ZipPath.sha256", "$hash  $(Split-Path -Leaf $ZipPath)`n", [Text.Encoding]::ASCII)
    return $hash
}

$releaseDir = Join-Path $TargetDir 'release'
Assert-StandaloneAppVersion `
    -AppPath $AppBinaryPath `
    -ExpectedVersion $Version
$packDefs = @(
    @{
        Id       = 'automations'
        Title    = 'Automations'
        Binaries = @('inkcove-workflow.exe')
    },
    @{
        Id       = 'pomodoro'
        Title    = 'Pomodoro'
        Binaries = @()
    },
    @{
        Id       = 'desktop-cards'
        Title    = 'Desktop Magnetic Cards'
        Binaries = @()
    }
)

foreach ($bin in @('inkcove-workflow.exe', 'inkcove-plugin.exe', 'inkcove-community.exe')) {
    $full = Join-Path $releaseDir $bin
    if (-not (Test-Path -LiteralPath $full -PathType Leaf)) {
        throw "Required release artifact missing for pack generation: $full"
    }
}

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$sdkParent = Split-Path -Parent $SdkOutputPath
if (-not (Test-Path -LiteralPath $sdkParent -PathType Container)) {
    New-Item -ItemType Directory -Force -Path $sdkParent | Out-Null
}
$tempBase = Join-Path ([IO.Path]::GetTempPath()) ("inkcove-packs-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tempBase | Out-Null
$completed = $false

try {
    $manifestEntries = @()
    foreach ($pack in $packDefs) {
        $packId = $pack.Id
        $packStage = Join-Path $tempBase $packId
        New-Item -ItemType Directory -Path $packStage | Out-Null

        foreach ($bin in $pack.Binaries) {
            Copy-Item -LiteralPath (Join-Path $releaseDir $bin) -Destination (Join-Path $packStage $bin)
        }

        if ($packId -eq 'automations' -and ($IncludePythonRuntime -or -not [string]::IsNullOrWhiteSpace($PythonArchivePath))) {
            & (Join-Path $PSScriptRoot 'prepare-python-runtime.ps1') -Destination (Join-Path $packStage 'runtime/python') -ArchivePath $PythonArchivePath
            if (-not (Test-Path -LiteralPath (Join-Path $packStage 'runtime/python/python.exe') -PathType Leaf)) {
                throw 'Bundled Python missing for automations pack.'
            }
        }

        $packMeta = [ordered]@{
            id       = $packId
            title    = $pack.Title
            version  = $Version
            binaries = $pack.Binaries
        } | ConvertTo-Json -Depth 4
        $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
        [IO.File]::WriteAllText((Join-Path $packStage 'manifest.json'), "$packMeta`n", $utf8NoBom)

        $archiveName = "inkcove-pack-$packId.zip"
        $zipPath = Join-Path $OutputDir $archiveName
        $payloadHashes = Get-StagePayloadHashes -StageDir $packStage
        $sha256 = New-CleanZipFromStage -StageDir $packStage -ZipPath $zipPath
        $actualPayloadHashes = Get-ZipPayloadHashes -ZipPath $zipPath
        Assert-PayloadMapsEqual -Expected $payloadHashes -Actual $actualPayloadHashes -Description $archiveName
        $sizeBytes = (Get-Item -LiteralPath $zipPath).Length

        $manifestEntries += [ordered]@{
            id        = $packId
            version   = $Version
            archive   = $archiveName
            sizeBytes = $sizeBytes
            sha256    = $sha256
            files     = $payloadHashes
        }
        Write-Host ("Packaged {0} ({1:N1} KB, sha256={2})" -f $archiveName, ($sizeBytes / 1KB), $sha256)
    }

    $catalog = [ordered]@{
        version = $Version
        packs   = $manifestEntries
    } | ConvertTo-Json -Depth 8
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [IO.File]::WriteAllText((Join-Path $OutputDir 'packs-manifest.json'), "$catalog`n", $utf8NoBom)

    # SDK tools are published beside the pack catalog and are deliberately excluded from the installer catalog.
    $sdkStage = Join-Path $tempBase 'sdk-tools'
    New-Item -ItemType Directory -Path $sdkStage | Out-Null
    foreach ($tool in @('inkcove-plugin.exe', 'inkcove-community.exe')) {
        Copy-Item -LiteralPath (Join-Path $releaseDir $tool) -Destination (Join-Path $sdkStage $tool)
    }
    $sdkHash = New-CleanZipFromStage -StageDir $sdkStage -ZipPath $SdkOutputPath
    $sdkSize = (Get-Item -LiteralPath $SdkOutputPath).Length
    Write-Host ("Packaged SDK tools {0} ({1:N1} KB, sha256={2})" -f $SdkOutputPath, ($sdkSize / 1KB), $sdkHash)
    $completed = $true
}
finally {
    if ($completed -and -not $KeepStaging) {
        Remove-VerifiedTempTree -Path $tempBase -ExpectedNamePattern '^inkcove-packs-[0-9a-f]{32}$'
    } elseif ($completed) {
        Write-Host "Pack staging retained: $tempBase"
    } else {
        Write-Warning "Pack generation failed; retained staging files for inspection: $tempBase"
    }
}

