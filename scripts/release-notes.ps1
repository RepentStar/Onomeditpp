[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Repository,
    [string]$Changelog = (Join-Path $PSScriptRoot '../CHANGELOG.md')
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/release-version.ps1"
Assert-ReleaseVersion $Version
$text = Get-Content -LiteralPath $Changelog -Raw
$pattern = "(?ms)^## R$([regex]::Escape($Version))\r?\n(.*?)(?=^## |\z)"
$entries = [regex]::Matches($text, $pattern)
if ($entries.Count -ne 1 -or $entries[0].Groups[1].Value -notmatch '(?m)^- \S') {
    throw "Missing, empty or duplicate changelog entry R$Version"
}

$url = "https://github.com/$Repository/releases/download/vR$Version"
$downloads = @"
### 下载与命令名

| Windows 文件 | 使用场景 | 启动方式 |
| --- | --- | --- |
| [onomedit.exe]($url/onomedit.exe) | 推荐，命令行和图形界面 | ``.\onomedit.exe version``，无参数启动 GUI |
| [onomedit-cli.exe]($url/onomedit-cli.exe) | 纯命令行和脚本 | ``.\onomedit-cli.exe version`` |
| [onomedit-gui.exe]($url/onomedit-gui.exe) | 纯图形界面 | 双击启动，无控制台 |

| Linux CLI 文件 | 使用场景 | 启动方式 |
| --- | --- | --- |
| [onomedit-cli-linux-x86_64.tar.gz]($url/onomedit-cli-linux-x86_64.tar.gz) | Linux x86_64 静态纯 CLI，无 glibc 依赖 | ``tar -xzf onomedit-cli-linux-x86_64.tar.gz && ./onomedit-cli version`` |
| [onomedit-cli-linux-aarch64.tar.gz]($url/onomedit-cli-linux-aarch64.tar.gz) | Linux ARM64 静态纯 CLI，无 glibc 依赖 | ``tar -xzf onomedit-cli-linux-aarch64.tar.gz && ./onomedit-cli version`` |
"@
$body = $entries[0].Groups[1].Value.Trim()
$highlight = [regex]::Match($body, '(?ms)\A### 本版亮点\r?\n.*?(?=^### |\z)')
if ($highlight.Success) {
    $highlight.Value.TrimEnd()
    ''
    $body = $body.Substring($highlight.Length).TrimStart()
}
$downloads
if ($body) { ''; $body }
@"

### 校验方法

下载 [SHA256SUMS.txt]($url/SHA256SUMS.txt)：

- Windows（PowerShell）：运行 ``Get-FileHash -Algorithm SHA256 .\onomedit.exe``，与对应文件名的哈希比较（下载其他文件时换成相应文件名）。
- Linux：在下载目录运行 ``sha256sum -c SHA256SUMS.txt --ignore-missing``。
"@
