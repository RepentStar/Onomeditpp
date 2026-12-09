<div align="center">

<img src="apps/onomedit/assets/onomedit.png" width="96" height="96" alt="Onomedit 应用图标">

# Onomeditpp

**用你熟悉的文本编辑器批量重命名文件和文件夹**

[下载 Windows 版](#安装) &emsp; [快速上手](#五分钟快速上手) &emsp; [命令参考](#全部子命令) &emsp; [配置参考](#配置参考)

</div>

Onomedit 把待改名称写进临时文件，每行一个。你可以在记事本、VS Code 或 Vim 里用查找替换、多光标、列编辑或宏改名。保存并关闭编辑器后，Onomedit 校验修改，执行重命名并记录日志

## 安装

### 使用 Windows 预编译程序

从 [GitHub Releases](https://github.com/RepentStar/Onomeditpp/releases) 下载所需版本。三个版本都可直接运行，无需安装 Python 或额外的 GUI 依赖

| 文件               | 使用方式                                                           |
| ------------------ | ------------------------------------------------------------------ |
| `onomedit.exe`     | GUI + CLI 完整版，双击启动 GUI 时会附带一个控制台窗口              |
| `onomedit-cli.exe` | 体积较小的纯命令行版本，在终端中以 `onomedit-cli` 运行             |
| `onomedit-gui.exe` | 纯 GUI 版，双击打开 GUI 且不弹终端窗口，支持文件拖拽，不支持命令行 |

把下载的程序放进 `PATH` 中的目录，即可在任意终端调用。下文的命令以 `onomedit` 为例。自行编译见[从源码运行](#从源码运行)

> [!NOTE]
> Onomeditpp 是 Onomedit 的 Rust 实现，编码全程由 Codex 完成。两种实现沿用 `onomedit` 程序名，设置互通，基本用法一致。也可以使用 [Python 实现](https://github.com/RepentStar/Onomedit)

## 五分钟快速上手

### 第一次使用 CLI

首次启动会自动探测编辑器。运行 `onomedit config` 查看当前设置，也可以手工选择编辑器

```powershell
onomedit config
onomedit config set-editor nvim

# VS Code 和 Sublime 使用 -w 等待临时文件关闭
onomedit config set-editor code -w
```

在空目录里创建三个测试文件，用 `--dry-run` 预览重命名

```powershell
New-Item photo-a.jpg, photo-b.jpg, photo-c.jpg
onomedit rename "*.jpg" --dry-run
```

默认的 `stem` 模式只让你编辑主文件名，保留 `.jpg` 扩展名。在编辑器中逐行修改

| 编辑器中的原名称 | 改为       | 预览目标       |
| ---------------- | ---------- | -------------- |
| `photo-a`        | `旅行-001` | `旅行-001.jpg` |
| `photo-b`        | `旅行-002` | `旅行-002.jpg` |
| `photo-c`        | `旅行-003` | `旅行-003.jpg` |

保存并关闭编辑器，在终端查看预览。确认后运行下面的命令，在新打开的编辑器里填入相同的名称，保存并关闭以执行重命名

```powershell
onomedit rename "*.jpg"
```

要撤销最近一次重命名，运行 `onomedit restore` 并确认

![快速上手：在编辑器中逐行改名并预览](demos/quickstart.gif)

### 第一次使用 GUI

```powershell
onomedit gui

# 直接双击完整版，或不带参数，也会打开 GUI
onomedit
```

1. 用“添加文件”“添加文件夹”“从剪贴板”或拖拽加入路径
2. 选择路径类型；需要处理目录内容时勾选“展开子文件夹”并设置层级
3. 点击“预览”，在编辑器里逐行改名，保存并关闭后查看只读计划
4. 准备执行时用“开始”打开编辑器，或用“直接应用规则”跳过编辑器

GUI 默认在编辑后直接执行，完成后退出。用下面的命令开启逐项确认，并在重命名后保持窗口打开

```powershell
onomedit config set skip_confirmation false
onomedit config set exit_after false
```

## 主要功能

| 操作                                     | 支持内容                                                                                                                |
| ---------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| [收集与排序](#输入路径)                  | 显式路径、glob、递归、管道和剪贴板。按名称、路径、修改时间、创建时间或大小排序，可反转。                                |
| [选择编辑范围](#路径类型)                | 可编辑完整路径、完整文件名、主文件名或扩展名。                                                                          |
| [占位符](#占位符)与[自动规则](#自动规则) | 插入编号、日期、文件时间、父目录、随机数或 GUID。支持普通替换、忽略大小写替换、正则替换、大小写及全半角转换、首尾插入。 |
| [预览与校验](#安全机制与使用建议)        | 支持 dry-run、行数校验、非法名称清理、重名预检、占用目标自动编号，以及重命名链和环。                                    |
| [按日志恢复](#日志与恢复边界)            | 成功的操作都会记入日志，可按会话逐级撤销、恢复全部剩余会话或手工选择当前会话中的记录。                                  |

## 路径类型

以 `C:\照片\a.tar.gz` 为例，路径类型决定临时文件展示哪一部分，以及保存后改动的范围

| 模式           | 编辑器显示         | 改为                 | 最终路径              |
| -------------- | ------------------ | -------------------- | --------------------- |
| `stem`（默认） | `a.tar`            | `archive`            | `C:\照片\archive.gz`  |
| `name`         | `a.tar.gz`         | `archive.zip`        | `C:\照片\archive.zip` |
| `ext`          | `.gz`              | `.zip`               | `C:\照片\a.tar.zip`   |
| `full`         | `C:\照片\a.tar.gz` | `C:\归档\archive.gz` | `C:\归档\archive.gz`  |

`stem` 和 `ext` 以最后一个扩展名为界，填写扩展名时通常要带 `.`。用 `full` 改名并移动时，程序会按需创建目标目录

![路径类型：只编辑扩展名](demos/path-types.gif)

用 `--path-type` 临时指定模式

```powershell
onomedit rename "*.jpg" --path-type stem
onomedit rename "*.jpeg" --path-type ext
onomedit rename "*.txt" --path-type name
onomedit rename "C:\待整理\*" --path-type full --dry-run
```

用 `config set` 修改默认值

```powershell
onomedit config set path_type name
```

## 输入路径

### 显式路径和 glob 通配符

```powershell
onomedit rename report.txt
onomedit rename a.txt b.txt "C:\My Photos\c.jpg"
onomedit rename "*.jpg"                 # * 不跨目录层级
onomedit rename "?.jpg"                 # a.jpg、1.jpg 等
onomedit rename "img[0-9].jpg"          # img0.jpg 到 img9.jpg
onomedit rename "*.jpg" "*.png"         # 同时匹配两类，推荐写法
```

路径含空格时请加引号。不存在的路径会被忽略；所有输入都无效时会报错

请不要写 `*[jpg,png]`，它是“匹配一个字符”的字符类，不表示扩展名集合。`*.{jpg,png}` 只可能由部分 Unix shell 预先展开，程序本身不支持；请并列写多个模式。模式重叠、重复路径或父子目录重叠时，Onomedit 会在处理前去重

### 递归匹配通配符

独占一个路径段的 `**` 匹配零层或任意多层目录。`./**/*.txt` 搜索当前目录及各层子目录，`./sub/**` 匹配 `sub` 本身及各层子项。写在同一个名称里的 `**` 按普通通配符处理，例如 `./**.txt` 等效于 `./*.txt`，如果想递归搜索匹配当前位置下所有 `.txt` 文件请用 `-r`

`-r` 或 `--recursive` 会在通配符模式的最后一个路径段前插入 `**`。例如，`-r './src/*.txt'` 等效于 `'./src/**/*.txt'`。模式已有独立的 `**` 时沿用原模式，显式文件和目录路径直接进入目录展开步骤

```powershell
onomedit rename './*.txt' -r --dry-run
onomedit rename "C:\test_files\**\report*.docx" --dry-run
onomedit rename "C:\test_files\report*.docx" -r --dry-run
onomedit rename './**/*.txt' --depth 0 --dry-run
```

默认 `stem` 模式保留 `.docx` 扩展名，每个文件仍在原目录中改名。通配符请加引号，避免被 shell 提前展开。确认预览后，去掉 `--dry-run` 执行

> [!IMPORTANT]
> **匹配**和**展开**是两回事，Onomedit 先进行匹配，再对匹配好的目标进行展开
> `--depth` 和 `subdirs_depth` 只控制匹配完成后如何处理目录项

### 目录和展开层级

内建配置启用目录展开，深度为 `0`。例如，`onomedit rename './*'` 会选中当前目录的直接子项，包括文件和目录

- `0` 保留目录本身
- `1` 用直接子项替换目录
- `N` 用第 1 到第 `N` 层的子项替换目录

```powershell
onomedit rename .\照片                       # 使用配置中的展开设置
onomedit rename .\照片 --depth 1             # 只处理直接子项
onomedit rename .\照片 --depth 3 --dry-run   # 最多展开三层
onomedit rename .\照片 --depth 0             # 修改“照片”目录本身
```

`--depth N` 在本次操作中覆盖配置深度并开启目录展开。省略该参数时，按配置文件中的 `expand_subdirs` 和 `subdirs_depth` 处理

### 剪贴板

不提供 `paths` 且 stdin 是交互终端时，`rename` 会读取剪贴板路径：

```powershell
# 先在资源管理器中复制文件或文件夹
onomedit rename
```

Windows 优先读取资源管理器的文件列表（CF_HDROP），也能解析以空格或换行分隔的文本路径；带空格的文本路径应放在双引号内。macOS 使用 `pbpaste`，Linux 会尝试 `xclip` 或 `xsel`

### stdin 管道

未提供 `paths` 且 stdin 来自管道时，逐行读取路径，优先于剪贴板。相对路径按 Onomedit 的当前工作目录解析

bash / zsh 示例：

```bash
find /data/photos -maxdepth 1 -type f | onomedit rename --path-type stem
cd /data/photos
ls | onomedit rename
```

PowerShell 应输出完整路径；不要把 `Get-ChildItem` 的格式化表格直接传入：

```powershell
Get-ChildItem C:\照片 -File | ForEach-Object FullName | onomedit rename

# 或先进入目标目录，再传裸文件名
Set-Location C:\照片
Get-ChildItem -File -Name *.jpg | onomedit rename
```

空管道会中止，不会回退剪贴板。文件名包含换行时不适合逐行管道输入

## `rename`：完整参数参考

运行 `onomedit rename --help` 查看命令帮助

```text
onomedit rename [--dry-run] [--no-editor]
                [--path-type {full,name,stem,ext}] [--absolute] [--multi-tab]
                [--timeout 秒] [--sort-by 键] [--reverse]
                [-r | --recursive] [--depth N] [--exclude 类型 [类型 ...]]
                [paths ...]
```

### 位置参数 `paths`

零个或多个文件、目录或 glob 模式。缺省时读取 stdin 管道或剪贴板

```powershell
onomedit rename a.txt b.txt "*.jpg"
```

### `--dry-run`

生成并显示计划，但不执行。它默认仍会打开编辑器；若只想预览自动规则，请同时用 `--no-editor`

```powershell
onomedit rename "*.jpg" --dry-run
onomedit rename "*.jpg" --no-editor --dry-run
```

开启以下配置后，dry-run 还会显示文本差异和编辑距离：

```powershell
onomedit config set preview.diff true
onomedit config set preview.distance true
```

### `--no-editor`

不打开编辑器，直接对原名称应用自动规则、占位符和安全清理。没有规则时通常不会产生变化

```powershell
onomedit rename "*.txt" --no-editor --dry-run
```

### `--path-type {full,name,stem,ext}`

临时指定本次编辑范围。四个值及其示例见[路径类型](#路径类型)

```powershell
onomedit rename "*.jpeg" --path-type ext
```

### `--absolute`

本次运行使用 `full` 路径类型时，可以用 `--absolute` 将选中的文件和目录以绝对路径写入编辑器。配置已设为 `full` 时可省略 `--path-type full`。按原顺序在每行填写一个完整的目标路径

```powershell
onomedit rename --path-type full --absolute --dry-run '.\照片\*.jpg'
```

例如将 `C:\素材\照片\原图.jpg` 改为 `C:\素材\归档\旅行\原图.jpg`。Windows 也接受 `\\server\share\归档\原图.jpg`，POSIX 使用以 `/` 开头的路径。空行、相对路径、根目录、尾随分隔符和 `..` 路径段会中止整个批次。使用 `--no-editor` 时，程序直接对绝对源路径应用规则

预览显示请求的目标。实际执行在同一卷内移动，按需创建父目录，并用 `原图 (1).jpg` 这类序号避开已被占用的名称。重复目标和目录依赖会在执行前报错。移动需要文件系统支持无覆盖重命名。成功日志记录实际落位的绝对路径，可在任意工作目录运行 `onomedit restore` 恢复

### `--multi-tab`

适用于 VS Code、Notepad++ 等已有实例或多标签编辑器。启用后直接轮询临时文件是否保存，而不只依赖编辑器进程退出

```powershell
onomedit rename "*.txt" --multi-tab
onomedit config set multi_tab true
```

使用 VS Code 时仍建议配置 `code -w`。如果普通等待方式在编辑器启动后立即返回，再尝试 `--multi-tab`

### `--timeout 秒`

临时设置等待编辑器保存的最长秒数，接受整数或小数；默认 120 秒。普通编辑器进程、启动器和多标签模式等待超时都会中止操作，CLI 返回退出码 1。此时源文件保持原状，临时编辑文件会被清理，编辑器进程继续由用户管理

```powershell
onomedit rename "*.jpg" --timeout 600
onomedit rename "*.jpg" --timeout 30.5
```

### `--sort-by 键`

决定临时文件的行顺序，也决定 `<n>` 编号顺序

| 键        | 顺序                               | 示例                                            |
| --------- | ---------------------------------- | ----------------------------------------------- |
| `default` | 保持收集顺序                       | `onomedit rename a.txt b.txt --sort-by default` |
| `name`    | 文件名，不区分大小写               | `onomedit rename . --depth 1 --sort-by name`    |
| `path`    | 完整路径                           | `onomedit rename . --depth 2 --sort-by path`    |
| `mtime`   | 修改时间，旧到新                   | `onomedit rename . --depth 1 --sort-by mtime`   |
| `ctime`   | 创建时间，旧到新                   | `onomedit rename . --depth 1 --sort-by ctime`   |
| `size`    | 文件大小，小到大；目录按系统统计值 | `onomedit rename . --depth 1 --sort-by size`    |

持久设置：

```powershell
onomedit config set sort_by mtime
```

### `--reverse`

反转本次顺序。与 `--sort-by` 一起用时得到降序；默认排序下反转收集顺序

```powershell
onomedit rename "*.jpg" --sort-by name --reverse
onomedit rename a.jpg b.jpg c.jpg --reverse
```

它只能临时开启反转，不能临时关闭配置中已开启的 `sort_reverse`。关闭时执行 `onomedit config set sort_reverse false`

### `-r` / `--recursive`

在普通通配符模式的最后一个路径段前插入 `**`。详见[递归匹配通配符](#递归匹配通配符)

### `--depth N`

临时覆盖匹配后的目录展开深度，并开启目录展开。内建深度为 `0`，保留目录本身

```powershell
onomedit rename .\素材 --depth 0
onomedit rename .\素材 --depth 1
onomedit rename .\素材 --depth 5 --dry-run
```

### `--exclude 类型...`

在已有 `exclude.*` 配置上追加本次排除项；未列出的类型保持原值。参数可接多个值，也可重复出现

| 短名 | 全名       | 排除对象 | 示例                                      |
| ---- | ---------- | -------- | ----------------------------------------- |
| `f`  | `file`     | 普通文件 | `onomedit rename . --depth 1 --exclude f` |
| `d`  | `dir`      | 目录     | `onomedit rename . --depth 2 --exclude d` |
| `l`  | `link`     | 符号链接 | `onomedit rename . --depth 2 --exclude l` |
| `r`  | `readonly` | 只读项   | `onomedit rename . --depth 1 --exclude r` |
| `h`  | `hidden`   | 隐藏项   | `onomedit rename . --depth 2 --exclude h` |
| `s`  | `system`   | 系统项   | `onomedit rename . --depth 2 --exclude s` |

```powershell
onomedit rename .\素材 --depth 2 --exclude h s --dry-run
onomedit rename .\素材 --exclude file --exclude dir
```

默认已排除符号链接、隐藏项和系统项。`--exclude` 不能取消已有排除；若要包含隐藏文件：

```powershell
onomedit config set exclude.hidden false
```

## 占位符

当 `apply_rules` 和 `enable_envvars` 均为 `true` 时，占位符会在编辑后的文件名部分和规则结果中展开。处理顺序是：自动规则 → 占位符 → 安全名称清理

| 写法                 | 含义                               | 示例结果                                         |
| -------------------- | ---------------------------------- | ------------------------------------------------ |
| `<n>起始;位数;步长;` | 批次内递增编号；相同参数组共享计数 | `<n>1;3;1;` → `001`、`002`、`003`                |
| `<d>格式;`           | 当前日期和时间                     | `<d>yyyyMMdd;` → `20260823`                      |
| `<t>格式;`           | 原文件修改时间                     | `<t>yyyy-MM-dd;` → `2026-08-20`                  |
| `<tc>格式;`          | 原文件创建时间                     | `<tc>HHmmss;` → `093015`                         |
| `<f>`                | 直接父目录名                       | `C:\相册\a.jpg` → `相册`                         |
| `<p>`                | 向上找到的第一个非隐藏父目录名     | 隐藏目录层级中可回退到可见父目录                 |
| `<r>`                | 每处独立的 8 位随机数字            | `04271836`                                       |
| `<rg>`               | 每处独立的 UUID/GUID               | `f47ac10b-...`                                   |
| `<clip>`             | 单行剪贴板文本上下文               | 无文本、多行文本或当前入口未提供上下文时保留原样 |

日期支持 `yyyy`、`yy`、`MM`、`M`、`dd`、`d`、`HH`、`H`、`hh`、`h`、`mm`、`m`、`ss`、`s`、`fff`

```text
IMG-<d>yyyyMMdd;-<n>1;4;1;
# → IMG-20260823-0001、IMG-20260823-0002……

<f>-<n>10;3;5;
# → 父目录名-010、父目录名-015……

<t>yyyyMMdd-HHmmss;-<r>
# → 20260820-093015-04271836
```

每个批次重置编号。步长或位数小于 1 会按 1 处理。未知或格式不完整的占位符会尽量原样保留

![占位符：在编辑器中写模板，保存后展开](demos/placeholders.gif)

## 自动规则

一次性改名可以用编辑器的查找替换、多光标或宏。需要反复执行相同操作时，可把规则写入 `auto_rules`，再用 `--no-editor` 直接应用

![自动规则：不打开编辑器直接应用规则](demos/auto-rules.gif)

<details>
<summary>展开规则字段与配置示例</summary>

`auto_rules` 是 JSON 数组，规则按数组顺序执行

| 字段        | 取值                             | 说明                       |
| ----------- | -------------------------------- | -------------------------- |
| `scope`     | `full` / `name` / `stem` / `ext` | 作用范围                   |
| `kind`      | 见下方示例                       | 规则类型                   |
| `condition` | 正则表达式                       | 可选；当前字段不匹配时跳过 |
| `enabled`   | `true` / `false`                 | 是否启用，默认 `true`      |

每种规则的完整示例：

```powershell
# 区分大小写普通替换：old → new
onomedit config set auto_rules '[{"scope":"stem","kind":"replace","find":"old","replace":"new"}]'

# 忽略大小写替换：IMG、Img、img → photo
onomedit config set auto_rules '[{"scope":"stem","kind":"replace_icase","find":"img","replace":"photo"}]'

# 正则替换：img12 → photo-12；反向引用使用 Python re 语法
onomedit config set auto_rules '[{"scope":"stem","kind":"regex","find":"^img(\\d+)$","replace":"photo-\\1"}]'

# 转为小写
onomedit config set auto_rules '[{"scope":"stem","kind":"convert","convert":"lower"}]'

# 在主文件名开头插入前缀
onomedit config set auto_rules '[{"scope":"stem","kind":"insert","insert":"旅行-","insert_at":"start"}]'

# 仅处理 IMG 开头的名称，在末尾加入编号模板
onomedit config set auto_rules '[{"scope":"stem","kind":"insert","insert":"-<n>1;3;1;","insert_at":"end","condition":"^IMG"}]'
```

`kind: "env"` 是占位符阶段的标记规则，本身不改变文本；通常无需手工配置

`convert` 支持：

| 值           | 作用                     | 示例                      |
| ------------ | ------------------------ | ------------------------- |
| `upper`      | 全部大写                 | `photo` → `PHOTO`         |
| `lower`      | 全部小写                 | `PHOTO` → `photo`         |
| `capitalize` | 只把首字符大写，其余保持 | `photoNAME` → `PhotoNAME` |
| `title`      | 标题化                   | `my photo` → `My Photo`   |
| `fullwidth`  | ASCII 半角转全角         | `ABC 12` → `ABC　12`      |
| `halfwidth`  | ASCII 范围全角转半角     | `ABC　12` → `ABC 12`      |
| `urldecode`  | URL 百分号解码           | `my%20photo` → `my photo` |

多条规则必须作为同一个 JSON 数组一次设置：

```powershell
onomedit config set auto_rules '[
  {"scope":"stem","kind":"replace","find":" ","replace":"-"},
  {"scope":"stem","kind":"convert","convert":"lower"}
]'
onomedit rename "*.jpg" --no-editor --dry-run
```

PowerShell 外层建议使用单引号保护 JSON。Windows `cmd.exe` 的转义不同，复杂规则更适合直接编辑 `config.json`。无效正则会跳过该规则

```powershell
onomedit config set enable_auto_rules false   # 暂停规则
onomedit config set auto_rules '[]'           # 清空规则
```

</details>

## 全部子命令

| 子命令                                            | 用途                       |
| ------------------------------------------------- | -------------------------- |
| `help [topic]`                                    | 查看总帮助或某个子命令帮助 |
| `config [操作]`                                   | 查看、修改或重置配置       |
| [`rename [paths...] [选项]`](#rename完整参数参考) | 批量重命名                 |
| `restore [--all] [--partial] [--yes]`             | 按日志恢复                 |
| `history [--all]`                                 | 查看日志                   |
| `history clear [--yes]`                           | 清除历史日志与恢复数据     |
| `gui`                                             | 启动图形界面               |
| `version`                                         | 显示版本                   |
| `completion shell`                                | 生成 shell 补全脚本        |

### `help [topic]`

项目使用 `help` 子命令。`topic` 可省略，或填写子命令名：

```powershell
onomedit help
onomedit help rename
onomedit help config
onomedit help restore
onomedit help history
onomedit help gui
onomedit help version
onomedit help completion
```

### `config`

不带操作时，以 JSON 显示完整生效配置和配置文件位置：

```powershell
onomedit config
```

#### `config set KEY VALUE`

`KEY` 是配置键，嵌套键使用点路径；`VALUE` 根据当前字段类型解析为布尔值、整数、浮点数、文本或 JSON

```powershell
onomedit config set path_type stem
onomedit config set subdirs_depth 3
onomedit config set editor_timeout 300.5
onomedit config set exclude.hidden false
onomedit config set shell_props '["尺寸","标题"]'
```

界面和 CLI 支持简体中文与英文，默认使用简体中文。可以在 GUI 设置窗口选择语言，
也可以通过命令持久切换；重新启动 Onomedit 后，所有窗口和后续命令都会使用新语言：

```powershell
onomedit config set language en-US  # English
onomedit config set language zh-CN  # 简体中文
```

布尔值可用 `true/false`、`1/0`、`yes/no` 或 `on/off`。未知键或类型错误不会写入

#### `config set-editor COMMAND...`

将一个或多个参数合并成编辑器命令：

```powershell
onomedit config set-editor notepad
onomedit config set-editor code -w
onomedit config set-editor "C:\Program Files\Notepad++\notepad++.exe"
```

路径含空格时必须加引号。需要传给编辑器的其他参数可继续写在后面

#### `config reset`

```powershell
onomedit config reset
```

覆盖现有配置并恢复默认。下次加载时会重新探测空的编辑器设置；重要规则建议提前备份

### `restore [--all] [--partial] [--yes]`

恢复按会话逐级撤销。第一次执行恢复最近一次会话，全部成功后，下一次执行恢复更早的会话。每项按 `新路径 → 旧路径` 倒序处理，并在移动前核对当前源目录项。成功及确认无变化的项会从撤销状态中消费；失败项保留，当前会话还有失败或未选择项时，后续恢复仍处理该会话

```powershell
onomedit restore              # 显示当前会话的记录条数，确认后恢复
onomedit restore --all        # 显示全部剩余撤销记录，确认后逐会话恢复
onomedit restore --all --yes  # 跳过条数提示与确认
onomedit restore --partial    # 编辑当前会话，保留想恢复的行
```

无参数和 `--all` 模式会在执行前显示待恢复条数并请求 `[y/N]` 确认。仅输入 `y` 或 `yes`（不区分大小写）会执行；直接回车或其他输入会取消。脚本及无人值守场景可使用 `--yes` 跳过条数提示与确认。撤销栈为空时，CLI 和 GUI 会提示“没有可恢复的记录”，CLI 默认恢复和 `--all` 返回退出码 0，`--partial` 返回退出码 1

`--partial` 会打开包含 `旧路径<-->新路径` 的临时文件。删除不想恢复的整行，保留想恢复的行，然后保存退出。未选择项留在当前会话，删除全部行时直接结束且不改变撤销状态。程序会核对每行仍与原日志记录完全一致。编辑器筛选本身已提供事前选择，因此该模式不再请求 `[y/N]` 确认。旧日志没有身份数据时会显示提示并按路径恢复

`--all` 从新到旧逐会话执行，每项成功或确认无变化后立即更新撤销状态。当前会话有失败或状态写入错误时，本次恢复在该会话结束后停止，修复后可重试剩余项。`--all` 与 `--partial` 同时出现时优先执行 `--partial`，只筛选当前会话。恢复目标被占用时会沿用安全冲突处理并可能添加序号
记录按一个会话处理

![执行重命名、查看日志并恢复](demos/rename-restore.gif)

### `history [--all]`

```powershell
onomedit history          # 最近一次会话
onomedit history --all    # 当前历史日志中的全部记录
```

输出格式：`C:\旧名称.txt<-->C:\新名称.txt`

### `history clear [--yes]`

清除日志目录中的 `last.log`、`history.log`、`history.1.log` 至 `history.5.log`、`error.log`、身份侧车 `identity.jsonl` 和撤销状态 `undo.json`

```powershell
onomedit history clear       # 显示清除范围并请求确认
onomedit history clear --yes  # 跳过确认
```

输入 `y` 或 `yes`（不区分大小写）确认执行，其他输入时取消

清除会永久移除历史与撤销数据

### `gui`

```powershell
onomedit gui
```

`onomedit.exe` 默认包含基于 egui 的 GUI 和原生拖拽支持；双击或不带参数运行也会打开 GUI。`onomedit-cli.exe` 不包含 GUI，执行此命令时会返回明确的不可用提示。`onomedit-gui.exe` 只提供 GUI，双击直接显示界面且不弹终端窗口

### `version`

```powershell
onomedit version
# onomedit R0.2.0
```

### `completion SHELL`

`SHELL` 必须是 `bash`、`zsh`、`pwsh`、`fish` 或 `psc`。脚本输出到 stdout，请重定向到文件

```bash
# bash
mkdir -p ~/.local/share/bash-completion/completions
onomedit completion bash > ~/.local/share/bash-completion/completions/onomedit
source ~/.local/share/bash-completion/completions/onomedit

# zsh：确保 ~/.zfunc 已加入 fpath，并执行过 compinit
mkdir -p ~/.zfunc
onomedit completion zsh > ~/.zfunc/_onomedit

# fish
mkdir -p ~/.config/fish/completions
onomedit completion fish > ~/.config/fish/completions/onomedit.fish
```

以下两种 PowerShell 补全方式选择其一加载：

```powershell
# 推荐：PSCompletions 模块版本，候选项带中文提示
onomedit completion psc > "$HOME\Documents\PowerShell\onomedit.psc.ps1"
. "$HOME\Documents\PowerShell\onomedit.psc.ps1"

# PowerShell 原生参数补全；将 dot-source 行加入 $PROFILE 可永久生效
onomedit completion pwsh > "$HOME\Documents\PowerShell\onomedit.ps1"
. "$HOME\Documents\PowerShell\onomedit.ps1"
```

补全同时支持 `onomedit` 和 `onomedit.exe`

## 配置参考

配置文件位置：

- Windows：`%APPDATA%\Onomedit\config.json`
- macOS：`~/Library/Application Support/Onomedit/config.json`
- Linux/其他：`${XDG_CONFIG_HOME:-~/.config}/Onomedit/config.json`

日志位于同目录的 `log` 文件夹。配置缺失时会创建默认文件；JSON 损坏时，原文件会先备份为 `config.json.bak`，然后恢复默认

| 键                  | 默认值    | 说明                                            |
| ------------------- | --------- | ----------------------------------------------- |
| `version`           | `1`       | 配置格式版本，通常不要手工修改                  |
| `editor`            | 自动探测  | 主编辑器命令                                    |
| `editor_alt`        | `""`      | 备用编辑器配置；当前主流程尚未自动回退使用      |
| `editor_timeout`    | `120.0`   | 编辑器等待秒数，超时中止操作                    |
| `multi_tab`         | `false`   | 多标签轮询模式                                  |
| `open_editor`       | `true`    | 是否打开编辑器；CLI 更推荐单次用 `--no-editor`  |
| `apply_rules`       | `true`    | 自动规则与占位符总开关                          |
| `path_type`         | `stem`    | `full/name/stem/ext`                            |
| `sort_by`           | `default` | `default/name/path/mtime/ctime/size`            |
| `sort_reverse`      | `false`   | 持久反转排序                                    |
| `enable_envvars`    | `true`    | 占位符开关                                      |
| `enable_auto_rules` | `true`    | `auto_rules` 开关                               |
| `expand_subdirs`    | `true`    | 是否展开输入目录                                |
| `subdirs_depth`     | `0`       | 匹配后的目录展开层级，`0` 保留目录本身          |
| `exclude.files`     | `false`   | 排除普通文件                                    |
| `exclude.dirs`      | `false`   | 排除目录                                        |
| `exclude.symlinks`  | `true`    | 排除符号链接                                    |
| `exclude.readonly`  | `false`   | 排除只读项                                      |
| `exclude.hidden`    | `true`    | 排除隐藏项                                      |
| `exclude.system`    | `true`    | 排除系统项                                      |
| `preview.diff`      | `false`   | dry-run/确认列表显示增删差异                    |
| `preview.distance`  | `false`   | 显示 Levenshtein 编辑距离                       |
| `safety.sanitize`   | `true`    | 清理非法字符、保留名和尾随点/空格               |
| `exit_after`        | `true`    | GUI 完成后自动退出                              |
| `skip_confirmation` | `true`    | GUI 编辑后直接执行，不显示确认窗口              |
| `shell_props`       | `[]`      | 预留 Shell 属性列表；当前重命名界面未展示这些列 |
| `auto_rules`        | `[]`      | 自动规则 JSON 数组                              |
| `temp_dir`          | `""`      | 临时文件目录；空值使用系统临时目录              |

首次探测编辑器时，优先读取 `EDITOR` 环境变量。未设置时，Windows 依次尝试记事本、VS Code；macOS 依次尝试 TextEdit、Sublime Text、VS Code、Vim；Linux 依次尝试 nano、vi、Kate

## GUI 功能说明

主窗口提供：

- 添加多个文件、文件夹、剪贴板路径和可选文件拖拽
- 路径类型、目录展开开关和 1–99 层深度设置
- “开始（打开编辑器）”“直接应用规则（跳过编辑器）”和“预览（进入重命名确认）”
- “恢复上次”和完整设置窗口

列表显示顺序就是写入编辑器的顺序。设置窗口改变排序后，主列表会刷新

“预览”是强制 dry-run：显示只读计划，不提供执行入口。普通流程在关闭 `skip_confirmation` 后进入确认页；确认项默认全选，可通过勾选框逐项选择，也支持全选、全不选，并可按配置显示差异和编辑距离。路径会尽量相对于公共目录显示，但真正执行始终使用完整路径。全部成功后确认页自动关闭

## 安全机制与使用建议

### 名称清理

默认开启 `safety.sanitize`：

- 将 Windows 非法字符 `< > : " / \\ | ? *` 和控制字符替换为 `_`
- 去除首尾空白及结尾的点和空格
- 为 `CON`、`PRN`、`AUX`、`NUL`、`COM1`、`LPT1` 等保留名添加 `_` 前缀
- 清理后为空的名称变成 `_`

该规则在所有平台都采用保守的跨平台名称。确有需要时可关闭：

```powershell
onomedit config set safety.sanitize false
```

### 冲突处理

- 多个源被编辑成同一个目标：整批预检失败，不执行任何一项
- 目标被本批次之外的文件占用：自动生成 `name (1).ext`、`name (2).ext`
- `a → b`、`b → a` 等交换、链和环：使用内部临时名称分两阶段完成
- 单个操作系统错误：记录失败并继续其他项目，命令最终返回非零状态
- 全路径模式目标父目录不存在：自动创建目录后重试

### 编辑器中的注意事项

- 一行必须对应一个输入项目；不要新增或删除行，行数不一致会中止
- 不建议用空行表示删除或跳过；安全清理可能将空名称改为 `_`
- 要跳过 GUI 中的部分项目，请关闭 `skip_confirmation`，在确认窗口取消选择
- CLI 先用 `--dry-run`；GUI 新手先关闭“跳过重命名确认”
- 使用 `<n>` 前先设置排序，因为编号严格按行顺序分配
- 改扩展名用 `name` 或 `ext`；默认 `stem` 会保留最后一个扩展名
- 移动文件用 `full`，并先 dry-run 检查盘符和目录

### 日志与恢复边界

日志目录包含：

- `last.log`：最近一次正向会话的成功记录；新会话开始时归档并清空
- `history.log`：累计正向记录，过大时轮转为 `history.1.log` 等
- `identity.jsonl`：成功落位后的文件身份，供恢复前核验
- `undo.json`：逐级撤销会话、稳定条目 ID 和当前游标，采用原子写入
- `operation.lock`：串行化会话初始化、恢复快照和撤销状态更新
- `error.log`：失败信息

正向改名写入 `last.log`、`history.log` 和 `identity.jsonl`。恢复只消费 `undo.json` 中的条目，这三份正向日志保留原记录。absolute 模式会保护这些活动日志、撤销状态、操作锁及撤销临时文件，避免把它们作为源或目标移动

恢复会核验新记录对应的设备/卷、文件 ID/inode 和目录项类型；身份不匹配时跳过该记录，避免将同路径替代项移走

恢复依赖日志和当前文件状态，不备份文件内容。它只能撤销路径变化，文件内容被其他程序删除或覆盖时需要从其他备份恢复

### 从旧版升级与回滚

Rust 版继续使用 v1 `config.json` 和同一套 `last.log`、`history.log`、`error.log`、`identity.jsonl` 格式，并通过新增的 `undo.json` 支持逐级恢复。升级前如需保守备份，可复制整个 `%APPDATA%\Onomedit` 目录

需要回滚时，先退出 Onomedit，再用上一份 Python 构建的发布程序替换可执行文件；不要删除配置和日志目录。两代程序可以读取相同格式，但回滚前仍建议保留该目录副本，以免后续重命名会话覆盖 `last.log`

## 常见问题

### 编辑器一闪而过，没有等待保存

```powershell
onomedit config set-editor code -w
onomedit config set multi_tab true
onomedit config set editor_timeout 600
```

### 提示编辑后的行数不一致

编辑器中新增或删除了行。确保每个原始项目仍有且只有一行；要跳过项目应在 GUI 确认窗口取消选择

### glob 没匹配到文件

检查当前目录、引号和模式。跨平台匹配多种扩展名可并列传入 `"*.jpg" "*.png"`。搜索多层目录时使用 `"**/*.jpg"` 或 `-r "*.jpg"`

### 管道输入无法解析

PowerShell 的 `Get-ChildItem` 默认输出对象，交给原生命令时可能变为含表头的文本。使用 `ForEach-Object FullName`，或先进入目标目录再用 `-Name`

### 想包含隐藏文件，但 `--exclude` 只能追加排除

```powershell
onomedit config set exclude.hidden false
# 完成后可恢复：onomedit config set exclude.hidden true
```

### GUI 无法启动或无法拖拽

确认使用的是完整版 `onomedit.exe` 或纯 GUI 版 `onomedit-gui.exe`，而不是 `onomedit-cli.exe`。从源码运行时不要关闭默认 feature：

```powershell
cargo run -p onomedit --bin onomedit -- gui
```

若程序可以启动但原生文件对话框、拖拽或编辑器聚焦异常，请记录 Windows 版本、编辑器命令和复现步骤。剪贴板及“添加文件/文件夹”按钮可作为输入替代方式

## 开发与打包

### 从源码运行

项目是 Cargo workspace，最低 Rust 版本为 1.85。发布构建和验收以 Windows 为主，仓库也保留 macOS 和 Linux 的实现

```powershell
git clone https://github.com/RepentStar/Onomeditpp.git
cd Onomeditpp

# 完整版，包含 egui 和 CLI
cargo build --locked -p onomedit --bin onomedit
.\target\debug\onomedit.exe version
.\target\debug\onomedit.exe gui

# CLI 版，跳过 GUI 依赖
cargo build --locked -p onomedit --no-default-features --bin onomedit-cli
.\target\debug\onomedit-cli.exe version
```

也可以用 `cargo run` 运行，程序参数放在 `--` 后

```powershell
cargo run -p onomedit --bin onomedit -- version
cargo run -p onomedit --bin onomedit -- gui
cargo run -p onomedit --no-default-features --bin onomedit-cli -- help rename
```

| 目录                                                    | 用途                                     |
| ------------------------------------------------------- | ---------------------------------------- |
| [`crates/onomedit-core`](crates/onomedit-core/)         | 路径、规则、收集、计划、执行、日志和恢复 |
| [`crates/onomedit-platform`](crates/onomedit-platform/) | 剪贴板、文件属性和外部编辑器协议         |
| [`apps/onomedit`](apps/onomedit/)                       | CLI 分发、补全脚本和可选的 egui GUI      |
| [`tests-rust/fixtures`](tests-rust/fixtures/)           | 共享兼容性和迁移快照                     |

### 检查与测试

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --no-default-features --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace --no-default-features
```

### Windows 发布构建

```powershell
cargo build --locked --release --bin onomedit
cargo build --locked --release --no-default-features --bin onomedit-cli
cargo build --locked --release --bin onomedit-gui
pwsh scripts/e2e_release.ps1
```

产物位于 `target\release\`。发布物 E2E 使用隔离配置目录，可直接运行，无需 Python

## 许可证

Onomedit 使用 [GPL-3.0-or-later](LICENSE) 许可证
