# 配置参考

[返回 README](../README.md)

配置命令见[`config`](commands.md#config)

## 配置文件位置

- Windows：`%APPDATA%\Onomedit\config.json`
- macOS：`~/Library/Application Support/Onomedit/config.json`
- Linux/其他：`${XDG_CONFIG_HOME:-~/.config}/Onomedit/config.json`

日志位于同目录的 `log` 文件夹。配置缺失时会创建默认文件；JSON 损坏时，原文件会先备份为 `config.json.bak`，然后恢复默认

自动规则预设与收藏保存在同目录的侧车文件 `rule_presets.json` 中（仅在保存自定义预设或收藏后创建），`config.json` 保持 `version = 1` 不变且不受影响。覆盖保存、删除或导入预设前会生成 `rule_presets.json.prev` 供回退使用；若 `rule_presets.json` 损坏，会先备份为 `rule_presets.json.bak` 再恢复默认状态。`config reset` 仅重置 `config.json`，不会删除 `rule_presets.json`

使用 `--debug` 时，调试日志会以追加模式写入同目录的 `debug.log`（UTF-8 / LF）。未传入 `--debug` 时不会创建该文件；`history clear` 只清理 `log` 目录下的重命名历史与撤销数据，不会删除 `debug.log`

## 全部配置键

| 键                  | 默认值    | 说明                                                                   |
| ------------------- | --------- | ---------------------------------------------------------------------- |
| `version`           | `1`       | 配置格式版本，通常不要手工修改                                         |
| `language`          | `"zh-CN"` | 界面与命令行语言：`zh-CN` / `en-US`                                    |
| `editor`            | 自动探测  | 主编辑器命令                                                           |
| `editor_alt`        | `""`      | 备用编辑器配置；当前主流程尚未自动回退使用                             |
| `editor_timeout`    | `120.0`   | 编辑器等待秒数，超时中止操作                                           |
| `multi_tab`         | `false`   | 多标签轮询模式                                                         |
| `open_editor`       | `true`    | 是否打开编辑器；CLI 更推荐单次用 `--no-editor`                         |
| `apply_rules`       | `true`    | 规则处理总开关，同时控制模板占位符解析（含 `$$` 反转义）与自动规则执行 |
| `path_type`         | `stem`    | `full/name/stem/ext`                                                   |
| `sort_by`           | `default` | `default/name/path/mtime/ctime/size`                                   |
| `sort_reverse`      | `false`   | 持久反转排序                                                           |
| `enable_envvars`    | `true`    | 旧配置兼容字段；模板占位符不读取此项                                   |
| `enable_auto_rules` | `true`    | `auto_rules` 开关（受 `apply_rules` 总开关控制）                       |
| `expand_subdirs`    | `true`    | 是否展开输入目录                                                       |
| `subdirs_depth`     | `0`       | 匹配后的目录展开层级，`0` 保留目录本身                                 |
| `respect_gitignore` | `true`    | 收集、匹配及展开后过滤所属 Git 仓库忽略的对象                          |
| `exclude.files`     | `false`   | 排除普通文件                                                           |
| `exclude.dirs`      | `false`   | 排除目录                                                               |
| `exclude.symlinks`  | `true`    | 排除符号链接                                                           |
| `exclude.readonly`  | `false`   | 排除只读项                                                             |
| `exclude.hidden`    | `true`    | 排除隐藏项                                                             |
| `exclude.system`    | `true`    | 排除系统项                                                             |
| `preview.diff`      | `false`   | dry-run/确认列表显示增删差异                                           |
| `preview.distance`  | `false`   | 显示 Levenshtein 编辑距离                                              |
| `safety.sanitize`   | `true`    | 清理非法字符、保留名和尾随点/空格                                      |
| `exit_after`        | `true`    | GUI 完成后自动退出                                                     |
| `skip_confirmation` | `true`    | GUI 普通批次编辑后直接执行；模板批次始终确认                           |
| `shell_props`       | `[]`      | 预留 Shell 属性列表；当前重命名界面未展示这些列                        |
| `auto_rules`        | `[]`      | 自动规则 JSON 数组                                                     |
| `temp_dir`          | `""`      | 临时文件目录；空值使用系统临时目录                                     |

## 编辑器探测

- **CLI 与默认配置初始化**：优先读取 `EDITOR` 环境变量。未设置时，Windows 依次尝试记事本、`code -w`；macOS 依次尝试 TextEdit、`subl -w`、`code -w`、`vim`；Linux 直接搜索 `PATH` 中的 `nano`、`vi`、`kate`（不依赖外部 `which` 命令）
- **GUI 设置中的“自动探测”**：Windows 和 macOS 沿用上述探测顺序；Linux 会优先检查 `VISUAL` 和非终端的 `EDITOR`，再按顺序探测常见图形编辑器（`code -w`、`codium -w`、`subl -w`、`kate`、`gnome-text-editor`、`gedit`、`mousepad`、`xed`、`pluma`、`geany`），均未命中时再回退到默认探测逻辑
- 支持 GUI 的 Vim 可配置为 `vim -g -f`。Linux GUI 会识别显式的 `-g` 图形模式。仅配置 `vim -g` 时，启动命令会自动补上 `-f`，配置文件保持不变。即使开启多标签模式，仍会等待 Vim 进程退出
