# Offline tests. All GitHub responses and executable metadata are local fixtures.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/winget.ps1"

$root = Join-Path ([IO.Path]::GetTempPath()) "onomedit winget $([guid]::NewGuid())"
$download = 'https://github.com/RepentStar/Onomeditpp/releases/download/vR0.10.0'
$digest = 'BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD'
$entry = "$($digest.ToLowerInvariant())  onomedit.exe"
$asset = @{ name = 'onomedit.exe'; browser_download_url = "$download/onomedit.exe"; digest = "sha256:$digest" }
$metadata = @{ tag_name = 'vR0.10.0'; draft = $false; prerelease = $false; assets = @($asset) }
$resource = @{ OriginalFilename = 'onomedit.exe'; ProductVersion = 'R0.10.0'; FileVersion = '0.10.0.0' }
$content = 'abc'
$checksums = $entry

function Invoke-RestMethod([string]$Uri) {
    if ($Uri -cne 'https://api.github.com/repos/RepentStar/Onomeditpp/releases/tags/vR0.10.0') {
        throw "Unexpected API URL $Uri"
    }
    $metadata
}

function Invoke-WebRequest([string]$Uri, [string]$OutFile) {
    switch -CaseSensitive ($Uri) {
        "$download/onomedit.exe" { [IO.File]::WriteAllText($OutFile, $content) }
        "$download/SHA256SUMS.txt" { [IO.File]::WriteAllText($OutFile, $checksums) }
        default { throw "Unexpected download $Uri" }
    }
}

function Get-OnomeditBinaryInfo { $resource }

function Assert-Rejected([string]$Reason, [string]$Number = '0.10.0') {
    try { New-OnomeditManifest $Number $root | Out-Null }
    catch {
        if ("$_" -notmatch $Reason) { throw }
        return
    }
    throw "Expected rejection: $Reason"
}

New-Item -ItemType Directory -Path $root | Out-Null
try {
    Assert-Rejected 'Invalid version' 'R0.10.0'
    Assert-Rejected 'Invalid version' '0.10.0-beta'
    Assert-Rejected 'after R0.4.0' '0.4.0'
    $metadata.draft = $true
    Assert-Rejected 'stable release'
    $metadata.draft = $false
    $metadata.prerelease = $true
    Assert-Rejected 'stable release'
    $metadata.prerelease = $false
    $metadata.tag_name = 'vR0.9.0'
    Assert-Rejected 'stable release'
    $metadata.tag_name = 'vR0.10.0'
    $metadata.assets = @($asset, $asset)
    Assert-Rejected 'duplicate'
    $metadata.assets = @($asset)
    $asset.browser_download_url = "$download/onomedit-cli.exe"
    Assert-Rejected 'unexpected onomedit.exe'
    $asset.browser_download_url = "$download/onomedit.exe"
    $content = 'changed'
    Assert-Rejected 'digest mismatch'
    $content = 'abc'
    $resource.ProductVersion = 'R0.9.0'
    Assert-Rejected 'resources'
    $resource.ProductVersion = 'R0.10.0'
    $resource.OriginalFilename = 'onomedit-cli.exe'
    Assert-Rejected 'resources'
    $resource.OriginalFilename = 'onomedit.exe'
    foreach ($checksums in @("$digest  onomedit-cli.exe", "$entry`n$entry", "$('0' * 64)  onomedit.exe")) {
        Assert-Rejected 'Invalid SHA256SUMS'
    }
    if (Get-ChildItem -LiteralPath $root -Force) { throw 'Rejected release left output behind' }

    $checksums = "$('0' * 64)  onomedit-cli.exe`n$entry`n$('1' * 64)  onomedit-gui.exe`n"
    $dir = New-OnomeditManifest '0.10.0' $root
    $expected = Join-Path $root 'manifests/r/RepentStar/Onomedit/0.10.0'
    if ($dir -cne $expected -or @(Get-ChildItem -LiteralPath $dir).Count -ne 4) { throw 'Wrong output layout' }
    $files = @{
        '' = 'version'
        '.installer' = 'installer'
        '.locale.zh-CN' = 'defaultLocale'
        '.locale.en-US' = 'locale'
    }
    foreach ($suffix in $files.Keys) {
        $lines = Get-Content -LiteralPath (Join-Path $dir "RepentStar.Onomedit$suffix.yaml")
        $type = $files[$suffix]
        $required = @('PackageIdentifier: RepentStar.Onomedit', 'PackageVersion: 0.10.0',
            "ManifestType: $type", 'ManifestVersion: 1.28.0',
            "# yaml-language-server: `$schema=https://aka.ms/winget-manifest.$type.1.28.0.schema.json")
        switch ($type) {
            'version' { $required += 'DefaultLocale: zh-CN' }
            'installer' {
                $required += 'InstallerType: portable', 'Commands:', '- onomedit', '- Architecture: x64',
                    "  InstallerUrl: $download/onomedit.exe", "  InstallerSha256: $digest",
                    'Dependencies:', '  PackageDependencies:', '  - PackageIdentifier: Microsoft.VCRedist.2015+.x64'
            }
            'defaultLocale' { $required += 'PackageLocale: zh-CN', 'PackageName: onomedit', 'Publisher: RepentStar' }
            'locale' { $required += 'PackageLocale: en-US' }
        }
        foreach ($line in $required) {
            if ($lines -cnotcontains $line) { throw "Missing in $type manifest: $line" }
        }
        if ($lines -match '/latest/|onomedit-(cli|gui)\.exe') { throw 'Unexpected download' }
    }
    Assert-Rejected 'already exists'
    Write-Host 'WinGet manifest tests passed'
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
