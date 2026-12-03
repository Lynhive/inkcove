param(
    [Parameter(Mandatory=$true)][string]$Directory,
    [ValidateSet('standalone', 'microsoft-store')][string]$Distribution = 'standalone',
    [switch]$BaseOnly
)
$ErrorActionPreference = 'Stop'
if ($BaseOnly) {
    $required = @('Inkcove.exe', 'inkcove-mcp.exe')
    if ($Distribution -eq 'microsoft-store') { $required += 'inkcove-store-startup.exe' }
    else { $required += 'inkcove-clipper-host.exe' }
} else {
    $required = @('Inkcove.exe', 'inkcove-workflow.exe', 'inkcove-community.exe', 'inkcove-mcp.exe', 'inkcove-plugin.exe')
    if ($Distribution -eq 'microsoft-store') { $required += 'inkcove-store-startup.exe' }
    else { $required += 'inkcove-clipper-host.exe' }
}
foreach ($name in $required) {
    if (-not (Test-Path -LiteralPath (Join-Path $Directory $name) -PathType Leaf)) { throw "Missing release binary: $name" }
}
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$needles = @([Environment]::UserName, [Environment]::GetFolderPath('UserProfile'), $repoRoot, $repoRoot.Replace('\','/')) | Where-Object { $_ }
$peNames = @(
    'Inkcove.exe',
    'inkcove-workflow.exe',
    'inkcove-clipper-host.exe',
    'inkcove-community.exe',
    'inkcove-store-startup.exe',
    'inkcove-mcp.exe',
    'inkcove-plugin.exe'
)
$files = @(Get-ChildItem -LiteralPath $Directory -File -Recurse)
foreach ($file in $files) {
    if ($file.Name -ieq 'inkcove_surface_pack.dll') { throw "Reference/demo DLL in package: $($file.FullName)" }
    if ($file.Extension -in @('.pdb','.rs','.rlib','.rmeta')) { throw "Development artifact in package: $($file.Name)" }
    $bytes = [IO.File]::ReadAllBytes($file.FullName)
    $ascii = [Text.Encoding]::ASCII.GetString($bytes)
    $unicode = [Text.Encoding]::Unicode.GetString($bytes)
    foreach ($needle in $needles) {
        if ($ascii.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase) -ge 0 -or $unicode.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            throw "Personal build string found in $($file.Name)"
        }
    }
    if ($file.Name -notin $peNames) { continue }
    if ($ascii.Contains('RSDS')) { throw "CodeView/PDB reference found in $($file.Name)" }
    $pe = [BitConverter]::ToInt32($bytes, 60)
    if ([BitConverter]::ToUInt16($bytes, $pe + 4) -ne 0x8664) { throw "Not an x64 binary: $($file.Name)" }
    if ([BitConverter]::ToUInt32($bytes, $pe + 16) -ne 0) { throw "COFF symbols remain: $($file.Name)" }
    Write-Host "$($file.Name): x64, no COFF symbols or CodeView/PDB reference"
}
$mcpPath = Join-Path (Resolve-Path -LiteralPath $Directory).Path 'inkcove-mcp.exe'
if (Test-Path -LiteralPath $mcpPath -PathType Leaf) {
    $requests = @(
        '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"inkcove-release-check","version":"1"}}}',
        '{"jsonrpc":"2.0","method":"notifications/initialized"}',
        '{"jsonrpc":"2.0","id":2,"method":"ping"}'
    )
    $response = $requests | & $mcpPath --workspace $Directory
    if ($LASTEXITCODE -ne 0) { throw 'MCP server failed to start.' }
    $replies = @($response | ForEach-Object { $_ | ConvertFrom-Json })
    if ($replies.Count -ne 2 -or $replies[0].jsonrpc -ne '2.0' -or $replies[0].id -ne 1 -or
        $replies[0].result.serverInfo.name -ne 'inkcove-mcp' -or $replies[1].id -ne 2 -or $null -eq $replies[1].result) {
        throw 'MCP server returned an invalid initialization response.'
    }
} else {
    throw 'Missing inkcove-mcp.exe for MCP smoke verification.'
}
Write-Host "Verified $($files.Count) package files; no known personal build strings or development artifacts"
