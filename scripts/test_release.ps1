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
    $cargoToml = Join-Path $root 'Cargo.toml'
    $originalCargoToml = [IO.File]::ReadAllBytes($cargoToml)
    [IO.File]::WriteAllText($cargoToml, "[workspace]`nmembers = []`n")
    Assert-Failure { Get-WorkspaceVersion } 'Expected one \[workspace\.package\]\.version in Cargo\.toml'
    [IO.File]::WriteAllText($cargoToml, "[workspace.package]`nedition = `"2024`"`n")
    Assert-Failure { Get-WorkspaceVersion } 'Expected one \[workspace\.package\]\.version in Cargo\.toml'
    [IO.File]::WriteAllBytes($cargoToml, $originalCargoToml)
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
    if (-not $notes.Contains('Get-FileHash') -or -not $notes.Contains('sha256sum -c SHA256SUMS.txt --ignore-missing')) {
        throw "Missing checksum instructions in release notes: $notes"
    }
    Assert-Failure { & "$PSScriptRoot/release-notes.ps1" -Version $current -Repository 'owner/repo' -Changelog $changelog } 'changelog entry'

    $assets = "$PSScriptRoot/release-assets.ps1"
    $windowsAssets = 'onomedit.exe','onomedit-cli.exe','onomedit-gui.exe'
    $linuxAssets = 'onomedit-cli-linux-x86_64.tar.gz','onomedit-cli-linux-aarch64.tar.gz'
    $allAssets = $windowsAssets + $linuxAssets
    foreach ($name in $allAssets + @('SHA256SUMS.txt')) {
        if (-not $notes.Contains("/releases/download/vR$target/$name")) { throw "Missing link to $name" }
        if ($name -ne 'SHA256SUMS.txt') { [IO.File]::WriteAllText((Join-Path $root $name), $name) }
    }

    # Test -Platform Windows
    & $assets -Directory $root -Platform Windows -ManifestName SHA256SUMS-windows.txt -WriteChecksums
    & $assets -Directory $root -Platform Windows -ManifestName SHA256SUMS-windows.txt
    if (@(Get-Content -LiteralPath (Join-Path $root 'SHA256SUMS-windows.txt')).Count -ne 3) {
        throw 'Expected 3 entries in SHA256SUMS-windows.txt'
    }
    Assert-Failure { & $assets -Directory $root -Platform All -ManifestName SHA256SUMS-windows.txt } 'does not match'

    # Test -Platform Linux
    & $assets -Directory $root -Platform Linux -ManifestName SHA256SUMS-linux.txt -WriteChecksums
    & $assets -Directory $root -Platform Linux -ManifestName SHA256SUMS-linux.txt
    if (@(Get-Content -LiteralPath (Join-Path $root 'SHA256SUMS-linux.txt')).Count -ne 2) {
        throw 'Expected 2 entries in SHA256SUMS-linux.txt'
    }
    Assert-Failure { & $assets -Directory $root -Platform Windows -ManifestName SHA256SUMS-linux.txt } 'does not match'

    # Test -Platform All (default)
    & $assets -Directory $root -WriteChecksums
    & $assets -Directory $root
    $manifestPath = Join-Path $root 'SHA256SUMS.txt'
    $manifestBytes = [IO.File]::ReadAllBytes($manifestPath)
    if ($manifestBytes.Length -ge 3 -and $manifestBytes[0] -eq 0xEF -and $manifestBytes[1] -eq 0xBB -and $manifestBytes[2] -eq 0xBF) {
        throw 'SHA256SUMS.txt must not have UTF-8 BOM'
    }
    if ($manifestBytes -contains [byte]13) {
        throw 'SHA256SUMS.txt must use LF line endings'
    }
    $manifestLines = @(Get-Content -LiteralPath $manifestPath)
    if ($manifestLines.Count -ne 5) { throw "Expected 5 entries in SHA256SUMS.txt, got $($manifestLines.Count)" }
    for ($i = 0; $i -lt $allAssets.Count; $i++) {
        if (-not $manifestLines[$i].EndsWith("  $($allAssets[$i])")) {
            throw "Unexpected order at index ${i}: $($manifestLines[$i])"
        }
    }

    # A platform download contains only its own assets and the unchanged published manifest.
    foreach ($platform in 'Windows', 'Linux') {
        $download = Join-Path $root $platform
        New-Item -ItemType Directory -Path $download | Out-Null
        $selected = if ($platform -eq 'Windows') { $windowsAssets } else { $linuxAssets }
        foreach ($asset in $selected) {
            Copy-Item -LiteralPath (Join-Path $root $asset) -Destination $download
        }
        Assert-Failure { & $assets -Directory $download -Platform $platform } 'Missing checksum manifest'
        $published = Join-Path $download 'SHA256SUMS.txt'
        Copy-Item -LiteralPath $manifestPath -Destination $published
        & $assets -Directory $download -Platform $platform
        Assert-Failure { & $assets -Directory $download } 'Missing or empty'
        Assert-Failure { & $assets -Directory $download -Platform All } 'Missing or empty'
        if ((Get-FileHash -LiteralPath $published).Hash -cne (Get-FileHash -LiteralPath $manifestPath).Hash) {
            throw 'Verification changed the published manifest'
        }

        $index = [array]::IndexOf($allAssets, $selected[0])
        $other = if ($platform -eq 'Windows') { 3 } else { 0 }
        foreach ($slot in $index, $other) {
            $line = $manifestLines[$slot]
            foreach ($invalid in '', $line.Substring(1), $line.Replace('  ', ' '),
                ('z' + $line.Substring(1)), ($line.Substring(0, 66) + 'extra.bin'),
                $line.ToUpperInvariant(), $manifestLines[$slot + 1]) {
                $bad = $manifestLines.Clone()
                $bad[$slot] = $invalid
                [IO.File]::WriteAllLines($published, $bad)
                Assert-Failure { & $assets -Directory $download -Platform $platform } 'does not match'
            }
        }
        [IO.File]::WriteAllLines($published, [string[]]($manifestLines | Where-Object { $_ -cne $manifestLines[$index] }))
        Assert-Failure { & $assets -Directory $download -Platform $platform } 'does not match'
        [IO.File]::WriteAllText($published, '')
        Assert-Failure { & $assets -Directory $download -Platform $platform } 'does not match'
        [IO.File]::WriteAllBytes($published, $manifestBytes)
        $sample = Join-Path $download $selected[0]
        [IO.File]::AppendAllText($sample, 'changed')
        Assert-Failure { & $assets -Directory $download -Platform $platform } 'does not match'
        [IO.File]::WriteAllText($sample, '')
        Assert-Failure { & $assets -Directory $download -Platform $platform } 'Missing or empty'
        Remove-Item -LiteralPath $sample
        Assert-Failure { & $assets -Directory $download -Platform $platform } 'Missing or empty'
    }

    # Reject mismatched count (extra line)
    [IO.File]::AppendAllText($manifestPath, "0000000000000000000000000000000000000000000000000000000000000000  extra.bin`n")
    Assert-Failure { & $assets -Directory $root -Platform All } 'does not match'
    & $assets -Directory $root -Platform All -WriteChecksums

    # Reject modified file (Windows and Linux)
    $winSample = Join-Path $root 'onomedit.exe'
    [IO.File]::AppendAllText($winSample, 'changed')
    Assert-Failure { & $assets -Directory $root -Platform All } 'does not match'
    Assert-Failure { & $assets -Directory $root -Platform Windows -ManifestName SHA256SUMS-windows.txt } 'does not match'
    [IO.File]::WriteAllText($winSample, 'onomedit.exe')

    $linuxSample = Join-Path $root 'onomedit-cli-linux-aarch64.tar.gz'
    [IO.File]::AppendAllText($linuxSample, 'changed')
    Assert-Failure { & $assets -Directory $root -Platform All } 'does not match'
    Assert-Failure { & $assets -Directory $root -Platform Linux -ManifestName SHA256SUMS-linux.txt } 'does not match'
    [IO.File]::WriteAllText($linuxSample, 'onomedit-cli-linux-aarch64.tar.gz')

    # Reject empty and missing files
    [IO.File]::WriteAllText($linuxSample, '')
    Assert-Failure { & $assets -Directory $root -Platform Linux -WriteChecksums } 'Missing or empty'
    Remove-Item -LiteralPath $linuxSample
    Assert-Failure { & $assets -Directory $root -Platform Linux -WriteChecksums } 'Missing or empty'
    Assert-Failure { & $assets -Directory $root -Platform All -WriteChecksums } 'Missing or empty'

    Remove-Item -LiteralPath $winSample
    Assert-Failure { & $assets -Directory $root -Platform Windows -WriteChecksums } 'Missing or empty'

    Write-Host 'Release preparation, notes and checksum tests passed'
}
finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
