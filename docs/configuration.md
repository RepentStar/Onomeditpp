# 配置参考

[返回 README](../README.md)

配置命令见[`config`](commands.md#config)

## 配置文件位置

- Windows：`%APPDATA%\Onomedit\config.json`
- macOS：`~/Library/Application Support/Onomedit/config.json`
- Linux/其他：`${XDG_CONFIG_HOME:-~/.config}/Onomedit/config.json`

日志位于同目录的 `log` 文件夹。配置文件缺失时会自动创建默认文件；如果文件损坏，原文件会先备份为 `config.json.bak` 并恢复默认设置

自动规则预设与收藏保存在同目录的 `rule_presets.json` 中（仅在保存自定义预设或收藏后创建）。覆盖保存、删除或导入预设前会自动保留一份备份供回退使用；若文件损坏，会先备份为 `rule_presets.json.bak` 再恢复默认状态。`config reset` 只重置 `config.json`，不会删除你的预设和收藏

使用 `--debug` 时，调试日志会追加写入同目录的 `debug.log`。不使用 `--debug` 时不会创建该文件；`history clear` 只清理 `log` 目录下的重命名历史与撤销数据，不会删除 `debug.log`

## 全部配置键

| 键                  | 默认值    | 说明                                                       |
| ------------------- | --------- | ---------------------------------------------------------- |
| `version`           | `1`       | 配置格式版本，无需手动修改                                 |
| `language`          | `"zh-CN"` | 界面与命令行语言：`zh-CN` / `en-US`                        |
| `editor`            | 自动探测  | 主编辑器命令                                               |
| `editor_alt`        | `""`      | 备用编辑器命令（预留项，当前版本暂未自动切换）             |
| `editor_timeout`    | `120.0`   | 等待编辑器保存的最长秒数，超时中止操作                     |
| `multi_tab`         | `false`   | 多标签编辑器保存检测模式                                   |
| `open_editor`       | `true`    | 是否打开编辑器；命令行更推荐单次用 `--no-editor`           |
| `apply_rules`       | `true`    | 规则与模板总开关，关闭后同时停用模板占位符和自动规则       |
| `path_type`         | `stem`    | 编辑范围：`full` / `name` / `stem` / `ext`                 |
| `sort_by`           | `default` | 排序方式：`default` / `name` / `path` / `mtime` / `ctime` / `size` |
| `sort_reverse`      | `false`   | 默认反转排序                                               |
| `enable_envvars`    | `true`    | 旧版兼容保留项（当前版本不使用）                           |
| `enable_auto_rules` | `true`    | 自动规则开关（受 `apply_rules` 总开关控制）                |
| `expand_subdirs`    | `true`    | 是否展开输入目录                                           |
| `subdirs_depth`     | `0`       | 匹配后的目录展开层级，`0` 保留目录本身                     |
| `respect_gitignore` | `true`    | 按 `.gitignore` 规则过滤所属 Git 仓库忽略的对象            |
| `exclude.files`     | `false`   | 排除普通文件                                               |
| `exclude.dirs`      | `false`   | 排除目录                                                   |
| `exclude.symlinks`  | `true`    | 排除符号链接                                               |
| `exclude.readonly`  | `false`   | 排除只读项                                                 |
| `exclude.hidden`    | `true`    | 排除隐藏项                                                 |
| `exclude.system`    | `true`    | 排除系统项                                                 |
| `preview.diff`      | `false`   | 预览和确认列表显示文本差异                                 |
| `preview.distance`  | `false`   | 预览和确认列表显示名称改动量（编辑距离）                   |
| `safety.sanitize`   | `true`    | 自动清理非法字符、保留名和尾随点/空格                      |
| `exit_after`        | `true`    | GUI 完成后自动退出                                         |
| `skip_confirmation` | `true`    | GUI 普通批次编辑后直接执行；模板批次始终确认               |
| `shell_props`       | `[]`      | 预留项（当前版本暂未使用）                                 |
| `auto_rules`        | `[]`      | 自动规则 JSON 数组                                         |
| `temp_dir`          | `""`      | 临时文件目录；留空时使用系统默认临时目录                   |

## 编辑器探测

- **默认初始化**：优先使用系统环境变量 `EDITOR`。未设置时，Windows 依次尝试记事本、`code -w`；macOS 依次尝试文本编辑（TextEdit）、`subl -w`、`code -w`、`vim`；Linux 依次尝试 `nano`、`vi`、`kate`
- **GUI 设置中的“自动探测”**：Windows 和 macOS 与上述一致；Linux 会优先识别常见的图形编辑器（如 VS Code、Sublime Text、Kate、GNOME 文本编辑器、gedit 等），找不到时再回退到默认探测逻辑
- 如果在 Linux 图形界面中使用 GVim，建议配置为 `vim -g -f`（若只配置了 `vim -g`，程序启动时会自动补上 `-f` 以等待编辑完成）
