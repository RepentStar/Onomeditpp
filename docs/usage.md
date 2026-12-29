# 路径、输入与 `rename` 参数

[返回 README](../README.md)

## 路径类型

以 `C:\照片\a.tar.gz` 为例，路径类型决定临时文件展示哪一部分，以及保存后改动的范围

| 模式           | 编辑器显示         | 改为                 | 最终路径              |
| -------------- | ------------------ | -------------------- | --------------------- |
| `stem`（默认） | `a.tar`            | `archive`            | `C:\照片\archive.gz`  |
| `name`         | `a.tar.gz`         | `archive.zip`        | `C:\照片\archive.zip` |
| `ext`          | `.gz`              | `.zip`               | `C:\照片\a.tar.zip`   |
| `full`         | `C:\照片\a.tar.gz` | `C:\归档\archive.gz` | `C:\归档\archive.gz`  |

`stem` 和 `ext` 以最后一个扩展名为界，填写扩展名时通常要带 `.`。用 `full` 改名并移动时，程序会按需创建目标目录

`full` 模式还能直接移动文件：在行首写入相对目录，文件会移到该目录，目录不存在时自动创建。相对路径以 Onomedit 的当前工作目录为基准。加上 `--absolute` 后编辑器给出绝对路径，可以把文件移到任意位置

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

独占一个路径段的 `**` 匹配零层或任意多层目录。`./**/*.txt` 搜索当前目录及各层子目录，`./sub/**` 匹配 `sub` 及其各层子目录中的文件（不包含 `sub` 目录本身和子目录）。写在同一个名称里的 `**` 按普通通配符处理，例如 `./**.txt` 等效于 `./*.txt`，如果想递归搜索匹配当前位置下所有 `.txt` 文件请用 `-r`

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

不提供 `paths` 且 stdin 是交互终端时，`rename` 会读取剪贴板路径

```powershell
# 先在资源管理器中复制文件或文件夹
onomedit rename
```

Windows 优先读取资源管理器的文件列表（CF_HDROP）。Linux 支持文件管理器复制的 `text/uri-list`（本地 `file://...`）。这两类文件列表在普通模式和 `--absolute` 模式下都只按字面路径收集。即使选中的文件已被移走，名称里的 `*`、`?` 和 `[]` 也不会匹配其他文件

纯文本剪贴板仍支持 glob，路径用空格或换行分隔，含空格的路径请加双引号。macOS 使用 `pbpaste`

Linux 设置了非空 `WAYLAND_DISPLAY` 时先用 Wayland（`wl-paste`），否则先用 X11（`xclip`，文本还会尝试 `xsel`）。每个显示系统先读 URI 列表，再试文本。工具不可用或格式不支持时继续尝试，当前显示系统的工具都无法提供所需格式时才回退到另一套。成功读取空内容、无可用路径或读取超时都会停止探测，避免误用旧列表

Linux 和 macOS 会分批读取剪贴板命令的输出。即使命令已经退出，程序也会读完缓冲区里的剩余数据。读取和等待命令退出共用 1.5 秒时限，超时会丢弃已读取的部分内容

### stdin 管道

未提供 `paths` 且 stdin 来自管道时，逐行读取路径，优先于剪贴板。相对路径按 Onomedit 的当前工作目录解析

bash / zsh 示例：

```bash
find /data/photos -maxdepth 1 -type f | onomedit rename --path-type stem
cd /data/photos
ls | onomedit rename
```

PowerShell 应输出完整路径；不要把 `Get-ChildItem` 的格式化表格直接传入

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
onomedit rename [--dry-run] [--no-editor] [--no-gitignore]
                [--path-type {full,name,stem,ext}] [--absolute] [--multi-tab]
                [--timeout 秒] [--sort-by 键] [--reverse]
                [-r | --recursive] [--depth N] [--exclude 类型 [类型 ...]]
                [--preset PRESET] [paths ...]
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

开启以下配置后，dry-run 还会显示文本差异和编辑距离

```powershell
onomedit config set preview.diff true
onomedit config set preview.distance true
```

### `--no-editor`

不打开编辑器，直接对原名称应用自动规则和安全清理。若规则生成模板，仍会先显示计划并要求确认；非交互执行请使用 `--dry-run`

```powershell
onomedit rename "*.txt" --no-editor --dry-run
```

### `--no-gitignore`

本次 CLI 操作关闭 Git 忽略过滤。默认配置 `respect_gitignore = true` 时，显式路径、glob 匹配和目录展开后的候选项都会按所属仓库的忽略规则过滤

```powershell
onomedit rename . --depth 2 --no-gitignore --no-editor --dry-run
onomedit config set respect_gitignore false
```

配置项也适用于 GUI 中添加文件夹后的展开列表；`exclude.*` 继续按配置生效。更多说明见 [Git 忽略规则](commands.md#rename-与-git-忽略规则)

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

使用 VS Code 或 Sublime 时，配置 `code -w` / `subl -w`（且未启用 `multi_tab`）会按显式等待参数等待编辑器进程退出；未带 `-w` 时程序会自动使用保存轮询。如果其他编辑器在启动后立即返回，可启用 `--multi-tab` 强制轮询保存

### `--timeout 秒`

临时设置等待编辑器保存的最长秒数，接受整数或小数；默认 120 秒。普通编辑器进程、启动器和多标签模式等待超时都会中止操作，CLI 返回退出码 1。此时源文件保持原状，临时编辑文件会被清理，编辑器进程继续由用户管理

```powershell
onomedit rename "*.jpg" --timeout 600
onomedit rename "*.jpg" --timeout 30.5
```

### `--sort-by 键`

决定临时文件的行顺序，也决定 `${seq()}` 编号顺序

| 键        | 顺序                               | 示例                                            |
| --------- | ---------------------------------- | ----------------------------------------------- |
| `default` | 保持收集顺序                       | `onomedit rename a.txt b.txt --sort-by default` |
| `name`    | 文件名，不区分大小写               | `onomedit rename . --depth 1 --sort-by name`    |
| `path`    | 完整路径                           | `onomedit rename . --depth 2 --sort-by path`    |
| `mtime`   | 修改时间，旧到新                   | `onomedit rename . --depth 1 --sort-by mtime`   |
| `ctime`   | 创建时间，旧到新（系统不支持时回退为修改时间） | `onomedit rename . --depth 1 --sort-by ctime`   |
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

### `--preset PRESET`

本次运行临时使用指定自动规则预设（可填完整 ID、内置短名如 `space_to_hyphen_lower` 或预设名称），仅覆盖本次调用的 `auto_rules` 并临时启用自动规则，不修改 `config.json`

```powershell
onomedit rename "*.jpg" --preset space_to_hyphen_lower --no-editor --dry-run
onomedit rename "*.jpg" --preset "我的规则" --no-editor
```

该参数遵循 `apply_rules` 总开关：若配置中 `apply_rules = false`，命令会报错退出而不应用预设。若所选预设包含 `${...}` 模板表达式（例如内置的 `mtime_date_prefix`、`seq_suffix`），仍会进入[模板预览与确认流程](templates.md#校验与确认)。预设管理命令见 [`preset`](commands.md#preset)
