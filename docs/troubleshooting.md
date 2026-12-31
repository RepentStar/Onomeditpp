# 常见问题

[返回 README](../README.md)

## 编辑器一闪而过，没有等待保存

```powershell
onomedit config set-editor code -w
onomedit config set multi_tab true
onomedit config set editor_timeout 600
```

## Vim 或 Neovim 超时后，按键或点击鼠标出现乱码

如果按键时出现 `:3u`、移动鼠标时出现一串坐标，说明终端还在向命令行发送编辑器使用的事件。Onomedit 会在强制终止编辑器后尝试恢复终端。若输入仍然异常，请新开一个终端标签页。超时的批次不会执行重命名

需要更多编辑时间时，可在本次 `rename` 命令后加 `--timeout 600`，将等待时间延长到 10 分钟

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

确认使用的是完整版 `onomedit.exe` 或纯 GUI 版 `onomedit-gui.exe`，而不是纯命令行版 `onomedit-cli.exe`（从源码运行时请参见[开发与打包](development.md)）

若程序可以启动但文件选择框、拖拽或编辑器切换异常，可以先改用“从剪贴板”或“添加文件/文件夹”按钮添加文件，并记录系统和编辑器信息以便反馈

## Linux 与 WSL 常见问题

- **WSL2 下操作 `/mnt/c` 等 Windows 盘目录失败**：WSL2 的跨系统挂载目录不支持安全无覆盖重命名，程序会主动中止以防止意外覆盖文件。处理 WSL 内的文件请在 Linux 目录（如 `~/`）中操作；处理 Windows 磁盘上的文件请直接使用 Windows 版 `onomedit.exe`
- **Linux 源码运行 GUI 的环境要求**：
  - 需要支持 OpenGL 2.0 及以上的图形驱动以及桌面环境支持
  - 若界面中文显示为方块，请安装常见中文字体（如 Noto Sans CJK 或文泉驿）
  - 原生文件选择框依赖桌面门户服务（如 `xdg-desktop-portal`）；若点击添加按钮无反应，仍可直接拖拽或使用“从剪贴板”添加路径
  - 无终端启动的 GUI 模式无法直接运行 `nano`、`vi`、普通 `vim`、`nvim` 等终端编辑器。可在设置中改用图形编辑器（如 `code -w`、`kate`、`gedit`、`vim -g -f`，也可点“自动探测”），或直接使用软件的“内置编辑”

## 收集调试日志（`--debug`）

遇到编辑器未触发保存、文件收集结果不符、移动或恢复失败等问题时，可在命令中添加 `--debug` 复现：

```powershell
# CLI 复现（同时打印到终端并写入 debug.log）
onomedit rename *.jpg --dry-run --debug

# GUI 复现
onomedit gui --debug
# 或纯 GUI 版（仅写入 debug.log）
onomedit-gui --debug
```

调试日志保存在配置目录下的 `debug.log`（Windows 为 `%APPDATA%\Onomedit\debug.log`，macOS 为 `~/Library/Application Support/Onomedit/debug.log`，Linux 为 `${XDG_CONFIG_HOME:-~/.config}/Onomedit/debug.log`）。反馈问题前请先检查并隐藏其中敏感的本地文件路径
