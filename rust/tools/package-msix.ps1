param(
    [Parameter(Mandatory=$true)][string]$StageDirectory,
    [Parameter(Mandatory=$true)][string]$OutputDirectory,
    [Parameter(Mandatory=$true)][string]$LogoPath,
    [string]$MakeAppx = 'C:/Program Files (x86)/Windows Kits/10/bin/10.0.26100.0/x64/makeappx.exe'
)
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$projectLicenseSource = Join-Path $repoRoot 'LICENSE'
if (-not (Test-Path -LiteralPath $projectLicenseSource -PathType Leaf)) {
    throw "Project license not found: $projectLicenseSource"
}
$stage = (Resolve-Path -LiteralPath $StageDirectory).Path
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'Use a fresh output directory; old packages are never overwritten.' }
$requiredPayloadItems = @('Inkcove.exe','inkcove-workflow.exe','inkcove-community.exe','inkcove-mcp.exe','inkcove-plugin.exe','inkcove-store-startup.exe','licenses')
$optionalPayloadItems = @('Inkcove.ico','runtime')
foreach ($name in $requiredPayloadItems) {
    if (-not (Test-Path -LiteralPath (Join-Path $stage $name))) { throw "Missing release payload: $name" }
}
$allowed = @($requiredPayloadItems + $optionalPayloadItems + 'LICENSE')
if (@(Get-ChildItem -LiteralPath $stage -Force | Where-Object { $_.Name -notin $allowed }).Count) { throw 'Unexpected file in Store staging directory.' }
if (@(Get-ChildItem -LiteralPath $stage -Force -Recurse | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Count) { throw 'Staging links are not allowed.' }
$info = (& (Join-Path $stage 'Inkcove.exe') --distribution-info | Out-String | ConvertFrom-Json)
if ($LASTEXITCODE -ne 0 -or $info.channel -ne 'microsoft-store') { throw 'Refusing to package a standalone build as a Store app.' }
if ($info.version -notmatch '^\d+\.\d+\.\d+$') { throw 'Store package requires a numeric release version.' }
$version = "$($info.version).0"
New-Item -ItemType Directory -Path $output | Out-Null
$payload = Join-Path $output 'payload'
New-Item -ItemType Directory -Path $payload | Out-Null
foreach ($name in @($requiredPayloadItems + $optionalPayloadItems)) {
    $source = Join-Path $stage $name
    if (Test-Path -LiteralPath $source) {
        Copy-Item -LiteralPath $source -Destination $payload -Recurse
    }
}
Copy-Item -LiteralPath $projectLicenseSource -Destination (Join-Path $payload 'LICENSE')
$manifest = [xml](Get-Content -LiteralPath (Join-Path $PSScriptRoot '../installer/msix/AppxManifest.xml') -Raw)
$manifest.Package.Identity.Version = $version
$manifest.Save((Join-Path $payload 'AppxManifest.xml'))
$assets = Join-Path $payload 'Assets'
New-Item -ItemType Directory -Path $assets | Out-Null
Add-Type -AssemblyName System.Drawing
$source = [Drawing.Image]::FromFile((Resolve-Path -LiteralPath $LogoPath).Path)
try {
    foreach ($asset in @(@('StoreLogo',50),@('Square44x44Logo',44),@('Square150x150Logo',150))) {
        $bitmap = [Drawing.Bitmap]::new([int]$asset[1],[int]$asset[1])
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try {
            $graphics.Clear([Drawing.Color]::Transparent)
            $graphics.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
            $graphics.DrawImage($source,0,0,[int]$asset[1],[int]$asset[1])
            $bitmap.Save((Join-Path $assets ($asset[0]+'.png')),[Drawing.Imaging.ImageFormat]::Png)
        } finally { $graphics.Dispose(); $bitmap.Dispose() }
    }
} finally { $source.Dispose() }
& (Join-Path $PSScriptRoot 'verify-release-binaries.ps1') -Directory $payload -Distribution microsoft-store
$package = Join-Path $output "Inkcove-$version-x64-Store.msix"
& $MakeAppx pack /d $payload /p $package /o
if ($LASTEXITCODE -ne 0) { throw 'MakeAppx manifest/package validation failed.' }
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead($package)
try {
    $mcp = $archive.GetEntry('inkcove-mcp.exe')
    if ($null -eq $mcp -or $mcp.Length -eq 0) { throw 'MCP server missing from the packed MSIX.' }
    $stream = $mcp.Open()
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $mcpHash = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '').ToLowerInvariant() }
    finally { $stream.Dispose(); $sha.Dispose() }
    $expectedMcpHash = (Get-FileHash -LiteralPath (Join-Path $stage 'inkcove-mcp.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($mcpHash -cne $expectedMcpHash) { throw 'The packed MCP server differs from the verified release executable.' }
    $license = $archive.GetEntry('LICENSE')
    if ($null -eq $license -or $license.Length -eq 0) { throw 'Project license missing from the packed MSIX.' }
    $stream = $license.Open()
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $licenseHash = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '').ToLowerInvariant() }
    finally { $stream.Dispose(); $sha.Dispose() }
    $expectedLicenseHash = (Get-FileHash -LiteralPath $projectLicenseSource -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($licenseHash -cne $expectedLicenseHash) { throw 'The packed project license differs from the repository LICENSE.' }
    if (@($archive.Entries | Where-Object {
        $_.FullName -match '(?i)(?:^|/)inkcove_surface_pack\.dll$' -or
        $_.FullName -match '(?i)(?:^|/)inkcove-pack-(?:mochi-ai|agenda|peers)\.zip(?:\.sha256)?$'
    }).Count -gt 0) {
        throw 'Retired official packs or the SDK reference DLL are present in the MSIX.'
    }
} finally {
    $archive.Dispose()
}
$hash = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText("$package.sha256", "$hash  $([IO.Path]::GetFileName($package))`n",[Text.Encoding]::ASCII)
Write-Host "Unsigned Store submission package: $package"
Write-Host 'Payload retained for inspection. No certificate installed, no app registered, no Store submission performed.'
