# 移动文件：full 路径类型写相对目录，absolute 模式写绝对路径并自动创建目录
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 a.jpg、b.jpg、c.jpg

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

Type 'onomedit rename "*.jpg" --path-type full'
Sleep 600ms
Enter
Sleep 4000ms

# 块编辑在三行行首插入 archive\，改成相对目录。
Type "gg0"
Ctrl+Q
Type "2jIarchive\"
Escape
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 2000ms

Type "Get-ChildItem -Recurse -Name"
Sleep 500ms
Enter
Sleep 1500ms

# absolute 模式：一次替换把 archive 目录换成还不存在的 backup。
Type 'onomedit rename "*.jpg" -r --path-type full --absolute'
Sleep 600ms
Enter
Sleep 4000ms

Type ":%s/\\archive\\/\\backup\\/"
Sleep 800ms
Enter
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 2000ms

Type "Get-ChildItem -Recurse -Name"
Sleep 500ms
Enter
Sleep 2000ms
