# 用 vhs 录制 README 演示 GIF。
# 每个演示都在独立的临时沙箱中运行：隔离 APPDATA（配置与日志）、准备演示文件，
# 调用 vhs 录制到 demos/ 目录，结束后清理沙箱。
[CmdletBinding()]
param(
    [string]$Executable,
    [string[]]$Demo
)

$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$tapeDir = Join-Path $repoRoot "demos"

if (-not (Get-Command vhs -ErrorAction SilentlyContinue)) {
    throw "未找到 vhs，请先安装后重试"
}

# 优先使用显式指定的程序，其次是 PATH 中的全局 onomedit，最后才回退到仓库构建产物。
$exe = $null
if ($Executable) {
    if (-not (Test-Path -LiteralPath $Executable)) {
        throw "未找到指定的 CLI 入口 $Executable"
    }
    $exe = (Resolve-Path -LiteralPath $Executable).Path
}
else {
    $command = Get-Command onomedit -ErrorAction SilentlyContinue
    if ($command -and $command.Source) {
        $exe = $command.Source
    }
}

if (-not $exe) {
    $built = Join-Path $repoRoot "target\release\onomedit.exe"
    if (Test-Path -LiteralPath $built) {
        $exe = (Resolve-Path -LiteralPath $built).Path
    }
    elseif (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "未找到 onomedit（PATH 与 target\release 均无），且未安装 cargo，请先安装 Rust 工具链"
    }
    else {
        Write-Host "未找到 onomedit，执行 cargo build 生成..."
        Push-Location $repoRoot
        try {
            cargo build --locked --release --bin onomedit
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build 失败，退出码: $LASTEXITCODE"
            }
        }
        finally {
            Pop-Location
        }
        $exe = (Resolve-Path -LiteralPath $built).Path
    }
}
Write-Host "使用 CLI 入口: $exe"

# 每个演示的沙箱准备脚本，参数为演示目录。
$demos = [ordered]@{
    quickstart = @{
        Tape  = "quickstart.tape"
        Setup = { }
    }
    "rename-restore" = @{
        Tape  = "rename-restore.tape"
        Setup = {
            param($dir)
            New-Item -Path (Join-Path $dir "draft-a.txt"), (Join-Path $dir "draft-b.txt"), (Join-Path $dir "draft-c.txt") -ItemType File | Out-Null
        }
    }
    "auto-rules" = @{
        Tape  = "auto-rules.tape"
        Setup = {
            param($dir)
            New-Item -Path (Join-Path $dir "My Photo.JPG"), (Join-Path $dir "My Holiday.JPG") -ItemType File | Out-Null
        }
    }
    placeholders = @{
        Tape  = "placeholders.tape"
        Setup = {
            param($dir)
            New-Item -Path (Join-Path $dir "a.jpg"), (Join-Path $dir "b.jpg"), (Join-Path $dir "c.jpg") -ItemType File | Out-Null
        }
    }
    "path-types" = @{
        Tape  = "path-types.tape"
        Setup = {
            param($dir)
            New-Item -Path (Join-Path $dir "photo-a.jpeg"), (Join-Path $dir "photo-b.jpeg"), (Join-Path $dir "photo-c.jpeg") -ItemType File | Out-Null
        }
    }
    "vim-macro" = @{
        Tape  = "vim-macro.tape"
        Setup = {
            param($dir)
            New-Item -Path (Join-Path $dir "photo 1.jpg"), (Join-Path $dir "photo 2.jpg"), (Join-Path $dir "photo 3.jpg") -ItemType File | Out-Null
        }
    }
    "sort-seq" = @{
        Tape  = "sort-seq.tape"
        Setup = {
            param($dir)
            New-Item -Path (Join-Path $dir "a.jpg"), (Join-Path $dir "b.jpg"), (Join-Path $dir "c.jpg") -ItemType File | Out-Null
        }
    }
    "conflict-safety" = @{
        Tape  = "conflict-safety.tape"
        Setup = {
            param($dir)
            New-Item -Path (Join-Path $dir "a.txt"), (Join-Path $dir "b.txt"), (Join-Path $dir "c.txt") -ItemType File | Out-Null
        }
    }
    "move-paths" = @{
        Tape  = "move-paths.tape"
        Setup = {
            param($dir)
            New-Item -ItemType Directory -Path (Join-Path $dir "照片") -Force | Out-Null
            New-Item -Path (Join-Path $dir "照片\a.jpg"), (Join-Path $dir "照片\b.jpg"), (Join-Path $dir "照片\c.jpg") -ItemType File | Out-Null
        }
    }
    "restore-partial" = @{
        Tape  = "restore-partial.tape"
        Setup = {
            param($dir)
            New-Item -Path (Join-Path $dir "note-1.txt"), (Join-Path $dir "note-2.txt"), (Join-Path $dir "note-3.txt") -ItemType File | Out-Null
        }
    }
    recursive = @{
        Tape  = "recursive.tape"
        Setup = {
            param($dir)
            New-Item -ItemType Directory -Path (Join-Path $dir "照片"), (Join-Path $dir "照片\sub"), (Join-Path $dir "照片\sub\deep") -Force | Out-Null
            New-Item -Path (Join-Path $dir "照片\c.jpg"), (Join-Path $dir "照片\sub\a.jpg"), (Join-Path $dir "照片\sub\deep\b.jpg") -ItemType File | Out-Null
        }
    }
}

$names = if ($Demo) {
    foreach ($name in $Demo) {
        if (-not $demos.Contains($name)) {
            throw "未知演示: $name（可选: $($demos.Keys -join ', ')）"
        }
        $name
    }
}
else {
    @($demos.Keys)
}

foreach ($name in $names) {
    $spec = $demos[$name]
    $tape = Join-Path $tapeDir $spec.Tape
    if (-not (Test-Path -LiteralPath $tape)) {
        throw "缺少 tape 文件: $tape"
    }

    $sandbox = Join-Path ([IO.Path]::GetTempPath()) ("onomedit-demo-$name-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
    $work = Join-Path $sandbox "work"
    New-Item -ItemType Directory -Path $work -Force | Out-Null
    $previousAppData = $env:APPDATA
    $previousDemoDir = $env:ONOMEDIT_DEMO_DIR
    $previousPath = $env:PATH
    $previousNottyFast = $env:NVIM_NOTTYFAST
    $previousColorTerm = $env:COLORTERM
    $previousXdgConfig = $env:XDG_CONFIG_HOME
    $previousNvimApp = $env:NVIM_APPNAME

    Write-Host "== 录制 $name =="
    try {
        $env:APPDATA = Join-Path $sandbox "appdata"
        $env:ONOMEDIT_DEMO_DIR = $work
        $env:PATH = (Split-Path -Parent $exe) + ";" + $env:PATH

        # nvim 0.12 启动时会向终端发能力查询（真彩色 XTGETTCAP、背景色 OSC11、OSC52），
        # vhs 的终端模拟器应答会泄漏成乱码甚至插进缓冲区。这里关掉这些探测：
        #   NVIM_NOTTYFAST=1  -> ttyfast=false，跳过背景色与真彩色查询（查询早于 config，只能用 env）
        #   COLORTERM=truecolor -> 直接认定真彩色，不再查询
        #   隔离 nvim 配置设 termfeatures.osc52=false -> 关掉 OSC52 探测
        $env:NVIM_NOTTYFAST = "1"
        $env:COLORTERM = "truecolor"
        $nvimCfg = Join-Path $sandbox "xdg\onomedit-demo"
        New-Item -ItemType Directory -Path $nvimCfg -Force | Out-Null
        Set-Content -LiteralPath (Join-Path $nvimCfg "init.lua") -Value "vim.g.termfeatures = { osc52 = false }" -Encoding utf8
        $env:XDG_CONFIG_HOME = Join-Path $sandbox "xdg"
        $env:NVIM_APPNAME = "onomedit-demo"

        & $exe config set-editor nvim | Out-Null
        if ($LASTEXITCODE -ne 0) {
            throw "配置演示编辑器失败，退出码: $LASTEXITCODE"
        }
        & $spec.Setup $work

        Push-Location $repoRoot
        try {
            vhs $tape
            if ($LASTEXITCODE -ne 0) {
                throw "vhs 录制 $name 失败，退出码: $LASTEXITCODE"
            }
        }
        finally {
            Pop-Location
        }
    }
    finally {
        $env:APPDATA = $previousAppData
        $env:PATH = $previousPath
        $env:NVIM_NOTTYFAST = $previousNottyFast
        $env:COLORTERM = $previousColorTerm
        $env:XDG_CONFIG_HOME = $previousXdgConfig
        $env:NVIM_APPNAME = $previousNvimApp
        if ($null -eq $previousDemoDir) {
            Remove-Item Env:ONOMEDIT_DEMO_DIR -ErrorAction SilentlyContinue
        }
        else {
            $env:ONOMEDIT_DEMO_DIR = $previousDemoDir
        }
        Remove-Item -LiteralPath $sandbox -Recurse -Force -ErrorAction SilentlyContinue
    }

    $gif = Join-Path $tapeDir ($spec.Tape -replace '\.tape$', '.gif')
    if (-not (Test-Path -LiteralPath $gif)) {
        throw "录制失败，未生成 $gif"
    }
    Write-Host "已生成 $gif"
}
