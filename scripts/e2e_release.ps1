# Rust 发布物端到端验证。测试只调用已构建的 exe，不依赖 Python 或开发环境入口。
[CmdletBinding()]
param(
    [string]$FullExecutable = (Join-Path $PSScriptRoot "..\target\release\onomedit.exe"),
    [string]$CliExecutable = (Join-Path $PSScriptRoot "..\target\release\onomedit-cli.exe"),
    [string]$GuiExecutable = (Join-Path $PSScriptRoot "..\target\release\onomedit-gui.exe"),
    [string]$ExpectedVersion
)

$ErrorActionPreference = "Stop"
. "$PSScriptRoot/release-version.ps1"
if (-not $ExpectedVersion) { $ExpectedVersion = Get-WorkspaceVersion }
Assert-ReleaseVersion $ExpectedVersion

function Test-ExecutableResources([string]$Path, [string]$Name, [string]$Description) {
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
    $numeric = "$($info.FileMajorPart).$($info.FileMinorPart).$($info.FileBuildPart).$($info.FilePrivatePart)"
    if ($info.ProductName -cne 'Onomedit' -or $info.ProductVersion -cne "R$ExpectedVersion" -or
        $info.FileVersion -cne "$ExpectedVersion.0" -or $numeric -cne "$ExpectedVersion.0" -or
        $info.OriginalFilename -cne "$Name.exe" -or $info.InternalName -cne $Name -or
        $info.FileDescription -cne "Onomedit ($Description)" -or -not $info.LegalCopyright) {
        throw "Windows 资源与 $Name R$ExpectedVersion 不符: $info"
    }
    $icon = [Drawing.Icon]::ExtractAssociatedIcon($Path)
    if (-not $icon) { throw "图标缺失: $Path" }
    $icon.Dispose()
}

function Resolve-Executable([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "发布物不存在: $Path"
    }
    return (Resolve-Path -LiteralPath $Path).Path
}

function Invoke-Checked([string]$Executable, [string[]]$Arguments) {
    $output = & $Executable @Arguments 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "命令失败 ($LASTEXITCODE): $Executable $($Arguments -join ' ')`n$($output -join [Environment]::NewLine)"
    }
    return $output
}

function Invoke-GuiSmoke([string]$Executable) {
    $bytes = [IO.File]::ReadAllBytes($Executable)
    $peOffset = [BitConverter]::ToInt32($bytes, 0x3c)
    $subsystem = [BitConverter]::ToUInt16($bytes, $peOffset + 24 + 68)
    if ($subsystem -ne 2) {
        throw "GUI-only 发布物必须使用 Windows GUI subsystem: $Executable"
    }
    $process = Start-Process -FilePath $Executable -WindowStyle Hidden -PassThru
    try {
        if (-not $process.WaitForExit(15000)) {
            $process.Kill()
            throw "GUI-only 资源检查超时: $Executable"
        }
        if ($process.ExitCode -ne 0) {
            throw "GUI-only 资源检查失败 ($($process.ExitCode)): $Executable"
        }
    }
    finally { $process.Dispose() }
}

function Assert-Tree([hashtable]$Files) {
    $items = @(Get-ChildItem -LiteralPath $PWD.Path -Force)
    if ($items.Count -ne $Files.Count) { throw "意外的文件树: $items" }
    foreach ($item in $items) {
        if ($item.Name -cnotin $Files.Keys -or
            [IO.File]::ReadAllText($item.FullName) -cne $Files[$item.Name]) {
            throw "文件名或内容错误: $item"
        }
    }
}

function Assert-UndoDone {
    $state = Get-Content -LiteralPath $undo -Raw | ConvertFrom-Json
    if ($state.cursor -cne 'Done' -or $state.sessions.Count -ne 0) { throw "撤销栈未清空" }
}

function Invoke-EditorTests {
    $editor = Join-Path $tempRoot 'mock editor.ps1'
    @'
param($Path)
$ErrorActionPreference = 'Stop'
$lines = [IO.File]::ReadAllLines($Path)
$action = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'action') -Raw
$output = switch ($action) {
    'prefix'   { $lines -replace '^photo-', '旅行-' }
    'template' { foreach ($line in $lines) { '旅行-${seq(width=3)}' } }
    'partial'  { $lines | Where-Object { $_.Contains('photo-a.jpg<-->') } }
    'conflict' { 'same'; 'same' }
    'occupied' { 'taken' }
    'swap'     { $lines[1]; $lines[0] }
    default    { throw "Unknown editor action $action" }
}
[IO.File]::WriteAllLines($Path, [string[]]$output)
'@ | Set-Content -LiteralPath $editor -Encoding utf8NoBOM
    $actionFile = Join-Path $tempRoot 'action'
    foreach ($language in 'zh-CN', 'en-US') {
        Write-Host "== $language 快速上手、模板与部分恢复 =="
        $env:APPDATA = Join-Path $tempRoot $language
        $undo = Join-Path $env:APPDATA 'Onomedit/log/undo.json'
        $folder = New-Item -ItemType Directory -Path (Join-Path $tempRoot "测试 & 照片 ($language)")
        Push-Location -LiteralPath $folder.FullName
        try {
            Invoke-Checked $full @('version') | Out-Null
            Invoke-Checked $full @('config', 'set', 'language', $language) | Out-Null
            Invoke-Checked $full @('config', 'set-editor', (Join-Path $PSHOME 'pwsh.exe'), '-NoProfile', '-File', $editor) | Out-Null
            $original = @{}
            foreach ($letter in 'a','b','c') {
                $original["photo-$letter.jpg"] = $letter
                [IO.File]::WriteAllText((Join-Path $PWD "photo-$letter.jpg"), $letter)
            }
            $rename = @('rename', 'photo-*.jpg', '--sort-by', 'name')
            foreach ($mode in 'template','prefix') {
                [IO.File]::WriteAllText($actionFile, $mode)
                $preview = (Invoke-Checked $full ($rename + '--dry-run')) -join "`n"
                $suffixes = if ($mode -eq 'template') { '001','002','003' } else { 'a','b','c' }
                foreach ($suffix in $suffixes) {
                    if (-not $preview.Contains("旅行-$suffix.jpg")) { throw "预览不符: $preview" }
                }
                Assert-Tree $original
                if (Test-Path -LiteralPath $undo) { throw '预览写入了撤销状态' }
            }

            Invoke-Checked $full $rename | Out-Null
            Assert-Tree @{'旅行-a.jpg'='a'; '旅行-b.jpg'='b'; '旅行-c.jpg'='c'}
            $history = Invoke-Checked $full @('history')
            foreach ($letter in 'a','b','c') {
                if ("photo-$letter.jpg<-->旅行-$letter.jpg" -cnotin $history) {
                    throw "历史与实际落位不符: $history"
                }
            }
            [IO.File]::WriteAllText($actionFile, 'partial')
            Invoke-Checked $full @('restore', '--partial') | Out-Null
            Assert-Tree @{'photo-a.jpg'='a'; '旅行-b.jpg'='b'; '旅行-c.jpg'='c'}
            $entries = (Get-Content -LiteralPath $undo -Raw | ConvertFrom-Json).sessions[0].entries
            if ($entries.Count -ne 2 -or "旅行-b.jpg" -cnotin $entries.new -or
                "旅行-c.jpg" -cnotin $entries.new) { throw "未选条目不符 $($entries.new)" }
            Invoke-Checked $full @('restore', '--yes') | Out-Null
            Assert-Tree $original
            Assert-UndoDone

            Write-Host '== 重复目标、外部占用、交换 =='
            $pair = @('rename','photo-a.jpg','photo-b.jpg','--sort-by','name')
            [IO.File]::WriteAllText($actionFile, 'conflict')
            $before = [IO.File]::ReadAllText($undo)
            $failure = & $full @pair 2>&1
            if ($LASTEXITCODE -eq 0 -or "$failure" -notmatch '目标重名|Duplicate targets') {
                throw "预期重复目标错误: $failure"
            }
            Assert-Tree $original
            if ([IO.File]::ReadAllText($undo) -cne $before) { throw '重复目标修改了撤销状态' }

            [IO.File]::WriteAllText($actionFile, 'occupied')
            [IO.File]::WriteAllText((Join-Path $PWD 'taken.jpg'), 'external')
            $original['taken.jpg'] = 'external'
            Invoke-Checked $cli @('rename','photo-a.jpg') | Out-Null
            Assert-Tree @{'taken (1).jpg'='a'; 'photo-b.jpg'='b'; 'photo-c.jpg'='c'; 'taken.jpg'='external'}
            if ("photo-a.jpg<-->taken (1).jpg" -cnotin (Invoke-Checked $cli @('history'))) {
                throw '占用目标日志缺少实际落位'
            }
            Invoke-Checked $cli @('restore','--yes') | Out-Null
            Assert-Tree $original
            Assert-UndoDone

            [IO.File]::WriteAllText($actionFile, 'swap')
            Invoke-Checked $cli $pair | Out-Null
            Assert-Tree @{'photo-a.jpg'='b'; 'photo-b.jpg'='a'; 'photo-c.jpg'='c'; 'taken.jpg'='external'}
            Invoke-Checked $cli @('restore','--yes') | Out-Null
            Assert-Tree $original
            Assert-UndoDone
        }
        finally { Pop-Location }
    }
}

$full = Resolve-Executable $FullExecutable
$cli = Resolve-Executable $CliExecutable
$gui = Resolve-Executable $GuiExecutable
$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ("onomedit_release_e2e_" + [guid]::NewGuid().ToString("N"))
$previousAppData = $env:APPDATA
$previousGuiSmoke = $env:ONOMEDIT_GUI_SMOKE

New-Item -ItemType Directory -Path $tempRoot | Out-Null
$env:APPDATA = Join-Path $tempRoot "appdata"

try {
    Write-Host "== 发布物 smoke =="
    Test-ExecutableResources $full onomedit 'CLI and GUI'
    Test-ExecutableResources $cli onomedit-cli 'CLI only'
    Test-ExecutableResources $gui onomedit-gui 'GUI only'
    foreach ($exe in $full, $cli) {
        $actual = (Invoke-Checked $exe @("version")) -join "`n"
        if ($actual -cne "onomedit R$ExpectedVersion") { throw "版本不符: $exe ($actual)" }
        Invoke-Checked $exe @("help", "rename") | Out-Null
    }
    $env:ONOMEDIT_GUI_SMOKE = "1"
    try {
        Invoke-GuiSmoke $gui
    }
    finally {
        if ($null -eq $previousGuiSmoke) {
            Remove-Item Env:ONOMEDIT_GUI_SMOKE -ErrorAction SilentlyContinue
        }
        else { $env:ONOMEDIT_GUI_SMOKE = $previousGuiSmoke }
    }

    $source = Join-Path $tempRoot "a.txt"
    $renamed = Join-Path $tempRoot "renamed.txt"
    [IO.File]::WriteAllText($source, "payload", [Text.UTF8Encoding]::new($false))

    Write-Host "== 隔离配置 =="
    Invoke-Checked $cli @("config", "set", "open_editor", "false") | Out-Null
    Invoke-Checked $cli @("config", "set", "expand_subdirs", "false") | Out-Null
    Invoke-Checked $cli @("config", "set", "exclude.hidden", "false") | Out-Null
    $rules = '[{"scope":"stem","kind":"replace","find":"a","replace":"renamed"}]'
    Invoke-Checked $cli @("config", "set", "auto_rules", $rules) | Out-Null
    $config = Invoke-Checked $cli @("config")
    if (($config -join "`n") -notmatch '"auto_rules"') {
        throw "config 输出缺少 auto_rules"
    }

    Write-Host "== rename / history / restore =="
    Invoke-Checked $cli @("rename", $source, "--no-editor") | Out-Host
    if ((Test-Path -LiteralPath $source) -or -not (Test-Path -LiteralPath $renamed)) {
        throw "rename 后文件树不符合预期"
    }

    $history = Invoke-Checked $cli @("history")
    if (($history -join "`n") -notmatch [regex]::Escape($renamed)) {
        throw "history 缺少重命名目标"
    }

    Invoke-Checked $cli @("restore", "--yes") | Out-Host
    if (-not (Test-Path -LiteralPath $source) -or (Test-Path -LiteralPath $renamed)) {
        throw "restore 后文件树不符合预期"
    }

    Write-Host "== dry-run =="
    Invoke-Checked $cli @("rename", $source, "--no-editor", "--dry-run") | Out-Host
    if (-not (Test-Path -LiteralPath $source) -or (Test-Path -LiteralPath $renamed)) {
        throw "dry-run 修改了文件树"
    }

    Invoke-EditorTests
    Write-Host "Rust 发布物 E2E 全部通过"
}
finally {
    if ($null -eq $previousAppData) {
        Remove-Item Env:APPDATA -ErrorAction SilentlyContinue
    }
    else {
        $env:APPDATA = $previousAppData
    }
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}
