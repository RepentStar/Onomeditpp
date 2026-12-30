# 命令参考

[返回 README](../README.md)

| 子命令                                                    | 用途                       |
| --------------------------------------------------------- | -------------------------- |
| `help [topic]`                                            | 查看总帮助或某个子命令帮助 |
| `config [操作]`                                           | 查看、修改或重置配置       |
| [`rename [paths...] [选项]`](usage.md#rename完整参数参考) | 批量重命名                 |
| `preset [操作]`                                           | 管理自动规则预设与收藏     |
| `restore [--all] [--partial] [--yes]`                     | 按日志恢复                 |
| `history [--all]`                                         | 查看日志                   |
| `history clear [--yes]`                                   | 清除历史日志与恢复数据     |
| `gui`                                                     | 启动图形界面               |
| `version`                                                 | 显示版本                   |
| `completion shell`                                        | 生成 shell 补全脚本        |

## 全局选项：`--debug`

`--debug` 可写在子命令前或子命令后，用于排查收集、编辑器等待、计划、文件移动、日志与恢复等问题：

```powershell
onomedit --debug rename *.jpg --dry-run
onomedit rename *.jpg --dry-run --debug
onomedit restore --debug
onomedit gui --debug
onomedit-gui --debug
```

- CLI 与 `onomedit gui --debug` 会实时输出调试记录到 `stderr`，同时追加写入配置目录下的 `debug.log`（LF 换行）；`stdout` 保持纯净，不影响 `completion`、`history` 等重定向输出
- 纯 GUI 版 `onomedit-gui --debug` 不弹出控制台，仅追加写入配置目录下的 `debug.log`
- 不传 `--debug` 时不会创建 `debug.log`，也无额外开销
- `--` 之后的参数以及 `config set-editor` 之后的编辑器命令参数保持字面语义，例如 `onomedit rename -- --debug` 将 `--debug` 视为文件名，`onomedit config set-editor myed --debug` 会将其保留为编辑器参数；若要同时记录该次命令的调试日志，请把 `--debug` 写在前面（`onomedit --debug config set-editor myed --debug`）

## `help [topic]`

项目使用 `help` 子命令。`topic` 可省略，或填写子命令名

```powershell
onomedit help
onomedit help rename
onomedit help config
onomedit help preset
onomedit help restore
onomedit help history
onomedit help gui
onomedit help version
onomedit help completion
```

## `config`

不带操作时，以 JSON 显示完整生效配置和配置文件位置

```powershell
onomedit config
```

### `config set KEY VALUE`

`KEY` 是配置键，嵌套键使用点路径；`VALUE` 根据当前字段类型解析为布尔值、整数、浮点数、文本或 JSON

```powershell
onomedit config set path_type stem
onomedit config set subdirs_depth 3
onomedit config set editor_timeout 300.5
onomedit config set exclude.hidden false
onomedit config set shell_props '["尺寸","标题"]'
```

界面和 CLI 支持简体中文与英文，默认使用简体中文。可以在 GUI 设置窗口选择语言，也可以通过命令持久切换；重新启动 Onomedit 后，所有窗口和后续命令都会使用新语言

```powershell
onomedit config set language en-US  # English
onomedit config set language zh-CN  # 简体中文
```

布尔值可用 `true/false`、`1/0`、`yes/no` 或 `on/off`。未知键或类型错误不会写入

### `config set-editor COMMAND...`

将一个或多个参数合并成编辑器命令

```powershell
onomedit config set-editor notepad
onomedit config set-editor code -w
onomedit config set-editor "C:\Program Files\Notepad++\notepad++.exe"
```

路径含空格时必须加引号。需要传给编辑器的其他参数可继续写在后面

### `config reset`

```powershell
onomedit config reset
```

覆盖现有配置并恢复默认。下次加载时会重新探测空的编辑器设置；重要规则建议提前备份

## `rename` 与 Git 忽略规则

`respect_gitignore` 默认开启。CLI 显式路径、glob 匹配结果和 `--depth` 展开结果，以及 GUI 添加文件夹后的展开列表，都按候选路径所属仓库的 Git 忽略规则过滤。Git 使用嵌套 `.gitignore`、否定规则及仓库配置；已被 Git 跟踪的文件仍可处理

```powershell
onomedit rename './**/*.txt' --no-editor --dry-run
onomedit rename . --depth 2 --no-gitignore --no-editor --dry-run
onomedit config set respect_gitignore false  # CLI 和 GUI 默认关闭过滤
onomedit config set respect_gitignore true   # 恢复默认过滤
```

`--no-gitignore` 只覆盖本次 CLI 调用，其他 `exclude.*` 排除设置继续生效。GUI 使用配置中的 `respect_gitignore`；更改配置后重启 GUI。仓库外的路径保留，Git 缺失或检查失败时沿用原候选列表

如需单次使用自动规则预设而不修改 `config.json`，可向 `rename` 传入 `--preset PRESET`，详见 [`rename` 完整参数参考](usage.md#--preset-preset)

## `preset`

管理内置常用预设、自定义预设、收藏、导入导出与预设库回退。预设与收藏存储在配置目录的 `rule_presets.json` 中，不修改 `config.json` 格式。完整清单见[内置常用预设](auto-rules.md#内置常用预设)，照片整理示例见 [EXIF 自动规则](auto-rules.md#按-exif-拍摄时间整理照片)。

指定 `<PRESET>` 时可使用完整 ID（如 `builtin.space_to_hyphen_lower`）、内置短名（如 `space_to_hyphen_lower`）或中英文名称（不区分大小写）。

### `preset` / `preset list [--favorites]`

列出全部内置与自定义预设，展示收藏星标、ID、名称、来源、规则数和说明。不带操作直接运行 `onomedit preset` 等同于 `onomedit preset list`

```powershell
onomedit preset
onomedit preset list
onomedit preset --favorites
onomedit preset list --favorites
```

### `preset show <PRESET>`

以格式化 JSON 输出指定预设的完整定义

```powershell
onomedit preset show space_to_hyphen_lower
onomedit preset show "我的规则"
```

### `preset apply <PRESET> [--replace]`

将预设中的规则写入 `config.json` 的 `auto_rules`。默认**追加**到现有规则末尾；传入 `--replace` 时用该预设**替换**现有 `auto_rules`

```powershell
onomedit preset apply space_to_hyphen_lower
onomedit preset apply space_to_hyphen_lower --replace
```

如果只想单次试跑而不改动 `config.json`，请改用 [`onomedit rename --preset PRESET`](usage.md#--preset-preset)

### `preset save <NAME> [--description TEXT] [--favorite] [--enabled-only] [--overwrite]`

将当前 `config.json` 中的 `auto_rules` 保存为自定义预设。当前没有可保存的规则时会报错退出

- `--description TEXT`：设置预设说明（默认空）
- `--favorite`：保存时同时加入收藏
- `--enabled-only`：仅保存 `enabled = true` 的规则
- `--overwrite`：已存在同名自定义预设时直接覆盖（保留原 ID 并写入 `rule_presets.json.prev` 备份）；未传入该选项时，重名会自动另存为 `NAME (2)`、`NAME (3)` 等副本

```powershell
onomedit preset save "我的规则" --description "清理空格与小写" --enabled-only --favorite
onomedit preset save "我的规则" --overwrite
```

### `preset favorite <PRESET> [--off]`

收藏指定预设（内置或自定义均可）；传入 `--off` 取消收藏

```powershell
onomedit preset favorite space_to_hyphen_lower
onomedit preset favorite space_to_hyphen_lower --off
```

### `preset delete <PRESET> [--yes]`

删除自定义预设。内置预设为只读，不能删除。默认显示目标名称和 ID 并请求 `[y/N]` 确认，传入 `--yes` 跳过确认；删除前自动将当前预设库备份为 `rule_presets.json.prev`

```powershell
onomedit preset delete "我的规则"
onomedit preset delete "我的规则" --yes
```

### `preset import <FILE>`

从 JSON 文件导入预设（上限 1 MiB，支持 UTF-8 及 BOM），支持预设包（`{"presets": [...]}`）、单个预设对象（`{"rules": [...]}`）和裸 `auto_rules` 数组三种格式。导入采用全量校验、只增不覆策略：重名自动另存为 `名称 (2)` 副本，并先备份原库为 `rule_presets.json.prev`；若规则含无效正则会保留并在 `stderr` 输出提示

```powershell
onomedit preset import presets.json
```

### `preset export <FILE> [--preset PRESET]`

以 `{"version": 1, "presets": [...]}` 预设包格式导出到 JSON 文件。默认导出全部自定义预设；传入 `--preset PRESET` 可只导出指定预设（包括内置预设）

```powershell
onomedit preset export presets.json
onomedit preset export single.json --preset space_to_hyphen_lower
```

### `preset rollback [--yes]`

将 `rule_presets.json` 回退到上一次覆盖保存、删除或导入前生成的备份 `rule_presets.json.prev`。默认请求 `[y/N]` 确认，传入 `--yes` 跳过确认；回退时会把当前内容移入 `.prev`，再次执行可切换回回退前的状态

```powershell
onomedit preset rollback
onomedit preset rollback --yes
```

## `restore [--all] [--partial] [--yes]`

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

恢复所依赖的日志、身份核验和限制见[安全与恢复](safety.md#日志与恢复边界)

## `history [--all]`

```powershell
onomedit history          # 最近一次会话
onomedit history --all    # 当前历史日志中的全部记录
```

输出格式：`C:\旧名称.txt<-->C:\新名称.txt`

## `history clear [--yes]`

清除日志目录中的 `last.log`、`history.log`、`history.1.log` 至 `history.5.log`、`error.log`、身份侧车 `identity.jsonl` 和撤销状态 `undo.json`

```powershell
onomedit history clear       # 显示清除范围并请求确认
onomedit history clear --yes  # 跳过确认
```

输入 `y` 或 `yes`（不区分大小写）确认执行，其他输入时取消

清除会永久移除历史与撤销数据

## `gui`

```powershell
onomedit gui
```

`onomedit.exe` 默认包含基于 egui 的 GUI 和原生拖拽支持；双击或不带参数运行也会打开 GUI。`onomedit-cli.exe` 不包含 GUI，执行此命令时会返回明确的不可用提示。`onomedit-gui.exe` 只提供 GUI，双击直接显示界面且不弹终端窗口

详细操作见 [GUI 使用说明](gui.md)

## `version`

Onomedit 的 Rust 版保留 `R` 版本前缀。若输出的版本号不带 `R`，请检查是否调用了同名的 Python 版。两版独立编号

```powershell
onomedit version
# onomedit R0.4.1
```

## `completion SHELL`

`SHELL` 可选 `bash`、`zsh`、`pwsh`、`fish` 或 `psc`。脚本输出到 stdout，同时支持 `onomedit` 和 `onomedit-cli`。使用纯 CLI 版时，将下方生成脚本的命令换成 `onomedit-cli completion SHELL`

```bash
# Bash 可将 source 行加入 ~/.bashrc
mkdir -p ~/.local/share/bash-completion/completions
onomedit completion bash > ~/.local/share/bash-completion/completions/onomedit
source ~/.local/share/bash-completion/completions/onomedit

# Zsh 保留 _onomedit 文件名，在 ~/.zshrc 中把 fpath 设置放到 compinit 之前
mkdir -p ~/.zfunc
onomedit completion zsh > ~/.zfunc/_onomedit
fpath=(~/.zfunc $fpath)
autoload -Uz compinit && compinit -D

# Fish 使用 conf.d，让两个命令在新会话中都能补全
mkdir -p ~/.config/fish/conf.d
onomedit completion fish > ~/.config/fish/conf.d/onomedit.fish
source ~/.config/fish/conf.d/onomedit.fish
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

PowerShell 和 Bash 也支持 `onomedit.exe` 和 `onomedit-cli.exe`
