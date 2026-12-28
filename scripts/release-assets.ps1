[CmdletBinding()]
param(
    [string]$Directory = (Join-Path $PSScriptRoot '../dist'),
    [switch]$WriteChecksums
)

$ErrorActionPreference = 'Stop'
$names = 'onomedit.exe', 'onomedit-cli.exe', 'onomedit-gui.exe'
$manifest = Join-Path $Directory 'SHA256SUMS.txt'

function Get-Checksums {
    foreach ($name in $names) {
        $path = Join-Path $Directory $name
        if (-not (Test-Path -LiteralPath $path -PathType Leaf) -or (Get-Item -LiteralPath $path).Length -eq 0) {
            throw "Missing or empty executable: $name"
        }
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()
        "$hash  $name"
    }
}

if ($WriteChecksums) {
    $lines = Get-Checksums
    [IO.File]::WriteAllText([IO.Path]::GetFullPath($manifest, $PWD.Path), ($lines -join "`n") + "`n")
}
$actual = @(Get-Content -LiteralPath $manifest)
$expected = Get-Checksums
if ($actual.Count -ne $names.Count -or ($actual -join "`n") -cne ($expected -join "`n")) {
    throw 'SHA256SUMS.txt does not match the three release executables'
}
Write-Host 'Verified all three SHA-256 checksums'
