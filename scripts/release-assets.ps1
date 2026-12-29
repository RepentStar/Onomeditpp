[CmdletBinding()]
param(
    [string]$Directory = (Join-Path $PSScriptRoot '../dist'),
    [ValidateSet('All', 'Windows', 'Linux')]
    [string]$Platform = 'All',
    [string]$ManifestName = 'SHA256SUMS.txt',
    [switch]$WriteChecksums
)

$ErrorActionPreference = 'Stop'
$windowsNames = 'onomedit.exe', 'onomedit-cli.exe', 'onomedit-gui.exe'
$linuxNames = 'onomedit-cli-linux-x86_64.tar.gz', 'onomedit-cli-linux-aarch64.tar.gz'
$names = switch ($Platform) {
    'Windows' { $windowsNames }
    'Linux'   { $linuxNames }
    'All'     { $windowsNames + $linuxNames }
}
$manifest = Join-Path $Directory $ManifestName

function Get-Checksums {
    foreach ($name in $names) {
        $path = Join-Path $Directory $name
        if (-not (Test-Path -LiteralPath $path -PathType Leaf) -or (Get-Item -LiteralPath $path).Length -eq 0) {
            throw "Missing or empty release asset: $name"
        }
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()
        "$hash  $name"
    }
}

if ($WriteChecksums) {
    $lines = Get-Checksums
    [IO.File]::WriteAllText(
        [IO.Path]::GetFullPath($manifest, $PWD.Path),
        ($lines -join "`n") + "`n",
        [Text.UTF8Encoding]::new($false)
    )
}
if (-not (Test-Path -LiteralPath $manifest -PathType Leaf)) {
    throw "Missing checksum manifest: $ManifestName"
}
$actual = @(Get-Content -LiteralPath $manifest)
$expected = @(Get-Checksums)
if ($actual.Count -ne $names.Count -or ($actual -join "`n") -cne ($expected -join "`n")) {
    throw "$ManifestName does not match the expected release assets ($Platform)"
}
Write-Host "Verified all $($names.Count) SHA-256 checksums ($Platform)"
