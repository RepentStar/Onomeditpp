# 执行重命名、查看日志并按日志恢复
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 draft-a.txt、draft-b.txt、draft-c.txt

Output demos/rename-restore.gif

Require onomedit

Set Shell pwsh
Set FontFamily "Cascadia Mono"
Set FontSize 18
Set Width 1000
Set Height 600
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

Type 'onomedit rename "*.txt"'
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

# 块选中三行共有的 draft 前缀，一次替换为 final。
Type "gg0"
Ctrl+Q
Type "jj4lc"
Type "final"
Escape
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 2500ms

Type "Get-ChildItem -Name"
Sleep 500ms
Enter
Sleep 1500ms

Type "onomedit history"
Sleep 500ms
Enter
Sleep 2000ms

Type "onomedit restore"
Sleep 500ms
Enter
Sleep 1500ms
Type "y"
Sleep 400ms
Enter
Sleep 2000ms

Type "Get-ChildItem -Name"
Sleep 500ms
Enter
Sleep 2500ms
