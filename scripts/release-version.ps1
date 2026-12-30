function Get-WorkspaceVersion {
    $text = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '../Cargo.toml'))
    $sections = [regex]::Matches($text, '(?ms)^\[workspace\.package\]\s*$(.*?)(?=^\[|\z)')
    if ($sections.Count -ne 1) {
        throw 'Expected one [workspace.package].version in Cargo.toml'
    }
    $versions = [regex]::Matches($sections[0].Groups[1].Value, '(?m)^version\s*=\s*"([^"]+)"\s*$')
    if ($versions.Count -ne 1) {
        throw 'Expected one [workspace.package].version in Cargo.toml'
    }
    $version = $versions[0].Groups[1].Value
    Assert-ReleaseVersion $version
    return $version
}

function Assert-ReleaseVersion([string]$Version) {
    if ($Version -cnotmatch '^(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}\z') {
        throw "Invalid version '$Version', expected major.minor.patch"
    }
    foreach ($part in $Version.Split('.')) {
        if ([long]$part -gt 65535) { throw "Windows version component exceeds 65535 in $Version" }
    }
}
