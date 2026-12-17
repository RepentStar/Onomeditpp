# 选择性恢复：restore --partial 在编辑器里列出 旧路径<-->新路径，删掉的行不恢复
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 note-1.txt、note-2.txt、note-3.txt

Output demos/restore-partial.gif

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

Type 'onomedit rename "*.txt"'
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

# 块编辑给三行统一加前缀。
Type "gg0"
Ctrl+Q
Type "2jI归档-"
Escape
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 2500ms

Type "onomedit restore --partial"
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

# 删掉第二行，只恢复其余两项。
Type "jdd"
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 2500ms

Type "Get-ChildItem -Name"
Sleep 500ms
Enter
Sleep 2500ms
