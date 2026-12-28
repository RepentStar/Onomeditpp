#Requires -Version 7.0
[CmdletBinding(DefaultParameterSetName='Bump', SupportsShouldProcess)]
param(
    [Parameter(Mandatory, ParameterSetName='Bump')]
    [ValidateSet('patch','minor','major')]
    [string]$Bump,
    [Parameter(Mandatory, ParameterSetName='Version')]
    [string]$Version
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/release-version.ps1"

function Update-VersionText([string]$Text, [string]$Pattern) {
    $matchesFound = [regex]::Matches($Text, $Pattern)
    if ($matchesFound.Count -ne 1) { throw "Version mismatch or ambiguous entry in $file" }
    $group = $matchesFound[0].Groups['version']
    if ($group.Value -cne $current) { throw "Version mismatch in $file" }
    return $Text.Remove($group.Index, $group.Length).Insert($group.Index, $Version)
}

function Invoke-CargoCheck([string[]]$Arguments) {
    & cargo @Arguments
    if ($LASTEXITCODE -ne 0) { throw "cargo $Arguments failed. Inspect the local changes." }
}

Push-Location (Join-Path $PSScriptRoot '..')
try {
    $status = git --no-optional-locks status --porcelain --untracked-files=normal
    if ($LASTEXITCODE -ne 0 -or $status) { throw "Expected a clean worktree and index. $status" }
    $current = Get-WorkspaceVersion
    $v = [version]$current
    if ($Bump) {
        $Version = switch ($Bump) {
            'major' { "$($v.Major + 1).0.0" }
            'minor' { "$($v.Major).$($v.Minor + 1).0" }
            'patch' { "$($v.Major).$($v.Minor).$($v.Build + 1)" }
        }
    }
    Assert-ReleaseVersion $Version
    if ([version]$Version -le $v) { throw "Target $Version must be newer than $current" }
    $tag = "vR$Version"
    $existing = git tag --list $tag
    if ($LASTEXITCODE -ne 0 -or $existing) { throw "Cannot use tag $tag" }

    # Build the complete plan in memory. Never ask Cargo to regenerate the lockfile.
    $plan = [ordered]@{}
    foreach ($file in 'Cargo.toml','Cargo.lock','docs/commands.md','tests-rust/fixtures/cli.json','CHANGELOG.md') {
        $text = [IO.File]::ReadAllText((Join-Path $PWD $file))
        switch ($file) {
            'Cargo.toml' {
                $text = Update-VersionText $text '(?ms)^\[workspace\.package\]\s*(?:(?!^\[).)*?^version\s*=\s*"(?<version>[^"]+)"'
            }
            'Cargo.lock' {
                foreach ($package in 'onomedit','onomedit-core','onomedit-platform') {
                    $pattern = '(?m)^\[\[package\]\]\r?\nname = "{0}"\r?\nversion = "(?<version>[^"]+)"' -f $package
                    $text = Update-VersionText $text $pattern
                }
            }
            'docs/commands.md' {
                $text = Update-VersionText $text '(?m)^# onomedit R(?<version>[0-9.]+)\r?$'
            }
            'tests-rust/fixtures/cli.json' {
                $case = @((ConvertFrom-Json -InputObject $text).cases | Where-Object name -CEQ version)
                if ($case.Count -ne 1 -or $case[0].stdout -cne "onomedit R$current`n" -or
                    $case[0].stdout_windows -cne "onomedit R$current`r`n") {
                    throw "Version mismatch in $file"
                }
                $text = Update-VersionText $text '"stdout": "onomedit R(?<version>[0-9.]+)\\n"'
                $text = Update-VersionText $text '"stdout_windows": "onomedit R(?<version>[0-9.]+)\\r\\n"'
            }
            'CHANGELOG.md' {
                $heading = [regex]'(?m)^## 待发布(?=\r?$)'
                if ($heading.Matches($text).Count -ne 1 -or
                    $text -cmatch "(?m)^## R$([regex]::Escape($Version))\s*$" -or
                    $text -cnotmatch '(?ms)^## 待发布\r?\n(?:(?!^## ).)*?^- \S') {
                    throw 'Expected a nonempty pending changelog and no duplicate release'
                }
                $newline = if ($text.Contains("`r`n")) { "`r`n" } else { "`n" }
                $text = $heading.Replace($text, "## 待发布$newline$newline## R$Version")
            }
        }
        $plan[$file] = $text
        Write-Host "$file  R$current -> R$Version"
    }
    if (-not $PSCmdlet.ShouldProcess($tag, 'Prepare local changes and run checks')) { return }
    foreach ($file in $plan.Keys) {
        [IO.File]::WriteAllText((Join-Path $PWD $file), $plan[$file])
    }
    $diffArgs = @('diff','--') + $plan.Keys
    git @diffArgs
    if ($LASTEXITCODE -ne 0) { throw 'Cannot display changes' }

    Invoke-CargoCheck @('fmt','--all','--','--check')
    foreach ($features in 'default','cli') {
        $flags = @('--workspace','--locked')
        if ($features -eq 'cli') { $flags += '--no-default-features' }
        Invoke-CargoCheck (@('clippy') + $flags + @('--all-targets','--','-D','warnings'))
        Invoke-CargoCheck (@('test') + $flags)
    }
    foreach ($file in $plan.Keys) {
        if ([IO.File]::ReadAllText((Join-Path $PWD $file)) -cne $plan[$file]) {
            throw "Unexpected change in $file during checks"
        }
    }
    Write-Host "Prepared $tag locally. Review the diff before committing."
}
finally { Pop-Location }
