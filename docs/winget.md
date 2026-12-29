# WinGet 清单与验收

面向发布维护者。首次上架计划使用 R0.4.0 之后的正式版。清单生成脚本只读公开 Release，写入本地目录。它不会运行下载的 EXE、安装软件或提交 PR

## 分发约定

| 项目 | 取值 |
| --- | --- |
| 包标识与发布者 | `RepentStar.Onomedit`，`RepentStar` |
| 包名、Moniker 和命令 | `onomedit` |
| 分发文件 | x64 完整版 `onomedit.exe`，`InstallerType: portable` |
| 运行库 | 正式清单依赖 `Microsoft.VCRedist.2015+.x64`，安装运行库时可能需要管理员权限 |
| 语言 | 默认 `zh-CN`，附加 `en-US` |
| 版本 | 例如清单 `0.4.0` 对应标签 `vR0.4.0` 和命令输出 `onomedit R0.4.0` |

清单沿用 Cargo 三段数字，按 [WinGet 的版本比较规则](https://github.com/microsoft/winget-pkgs/blob/master/doc/Authoring.md#version-sorting-in-winget) 逐段排序。产品版本和命令输出保留 `R`。只声明一个命令，单文件便携包会用它创建命令入口。不要加入 Python 版的安装标识或升级映射。纯 CLI 和纯 GUI 版仍从 GitHub Releases 下载

## 生成与校验

在 Windows 仓库根目录使用 PowerShell 7.2 及以上版本。先运行离线测试，覆盖清单内容、版本、错误附件、校验和与拒绝覆盖。发布测试 `scripts/test_release.ps1` 已包含此项

```powershell
pwsh -NoProfile -File scripts/test_winget.ps1
```

**正式版**需要先公开 GitHub Release。默认读取当前工作区版本，也可以用 `-Version` 指定已发布的三段数字版本。脚本拒绝将 R0.4.0 及更早版本作为首发清单

```powershell
$manifest = & ./scripts/winget.ps1
winget validate --manifest $manifest
```

脚本按 `vR<版本>` 查询正式发行版，从 `https://github.com/RepentStar/Onomeditpp/releases/download/vR<版本>/` 下载完整版及 `SHA256SUMS.txt`。核对 GitHub 附件摘要、实际 SHA-256、校验清单中唯一的完整版条目、x64 控制台子系统、原始文件名和 Windows 版本资源。任何一项失败都应停止，保留原发行文件并调查差异

输出目录为 `dist/winget/manifests/r/RepentStar/Onomedit/<版本>/`，含 version、installer 和两份语言清单。脚本拒绝覆盖已有目录。复验可直接对已有目录运行 `winget validate`，重新生成时用 `-OutputRoot` 指定新的输出根目录

**升级测试基线**单独生成。历史版本 [vR0.4.0](https://github.com/RepentStar/Onomeditpp/releases/tag/vR0.4.0) 没有随附校验清单和版本资源。脚本另外核对已知的公开 EXE 哈希，并将结果隔离在 `dist/winget/baseline/` 下。不要提交这组清单

```powershell
$baseline = & ./scripts/winget.ps1 -Baseline
winget validate --manifest $baseline
```

两个生成命令均须成功返回目录，且各自的 `winget validate` 退出码为 0。清单校验只检查格式与字段，安装行为还需以下验收

首次安装要覆盖缺少 VC++ 运行库的环境，确认 WinGet 能解析并安装依赖。历史基线清单保持原样，升级用例若缺少 `VCRUNTIME140.dll`，先在该用例的虚拟机中安装微软官方 x64 运行库。GUI 验收需要支持 OpenGL 2.0 或更高版本的环境

## 隔离安装与升级

使用可回滚的 Windows 测试虚拟机，记录 `winget --version` 并创建快照。只在测试机上以管理员身份运行 `winget settings --enable LocalManifestFiles`。回到普通用户终端，把 `$baseline`、`$manifest` 设为测试机上相应的四文件目录。每个用例结束后还原快照

1. 在缺少运行库的干净快照上用 `winget install --manifest $manifest --dependency-source winget` 验证首次安装。确认运行库安装成功，Onomedit 位于当前用户的 WinGet 目录。重开终端，检查下方命令输出、完整版 GUI 和临时文件预览。运行库已就绪后，再复验 `winget install --manifest $manifest --scope user --dependency-source winget`。每次重开终端都重新设置变量和测试进程的 `APPDATA`
2. 还原快照后启用本地清单，按以下顺序升级。只用临时文件生成一条可撤销的测试记录。在升级、卸载前后分别核对测试配置目录下的 `config.json` 和 `log` 文件内容，尤其是 `undo.json`。运行应用前先核对文件，避免把应用自己的写入算作安装器操作

在 WinGet v1.30.320 中，`--scope user` 也会限制依赖项的安装范围。缺少运行库时会因微软仅提供机器级安装程序而报 `0x8A150104`；运行库已安装时，`--scope user` 的安装与升级均可正常完成，且 `winget upgrade` 不接受 `--dependency-source`。本地清单安装记录可能显示为 `ARP\User\X64\RepentStar.Onomedit__DefaultSource`。查询时使用 `winget list --name onomedit`，加上 `--source winget` 可能过滤掉尚未上架的记录

```powershell
winget install --manifest $baseline --scope user
# 如需重开终端，重新设置两个清单路径
Get-Command onomedit -All
where.exe onomedit
winget list --name onomedit

# 仅在专用应用测试进程中设置，退出该进程后回到原终端操作 WinGet
pwsh -NoProfile -Command '$env:APPDATA = Join-Path $env:TEMP "onomedit-acceptance"; onomedit version'

winget upgrade --manifest $manifest --scope user
winget list --name onomedit
Get-Command onomedit -All
pwsh -NoProfile -Command '$env:APPDATA = Join-Path $env:TEMP "onomedit-acceptance"; onomedit version'
# 再次执行应提示无可用更新，确认后再卸载
winget upgrade --manifest $manifest --scope user
winget uninstall --manifest $manifest --scope user
```

3. 核对安装记录从 `0.4.0` 升至新数字版本，命令输出对应的 `R` 版本。重复升级应无可用更新。具备对应发行版时验证跨位数排序，如 `0.9.0 → 0.10.0`。本地清单和公共源的安装记录可能不同，公开后还需复验公共源升级
4. 分别测试 Python 版先装、后装和手动下载版已在 PATH 的情况。记录安装前后及卸载后的全部命令路径。按完整路径分别运行各版 `version`，验证 Python 版不会被当作升级对象。卸载仅移除本包的程序和入口，保留其他程序、配置与历史。两版共享数据，见[升级与回滚](safety.md#从旧版升级与回滚)

## 提交与后续维护

- 提交前重新运行 `winget search --source winget --query onomedit`，检查[社区仓库](https://github.com/microsoft/winget-pkgs)和[待审 PR](https://github.com/microsoft/winget-pkgs/pulls?q=is%3Apr+is%3Aopen+onomedit)。出现同名包先核实来源及维护者
- 核对[首次贡献要求](https://github.com/microsoft/winget-pkgs/blob/master/doc/FirstContribution.md)和 [PR 模板](https://github.com/microsoft/winget-pkgs/blob/master/.github/PULL_REQUEST_TEMPLATE.md)中的 Schema 版本。完成隔离验收后，向社区仓库提交单一正式版本的四份 YAML，保留 `manifests/` 以下目录结构。由提交者处理 CLA
- 合并并同步到公共源后，在干净快照中用 `winget show --id RepentStar.Onomedit -e --source winget` 检查版本及下载地址，再用同一标识验证安装、查询与卸载。通过后更新中英文 README 和 PATH 排障说明
- 下次正式发布时手动更新，实测公共源升级且无重复升级提示后再评估自动提交 PR。将来若接入自动化，只处理已公开的正式版，清单失败可独立重试
