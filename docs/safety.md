# 安全与恢复

[返回 README](../README.md)

## 名称清理

默认开启 `safety.sanitize`：

- 将 Windows 非法字符 `< > : " / \ | ? *` 和控制字符替换为 `_`（非 `full` 模式下路径分隔符同样会被替换为 `_`，防止相对路径穿越到父目录外）
- 去除首尾空白及结尾的点和空格
- 为 `CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9` 以及 `CONIN$`、`CONOUT$`、`COM¹`–`COM³`、`LPT¹`–`LPT³` 等 Windows 保留设备名添加 `_` 前缀（包含带扩展名或扩展名前带空格的写法，如 `CON.txt`、`CON .txt`）
- 清理后为空的名称回退为 `_`
- 即使关闭 `safety.sanitize`（设为 `false`），所有平台仍会拒绝无效的目录指向目标（空名称、`.`、`..`、以路径分隔符结尾，以及 `sub/..`、`sub/.` 等含 `.`/`..` 末段的路径）；在 Windows 上还会拒绝保留设备名（如 `CON`、`NUL` 等）及以点或空格结尾的名称，防止创建 Win32 无法访问的文件

该规则在所有平台都采用保守的跨平台名称。确有需要时可关闭：

```powershell
onomedit config set safety.sanitize false
```

## 冲突处理

- 多个源被编辑成同一个目标：整批预检失败，不执行任何一项
- 目标被本批次之外的文件占用：自动生成 `name (1).ext`、`name (2).ext`
- `a → b`、`b → a` 等交换、链和环：使用内部临时名称分两阶段完成
- 单个操作系统错误：记录失败并继续其他项目，命令最终返回非零状态
- 全路径模式目标父目录不存在：自动创建目录后重试

## 编辑器中的注意事项

- 一行必须对应一个输入项目；不要新增或删除行，行数不一致会中止
- 不建议用空行表示删除或跳过；安全清理可能将空名称改为 `_`
- 要跳过 GUI 中的部分项目，请关闭 `skip_confirmation`，在确认窗口取消选择
- CLI 先用 `--dry-run`；GUI 新手先关闭“跳过重命名确认”
- 使用 `${seq()}` 前先设置排序，因为编号严格按编辑器行顺序分配
- 改扩展名用 `name` 或 `ext`；默认 `stem` 会保留最后一个扩展名
- 移动文件用 `full`，并先 dry-run 检查盘符和目录

## 日志与恢复边界

日志目录包含：

- `last.log`：最近一次正向会话的成功记录；新会话开始时归档并清空
- `history.log`：累计正向记录，过大时轮转为 `history.1.log` 等
- `identity.jsonl`：成功落位后的文件身份，供恢复前核验
- `undo.json`：逐级撤销会话、稳定条目 ID 和当前游标，采用原子写入
- `operation.lock`：串行化会话初始化、恢复快照和撤销状态更新
- `error.log`：失败信息

正向改名写入 `last.log`、`history.log` 和 `identity.jsonl`。恢复只消费 `undo.json` 中的条目，这三份正向日志保留原记录。absolute 模式会保护这些活动日志、撤销状态、操作锁及撤销临时文件，避免把它们作为源或目标移动

恢复会核验新记录对应的设备/卷、文件 ID/inode 和目录项类型，身份不匹配时跳过该记录。若原文件被删除，文件系统可能将同一 ID/inode 分配给同路径的新文件，此时身份核验可能无法区分两者

恢复依赖日志和当前文件状态，不备份文件内容。它只能撤销路径变化，文件内容被其他程序删除或覆盖时需要从其他备份恢复

恢复命令见[`restore`](commands.md#restore---all---partial---yes)

## 从旧版升级与回滚

Onomedit 的新功能由本仓库的 Rust 版提供。[Python 版](https://github.com/RepentStar/Onomedit) 仅修复安全漏洞。两版独立编号，不能直接比较数字大小来判断新旧

两版共用[配置目录](configuration.md#配置文件位置)和日志目录。Rust 版沿用 v1 `config.json`。当前两版都用 `log/undo.json` 记录逐级撤销状态，新会话会更新 `last.log`。切换程序后也会读写这些文件

1. 切换前先退出两个版本，备份整个配置目录（Windows 上为 `%APPDATA%\Onomedit`），并保留原程序
2. 在新版所在目录用 PowerShell 运行 `.\onomedit.exe version`，确认版本号带 `R`。若直接输入 `onomedit version` 得到不同结果，可用 `Get-Command onomedit -All` 查看命令来源
3. 需要回滚时，退出当前程序，再用完整路径启动保留的旧版。不要删除配置或日志。回滚程序不会撤销文件移动，旧备份中的历史可能与当前文件位置不一致。执行 `restore` 前先用 `history` 核对记录和实际路径
