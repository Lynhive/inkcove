param(
    [string]$BinaryPath,
    [string]$TargetDir = (Join-Path $PSScriptRoot '../target'),
    [string]$OutputDir = (Join-Path $PSScriptRoot '../../release'),
    [string]$Version,
    [string]$InnoSetupCompiler,
    [string]$PythonArchivePath,
    [switch]$IncludePythonRuntime,
    [string]$WebClipperDirectory = (Join-Path $PSScriptRoot '../../browser-extension/dist'),
    [string]$WebClipperArchivePath,
    [string]$UpdateNotes,
    [string]$UpdateSignaturePath,
    [switch]$RequireUpdateSignature,
    [switch]$KeepStaging,
    [switch]$UseBuiltBinaries
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$projectLicenseSource = Join-Path $repoRoot 'LICENSE'
if (-not (Test-Path -LiteralPath $projectLicenseSource -PathType Leaf)) {
    throw "Project license not found: $projectLicenseSource"
}
$TargetDir = [IO.Path]::GetFullPath($TargetDir)

if ([string]::IsNullOrWhiteSpace($Version)) {
    $metadata = cargo metadata --manifest-path (Join-Path $repoRoot 'rust/Cargo.toml') --no-deps --format-version 1 | ConvertFrom-Json
    $Version = $metadata.packages | Where-Object { $_.name -eq 'mochi-app' } | Select-Object -ExpandProperty version -First 1
}

if ($Version -notmatch '^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$') {
    throw "Version '$Version' is not a valid release version."
}

Push-Location $repoRoot
try {
    & node scripts/generate-icons.mjs
    if ($LASTEXITCODE -ne 0) { throw 'Icon generation failed.' }

    $existingApp = -not [string]::IsNullOrWhiteSpace($BinaryPath)
    if (-not $UseBuiltBinaries) {
        & (Join-Path $PSScriptRoot 'build-release-binaries.ps1') -TargetDir $TargetDir -SkipApp:$existingApp
    }
    if (-not $existingApp) {
        $BinaryPath = Join-Path $TargetDir 'release/Inkcove.exe'
    }
}
finally {
    Pop-Location
}

if (-not [System.IO.Path]::IsPathRooted($BinaryPath)) {
    $BinaryPath = Join-Path $repoRoot $BinaryPath
}
$BinaryPath = (Resolve-Path -LiteralPath $BinaryPath).Path
if (-not (Test-Path -LiteralPath $BinaryPath -PathType Leaf)) {
    throw "Application binary not found: $BinaryPath"
}
$distributionInfo = (& $BinaryPath --distribution-info | Out-String | ConvertFrom-Json)
if ($LASTEXITCODE -ne 0 -or $distributionInfo.channel -ne 'standalone' -or $distributionInfo.version -ne $Version) {
    throw 'The application binary does not match the standalone installer version.'
}
if ($null -eq $distributionInfo.PSObject.Properties['compiledUpdatePublicKey']) {
    throw 'The application binary must report its compiled update public key.'
}
$compiledUpdatePublicKey = [string]$distributionInfo.compiledUpdatePublicKey
$publishPublicKey = if ([string]::IsNullOrWhiteSpace($compiledUpdatePublicKey)) { $env:INKCOVE_UPDATE_PUBLIC_KEY } else { $compiledUpdatePublicKey }
$requirePublishSignature = $RequireUpdateSignature -or -not [string]::IsNullOrWhiteSpace($compiledUpdatePublicKey)

if ([string]::IsNullOrWhiteSpace($InnoSetupCompiler)) {
    $programFilesX86 = [Environment]::GetFolderPath('ProgramFilesX86')
    $programFiles = [Environment]::GetFolderPath('ProgramFiles')
    $candidates = @(
        (Get-Command 'ISCC.exe' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -First 1),
        (Join-Path $programFilesX86 'Inno Setup 6\ISCC.exe'),
        (Join-Path $programFilesX86 'Inno Setup 7\ISCC.exe'),
        (Join-Path $programFiles 'Inno Setup 6\ISCC.exe'),
        (Join-Path $programFiles 'Inno Setup 7\ISCC.exe')
    ) | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) }
    $InnoSetupCompiler = $candidates | Select-Object -First 1
}

if ([string]::IsNullOrWhiteSpace($InnoSetupCompiler) -or -not (Test-Path -LiteralPath $InnoSetupCompiler -PathType Leaf)) {
    throw 'Inno Setup 6 or newer is required. Install it from https://jrsoftware.org/isinfo.php and run this command again.'
}
$InnoSetupCompiler = (Resolve-Path -LiteralPath $InnoSetupCompiler).Path

if (-not [IO.Path]::IsPathRooted($OutputDir)) {
    $OutputDir = Join-Path $repoRoot $OutputDir
}
$OutputDir = [IO.Path]::GetFullPath($OutputDir)
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$officialPacksOutput = Join-Path $OutputDir 'official-packs'
$sdkOutput = Join-Path $OutputDir 'inkcove-sdk-tools.zip'
$retiredPackArtifacts = @('mochi-ai', 'agenda', 'peers') | ForEach-Object {
    Join-Path $officialPacksOutput "inkcove-pack-$_.zip"
    Join-Path $officialPacksOutput "inkcove-pack-$_.zip.sha256"
}
if (@($retiredPackArtifacts | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf }).Count -gt 0) {
    $officialPacksOutput = Join-Path $OutputDir "official-packs-$Version"
    $sdkOutput = Join-Path $OutputDir "inkcove-sdk-tools-$Version.zip"
}
& (Join-Path $PSScriptRoot 'package-official-packs.ps1') `
    -TargetDir $TargetDir `
    -OutputDir $officialPacksOutput `
    -Version $Version `
    -AppBinaryPath $BinaryPath `
    -SdkOutputPath $sdkOutput `
    -PythonArchivePath $PythonArchivePath `
    -KeepStaging:$KeepStaging `
    -IncludePythonRuntime:$IncludePythonRuntime
if (-not $?) { throw 'Official pack packaging failed.' }

$packCatalogPath = Join-Path $officialPacksOutput 'packs-manifest.json'
if (-not (Test-Path -LiteralPath $packCatalogPath -PathType Leaf)) {
    throw "Official pack catalog missing: $packCatalogPath"
}
$packCatalog = Get-Content -LiteralPath $packCatalogPath -Raw | ConvertFrom-Json
if ($packCatalog.version -ne $Version) { throw 'Official pack catalog version does not match the installer version.' }
$expectedPackIds = @('automations', 'pomodoro', 'desktop-cards')
$catalogPackIds = @($packCatalog.packs | ForEach-Object { [string]$_.id })
if ((Compare-Object -ReferenceObject $expectedPackIds -DifferenceObject $catalogPackIds -CaseSensitive).Count -gt 0 -or
    $catalogPackIds.Count -ne $expectedPackIds.Count) {
    throw 'Official pack catalog does not contain exactly the three expected packs.'
}

$stage = Join-Path ([System.IO.Path]::GetTempPath()) ("mochi-package-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $stage | Out-Null
$packageCreated = $false

try {
    Copy-Item -LiteralPath $projectLicenseSource -Destination (Join-Path $stage 'LICENSE')
    Copy-Item -LiteralPath $BinaryPath -Destination (Join-Path $stage 'Inkcove.exe')
    Copy-Item -LiteralPath (Join-Path $TargetDir 'release/inkcove-mcp.exe') -Destination $stage
    Copy-Item -LiteralPath (Join-Path $TargetDir 'release/inkcove-clipper-host.exe') -Destination $stage
    Copy-Item -LiteralPath (Join-Path $repoRoot 'build/icon.ico') -Destination (Join-Path $stage 'Inkcove.ico')
    $licensesSource = Join-Path (Split-Path -Parent $BinaryPath) 'licenses'
    if (-not (Test-Path -LiteralPath $licensesSource -PathType Container)) {
        throw "Bundled license directory not found: $licensesSource"
    }
    Copy-Item -LiteralPath $licensesSource -Destination (Join-Path $stage 'licenses') -Recurse
    $extDistSource = $WebClipperDirectory
    if (Test-Path -LiteralPath (Join-Path $extDistSource 'manifest.json') -PathType Leaf) {
        New-Item -ItemType Directory -Force -Path (Join-Path $stage 'resources') | Out-Null
        Copy-Item -LiteralPath $extDistSource -Destination (Join-Path $stage 'resources/browser-extension') -Recurse
    }

    $stagedOfficialPacks = Join-Path $stage 'official-packs'
    New-Item -ItemType Directory -Path $stagedOfficialPacks | Out-Null
    Copy-Item -LiteralPath $packCatalogPath -Destination $stagedOfficialPacks
    foreach ($packEntry in $packCatalog.packs) {
        $archiveName = [string]$packEntry.archive
        if ([IO.Path]::GetFileName($archiveName) -cne $archiveName -or $archiveName -cne "inkcove-pack-$($packEntry.id).zip") {
            throw "Unsafe or unexpected official pack archive name in catalog: $archiveName"
        }
        if ($packEntry.version -ne $Version -or $packEntry.sizeBytes -le 0 -or $packEntry.sha256 -notmatch '^[a-fA-F0-9]{64}$') {
            throw "Invalid version or integrity metadata for official pack '$($packEntry.id)'."
        }
        $archivePath = Join-Path $officialPacksOutput $archiveName
        if (-not (Test-Path -LiteralPath $archivePath -PathType Leaf)) { throw "Official pack archive missing: $archivePath" }
        $archiveItem = Get-Item -LiteralPath $archivePath
        if ($archiveItem.Length -ne [long]$packEntry.sizeBytes) { throw "Official pack size mismatch: $archiveName" }
        $archiveHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $archivePath).Hash.ToLowerInvariant()
        if ($archiveHash -cne ([string]$packEntry.sha256).ToLowerInvariant()) { throw "Official pack SHA-256 mismatch: $archiveName" }
        Copy-Item -LiteralPath $archivePath -Destination $stagedOfficialPacks
    }

    & (Join-Path $PSScriptRoot 'verify-release-binaries.ps1') -Directory $stage -Distribution standalone -BaseOnly

    $env:MOCHI_PACKAGE_VERSION = $Version
    $env:MOCHI_PACKAGE_STAGE = $stage
    $env:MOCHI_PACKAGE_OUTPUT = $OutputDir
    & $InnoSetupCompiler (Join-Path $repoRoot 'rust/installer/Inkcove.iss')
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup compilation failed.' }
    $expectedInstaller = Join-Path $OutputDir "Inkcove-$Version-x64-Setup.exe"
    if (-not (Test-Path -LiteralPath $expectedInstaller -PathType Leaf)) { throw "Installer was not produced: $expectedInstaller" }
    $packageCreated = $true
}
finally {
    Remove-Item Env:MOCHI_PACKAGE_VERSION -ErrorAction SilentlyContinue
    Remove-Item Env:MOCHI_PACKAGE_STAGE -ErrorAction SilentlyContinue
    Remove-Item Env:MOCHI_PACKAGE_OUTPUT -ErrorAction SilentlyContinue
    if ($packageCreated -and $KeepStaging) {
        Write-Host "Installer staging retained: $stage"
    } elseif ($packageCreated -and (Test-Path -LiteralPath $stage -PathType Container)) {
        $verifiedStage = [IO.Path]::GetFullPath($stage).TrimEnd('\', '/')
        $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\', '/')
        if ((Split-Path -Parent $verifiedStage).TrimEnd('\', '/') -ine $tempRoot -or
            (Split-Path -Leaf $verifiedStage) -notmatch '^mochi-package-[0-9a-f]{32}$') {
            throw "Refusing cleanup outside verified package staging directory: $verifiedStage"
        }
        $stageItems = @(Get-ChildItem -LiteralPath $verifiedStage -Force -Recurse)
        if (@($stageItems | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Count -gt 0) {
            throw "Refusing to clean package staging directory containing links: $verifiedStage"
        }
        foreach ($stageFile in @($stageItems | Where-Object { -not $_.PSIsContainer } | Sort-Object FullName)) {
            Remove-Item -LiteralPath $stageFile.FullName -ErrorAction Stop
        }
        foreach ($stageDirectory in @($stageItems | Where-Object { $_.PSIsContainer } | Sort-Object { $_.FullName.Length } -Descending)) {
            Remove-Item -LiteralPath $stageDirectory.FullName -ErrorAction Stop
        }
        if (@(Get-ChildItem -LiteralPath $verifiedStage -Force).Count -ne 0) {
            throw "Package staging directory contains unexpected files: $verifiedStage"
        }
        Remove-Item -LiteralPath $verifiedStage -ErrorAction Stop
        if (Test-Path -LiteralPath $verifiedStage) { throw "Package staging directory remains: $verifiedStage" }
    } elseif (Test-Path -LiteralPath $stage -PathType Container) {
        Write-Warning "Installer packaging failed; retained staging directory for inspection: $stage"
    }
}

$installer = Join-Path $OutputDir "Inkcove-$Version-x64-Setup.exe"
if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) {
    throw "Installer was not produced: $installer"
}

$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $installer).Hash.ToLowerInvariant()
[System.IO.File]::WriteAllText("$installer.sha256", "$hash  $(Split-Path -Leaf $installer)`n", [System.Text.Encoding]::ASCII)

Write-Host "Installer: $installer"
Write-Host "SHA-256:  $hash"
Write-Host "Official packs: $officialPacksOutput"

& (Join-Path $PSScriptRoot 'prepare-publish-artifacts.ps1') `
    -InstallerPath $installer `
    -WebClipperArchivePath $WebClipperArchivePath `
    -OutputDir (Join-Path $OutputDir 'publish') `
    -Version $Version `
    -Notes $UpdateNotes `
    -SignaturePath $UpdateSignaturePath `
    -PublicKey $publishPublicKey `
    -RequireSignature:$requirePublishSignature
if (-not $?) { throw 'Publish artifact preparation failed.' }

# 不运行 UPX 等可执行文件压缩工具：它们几乎不能保护 Rust 代码，
# 却更容易触发 Windows Defender 或 SmartScreen。
# 发布配置会去除符号、启用 LTO，并省略调试产物。
