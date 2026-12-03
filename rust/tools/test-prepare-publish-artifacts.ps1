param([Parameter(Mandatory = $true)][string]$OutputDir)

$ErrorActionPreference = 'Stop'
$OutputDir = [IO.Path]::GetFullPath($OutputDir)
$tempRoots = @([IO.Path]::GetTempPath(), $env:RUNNER_TEMP) | Where-Object { $_ }
$insideTemp = @($tempRoots | Where-Object {
    $OutputDir.StartsWith([IO.Path]::GetFullPath($_).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)
}).Count -gt 0
if (-not $insideTemp) { throw 'Publish test fixtures must be placed in a dedicated temporary directory.' }
if (Test-Path -LiteralPath $OutputDir) {
    $item = Get-Item -LiteralPath $OutputDir -Force
    if (-not $item.PSIsContainer -or $item.Attributes -band [IO.FileAttributes]::ReparsePoint -or
        @(Get-ChildItem -LiteralPath $OutputDir -Force).Count -gt 0) { throw 'Publish test directory must be empty and cannot be a link.' }
}
New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
Write-Host "Publish test fixtures (retained for inspection): $OutputDir"
$script = Join-Path $PSScriptRoot 'prepare-publish-artifacts.ps1'
$installer = Join-Path $OutputDir 'Inkcove-1.5.0-x64-Setup.exe'
$clipper = Join-Path $OutputDir 'clipper.zip'
$publish = Join-Path $OutputDir 'publish'
$fixture = @{ InstallerPath = $installer; WebClipperArchivePath = $clipper; OutputDir = $publish }
$bytes = [byte[]]::new(512)
$bytes[0] = 0x4d; $bytes[1] = 0x5a; $bytes[60] = 0x80
$bytes[128] = 0x50; $bytes[129] = 0x45
[IO.File]::WriteAllBytes($installer, $bytes)
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open($clipper, [IO.Compression.ZipArchiveMode]::Create)
try {
    $writer = [IO.StreamWriter]::new($zip.CreateEntry('manifest.json').Open())
    try { $writer.Write('{"manifest_version":3,"version":"1.5.0"}') } finally { $writer.Dispose() }
} finally { $zip.Dispose() }

function Assert-Fails([scriptblock]$Action, [string]$Reason) {
    $failed = $false
    try { & $Action } catch { $failed = $true }
    if (-not $failed) { throw "Expected failure: $Reason" }
}

& $script @fixture -Version '1.5.0' -PublicKey '' -Notes "Release notes`n第二行"
$manifestPath = Join-Path $publish 'pages/updates/latest.json'
$manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
$expectedHash = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToLowerInvariant()
if ($manifest.schemaVersion -ne 1 -or $manifest.version -cne '1.5.0' -or
    $manifest.notes -cne "Release notes`n第二行" -or $manifest.installer.size -ne 512 -or
    $manifest.installer.sha256 -cne $expectedHash -or
    $manifest.installer.url -cne 'https://download.inkcove.org/releases/1.5.0/Inkcove-1.5.0-x64-Setup.exe') {
    throw 'Generated manifest does not describe the final installer.'
}
if (@($manifest.PSObject.Properties.Name).Count -ne 4 -or
    @($manifest.installer.PSObject.Properties.Name).Count -ne 3) { throw 'Manifest contains unexpected fields.' }
foreach ($path in @('r2/inkcove.exe', 'r2/releases/1.5.0/Inkcove-1.5.0-x64-Setup.exe')) {
    if ((Get-FileHash -LiteralPath (Join-Path $publish $path) -Algorithm SHA256).Hash.ToLowerInvariant() -cne $expectedHash) {
        throw 'Installer aliases do not have identical final bytes.'
    }
}
$expectedClipperHash = (Get-FileHash -LiteralPath $clipper -Algorithm SHA256).Hash
$expectedClipperSize = (Get-Item -LiteralPath $clipper).Length
foreach ($path in @('r2/inkcove.zip', 'r2/inkcove.vsix')) {
    $publishedClipper = Join-Path $publish $path
    if ((Get-Item -LiteralPath $publishedClipper).Length -ne $expectedClipperSize -or
        (Get-FileHash -LiteralPath $publishedClipper -Algorithm SHA256).Hash -cne $expectedClipperHash) {
        throw "Clipper ZIP alias differs from the input archive: $path"
    }
}
if (Test-Path -LiteralPath (Join-Path $publish 'r2/updates/latest.json')) { throw 'Update metadata must not be placed on R2.' }
if ([IO.File]::ReadAllText((Join-Path $publish 'pages/_headers')) -notmatch 'Cache-Control: no-cache, no-store, must-revalidate') {
    throw 'Pages update headers must prevent stale metadata.'
}
Assert-Fails { & $script @fixture -Version '1.5.0' -PublicKey '' -Notes ('记' * 24000) } 'manifest exceeds the client byte limit'
# An idempotent rerun may reuse an identical immutable object.
& $script @fixture -Version '1.5.0' -PublicKey ''
$beforeManifest = [IO.File]::ReadAllText($manifestPath)
$bytes[511] = 1
[IO.File]::WriteAllBytes($installer, $bytes)
Assert-Fails { & $script @fixture -Version '1.5.0' -PublicKey '' } 'immutable release object replacement'
if ([IO.File]::ReadAllText($manifestPath) -cne $beforeManifest -or
    (Get-FileHash -LiteralPath (Join-Path $publish 'r2/inkcove.exe') -Algorithm SHA256).Hash.ToLowerInvariant() -cne $expectedHash) {
    throw 'Immutable conflict changed the manifest or stable installer alias.'
}
$bytes[511] = 0
[IO.File]::WriteAllBytes($installer, $bytes)
Assert-Fails { & $script @fixture -Version '1.5.0' -PublicKey '' -RequireSignature } 'required signature missing'
Assert-Fails { & $script @fixture -PublicKey '' -Version '../1.5.0' } 'invalid version/path traversal'

# The private test key exists only in this Node process; no signing secret is saved.
$signScript = @'
const { generateKeyPairSync, sign } = require('node:crypto');
let input = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', chunk => input += chunk);
process.stdin.on('end', () => {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  const payload = JSON.parse(input);
  const raw = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32);
  process.stdout.write(JSON.stringify({key: raw.toString('base64'), signature: sign(null, Buffer.from(payload), privateKey).toString('base64')}));
});
'@
$signing = (ConvertTo-Json -InputObject "inkcove-release-v1`nInkcove-1.5.0-x64-Setup.exe`n$expectedHash`n" -Compress) | & node -e $signScript | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Test signature generation failed.' }
$signaturePath = "$installer.sig"
$signatureText = "# Existing detached signature`n$($signing.signature)`n"
[IO.File]::WriteAllText($signaturePath, $signatureText, [Text.UTF8Encoding]::new($false))
Assert-Fails { & $script @fixture -Version '1.5.0' -PublicKey '' } 'signature without verification key'
& $script @fixture -Version '1.5.0' -PublicKey $signing.key -RequireSignature
$signedManifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
if ($signedManifest.installer.signature -cne $signatureText) { throw 'Existing signature representation was not preserved.' }
$beforeManifest = [IO.File]::ReadAllText($manifestPath)
$bytes[511] = 2
[IO.File]::WriteAllBytes($installer, $bytes)
Assert-Fails { & $script @fixture -Version '1.5.0' -PublicKey $signing.key } 'signature for tampered final installer'
if ([IO.File]::ReadAllText($manifestPath) -cne $beforeManifest) { throw 'Invalid signature changed update metadata.' }
Write-Host 'Publish artifact integrity, immutable paths, schema, and Ed25519 signature tests passed.'
exit 0
