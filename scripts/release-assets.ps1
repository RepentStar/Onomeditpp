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
$allNames = $windowsNames + $linuxNames
$manifestNames = if ($actual.Count -eq $allNames.Count) { $allNames } else { $names }
$mismatch = "$ManifestName does not match the expected release assets ($Platform)"
if ($actual.Count -ne $manifestNames.Count) { throw $mismatch }
for ($i = 0; $i -lt $actual.Count; $i++) {
    # Require the canonical order and format even for assets outside the selected platform.
    $name = $manifestNames[$i]
    if ($actual[$i] -cnotmatch '^[0-9a-f]{64}  ([a-z0-9_.-]+)$' -or $Matches[1] -cne $name) {
        throw $mismatch
    }
    if ($name -cin $names -and $actual[$i] -cnotin $expected) { throw $mismatch }
}
Write-Host "Verified all $($names.Count) SHA-256 checksums ($Platform)"
