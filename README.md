<div align="center">

# <img src="docs/banner.svg" alt="Onomedit" width="410">

[![Release](https://img.shields.io/github/v/release/RepentStar/Onomeditpp)](https://github.com/RepentStar/Onomeditpp/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/RepentStar/Onomeditpp/total)](https://github.com/RepentStar/Onomeditpp/releases)
[![CI](https://github.com/RepentStar/Onomeditpp/actions/workflows/ci.yml/badge.svg)](https://github.com/RepentStar/Onomeditpp/actions/workflows/ci.yml)
[![GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

**像编辑文本一样，批量重命名文件和文件夹**

在记事本、VS Code 或 Vim 里编辑一列文件名，用查找替换、多光标或宏批量修改。改名前可以预览，改名后可以按记录撤销

[下载 Windows 完整版](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit.exe) · [全部版本](https://github.com/RepentStar/Onomeditpp/releases) · [快速上手](#快速上手) · [English](README.en.md)

![在 Vim 中批量替换前缀，查看历史并恢复](demos/rename-restore.gif)

演示使用完整版的 `onomedit` 命令

</div>

## 安装

| Windows 下载 | 适用场景 | 启动方式 |
| --- | --- | --- |
| [onomedit.exe](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit.exe) | **推荐**，命令行和图形界面 | `.\onomedit.exe version`，无参数打开 GUI，附带控制台 |
| [onomedit-cli.exe](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit-cli.exe) | 仅命令行和脚本使用 | `.\onomedit-cli.exe version` |
| [onomedit-gui.exe](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit-gui.exe) | 只用图形界面 | 双击启动，无控制台 |

| Linux CLI 下载 | 适用场景 | 启动方式 |
| --- | --- | --- |
| [onomedit-cli-linux-x86_64.tar.gz](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit-cli-linux-x86_64.tar.gz) | Linux x86_64 纯命令行版（开箱即用） | `tar -xzf onomedit-cli-linux-x86_64.tar.gz && ./onomedit-cli version` |
| [onomedit-cli-linux-aarch64.tar.gz](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit-cli-linux-aarch64.tar.gz) | Linux ARM64 纯命令行版（开箱即用） | `tar -xzf onomedit-cli-linux-aarch64.tar.gz && ./onomedit-cli version` |

Windows 三个文件任选一个即可直接运行，无需安装或配置环境变量。若提示缺少 `VCRUNTIME140.dll`，请安装微软官方的 [Visual C++ v14 x64 运行库](https://aka.ms/vc14/vc_redist.x64.exe)；使用图形界面需要显卡驱动支持 OpenGL 2.0 或更高版本

Linux 发行包为独立静态构建的纯命令行版本，不依赖系统运行库，解压即可运行（不含图形界面）。如需在 Linux 上使用图形界面，请参见[开发与打包](docs/development.md)从源码构建

## 快速上手

### 1. 预览三个新文件名

把完整版 `onomedit.exe` 放进空文件夹，在该目录打开 PowerShell。以下示例使用默认配置，先查看版本，再创建三个空文件并预览改名

```powershell
.\onomedit.exe version
New-Item -ItemType File -Path photo-a.jpg, photo-b.jpg, photo-c.jpg
.\onomedit.exe rename "photo-*.jpg" --sort-by name --dry-run
```

在编辑器里用“全部替换”把 `photo-` 改成 `旅行-`，保留三行，保存并关闭。默认的 `stem` 模式保留 `.jpg` 扩展名。终端会显示以下预览，磁盘上的文件名保持不变

| 原名称 | 预览目标 |
| --- | --- |
| photo-a.jpg | 旅行-a.jpg |
| photo-b.jpg | 旅行-b.jpg |
| photo-c.jpg | 旅行-c.jpg |

### 2. 执行并核对

确认预览无误后，去掉 `--dry-run` 再运行一次，重复刚才的替换。**普通批次在保存并关闭编辑器后会直接执行重命名**

```powershell
.\onomedit.exe rename "photo-*.jpg" --sort-by name
```

改名成功后，运行 `.\onomedit.exe history` 核对最近一次记录。确认是这三个文件且想撤销时，再运行 `.\onomedit.exe restore` 并确认

> 预览不会生成撤销记录，预览后直接恢复可能撤销更早的操作。恢复只能撤销路径变化，无法找回丢失的文件内容，详见[安全与恢复](docs/safety.md)

### 3. 继续使用

把程序目录加入 `PATH` 后可使用下文的 `onomedit`，否则继续用 `.\onomedit.exe`。纯 CLI 版使用 `onomedit-cli`，不支持 `gui` 子命令

> [!NOTE]
> Rust 版和 [Python 版](https://github.com/RepentStar/Onomedit) 都提供 `onomedit` 命令。运行 `onomedit version`，版本号带 `R` 前缀表示当前使用的是 Rust 版。两版共用配置和日志，切换前请参阅[升级与回滚说明](docs/safety.md#从旧版升级与回滚)

首次启动时会自动探测编辑器。用 `onomedit config` 查看设置，也可以用 `set-editor` 指定编辑器

```powershell
onomedit config
onomedit config set-editor nvim     # Neovim
onomedit config set-editor code -w  # VS Code，等待临时文件关闭
```

[功能一览](#功能一览) · [示例](#示例) · [详细文档](#详细文档)

## 功能一览

| 功能           | 说明                                                                  | 上手试试                          |
| -------------- | --------------------------------------------------------------------- | --------------------------------- |
| 编辑器批量改名 | 名字写进临时文件，记事本 / VS Code / Vim 的查找替换、多光标、宏随便用 | `onomedit rename "*.jpg"`         |
| 四种编辑范围   | 只改主名、全名、扩展名，或是整条路径                                  | `--path-type ext`                 |
| 改名顺带搬家   | `full` 模式写新目录就移过去，文件夹自动建；`--absolute` 可直接跨目录  | `--absolute`                      |
| 模板占位符     | `${seq()}`、`${date()}`、`${upper()}` 等变量函数自由组合              | 编辑器里写 `旅行-${seq(width=3)}` |
| 剪贴板 / 管道  | 资源管理器复制后改名，或者管道喂路径                                  | `onomedit rename`                 |
| 通配符 & 递归  | glob 匹配，`-r` 或 `**` 一次搜遍各层子目录                            | `rename ".\照片\*.jpg" -r`        |
| 目录展开       | `--depth` 控制展开几层，`0` 就是改目录本身                            | `--depth 2`                       |
| 历史 & 撤销    | 看记录、逐级恢复，`--partial` 还能挑着恢复                            | `onomedit restore`                |
| 排序 & 编号    | 按名称 / 时间 / 大小排序，`--reverse` 反转，编号顺序跟着走            | `--sort-by mtime`                 |
| Git 忽略过滤   | 默认跳过 `.gitignore` 忽略的文件，未安装 Git 也能正常使用             | `--no-gitignore` 可关             |
| 排除项         | 默认跳过隐藏 / 系统 / 符号链接，还能追加文件、目录、只读              | `--exclude h s`                   |
| 自动规则与预设 | 常用替换 / 正则 / 大小写 / 插入存成规则或预设，支持收藏与导入导出   | `onomedit preset` / `--no-editor` |
| 预览试跑       | `--dry-run` 只看计划不动文件，可选显示文本差异                        | `--dry-run`                       |
| 冲突安全       | 重名自动中止、目标被占用自动编号，支持直接互换文件名                  | 自动处理，不用操心                |
| 名称清理       | 非法字符、保留名、尾随点空格自动收拾干净                              | 默认开启                          |
| GUI            | 拖拽添加、内置编辑、预览确认、逐项勾选、恢复上次                      | `onomedit gui`                    |
| 编辑器适配     | 自动探测编辑器，支持 VS Code 等多标签编辑器和超时保护                 | `config set-editor code -w`       |
| 配置 & 语言    | 支持中英文界面，可按需自定义默认行为                                  | `onomedit config`                 |
| Shell 补全     | bash / zsh / fish / pwsh / psc 补全脚本                               | `onomedit completion pwsh`        |
| 调试日志       | 遇到问题时可用 `--debug` 记录排查日志                                 | `onomedit rename *.jpg --debug`   |
| 三种发行版     | 完整版、纯 CLI、纯 GUI，按需下载                                      | 见[安装](#安装)                   |

## 使用 GUI

```powershell
onomedit gui

# 双击完整版，或不带参数运行，也会打开 GUI
onomedit
```

1. 通过“添加文件”“添加文件夹”“从剪贴板”或拖拽加入路径
2. 选择路径类型；处理目录内容时，勾选“展开子文件夹”并设置层级
3. 点击“开始”打开外部编辑器，保存并关闭后执行重命名；也可以点击“内置编辑”直接在软件内批量修改
4. 点击“预览”可先查看只读计划；“直接应用规则”会跳过编辑器

普通批次默认在编辑后直接执行，模板批次始终显示确认窗口。逐项确认、执行后保留窗口等设置见 [GUI 使用说明](docs/gui.md)

## 示例

以下示例以 PowerShell 为主。先保留 `--dry-run` 查看计划，确认后再去掉该参数执行

### 批量修改前缀

整理剧集或统一文档前缀时，可用查找替换、正则或多光标。重复操作可以保存为[自动规则](docs/auto-rules.md)

在 Vim 中用 `Ctrl+Q` 进入块选择，选中前缀后按 `c` 修改，用 `g Ctrl+A` 递增选中的数字

![块编辑批量编号并预览](demos/quickstart.gif)

处理源码时可以用 Vim 宏重放编辑动作。请先预览匹配范围，已跟踪的文件仍会参与改名，详见 [Git 忽略规则](docs/commands.md#rename-与-git-忽略规则)

![用 Vim 宏批量改名](demos/vim-macro.gif)

### 处理指定文件或多种扩展名

直接列出文件，或用多个 glob 模式收集文件

```powershell
onomedit rename report.txt draft.txt
onomedit rename "*.jpg" "*.png" --dry-run
onomedit rename "C:\My Photos\cover.jpg" "D:\素材\封面.png"
```

默认 `stem` 模式只显示主文件名。例如编辑器中出现 `photo-a`，改为 `旅行-001` 后，目标是 `旅行-001.jpg`，扩展名保持不变

### 只修改扩展名

`--path-type ext` 让编辑器只显示最后一个扩展名

```powershell
onomedit rename "*.jpeg" --path-type ext --dry-run
```

把编辑器中的 `.jpeg` 改为 `.jpg`，`photo-a.jpeg` 就会变成 `photo-a.jpg`。也可以处理整个文件名

```powershell
onomedit rename "archive.tar.gz" --path-type name --dry-run
```

将编辑器中的 `archive.tar.gz` 改为 `backup.zip`，即可同时修改主文件名和扩展名。四种路径类型的对照表见 [路径与输入](docs/usage.md#路径类型)

![路径类型：只编辑扩展名](demos/path-types.gif)

### 递归处理各层子目录

`-r` 会在普通通配符模式的最后一段前加入 `**`

```powershell
onomedit rename ".\照片\*.jpg" -r --dry-run
onomedit rename ".\照片\**\*.jpg" --dry-run
```

这两条命令都会收集“照片”目录及其各层子目录中的 JPG 文件。每个文件仍在原目录中改名

![递归匹配：一次收集各层子目录中的匹配项](demos/recursive.gif)

### 展开目录并排除项目

```powershell
# 处理“素材”的直接子项
onomedit rename ".\素材" --depth 1 --dry-run

# 展开两层，并追加排除隐藏项和系统项
onomedit rename ".\素材" --depth 2 --exclude h s --dry-run

# 保留并修改“素材”目录本身
onomedit rename ".\素材" --depth 0 --dry-run
```

`--depth` 控制匹配完成后的目录展开。匹配规则、排除类型和配置默认值见 [路径与输入](docs/usage.md#输入路径)

### 按照片修改时间编号

```powershell
onomedit rename "*.jpg" --sort-by mtime --dry-run
```

在编辑器中把每一行都改为：

```text
旅行-${seq(width=3)}
```

保存后，模板按编辑器中的行顺序生成 `旅行-001.jpg`、`旅行-002.jpg`、`旅行-003.jpg`。`mtime` 指文件修改时间，与照片的 EXIF 拍摄时间可能不同。加上 `--reverse` 可反转顺序

要把拍摄时间写进文件名，可在编辑器中填写 `${date(taken_at, "yyyyMMdd-HHmmss")}-${stem}`。例如 `IMG_001.jpg` 会变成 `20240501-233025-IMG_001.jpg`。JPEG 和 TIFF 会保留相机当地时间，无法读取拍摄时间时自动改用文件修改时间（`mtime`）。详见[照片拍摄时间](docs/templates.md#照片拍摄时间)

也可以跳过编辑器，直接预览两种 [EXIF 自动规则](docs/auto-rules.md#按-exif-拍摄时间整理照片)

```powershell
# 保留原名，添加拍摄时间前缀
onomedit rename "*.jpg" --preset taken_at_prefix --no-editor --dry-run

# 替换原名，每天从 001 开始编号，如 20240501-001.jpg、20240502-001.jpg
onomedit rename "*.jpg" --preset taken_at_daily_seq --sort-by name --no-editor --dry-run
```

第二条命令按文件名顺序分配同一天的编号。两种预设去掉 `--dry-run` 后都需要在终端确认

需要自定义起始值和步长时，可以写：

```text
IMG-${seq(start=10, step=5, width=3)}
```

结果为 `IMG-010`、`IMG-015`、`IMG-020`

下图改用 `--sort-by name` 按名称排序，编号仍跟随编辑器中的行顺序

![按名称排序并确认编号结果](demos/sort-seq.gif)

### 组合日期、原名和文本函数

在编辑器中写入以下模板，可与普通文本自由组合

```text
${date(mtime, "yyyyMMdd")}-${upper(stem)}
${parent}-${replace(stem, " ", "-")}
${pad(index, width=3)}-${lower(stem)}
```

第一行添加修改日期并将原主文件名转为大写，第二行添加父目录名并替换空格，第三行添加从 `001` 开始的行号。含模板的批次会显示计划，确认后沿用计划中已生成的值

更多变量和函数见 [模板占位符](docs/templates.md)

![模板占位符：按修改日期和原名生成新名称](demos/placeholders.gif)

### 改名并移动文件

在当前工作目录下使用相对路径编辑

```powershell
Set-Location C:\素材
onomedit rename ".\照片\*.jpg" --path-type full --dry-run
```

将编辑器中的一行从 `.\照片\原图.jpg` 改为 `.\归档\旅行\原图.jpg`，文件就会移动到目标目录，所需目录会自动创建

需要跨目录填写完整目标路径时，直接加上 `--absolute`（未显式指定 `--path-type` 时默认本次启用 `full`，无需再写 `--path-type full`；显式传入 `--path-type full --absolute` 同样有效，但不能与非 `full` 的 `--path-type` 混用）

```powershell
onomedit rename ".\照片\*.jpg" --absolute --dry-run
```

例如把 `C:\素材\照片\原图.jpg` 改为 `C:\素材\归档\旅行\原图.jpg`。普通 `full` 模式允许相对路径，使用模板时需要填写完整的绝对路径。绝对路径的校验规则见 [路径与输入](docs/usage.md#--absolute)

![移动文件：相对目录与 absolute 模式](demos/move-paths.gif)

### 交换两个文件的名称

```powershell
onomedit rename a.txt b.txt --path-type name --dry-run
```

在编辑器中把 `a.txt` 改为 `b.txt`，同时把 `b.txt` 改为 `a.txt`。程序会自动安全地完成互换，无需手动中转。重名预检、占用目标编号和循环改名的处理见 [安全与恢复](docs/safety.md#冲突处理)

![冲突处理：重名目标整批中止，占用目标自动编号](demos/conflict-safety.gif)

### 重复任务使用自动规则

把常用操作保存为规则，之后无需逐行编辑

```powershell
onomedit config set auto_rules '[
  {"scope":"stem","kind":"replace","find":" ","replace":"-"},
  {"scope":"stem","kind":"convert","convert":"lower"}
]'

# 预览规则结果
onomedit rename "*.jpg" --no-editor --dry-run

# 确认后直接应用
onomedit rename "*.jpg" --no-editor
```

这组规则会把 `My Photo.JPG` 改为 `my-photo.JPG`。规则保存在配置中，也可以直接使用内置预设、收藏或 `onomedit rename "*.jpg" --preset space_to_hyphen_lower --no-editor --dry-run` 单次套用；详见 [自动规则](docs/auto-rules.md)

![自动规则：不打开编辑器直接应用规则](demos/auto-rules.gif)

### 从剪贴板读取路径

在资源管理器中复制文件或文件夹，然后运行：

```powershell
onomedit rename
```

程序会读取剪贴板中的路径并打开编辑器，适合处理手动挑选的文件

### 从管道读取路径

PowerShell 输出完整路径：

```powershell
Get-ChildItem C:\照片 -File -Filter *.jpg |
    ForEach-Object FullName |
    onomedit rename --dry-run
```

也可以先进入目标目录，再传入裸文件名：

```powershell
Set-Location C:\照片
Get-ChildItem -File -Name *.jpg | onomedit rename --dry-run
```

bash / zsh 示例：

```bash
find /data/photos -maxdepth 1 -type f | onomedit rename --dry-run
```

### 查看历史并恢复

```powershell
onomedit history           # 查看最近一次会话
onomedit restore           # 确认后恢复最近一次会话
onomedit restore --all     # 恢复全部剩余会话
```

只恢复最近一次会话中的部分项目：

```powershell
onomedit restore --partial
```

在编辑器中删除不需要恢复的整行，保留要恢复的行，保存并关闭。恢复依赖日志和当前文件状态，详细行为见 [命令参考](docs/commands.md#restore---all---partial---yes)和[安全与恢复](docs/safety.md#日志与恢复边界)

![选择性恢复：在编辑器里删掉不想恢复的行](demos/restore-partial.gif)

## 详细文档

| 文档                                | 内容                                                     |
| ----------------------------------- | -------------------------------------------------------- |
| [路径与输入](docs/usage.md)         | 路径类型、glob、递归、目录展开、排序及 `rename` 全部参数 |
| [模板占位符](docs/templates.md)     | 变量、函数、编号顺序、严格语法和计划确认                 |
| [自动规则](docs/auto-rules.md)      | 规则字段、内置预设、收藏、导入导出、JSON 配置和完整示例  |
| [命令参考](docs/commands.md)        | `config`、`preset`、`restore`、`history`、`completion` 等子命令 |
| [配置参考](docs/configuration.md)   | 配置文件位置、全部配置键和编辑器探测顺序                 |
| [GUI 使用说明](docs/gui.md)         | 预览、确认、选择执行项和窗口行为                         |
| [安全与恢复](docs/safety.md)        | 名称清理、冲突处理、日志、撤销边界和版本迁移             |
| [常见问题](docs/troubleshooting.md) | 编辑器等待、行数、glob、管道和 GUI 问题                  |
| [开发与打包](docs/development.md)   | 源码运行、项目结构、测试和 Windows 本地构建              |

## 从源码运行

本仓库（Onomeditpp）是 Onomedit 的主仓库，使用 Rust 开发，编码全程由 Codex 完成。[Python 版](https://github.com/RepentStar/Onomedit) 仅修复安全漏洞

项目声明的最低 Rust 版本为 1.88

```powershell
git clone https://github.com/RepentStar/Onomeditpp.git
cd Onomeditpp
cargo run -p onomedit --bin onomedit -- version
cargo run -p onomedit --bin onomedit -- gui
```

纯 CLI 构建、测试和打包命令见 [开发与打包](docs/development.md)

## 许可证

Onomedit 使用 [GPL-3.0-or-later](LICENSE) 许可证
