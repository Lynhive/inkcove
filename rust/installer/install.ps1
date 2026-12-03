$ErrorActionPreference = 'Stop'

function Get-PinnedPowerShellPath {
    $systemRoot = if ($env:SystemRoot) { $env:SystemRoot } else { 'C:\Windows' }
    $psPath = Join-Path $systemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    if (-not (Test-Path -LiteralPath $psPath -PathType Leaf)) {
        throw "未找到受信任的系统 PowerShell：$psPath"
    }
    return $psPath
}

function Normalize-DirectoryPath {
    param([Parameter(Mandatory = $true)][string]$Path)
    return [IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
}

$stagingRoot = $null
$backupRoot = $null
$movedOldToBackup = $false
$movedStageToInstall = $false
$installRoot = $null

try {
    $powershellExe = Get-PinnedPowerShellPath
    $sourceRoot = Normalize-DirectoryPath ([IO.Path]::GetDirectoryName($PSCommandPath))
    $localAppData = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
    $legacyInstallRoot = Normalize-DirectoryPath (Join-Path $localAppData 'Mochi Native')
    $installRoot = if ((Test-Path -LiteralPath (Join-Path $legacyInstallRoot 'mochi-app.exe') -PathType Leaf) -or
        (Test-Path -LiteralPath (Join-Path $legacyInstallRoot 'Inkcove.exe') -PathType Leaf)) {
        $legacyInstallRoot
    } else {
        Normalize-DirectoryPath (Join-Path $localAppData 'Programs\Inkcove')
    }
    $installParent = Split-Path -Parent $installRoot
    $installedExe = Join-Path $installRoot 'Inkcove.exe'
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
        throw 'Inkcove 或其后台助手进程正在运行。请先完全退出应用后再安装更新。'
    }

    $sourceExe = Join-Path $sourceRoot 'Inkcove.exe'
    if (-not (Test-Path -LiteralPath $sourceExe -PathType Leaf)) {
        $sourceExe = Join-Path $sourceRoot 'mochi-app.exe'
    }
    if (-not (Test-Path -LiteralPath $sourceExe -PathType Leaf)) {
        throw '安装包缺少主程序 Inkcove.exe。'
    }
    $sourceUninstall = Join-Path $sourceRoot 'uninstall.ps1'
    if (-not (Test-Path -LiteralPath $sourceUninstall -PathType Leaf)) {
        throw '安装包缺少卸载脚本 uninstall.ps1。'
    }

    New-Item -ItemType Directory -Force -Path $installParent | Out-Null
    New-Item -ItemType Directory -Force -Path $startMenuRoot | Out-Null

    $nonce = [Guid]::NewGuid().ToString('N')
    $stagingRoot = Join-Path $installParent ('.inkcove-stage-' + $nonce)
    $backupRoot = Join-Path $installParent ('.inkcove-backup-' + $nonce)
    New-Item -ItemType Directory -Force -Path $stagingRoot | Out-Null

    $installedEntries = New-Object System.Collections.Generic.List[string]

    Copy-Item -LiteralPath $sourceExe -Destination (Join-Path $stagingRoot 'Inkcove.exe') -Force
    $installedEntries.Add('Inkcove.exe')

    foreach ($helper in 'inkcove-workflow', 'inkcove-clipper-host', 'inkcove-community', 'inkcove-mcp', 'inkcove-plugin') {
        $sourceHelper = Join-Path $sourceRoot "$helper.exe"
        if (Test-Path -LiteralPath $sourceHelper -PathType Leaf) {
            Copy-Item -LiteralPath $sourceHelper -Destination (Join-Path $stagingRoot "$helper.exe") -Force
            $installedEntries.Add("$helper.exe")
        }
    }

    $sourceLicenses = Join-Path $sourceRoot 'licenses'
    if (Test-Path -LiteralPath $sourceLicenses -PathType Container) {
        Copy-Item -LiteralPath $sourceLicenses -Destination (Join-Path $stagingRoot 'licenses') -Recurse -Force
        $installedEntries.Add('licenses')
    }

    Copy-Item -LiteralPath $sourceUninstall -Destination (Join-Path $stagingRoot 'uninstall.ps1') -Force
    $installedEntries.Add('uninstall.ps1')

    $manifestName = '.inkcove-install-manifest.json'
    $installedEntries.Add($manifestName)
    $manifest = [ordered]@{
        schema      = 1
        app         = 'Inkcove'
        installRoot = $installRoot
        entries     = @($installedEntries)
    }
    $manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $stagingRoot $manifestName) -Encoding UTF8

    # 原子替换安装目录：先将旧目录移至备份位置，再将暂存目录迁入目标位置；失败时完整回滚。
    if (Test-Path -LiteralPath $installRoot) {
        Move-Item -LiteralPath $installRoot -Destination $backupRoot -Force
        $movedOldToBackup = $true
    }
    Move-Item -LiteralPath $stagingRoot -Destination $installRoot -Force
    $movedStageToInstall = $true

    if ($movedOldToBackup -and (Test-Path -LiteralPath $backupRoot)) {
        Remove-Item -LiteralPath $backupRoot -Recurse -Force -ErrorAction SilentlyContinue
    }

    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut((Join-Path $startMenuRoot 'Inkcove.lnk'))
    $shortcut.TargetPath = $installedExe
    $shortcut.WorkingDirectory = $installRoot
    $shortcut.IconLocation = "$installedExe,0"
    $shortcut.Description = 'Inkcove'
    $shortcut.Save()

    $uninstall = $shell.CreateShortcut((Join-Path $startMenuRoot 'Uninstall Inkcove.lnk'))
    $uninstall.TargetPath = $powershellExe
    $uninstall.Arguments = '-NoLogo -NoProfile -ExecutionPolicy Bypass -File "' + (Join-Path $installRoot 'uninstall.ps1') + '"'
    $uninstall.WorkingDirectory = $installRoot
    $uninstall.Description = 'Uninstall Inkcove'
    $uninstall.Save()

    foreach ($legacyName in 'Mochi Native.lnk', 'Uninstall Mochi Native.lnk') {
        $legacyShortcut = Join-Path $startMenuRoot $legacyName
        if (Test-Path -LiteralPath $legacyShortcut -PathType Leaf) {
            Remove-Item -LiteralPath $legacyShortcut -ErrorAction Stop
        }
    }

    # 双击安装包和应用内更新均复用这里：安装成功后启动新版，避免用户只看到
    # IExpress 的短暂进程就误以为“闪退”。
    Start-Process -FilePath $installedExe -WorkingDirectory $installRoot
}
catch {
    try {
        if ($movedStageToInstall -and $installRoot -and (Test-Path -LiteralPath $installRoot)) {
            Remove-Item -LiteralPath $installRoot -Recurse -Force -ErrorAction SilentlyContinue
        }
        if ($movedOldToBackup -and $backupRoot -and (Test-Path -LiteralPath $backupRoot) -and $installRoot -and (-not (Test-Path -LiteralPath $installRoot))) {
            Move-Item -LiteralPath $backupRoot -Destination $installRoot -Force -ErrorAction SilentlyContinue
        }
        if ($stagingRoot -and (Test-Path -LiteralPath $stagingRoot)) {
            Remove-Item -LiteralPath $stagingRoot -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    catch {
        # 回滚清理失败不掩盖原始安装异常
    }

    Add-Type -AssemblyName PresentationFramework
    [System.Windows.MessageBox]::Show(
        "Inkcove 安装失败：`n$($_.Exception.Message)",
        'Inkcove',
        'OK',
        'Error'
    ) | Out-Null
    exit 1
}
