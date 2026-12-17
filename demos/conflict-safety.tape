# 冲突处理：重名目标整批中止；目标被批次外的文件占用时自动编号
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 a.txt、b.txt、c.txt

Output demos/conflict-safety.gif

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

# 块编辑把前两行改成同一个名称，制造重名目标。
Type "gg0"
Ctrl+Q
Type "jc"
Sleep 300ms
Type "x"
Escape
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 3000ms

Type "Get-ChildItem -Name"
Sleep 500ms
Enter
Sleep 1500ms

# 第二批只处理 a.txt 和 c.txt，把 a 改成已被 b.txt 占用的名称。
Type "onomedit rename a.txt c.txt"
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

Type "ggcwb"
Escape
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 2500ms

Type "Get-ChildItem -Name"
Sleep 500ms
Enter
Sleep 2500ms
