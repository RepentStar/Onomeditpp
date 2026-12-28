<div align="center">

<img src="apps/onomedit/assets/onomedit.png" width="96" height="96" alt="Onomedit 应用图标">

# Onomedit

**用你熟悉的文本编辑器批量重命名文件和文件夹**

[下载 Windows 完整版](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit.exe) &emsp; [全部发行版](https://github.com/RepentStar/Onomeditpp/releases)

[功能一览](#功能一览) &emsp; [安装](#安装) &emsp; [快速上手](#快速上手) &emsp; [示例](#示例) &emsp; [详细文档](#详细文档)

</div>

Onomedit 把待改名称写进临时文件，每行一个。你可以用记事本、VS Code 或 Vim 的查找替换、多光标、列编辑和宏批量改名。保存并关闭编辑器后，程序会校验并执行重命名

## 功能一览

| 功能           | 说明                                                                  | 上手试试                          |
| -------------- | --------------------------------------------------------------------- | --------------------------------- |
| 编辑器批量改名 | 名字写进临时文件，记事本 / VS Code / Vim 的查找替换、多光标、宏随便用 | `onomedit rename "*.jpg"`         |
| 四种编辑范围   | 只改主名、全名、扩展名，或是整条路径                                  | `--path-type ext`                 |
| 改名顺带搬家   | `full` 模式写新目录就移过去，文件夹自动建；`--absolute` 能跨目录      | `--path-type full --absolute`     |
| 模板占位符     | `${seq()}`、`${date()}`、`${upper()}` 等变量函数自由组合              | 编辑器里写 `旅行-${seq(width=3)}` |
| 剪贴板 / 管道  | 资源管理器复制后改名，或者管道喂路径                                  | `onomedit rename`                 |
| 通配符 & 递归  | glob 匹配，`-r` 或 `**` 一次搜遍各层子目录                            | `rename ".\照片\*.jpg" -r`        |
| 目录展开       | `--depth` 控制展开几层，`0` 就是改目录本身                            | `--depth 2`                       |
| 历史 & 撤销    | 看记录、逐级恢复，`--partial` 还能挑着恢复                            | `onomedit restore`                |
| 排序 & 编号    | 按名称 / 时间 / 大小排序，`--reverse` 反转，编号顺序跟着走            | `--sort-by mtime`                 |
| Git 忽略过滤   | 默认尊重 `.gitignore`，不误碰仓库忽略的文件                           | `--no-gitignore` 可关             |
| 排除项         | 默认跳过隐藏 / 系统 / 符号链接，还能追加文件、目录、只读              | `--exclude h s`                   |
| 自动规则       | 常用替换 / 正则 / 大小写 / 插入存成规则，不开编辑器直接跑             | `--no-editor`                     |
| 预览试跑       | `--dry-run` 只看计划不动文件，还能显示差异和编辑距离                  | `--dry-run`                       |
| 冲突安全       | 重名整批中止、被占用自动编号、交换 / 链用临时名两阶段搞定             | 自动处理，不用操心                |
| 名称清理       | 非法字符、保留名、尾随点空格自动收拾干净                              | 默认开启                          |
| GUI            | 拖拽添加、预览确认、逐项勾选、恢复上次                                | `onomedit gui`                    |
| 编辑器适配     | 自动探测编辑器，支持 `code -w`、多标签轮询、超时控制                  | `config set-editor code -w`       |
| 配置 & 语言    | 查看 / 修改 / 重置配置，中英文切换，与 Python 版共用配置目录          | `onomedit config`                 |
| Shell 补全     | bash / zsh / fish / pwsh / psc 补全脚本                               | `onomedit completion pwsh`        |
| 调试日志       | `--debug` 记录收集、编辑器等待、移动与恢复细节                        | `onomedit rename *.jpg --debug`   |
| 三种发行版     | 完整版、纯 CLI、纯 GUI，按需下载                                      | 见[安装](#安装)                   |

想动手直接看[快速上手](#快速上手)，更多玩法在[示例](#示例)，细节都在[详细文档](#详细文档)

## 安装

推荐下载 [Windows 完整版 `onomedit.exe`](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit.exe)，在终端使用 `onomedit` 命令。完整版也支持图形界面，无需安装 Python 或额外的 GUI 依赖。其他版本见 [GitHub Releases](https://github.com/RepentStar/Onomeditpp/releases)

| 文件               | 使用方式                                          |
| ------------------ | ------------------------------------------------- |
| `onomedit.exe`     | GUI + CLI 完整版，双击启动 GUI 时会附带控制台窗口 |
| `onomedit-cli.exe` | 纯命令行版本，在终端中以 `onomedit-cli` 运行      |
| `onomedit-gui.exe` | 纯 GUI 版，双击打开且不弹终端窗口，支持文件拖拽   |

在下载目录打开 PowerShell，运行 `.\onomedit.exe version` 查看版本。把程序放入 `PATH` 中的目录后，即可在任意终端使用下文的 `onomedit` 命令。未配置 `PATH` 时，在程序所在目录将命令中的 `onomedit` 换成 `.\onomedit.exe`

> [!NOTE]
> 本仓库（Onomeditpp）是 Onomedit 的主仓库，使用 Rust 开发，编码全程由 Codex 完成。版本号保留 `R` 前缀。[Python 版](https://github.com/RepentStar/Onomedit) 已进入维护阶段，仅修复安全漏洞。两版都提供 `onomedit` 命令，切换前请参阅[升级与回滚说明](docs/safety.md#从旧版升级与回滚)

## 快速上手

### 1. 选择编辑器

首次启动会自动探测编辑器。运行 `onomedit config` 查看设置，也可以手动指定

```powershell
onomedit config
onomedit config set-editor nvim

# VS Code 和 Sublime 使用 -w 等待临时文件关闭
onomedit config set-editor code -w
```

### 2. 在编辑器中改名

在空目录创建三个测试文件，用 `--dry-run` 预览

```powershell
New-Item photo-a.jpg, photo-b.jpg, photo-c.jpg
onomedit rename "*.jpg" --dry-run
```

默认的 `stem` 模式只编辑主文件名，保留 `.jpg` 扩展名。在编辑器中用块编辑批量修改（Ctrl+Q 选列、`c` 统一改、`g Ctrl+A` 递增编号）

| 原名称    | 改为       | 预览目标       |
| --------- | ---------- | -------------- |
| `photo-a` | `旅行-001` | `旅行-001.jpg` |
| `photo-b` | `旅行-002` | `旅行-002.jpg` |
| `photo-c` | `旅行-003` | `旅行-003.jpg` |

保存并关闭编辑器即可查看预览。确认结果后，去掉 `--dry-run` 再执行一次，在重新打开的编辑器中填入相同名称并保存关闭

```powershell
onomedit rename "*.jpg"
onomedit restore  # 需要撤销最近一次重命名时运行
```

![快速上手：用块编辑批量改名并预览](demos/quickstart.gif)

临时文件就是普通文本，可以直接使用编辑器的批量编辑能力。下面用 Vim 宏录制一次修改，再重放到其余行

![用 Vim 宏批量改名](demos/vim-macro.gif)

### 3. 使用 GUI

```powershell
onomedit gui

# 双击完整版，或不带参数运行，也会打开 GUI
onomedit
```

1. 通过“添加文件”“添加文件夹”“从剪贴板”或拖拽加入路径
2. 选择路径类型；处理目录内容时，勾选“展开子文件夹”并设置层级
3. 点击“开始”打开编辑器，保存并关闭后执行重命名
4. 点击“预览”可先查看只读计划；“直接应用规则”会跳过编辑器

普通批次默认在编辑后直接执行，模板批次始终显示确认窗口。逐项确认、执行后保留窗口等设置见 [GUI 使用说明](docs/gui.md)

## 示例

以下示例以 PowerShell 为主。先保留 `--dry-run` 查看计划，确认后再去掉该参数执行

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

### 按名称排序并连续编号

```powershell
onomedit rename "*.jpg" --sort-by name --dry-run
```

在编辑器中把每一行都改为：

```text
旅行-${seq(width=3)}
```

保存后，模板按编辑器中的行顺序生成 `旅行-001.jpg`、`旅行-002.jpg`、`旅行-003.jpg`。把 `--sort-by name` 换成 `--sort-by mtime`，即可按修改时间编号；加上 `--reverse` 可反转顺序

需要自定义起始值和步长时，可以写：

```text
IMG-${seq(start=10, step=5, width=3)}
```

结果为 `IMG-010`、`IMG-015`、`IMG-020`

![排序决定编号顺序，模板计划冻结后确认执行](demos/sort-seq.gif)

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

需要跨目录填写完整目标路径时，使用 `--absolute`

```powershell
onomedit rename ".\照片\*.jpg" --path-type full --absolute --dry-run
```

例如把 `C:\素材\照片\原图.jpg` 改为 `C:\素材\归档\旅行\原图.jpg`。绝对路径的校验规则见 [路径与输入](docs/usage.md#--absolute)

![移动文件：相对目录与 absolute 模式](demos/move-paths.gif)

### 交换两个文件的名称

```powershell
onomedit rename a.txt b.txt --path-type name --dry-run
```

在编辑器中把 `a.txt` 改为 `b.txt`，同时把 `b.txt` 改为 `a.txt`。程序会使用内部临时名称完成交换。重名预检、占用目标编号和重命名链的处理见 [安全与恢复](docs/safety.md#冲突处理)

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

这组规则会把 `My Photo.JPG` 改为 `my-photo.JPG`。规则保存在配置中，可以组合替换、正则、大小写转换、插入和模板；详见 [自动规则](docs/auto-rules.md)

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

![执行重命名、查看日志并恢复](demos/rename-restore.gif)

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
| [自动规则](docs/auto-rules.md)      | 规则字段、执行顺序、JSON 配置和完整示例                  |
| [命令参考](docs/commands.md)        | `config`、`restore`、`history`、`completion` 等子命令    |
| [配置参考](docs/configuration.md)   | 配置文件位置、全部配置键和编辑器探测顺序                 |
| [GUI 使用说明](docs/gui.md)         | 预览、确认、选择执行项和窗口行为                         |
| [安全与恢复](docs/safety.md)        | 名称清理、冲突处理、日志、撤销边界和版本迁移             |
| [常见问题](docs/troubleshooting.md) | 编辑器等待、行数、glob、管道和 GUI 问题                  |
| [开发与打包](docs/development.md)   | 源码运行、项目结构、测试和 Windows 发布构建              |

## 从源码运行

项目要求 Rust 1.88 或更高版本

```powershell
git clone https://github.com/RepentStar/Onomeditpp.git
cd Onomeditpp
cargo run -p onomedit --bin onomedit -- version
cargo run -p onomedit --bin onomedit -- gui
```

纯 CLI 构建、测试和打包命令见 [开发与打包](docs/development.md)

## 许可证

Onomedit 使用 [GPL-3.0-or-later](LICENSE) 许可证
