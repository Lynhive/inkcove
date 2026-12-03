param(
    [string]$TargetDir = (Join-Path $PSScriptRoot '../target'),
    [Parameter(Mandatory = $true)][string]$OutputDir
)

$ErrorActionPreference = 'Stop'
$TargetDir = [IO.Path]::GetFullPath($TargetDir)
$OutputDir = [IO.Path]::GetFullPath($OutputDir)
$allowedTempRoots = @([IO.Path]::GetTempPath())
if (-not [string]::IsNullOrWhiteSpace($env:RUNNER_TEMP)) { $allowedTempRoots += $env:RUNNER_TEMP }
$isTempOutput = $false
foreach ($root in $allowedTempRoots) {
    $rootFull = [IO.Path]::GetFullPath($root).TrimEnd('\', '/')
    if ($OutputDir.StartsWith($rootFull + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        $isTempOutput = $true
        break
    }
}
if (-not $isTempOutput) { throw "Pack test output must be inside a temporary directory: $OutputDir" }
if (Test-Path -LiteralPath $OutputDir) {
    $outputItem = Get-Item -LiteralPath $OutputDir
    if ($outputItem.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Pack test output directory cannot be a link: $OutputDir"
    }
    if (@(Get-ChildItem -LiteralPath $OutputDir -Force).Count -ne 0) {
        throw "Pack test output directory must be empty: $OutputDir"
    }
} else {
    New-Item -ItemType Directory -Path $OutputDir | Out-Null
}

$packScript = Join-Path $PSScriptRoot 'package-official-packs.ps1'
$appBinary = Join-Path $TargetDir 'release/Inkcove.exe'
$sdkOutput = Join-Path $OutputDir 'inkcove-sdk-tools.zip'
& $packScript -TargetDir $TargetDir -OutputDir $OutputDir -AppBinaryPath $appBinary -SdkOutputPath $sdkOutput -KeepStaging
if (-not $?) { throw 'Official pack generation failed during packaging test.' }

$catalogPath = Join-Path $OutputDir 'packs-manifest.json'
$catalog = Get-Content -LiteralPath $catalogPath -Raw | ConvertFrom-Json
$expectedIds = @('automations', 'pomodoro', 'desktop-cards')
$actualIds = @($catalog.packs | ForEach-Object { [string]$_.id })
if ((Compare-Object -ReferenceObject $expectedIds -DifferenceObject $actualIds -CaseSensitive).Count -gt 0 -or
    $actualIds.Count -ne $expectedIds.Count) {
    throw "Pack catalog does not match the expected list: $($actualIds -join ', ')"
}

$expectedArchives = @($expectedIds | ForEach-Object { "inkcove-pack-$_.zip" } | Sort-Object)
$actualArchives = @(Get-ChildItem -LiteralPath $OutputDir -File -Filter 'inkcove-pack-*.zip' | ForEach-Object { $_.Name } | Sort-Object)
if ((Compare-Object -ReferenceObject $expectedArchives -DifferenceObject $actualArchives -CaseSensitive).Count -gt 0) {
    throw "Pack output archives do not match the catalog: $($actualArchives -join ', ')"
}

foreach ($pack in $catalog.packs) {
    $archivePath = Join-Path $OutputDir ([string]$pack.archive)
    if ((Get-Item -LiteralPath $archivePath).Length -ne [long]$pack.sizeBytes -or
        (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash -ine [string]$pack.sha256) {
        throw "Catalog integrity mismatch: $($pack.id)"
    }
    $archive = [IO.Compression.ZipFile]::OpenRead($archivePath)
    try {
        $entry = $archive.GetEntry('manifest.json')
        if ($null -eq $entry) { throw "Manifest missing: $($pack.id)" }
        $reader = New-Object IO.StreamReader($entry.Open())
        try { $manifest = $reader.ReadToEnd() | ConvertFrom-Json }
        finally { $reader.Dispose() }
        if ($manifest.id -cne [string]$pack.id -or $manifest.version -cne [string]$catalog.version) {
            throw "Manifest identity mismatch: $($pack.id)"
        }
        $expectedBinaries = if ($pack.id -eq 'automations') { @('inkcove-workflow.exe') } else { @() }
        $actualBinaries = @($manifest.binaries)
        if (($manifest.binaries -isnot [Array]) -or $actualBinaries.Count -ne $expectedBinaries.Count -or
            (@($actualBinaries | Where-Object { $_ -cnotin $expectedBinaries }).Count -gt 0)) {
            throw "Manifest binaries differ from the expected payload: $($pack.id)"
        }
        $expectedFiles = @('manifest.json') + $expectedBinaries
        $actualFiles = @($archive.Entries | ForEach-Object { $_.FullName })
        if ((Compare-Object -ReferenceObject $expectedFiles -DifferenceObject $actualFiles -CaseSensitive).Count -gt 0 -or
            $actualFiles.Count -ne $expectedFiles.Count) {
            throw "Unexpected payload in official pack: $($pack.id)"
        }
        $catalogFiles = @($pack.files.PSObject.Properties | ForEach-Object { $_.Name })
        if ((Compare-Object -ReferenceObject $expectedFiles -DifferenceObject $catalogFiles -CaseSensitive).Count -gt 0 -or
            $catalogFiles.Count -ne $expectedFiles.Count) {
            throw "Unexpected file map in official pack catalog: $($pack.id)"
        }
    } finally { $archive.Dispose() }
}

foreach ($retiredId in @('mochi-ai', 'agenda', 'peers')) {
    foreach ($suffix in @('.zip', '.zip.sha256')) {
        $staleOutput = Join-Path $OutputDir "stale-$retiredId$suffix-fixture"
        New-Item -ItemType Directory -Path $staleOutput | Out-Null
        $staleName = "inkcove-pack-$retiredId$suffix"
        [IO.File]::WriteAllText((Join-Path $staleOutput $staleName), 'fixture')
        $guardThrew = $false
        try {
            & $packScript `
                -TargetDir $TargetDir `
                -OutputDir $staleOutput `
                -Version ([string]$catalog.version) `
                -AppBinaryPath $appBinary `
                -SdkOutputPath (Join-Path $staleOutput 'inkcove-sdk-tools.zip') `
                -KeepStaging
        } catch {
            $guardThrew = $true
        }
        $remainingStaleFiles = @(Get-ChildItem -LiteralPath $staleOutput -File -Force | ForEach-Object { $_.Name })
        if (-not $guardThrew -or $remainingStaleFiles.Count -ne 1 -or $remainingStaleFiles[0] -cne $staleName -or
            (Get-Content -LiteralPath (Join-Path $staleOutput $staleName) -Raw) -cne 'fixture') {
            throw "Pack generation changed a retired pack output directory: $staleName"
        }
    }
}

$innoPath = Join-Path $PSScriptRoot '../installer/Inkcove.iss'
$inno = Get-Content -LiteralPath $innoPath -Raw
$appIdLines = @($inno -split "`r?`n" | Where-Object { $_ -match '^AppId=' } | ForEach-Object { $_.Trim() })
if ($appIdLines.Count -ne 1 -or $appIdLines[0] -cne 'AppId={{B7972D74-8E6F-4C22-82A4-B92B7439C1A5}') {
    throw 'Installer AppId changed unexpectedly.'
}
$installDelete = [regex]::Match($inno, '(?ms)^\[InstallDelete\]\s*(.*?)(?=^\[Icons\])').Groups[1].Value
$expectedCleanup = @('mochi-ai', 'agenda', 'peers') | ForEach-Object {
    'Type: files; Name: "{app}\official-packs\inkcove-pack-' + $_ + '.zip"'
    'Type: files; Name: "{app}\official-packs\inkcove-pack-' + $_ + '.zip.sha256"'
}
$actualCleanup = @($installDelete -split "`r?`n" | Where-Object { $_ -match 'official-packs\\' } | ForEach-Object { $_.Trim() })
if ((Compare-Object -ReferenceObject $expectedCleanup -DifferenceObject $actualCleanup -CaseSensitive).Count -gt 0 -or
    $actualCleanup.Count -ne $expectedCleanup.Count) {
    throw 'Installer upgrade cleanup does not target exactly the retired pack ZIPs and sidecars.'
}
if ($installDelete -match '(?i)\{(?:localappdata|userappdata|userdocs|userprofile)\}' -or
    $installDelete -match '(?i)Name:\s*"\{app\}\\inkcove-mcp\.exe"') {
    throw 'Installer upgrade cleanup targets user data or the mainline MCP executable.'
}
$innoFiles = [regex]::Match($inno, '(?ms)^\[Files\]\s*(.*?)(?=^\[InstallDelete\])').Groups[1].Value
if ($innoFiles -notmatch '(?m)^Source: "\{#AppSource\}\\inkcove-mcp\.exe"; DestDir: "\{app\}";' -or
    $innoFiles -match 'inkcove_surface_pack') {
    throw 'Installer base payload must include MCP and exclude the SDK reference DLL.'
}

Write-Host 'Official pack output and installer upgrade checks passed.'
