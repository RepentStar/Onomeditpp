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

## Linux 与 WSL 常见问题

- **WSL2 下操作 `/mnt/c` 等 Windows 挂载目录失败**：WSL2 的 `/mnt/c`（9p/drvfs）不支持 Linux 的 `renameat2(RENAME_NOREPLACE)` 无覆盖重命名，程序会安全中止以避免覆盖风险。处理 WSL 内文件请在原生 Linux 文件系统（如 `~/`）中操作；处理 Windows 盘文件请直接使用 Windows 版 `onomedit.exe`
- **Linux 源码运行 GUI 的环境要求**：
  - 需要支持 OpenGL 2.0 及以上的图形驱动（如 Mesa）以及 X11 或 Wayland 运行库
  - 中文字体优先通过 `fontconfig`（`fc-list` / `fc-match`）匹配，TTC 字体集合使用匹配到的字面索引（face index）。缺少索引时默认使用第 0 项，索引无效或越界时继续尝试其他候选和常见字体路径。若界面中文显示为方块，请安装 Noto Sans CJK 或文泉驿等中文字体
  - 原生文件选择框依赖 D-Bus 会话（`DBUS_SESSION_BUS_ADDRESS`）和 `xdg-desktop-portal`；环境缺失时仍可通过拖拽或“从剪贴板”添加路径
  - 无终端启动的 GUI 模式不能直接运行 `nano`、`vi`、普通 `vim`、`nvim` 等终端编辑器。支持图形界面的 Vim 可用 `vim -g -f`。也可在设置中配置其他图形编辑器（如 `code -w`、`kate`、`gedit`，可用“自动探测”），或直接使用“内置编辑”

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
