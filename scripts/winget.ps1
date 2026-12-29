#Requires -Version 7.2
# Prepare a local manifest set only. Never run the downloaded program or publish files.
[CmdletBinding(DefaultParameterSetName = 'Release')]
param(
    [Parameter(ParameterSetName = 'Release')][string]$Version,
    [Parameter(ParameterSetName = 'Baseline', Mandatory)][switch]$Baseline,
    [string]$OutputRoot = (Join-Path $PSScriptRoot '../dist/winget')
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/release-version.ps1"

function Get-OnomeditBinaryInfo([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $pe = [Reflection.PortableExecutable.PEReader]::new($stream)
        try {
            if ($pe.PEHeaders.CoffHeader.Machine -ne 'Amd64' -or
                $pe.PEHeaders.PEHeader.Subsystem -ne 'WindowsCui') {
                throw 'Expected an x64 console executable'
            }
        } finally { $pe.Dispose() }
    } finally { $stream.Dispose() }
    [Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
}

function Get-OnomeditInstallerHash([string]$Version, [string]$Url, [switch]$Baseline) {
    $tag = "vR$Version"
    $release = Invoke-RestMethod "https://api.github.com/repos/RepentStar/Onomeditpp/releases/tags/$tag"
    if ($release.tag_name -cne $tag -or $release.draft -ne $false -or $release.prerelease -ne $false) {
        throw "Expected public stable release $tag"
    }
    $asset = @($release.assets | Where-Object name -CEQ 'onomedit.exe')
    if ($asset.Count -ne 1 -or $asset[0].browser_download_url -cne "$Url/onomedit.exe") {
        throw "Missing, duplicate or unexpected onomedit.exe for $tag"
    }
    $file = [IO.Path]::GetTempFileName()
    try {
        Invoke-WebRequest "$Url/onomedit.exe" -OutFile $file
        $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash
        if ($asset[0].digest -ne "sha256:$hash") { throw "GitHub digest mismatch for $tag" }
        $info = Get-OnomeditBinaryInfo $file
        if ($Baseline) {
            # This exact historical build predates SHA256SUMS.txt and VERSIONINFO.
            if ($Version -cne '0.4.0' -or
                $hash -cne '2B3B100347277D813B813CD2FDB547DD2BD8639A868941EF095416B9A47B127D') {
                throw 'Unexpected baseline binary'
            }
        } else {
            if ($info.ProductVersion -cne "R$Version" -or $info.FileVersion -cne "$Version.0" -or
                $info.OriginalFilename -cne 'onomedit.exe') { throw "Wrong executable resources for $tag" }
            Invoke-WebRequest "$Url/SHA256SUMS.txt" -OutFile $file
            $lines = @(Get-Content -LiteralPath $file | Where-Object { $_ -match '\s+\*?onomedit\.exe\s*$' })
            if ($lines.Count -ne 1 -or $lines[0] -ne "$hash  onomedit.exe") {
                throw "Invalid SHA256SUMS.txt entry for $tag"
            }
        }
        return $hash
    } finally { Remove-Item -LiteralPath $file }
}

function New-OnomeditManifest([string]$Version, [string]$OutputRoot, [switch]$Baseline) {
    Assert-ReleaseVersion $Version
    if (!$Baseline -and [version]$Version -le [version]'0.4.0') {
        throw 'Use a release after R0.4.0, or -Baseline for isolated testing only'
    }
    $id = 'RepentStar.Onomedit'
    $schema = '1.28.0'
    $repo = 'https://github.com/RepentStar/Onomeditpp'
    $url = "$repo/releases/download/vR$Version"
    $root = [IO.Path]::GetFullPath($OutputRoot, $PWD.Path)
    if ($Baseline) { $root = Join-Path $root 'baseline' }
    $parent = Join-Path $root 'manifests/r/RepentStar/Onomedit'
    $dir = Join-Path $parent $Version
    if (Test-Path -LiteralPath $dir) { throw "Output already exists: $dir" }
    $hash = Get-OnomeditInstallerHash $Version $url -Baseline:$Baseline

    function Write-Manifest([string]$Type, [string]$Suffix, [string]$Body) {
        $yaml = @"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.$Type.$schema.schema.json

PackageIdentifier: $id
PackageVersion: $Version
$Body
ManifestType: $Type
ManifestVersion: $schema
"@
        [IO.File]::WriteAllText((Join-Path $staging "$id$Suffix.yaml"), $yaml.Replace("`r`n", "`n") + "`n")
    }

    # Expose the version directory only after all four files are complete.
    $staging = Join-Path $parent ".$Version-$([guid]::NewGuid())"
    New-Item -Path $staging -ItemType Directory | Out-Null
    try {
        Write-Manifest version '' 'DefaultLocale: zh-CN'
        $installer = @"
InstallerType: portable
Commands:
- onomedit
Installers:
- Architecture: x64
  InstallerUrl: $url/onomedit.exe
  InstallerSha256: $hash
"@
        # Keep the historical upgrade fixture unchanged.
        if (!$Baseline) {
            $installer += @"

Dependencies:
  PackageDependencies:
  - PackageIdentifier: Microsoft.VCRedist.2015+.x64
"@
        }
        Write-Manifest installer '.installer' $installer
        Write-Manifest defaultLocale '.locale.zh-CN' @"
PackageLocale: zh-CN
Publisher: RepentStar
PublisherUrl: https://github.com/RepentStar
PublisherSupportUrl: $repo/issues
PackageName: onomedit
PackageUrl: $repo
License: GPL-3.0-or-later
LicenseUrl: $repo/blob/vR$Version/LICENSE
ShortDescription: 使用外部编辑器批量重命名文件和文件夹，支持预览和撤销。
Moniker: onomedit
ReleaseNotesUrl: $repo/releases/tag/vR$Version
"@
        Write-Manifest locale '.locale.en-US' @"
PackageLocale: en-US
ShortDescription: Batch rename files and folders in an external editor with preview and undo.
"@
        [IO.Directory]::Move($staging, $dir)
    } catch {
        Remove-Item -LiteralPath $staging -Recurse -Force
        throw
    }
    return $dir
}

if ($MyInvocation.InvocationName -ne '.') {
    if ($Baseline) { $Version = '0.4.0' }
    elseif (!$PSBoundParameters.ContainsKey('Version')) { $Version = Get-WorkspaceVersion }
    New-OnomeditManifest $Version $OutputRoot -Baseline:$Baseline
}
