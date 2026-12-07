# 用 vhs 录制 README 演示 GIF。
# 每个演示都在独立的临时沙箱中运行：隔离 APPDATA（配置与日志）、准备演示文件，
# 调用 vhs 录制到 demos/ 目录，结束后清理沙箱。
[CmdletBinding()]
param(
    [string]$Executable = (Join-Path $PSScriptRoot "..\target\release\onomedit.exe"),
    [string[]]$Demo
)

$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$tapeDir = Join-Path $repoRoot "demos"
$exe = $Executable
if (Test-Path -LiteralPath $Executable) {
    $exe = (Resolve-Path -LiteralPath $Executable).Path
}

if (-not (Get-Command vhs -ErrorAction SilentlyContinue)) {
    throw "未找到 vhs，请先安装后重试"
}

if (-not (Test-Path -LiteralPath $exe)) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "未找到 CLI 入口 $exe，且未安装 cargo，请先安装 Rust 工具链"
    }
    Write-Host "未找到 CLI 入口 $exe，执行 cargo build 生成..."
    Push-Location $repoRoot
    try {
        cargo build --locked --release --bin onomedit
    }
    finally {
        Pop-Location
    }
    $exe = (Resolve-Path -LiteralPath (Join-Path $repoRoot "target\release\onomedit.exe")).Path
}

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
            New-Item -Path (Join-Path $dir "IMG_0001.JPG"), (Join-Path $dir "IMG_0002.JPG"), (Join-Path $dir "IMG_0003.JPG") -ItemType File | Out-Null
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
            New-Item -Path (Join-Path $dir "a.tar.gz"), (Join-Path $dir "b.tar.gz") -ItemType File | Out-Null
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
    $previousPath = $env:PATH

    Write-Host "== 录制 $name =="
    try {
        $env:APPDATA = Join-Path $sandbox "appdata"
        $env:ONOMEDIT_DEMO_DIR = $work
        $env:PATH = (Split-Path -Parent $exe) + ";" + $env:PATH

        & $exe config set-editor nvim | Out-Null
        & $spec.Setup $work

        Push-Location $repoRoot
        try {
            vhs $tape
        }
        finally {
            Pop-Location
        }
    }
    finally {
        $env:APPDATA = $previousAppData
        $env:PATH = $previousPath
        Remove-Item Env:ONOMEDIT_DEMO_DIR -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $sandbox -Recurse -Force -ErrorAction SilentlyContinue
    }

    $gif = Join-Path $tapeDir ($spec.Tape -replace '\.tape$', '.gif')
    if (-not (Test-Path -LiteralPath $gif)) {
        throw "录制失败，未生成 $gif"
    }
    Write-Host "已生成 $gif"
}
