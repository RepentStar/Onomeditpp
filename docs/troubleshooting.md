# 常见问题

[返回 README](../README.md)

## 编辑器一闪而过，没有等待保存

```powershell
onomedit config set-editor code -w
onomedit config set multi_tab true
onomedit config set editor_timeout 600
```

## 提示编辑后的行数不一致

编辑器中新增或删除了行。确保每个原始项目仍有且只有一行；要跳过项目应在 GUI 确认窗口取消选择

## glob 没匹配到文件

检查当前目录、引号和模式。跨平台匹配多种扩展名可并列传入 `"*.jpg" "*.png"`。搜索多层目录时使用 `"**/*.jpg"` 或 `-r "*.jpg"`

## 管道输入无法解析

PowerShell 的 `Get-ChildItem` 默认输出对象，交给原生命令时可能变为含表头的文本。使用 `ForEach-Object FullName`，或先进入目标目录再用 `-Name`

## 想包含隐藏文件，但 `--exclude` 只能追加排除

```powershell
onomedit config set exclude.hidden false
# 完成后可恢复：onomedit config set exclude.hidden true
```

## GUI 无法启动或无法拖拽

确认使用的是完整版 `onomedit.exe` 或纯 GUI 版 `onomedit-gui.exe`，而不是 `onomedit-cli.exe`。从源码运行时不要关闭默认 feature：

```powershell
cargo run -p onomedit --bin onomedit -- gui
```

若程序可以启动但原生文件对话框、拖拽或编辑器聚焦异常，请记录 Windows 版本、编辑器命令和复现步骤。剪贴板及“添加文件/文件夹”按钮可作为输入替代方式

## 收集调试日志（`--debug`）

遇到编辑器未触发保存、文件收集结果不符、移动或恢复失败等问题时，可在命令中添加 `--debug` 复现：

```powershell
# CLI 复现（日志输出到 stderr 并追加到配置目录 debug.log）
onomedit rename *.jpg --dry-run --debug

# GUI 复现
onomedit gui --debug
# 或纯 GUI 版（仅写入 debug.log）
onomedit-gui --debug
```

调试日志文件位于配置目录下的 `debug.log`（Windows 为 `%APPDATA%\Onomedit\debug.log`，macOS 为 `~/Library/Application Support/Onomedit/debug.log`，Linux 为 `${XDG_CONFIG_HOME:-~/.config}/Onomedit/debug.log`）。文件按会话追加并实时落盘，反馈问题前请先检查并脱敏其中包含的本地文件路径
