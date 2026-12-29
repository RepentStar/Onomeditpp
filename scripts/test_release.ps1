# Exercise the preparation script in disposable files. No actual tags, commits or remotes.
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) "onomedit-test-$([guid]::NewGuid())"
$files = 'Cargo.toml','Cargo.lock','docs/commands.md','tests-rust/fixtures/cli.json','CHANGELOG.md'
$checks = [Collections.Generic.List[string]]::new()
$dirty = ''
$presentTag = ''
$fail = $false

function git {
    $global:LASTEXITCODE = 0
    switch -Wildcard ("$args") {
        '--no-optional-locks status *' { $dirty }
        'tag --list *' { if ($presentTag -and $args[-1] -eq $presentTag) { $presentTag } }
        'diff -- *' { }
        default { throw "Unexpected git $args" }
    }
}

function cargo {
    $checks.Add("$args")
    $global:LASTEXITCODE = [int]$fail
}

function Assert-Failure([scriptblock]$Action, [string]$Reason) {
    try { & $Action | Out-Null }
    catch {
        if ("$_" -notmatch $Reason) { throw }
        return
    }
    throw "Expected failure: $Reason"
}

function Get-Snapshot {
    foreach ($file in $files) { (Get-FileHash -LiteralPath (Join-Path $root $file)).Hash }
}

New-Item -ItemType Directory -Path $root | Out-Null
try {
    foreach ($file in $files + @('scripts/release.ps1','scripts/release-version.ps1')) {
        $destination = Join-Path $root $file
        [IO.Directory]::CreateDirectory((Split-Path $destination)) | Out-Null
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot "../$file") -Destination $destination
    }
    $scriptPath = Join-Path $root 'scripts/release.ps1'
    $changelog = Join-Path $root 'CHANGELOG.md'
    [IO.File]::WriteAllText($changelog, "## 待发布`n`n### 本版亮点`n`n- test`n")
    . "$root/scripts/release-version.ps1"
    $current = Get-WorkspaceVersion
    $v = [version]$current
    $next = "$($v.Major).$($v.Minor).$($v.Build + 1)"
    $before = Get-Snapshot
    $preview = & $scriptPath -Bump patch -WhatIf 6>&1
    foreach ($file in $files) {
        if ("$preview" -notlike "*$file  R$current -> R$next*") { throw "Missing preview: $file" }
    }
    if (Compare-Object $before (Get-Snapshot)) { throw 'Preview modified files' }
    foreach ($dirty in ' M file','M  file','?? file') {
        Assert-Failure { & $scriptPath -Bump minor } 'clean worktree'
    }
    $dirty = ''
    $presentTag = "vR$next"
    Assert-Failure { & $scriptPath -Bump patch } 'Cannot use tag'
    $presentTag = ''
    Assert-Failure { & $scriptPath -Version $current } 'must be newer'
    Assert-Failure { & $scriptPath -Version '1.2.3-rc' } 'Invalid version'
    Assert-Failure { & $scriptPath -Version '1.2.65536' } 'exceeds'
    Assert-Failure { & $scriptPath -Version $next -Bump major } '.'
    $lock = Join-Path $root 'Cargo.lock'
    $original = [IO.File]::ReadAllText($lock)
    [IO.File]::WriteAllText($lock, $original.Replace("version = `"$current`"", 'version = "0.0.0"'))
    Assert-Failure { & $scriptPath -Bump major } 'Version mismatch'
    [IO.File]::WriteAllText($lock, $original)
    if ($checks.Count -or (Compare-Object $before (Get-Snapshot))) { throw 'Preflight wrote changes' }

    $fail = $true
    Assert-Failure { & $scriptPath -Version $next } 'cargo fmt .* failed'
    if ($checks.Count -ne 1 -or (Get-WorkspaceVersion) -ne $next) { throw 'Check failure handling' }
    $fail = $false
    $checks.Clear()
    [IO.File]::WriteAllText($changelog, "## 待发布`n`n- second`n`n## R$next`n`n- test`n")
    $before = Get-Snapshot
    & $scriptPath -Bump minor
    $target = "$($v.Major).$($v.Minor + 1).0"
    $after = Get-Snapshot
    for ($i = 0; $i -lt $files.Count; $i++) {
        if ($before[$i] -eq $after[$i]) { throw "Unchanged file $($files[$i])" }
    }
    if ((Get-WorkspaceVersion) -ne $target -or $checks.Count -ne 5 -or
        $checks[0] -ne 'fmt --all -- --check' -or
        $checks[3] -ne 'clippy --workspace --locked --no-default-features --all-targets -- -D warnings' -or
        $checks[4] -ne 'test --workspace --locked --no-default-features') { throw "Bad checks: $checks" }
    $expected = [regex]::Replace($original, '(?m)(^name = "onomedit(?:-core|-platform)?"\r?\nversion = ")[^"]+', ('${1}' + $target))
    if ([IO.File]::ReadAllText($lock) -cne $expected) { throw 'Unrelated lockfile change' }
    if (-not [IO.File]::ReadAllText($changelog).Contains("## R$target`n`n- second`n`n## R$next")) {
        throw 'Changelog history was not preserved'
    }
    $notes = (& "$PSScriptRoot/release-notes.ps1" -Version $target -Repository 'owner/repo' -Changelog $changelog) -join "`n"
    if (-not $notes.Contains('- second') -or $notes.Contains('- test') -or $notes.Contains('/latest/')) {
        throw "Wrong changelog section: $notes"
    }
    Assert-Failure { & "$PSScriptRoot/release-notes.ps1" -Version $current -Repository 'owner/repo' -Changelog $changelog } 'changelog entry'
    $assets = "$PSScriptRoot/release-assets.ps1"
    foreach ($name in 'onomedit.exe','onomedit-cli.exe','onomedit-gui.exe','SHA256SUMS.txt') {
        if (-not $notes.Contains("/releases/download/vR$target/$name")) { throw "Missing link to $name" }
        if ($name -ne 'SHA256SUMS.txt') { [IO.File]::WriteAllText((Join-Path $root $name), $name) }
    }
    & $assets -Directory $root -WriteChecksums
    & $assets -Directory $root
    $sample = Join-Path $root 'onomedit.exe'
    [IO.File]::AppendAllText($sample, 'changed')
    Assert-Failure { & $assets -Directory $root } 'does not match'
    Remove-Item -LiteralPath $sample
    Assert-Failure { & $assets -Directory $root -WriteChecksums } 'Missing or empty'
    Write-Host 'Release preparation, notes and checksum tests passed'
}
finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}

& "$PSScriptRoot/test_winget.ps1"
