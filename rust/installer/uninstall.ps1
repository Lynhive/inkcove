$ErrorActionPreference = 'Stop'

function Get-PinnedPowerShellPath {
    $systemRoot = if ($env:SystemRoot) { $env:SystemRoot } else { 'C:\Windows' }
    $psPath = Join-Path $systemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    if (-not (Test-Path -LiteralPath $psPath -PathType Leaf)) {
        throw "Trusted Windows PowerShell executable not found: $psPath"
    }
    return $psPath
}

function Normalize-DirectoryPath {
    param([Parameter(Mandatory = $true)][string]$Path)
    return [IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
}

function Test-PathIsStrictlyInside {
    param(
        [Parameter(Mandatory = $true)][string]$Root,
        [Parameter(Mandatory = $true)][string]$Candidate
    )
    $normRoot = Normalize-DirectoryPath $Root
    $normCandidate = Normalize-DirectoryPath $Candidate
    if ($normCandidate -ieq $normRoot) {
        return $false
    }
    $prefix = $normRoot + [IO.Path]::DirectorySeparatorChar
    return $normCandidate.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)
}

$powershellExe = Get-PinnedPowerShellPath
$installRoot = Normalize-DirectoryPath ([IO.Path]::GetDirectoryName($PSCommandPath))
$startMenuRoot = Join-Path ([Environment]::GetFolderPath([Environment+SpecialFolder]::StartMenu)) 'Programs'

$runningProcesses = @(
    'Inkcove',
    'Mochi',
    'mochi-app',
    'inkcove-workflow',
    'inkcove-clipper-host',
    'inkcove-community',
    'inkcove-mcp',
    'inkcove-plugin'
)
if (Get-Process -Name $runningProcesses -ErrorAction SilentlyContinue) {
    throw 'Inkcove or one of its helper processes is running. Close it before uninstalling.'
}

# 严格校验安装目录身份，防止 uninstall.ps1 被误复制到敏感目录后误删用户文件。
$pathRoot = ([IO.Path]::GetPathRoot($installRoot)).TrimEnd('\', '/')
if ([string]::IsNullOrWhiteSpace($installRoot) -or ($installRoot -ieq $pathRoot) -or ($installRoot.Length -le 3)) {
    throw "Refusing to uninstall from drive root or invalid directory: $installRoot"
}

$userProfile = [Environment]::GetFolderPath([Environment+SpecialFolder]::UserProfile)
$localAppData = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
$forbiddenCandidates = @(
    $env:SystemRoot,
    [Environment]::GetFolderPath([Environment+SpecialFolder]::Windows),
    [Environment]::GetFolderPath([Environment+SpecialFolder]::System),
    [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles),
    [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86),
    [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData),
    $userProfile,
    [Environment]::GetFolderPath([Environment+SpecialFolder]::Desktop),
    [Environment]::GetFolderPath([Environment+SpecialFolder]::DesktopDirectory),
    [Environment]::GetFolderPath([Environment+SpecialFolder]::MyDocuments),
    (if ($userProfile) { Join-Path $userProfile 'Downloads' } else { $null }),
    [Environment]::GetFolderPath([Environment+SpecialFolder]::ApplicationData),
    $localAppData,
    (if ($localAppData) { Join-Path $localAppData 'Programs' } else { $null }),
    [IO.Path]::GetTempPath()
)
$forbiddenRoots = New-Object System.Collections.Generic.HashSet[string] ([System.StringComparer]::OrdinalIgnoreCase)
foreach ($candidate in $forbiddenCandidates) {
    if (-not [string]::IsNullOrWhiteSpace($candidate)) {
        [void]$forbiddenRoots.Add((Normalize-DirectoryPath $candidate))
    }
}
if ($forbiddenRoots.Contains($installRoot)) {
    throw "Refusing to uninstall from protected system or user directory: $installRoot"
}

$authorizedRoots = @(
    (Normalize-DirectoryPath (Join-Path $localAppData 'Programs\Inkcove')),
    (Normalize-DirectoryPath (Join-Path $localAppData 'Mochi Native'))
)
$inAuthorizedLocation = $authorizedRoots -contains $installRoot

$manifestPath = Join-Path $installRoot '.inkcove-install-manifest.json'
$manifestMatchesSelf = $false
$manifestEntries = @()
if (Test-Path -LiteralPath $manifestPath -PathType Leaf) {
    try {
        $manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($manifest -and $manifest.installRoot -and ((Normalize-DirectoryPath ([string]$manifest.installRoot)) -ieq $installRoot)) {
            $manifestMatchesSelf = $true
            if ($manifest.entries) {
                $manifestEntries = @($manifest.entries | ForEach-Object { [string]$_ })
            }
        }
    }
    catch {
        $manifestMatchesSelf = $false
    }
}

$hasMainBinary = (Test-Path -LiteralPath (Join-Path $installRoot 'Inkcove.exe') -PathType Leaf) -or
    (Test-Path -LiteralPath (Join-Path $installRoot 'mochi-app.exe') -PathType Leaf)

if (-not (($inAuthorizedLocation -or $manifestMatchesSelf) -and $hasMainBinary)) {
    throw "Refusing to uninstall: '$installRoot' is not a verified Inkcove installation directory."
}

foreach ($shortcutName in 'Inkcove.lnk', 'Uninstall Inkcove.lnk', 'Mochi Native.lnk', 'Uninstall Mochi Native.lnk') {
    $shortcutPath = Join-Path $startMenuRoot $shortcutName
    if (Test-Path -LiteralPath $shortcutPath -PathType Leaf) {
        Remove-Item -LiteralPath $shortcutPath -ErrorAction Stop
    }
}

# 仅删除白名单内的已知 Inkcove 安装产物及清单内校验通过的相对条目，绝不盲目递归删除整个目录。
$knownEntries = @(
    'Inkcove.exe',
    'mochi-app.exe',
    'inkcove-workflow.exe',
    'inkcove-clipper-host.exe',
    'inkcove-community.exe',
    'inkcove-mcp.exe',
    'inkcove-plugin.exe',
    'inkcove_surface_pack.dll',
    'licenses',
    'uninstall.ps1',
    '.inkcove-install-manifest.json'
)

$targetSet = New-Object System.Collections.Generic.HashSet[string] ([System.StringComparer]::OrdinalIgnoreCase)
foreach ($entry in ($knownEntries + $manifestEntries)) {
    if ([string]::IsNullOrWhiteSpace($entry)) {
        continue
    }
    $trimmed = $entry.Trim()
    if ([IO.Path]::IsPathRooted($trimmed)) {
        continue
    }
    $candidate = Normalize-DirectoryPath (Join-Path $installRoot $trimmed)
    if (Test-PathIsStrictlyInside -Root $installRoot -Candidate $candidate) {
        [void]$targetSet.Add($candidate)
    }
}

$cleanup = Join-Path ([IO.Path]::GetTempPath()) ('inkcove-uninstall-' + [Guid]::NewGuid().ToString('N') + '.ps1')
$escapedRoot = $installRoot.Replace("'", "''")
$escapedCleanup = $cleanup.Replace("'", "''")
$escapedTargets = ($targetSet | ForEach-Object { "    '" + $_.Replace("'", "''") + "'" }) -join ",`r`n"

@"
Start-Sleep -Milliseconds 500
`$targets = @(
$escapedTargets
)
foreach (`$target in `$targets) {
    if (-not (Test-Path -LiteralPath `$target)) {
        continue
    }
    `$item = Get-Item -LiteralPath `$target -Force -ErrorAction SilentlyContinue
    if (-not `$item) {
        continue
    }
    if (`$item.PSIsContainer) {
        # 拒绝跟随目录联接/符号链接递归删除
        if (`$item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            [IO.Directory]::Delete(`$target, `$false)
        } else {
            Remove-Item -LiteralPath `$target -Recurse -Force -ErrorAction SilentlyContinue
        }
    } else {
        Remove-Item -LiteralPath `$target -Force -ErrorAction SilentlyContinue
    }
}
if (Test-Path -LiteralPath '$escapedRoot' -PathType Container) {
    `$remaining = @(Get-ChildItem -LiteralPath '$escapedRoot' -Force -ErrorAction SilentlyContinue)
    if (`$remaining.Count -eq 0) {
        Remove-Item -LiteralPath '$escapedRoot' -Force -ErrorAction SilentlyContinue
    }
}
Remove-Item -LiteralPath '$escapedCleanup' -Force -ErrorAction SilentlyContinue
"@ | Set-Content -LiteralPath $cleanup -Encoding UTF8

Start-Process -FilePath $powershellExe -WindowStyle Hidden -ArgumentList @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $cleanup)
Write-Host 'Uninstall started.'
