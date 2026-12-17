# 移动文件：full 相对路径把 照片 移到 归档\旅行；--absolute 显示绝对路径再移到 备份（对应 README 示例）
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 照片\a.jpg、照片\b.jpg、照片\c.jpg

Output demos/move-paths.gif

Require onomedit

Set Shell pwsh
Set FontFamily "Cascadia Mono"
Set FontSize 18
Set Width 1100
Set Height 620
Set Padding 16
Set WindowBar Rings
Set BorderRadius 10
Set TypingSpeed 45ms

Hide
Sleep 1500ms
Type "Set-Location $env:ONOMEDIT_DEMO_DIR"
Enter
Sleep 500ms
Type "function prompt { 'PS demo> ' }"
Enter
Sleep 500ms
Type "Clear-Host"
Enter
Sleep 1000ms
Show

# full 模式（不带 --absolute）显示相对 cwd 的路径：照片\a.jpg …
Type 'onomedit rename ".\照片\*.jpg" --path-type full'
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

# 可视块选中三行行首的“照片”，改成“归档\旅行”，文件随之移动并自动建目录。
Type "gg0"
Ctrl+Q
Type "2j1l"
Type "c"
Sleep 300ms
Type "归档\\旅行"
Escape
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 2500ms

Type "Get-ChildItem -Recurse -Name"
Sleep 500ms
Enter
Sleep 2500ms

# --absolute 模式：编辑器给出完整绝对路径。
Type 'onomedit rename ".\归档\旅行\*.jpg" --path-type full --absolute'
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

# 搜索定位到“归档”，可视块选中“归档\旅行”改成“备份”，移动到另一个新目录。
Type "/归档"
Enter
Sleep 500ms
Ctrl+Q
Type "2j4l"
Type "c"
Sleep 300ms
Type "备份"
Escape
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 2500ms

Type "Get-ChildItem -Recurse -Name"
Sleep 500ms
Enter
Sleep 2500ms