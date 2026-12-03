param(
    [ValidateSet('standalone', 'microsoft-store')][string]$Distribution = 'standalone',
    [string]$TargetDir = (Join-Path $PSScriptRoot '../target'),
    [switch]$SkipApp
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$TargetDir = [IO.Path]::GetFullPath($TargetDir)
$profileRoot = [Environment]::GetFolderPath('UserProfile')
$cargoRoot = if ($env:CARGO_HOME) { [IO.Path]::GetFullPath($env:CARGO_HOME) } else { Join-Path $profileRoot '.cargo' }
$separator = [char]31
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$previousCL = $env:CL
$previousCFlags = $env:CFLAGS_x86_64_pc_windows_msvc
$previousCxxFlags = $env:CXXFLAGS_x86_64_pc_windows_msvc
$flags = if ($null -ne $previousFlags) { @($previousFlags -split $separator) }
         elseif ($env:RUSTFLAGS) { @($env:RUSTFLAGS -split '\s+' | Where-Object { $_ }) }
         else { @() }
# Cargo's encoded form also represents source paths containing spaces.
$flags = @($flags | Where-Object { $_ }) + @(
    "--remap-path-prefix=$profileRoot=/build/user",
    "--remap-path-prefix=$cargoRoot=/cargo",
    "--remap-path-prefix=$repoRoot=/inkcove",
    '-Clink-arg=/DEBUG:NONE'
)
$arguments = @('build', '--release', '--locked', '--manifest-path', (Join-Path $repoRoot 'rust/Cargo.toml'),
    '--target-dir', $TargetDir, '-p', 'mochi-core', '--bin', 'inkcove-mcp', '--bin', 'inkcove-community', '--bin', 'inkcove-workflow', '-p', 'mochi-plugin-host', '--bin', 'inkcove-plugin')
if (-not $SkipApp) { $arguments += @('-p', 'mochi-app', '--bin', 'Inkcove') }
if ($Distribution -eq 'microsoft-store') {
    $arguments += @('--bin', 'inkcove-store-startup', '--features', 'mochi-core/microsoft-store')
    if (-not $SkipApp) { $arguments += @('--features', 'mochi-app/microsoft-store') }
} else {
    $arguments += @('--bin', 'inkcove-clipper-host')
}
Push-Location (Join-Path $repoRoot 'rust')
try {
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join $separator
    # Native dependencies such as libgit2 embed __FILE__ from C headers.
    # QuickJS sets CFLAGS itself. Target-specific flags also invalidate cc's cache.
    $env:CL = "$previousCL /experimental:deterministic `"/pathmap:$cargoRoot=cargo`" `"/pathmap:$repoRoot=inkcove`""
    $env:CFLAGS_x86_64_pc_windows_msvc = "$previousCFlags /experimental:deterministic"
    $env:CXXFLAGS_x86_64_pc_windows_msvc = "$previousCxxFlags /experimental:deterministic"
    & cargo @arguments
    if ($LASTEXITCODE -ne 0) { throw "Release build failed for $Distribution." }
} finally {
    Pop-Location
    [Environment]::SetEnvironmentVariable('CARGO_ENCODED_RUSTFLAGS', $previousFlags, 'Process')
    [Environment]::SetEnvironmentVariable('CL', $previousCL, 'Process')
    [Environment]::SetEnvironmentVariable('CFLAGS_x86_64_pc_windows_msvc', $previousCFlags, 'Process')
    [Environment]::SetEnvironmentVariable('CXXFLAGS_x86_64_pc_windows_msvc', $previousCxxFlags, 'Process')
}
