param(
    [Parameter(Mandatory = $true)][string]$InstallerPath,
    [string]$WebClipperArchivePath,
    [string]$OutputDir = (Join-Path $PSScriptRoot '../../release/publish'),
    [string]$Version,
    [string]$Notes,
    [string]$SignaturePath,
    [string]$PublicKey = $env:INKCOVE_UPDATE_PUBLIC_KEY,
    [switch]$RequireSignature
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
if ([string]::IsNullOrWhiteSpace($Version)) {
    $Version = [string](Get-Content -LiteralPath (Join-Path $repoRoot 'package.json') -Raw | ConvertFrom-Json).version
}
if ($Version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') {
    throw "Publish artifacts require a stable release version: $Version"
}
$installerName = "Inkcove-$Version-x64-Setup.exe"
$InstallerPath = (Resolve-Path -LiteralPath $InstallerPath).Path
if ([IO.Path]::GetFileName($InstallerPath) -cne $installerName) {
    throw "Expected final installer named $installerName"
}
$installerItem = Get-Item -LiteralPath $InstallerPath
if ($installerItem.PSIsContainer -or $installerItem.Length -lt 64 -or $installerItem.Length -gt 512MB) {
    throw 'Installer must be a nonempty Windows executable no larger than 512 MiB.'
}
$installerStream = [IO.File]::OpenRead($InstallerPath)
try {
    $reader = [IO.BinaryReader]::new($installerStream)
    if ($reader.ReadUInt16() -ne 0x5a4d) { throw 'Installer has no DOS executable header.' }
    $installerStream.Position = 60
    $peOffset = $reader.ReadUInt32()
    if ($peOffset -lt 64 -or $peOffset -gt $installerItem.Length - 6) { throw 'Installer has an invalid PE header offset.' }
    $installerStream.Position = $peOffset
    if ($reader.ReadUInt32() -ne 0x00004550) { throw 'Installer has no PE executable header.' }
} finally {
    $installerStream.Dispose()
}
$installerHash = (Get-FileHash -LiteralPath $InstallerPath -Algorithm SHA256).Hash.ToLowerInvariant()

if ([string]::IsNullOrWhiteSpace($WebClipperArchivePath)) {
    $WebClipperArchivePath = Join-Path $repoRoot "browser-extension/artifacts/inkcove-web-clipper-chrome-$Version.zip"
}
$WebClipperArchivePath = (Resolve-Path -LiteralPath $WebClipperArchivePath).Path
if (-not (Test-Path -LiteralPath $WebClipperArchivePath -PathType Leaf)) { throw 'Web clipper archive is missing.' }
Add-Type -AssemblyName System.IO.Compression.FileSystem
$clipperZip = [IO.Compression.ZipFile]::OpenRead($WebClipperArchivePath)
try {
    $manifestEntry = $clipperZip.GetEntry('manifest.json')
    if ($null -eq $manifestEntry -or $manifestEntry.Length -gt 1MB) { throw 'Web clipper ZIP must contain its root manifest.json.' }
    $manifestReader = [IO.StreamReader]::new($manifestEntry.Open())
    try { $clipperManifest = $manifestReader.ReadToEnd() | ConvertFrom-Json }
    finally { $manifestReader.Dispose() }
    if ($clipperManifest.version -cne $Version -or $clipperManifest.manifest_version -ne 3) {
        throw 'Web clipper ZIP version must match the release and use extension manifest version 3.'
    }
} finally {
    $clipperZip.Dispose()
}
$clipperHash = (Get-FileHash -LiteralPath $WebClipperArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
$clipperSize = (Get-Item -LiteralPath $WebClipperArchivePath).Length

# Preserve the existing detached-signature text and its canonical payload format.
if ([string]::IsNullOrWhiteSpace($SignaturePath) -and (Test-Path -LiteralPath "$InstallerPath.sig" -PathType Leaf)) {
    $SignaturePath = "$InstallerPath.sig"
}
$signatureText = $null
if (-not [string]::IsNullOrWhiteSpace($SignaturePath)) {
    $SignaturePath = (Resolve-Path -LiteralPath $SignaturePath).Path
    if ((Get-Item -LiteralPath $SignaturePath).Length -gt 16KB) { throw 'Detached update signature is too large.' }
    $signatureText = [IO.File]::ReadAllText($SignaturePath)
}
$hasPublicKey = -not [string]::IsNullOrWhiteSpace($PublicKey)
if (($RequireSignature -or $hasPublicKey) -and $null -eq $signatureText) {
    throw 'This release requires an existing Ed25519 installer signature.'
}
if ($null -ne $signatureText) {
    if (-not $hasPublicKey) { throw 'An Ed25519 public key is required to validate the supplied installer signature.' }
    $signatureLine = @($signatureText -split '\r?\n' | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith('#') }) | Select-Object -First 1
    try {
        $keyBytes = [Convert]::FromBase64String($PublicKey.Trim())
        $signatureBytes = [Convert]::FromBase64String($signatureLine)
    } catch { throw 'Ed25519 public key or detached signature is not valid Base64.' }
    if ($keyBytes.Length -ne 32 -or $signatureBytes.Length -ne 64) { throw 'Ed25519 public key or detached signature has an invalid length.' }
    $verification = @{
        key = $PublicKey.Trim()
        signature = $signatureLine
        payload = "inkcove-release-v1`n$installerName`n$installerHash`n"
    } | ConvertTo-Json -Compress
    $verifyScript = @'
const { createPublicKey, verify } = require('node:crypto');
let input = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', chunk => input += chunk);
process.stdin.on('end', () => {
  try {
    const record = JSON.parse(input);
    const key = createPublicKey({key: Buffer.concat([
      Buffer.from('302a300506032b6570032100', 'hex'), Buffer.from(record.key, 'base64')
    ]), format: 'der', type: 'spki'});
    if (!verify(null, Buffer.from(record.payload, 'utf8'), key, Buffer.from(record.signature, 'base64')))
      throw new Error('Ed25519 signature does not match the final installer');
  } catch (error) { process.stderr.write(error.message + '\n'); process.exitCode = 1; }
});
'@
    $verification | & node -e $verifyScript
    if ($LASTEXITCODE -ne 0) { throw 'Ed25519 installer signature verification failed.' }
}

$installerMetadata = [ordered]@{
    url = "https://download.inkcove.org/releases/$Version/$installerName"
    size = [long]$installerItem.Length
    sha256 = $installerHash
}
if ($null -ne $signatureText) { $installerMetadata.signature = $signatureText }
$manifest = [ordered]@{ schemaVersion = 1; version = $Version }
if (-not [string]::IsNullOrWhiteSpace($Notes)) { $manifest.notes = $Notes }
$manifest.installer = $installerMetadata
$manifestText = ($manifest | ConvertTo-Json -Depth 5) + "`n"
if ([Text.Encoding]::UTF8.GetByteCount($manifestText) -gt 64KB) {
    throw 'Update manifest exceeds the 64 KiB client limit. Shorten the release notes.'
}

if (-not [IO.Path]::IsPathRooted($OutputDir)) { $OutputDir = Join-Path $repoRoot $OutputDir }
$OutputDir = [IO.Path]::GetFullPath($OutputDir)
$versionedInstaller = Join-Path $OutputDir "r2/releases/$Version/$installerName"
$stableInstaller = Join-Path $OutputDir 'r2/inkcove.exe'
$clipperDestination = Join-Path $OutputDir 'r2/inkcove.zip'
$legacyClipperDestination = Join-Path $OutputDir 'r2/inkcove.vsix'
$manifestPath = Join-Path $OutputDir 'pages/updates/latest.json'
$headersPath = Join-Path $OutputDir 'pages/_headers'

function Assert-NoLinkedPath([string]$Path) {
    $candidate = [IO.Path]::GetFullPath($Path)
    while ($candidate) {
        if (Test-Path -LiteralPath $candidate) {
            $item = Get-Item -LiteralPath $candidate -Force
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Publish paths cannot contain links: $candidate" }
        }
        $parent = [IO.Path]::GetDirectoryName($candidate)
        if ($parent -eq $candidate) { break }
        $candidate = $parent
    }
}
foreach ($destination in @($versionedInstaller, $stableInstaller, $clipperDestination, $legacyClipperDestination, $manifestPath, $headersPath)) {
    Assert-NoLinkedPath $destination
    if (Test-Path -LiteralPath $destination -PathType Container) { throw "Publish file path is a directory: $destination" }
}
# Check the immutable object before touching either mutable alias or the manifest.
if (Test-Path -LiteralPath $versionedInstaller -PathType Leaf) {
    $existing = Get-Item -LiteralPath $versionedInstaller
    $existingHash = (Get-FileHash -LiteralPath $versionedInstaller -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($existing.Length -ne $installerItem.Length -or $existingHash -cne $installerHash) {
        throw "Refusing to overwrite an immutable release object with different bytes: $versionedInstaller"
    }
}
foreach ($directory in @((Split-Path -Parent $versionedInstaller), (Split-Path -Parent $manifestPath))) {
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
}
if (-not (Test-Path -LiteralPath $versionedInstaller -PathType Leaf)) {
    [IO.File]::Copy($InstallerPath, $versionedInstaller, $false)
}
[IO.File]::Copy($InstallerPath, $stableInstaller, $true)
[IO.File]::Copy($WebClipperArchivePath, $clipperDestination, $true)
# Keep the old download URL working for previously distributed links and clients.
[IO.File]::Copy($WebClipperArchivePath, $legacyClipperDestination, $true)
foreach ($copy in @($versionedInstaller, $stableInstaller)) {
    if ((Get-Item -LiteralPath $copy).Length -ne $installerItem.Length -or
        (Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash.ToLowerInvariant() -cne $installerHash) {
        throw "Final published installer differs from the signed input: $copy"
    }
}
foreach ($copy in @($clipperDestination, $legacyClipperDestination)) {
    if ((Get-Item -LiteralPath $copy).Length -ne $clipperSize -or
        (Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash.ToLowerInvariant() -cne $clipperHash) {
        throw "Final web clipper download differs from its input ZIP: $copy"
    }
}
[IO.File]::WriteAllText($headersPath, [IO.File]::ReadAllText((Join-Path $repoRoot 'scripts/cloudflare-pages/_headers')), [Text.UTF8Encoding]::new($false))
[IO.File]::WriteAllText($manifestPath, $manifestText, [Text.UTF8Encoding]::new($false))
Write-Host "Pages (inkcove.org): $(Join-Path $OutputDir 'pages')"
Write-Host "R2 (download.inkcove.org): $(Join-Path $OutputDir 'r2')"
Write-Host "Installer: $($installerItem.Length) bytes, SHA-256 $installerHash"
