# 递归匹配：-r 收集当前目录和各层子目录中的匹配项，仍在原目录内改名
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 c.jpg、sub\a.jpg、sub\deep\b.jpg

Output demos/recursive.gif

Require onomedit

Set Shell pwsh
Set FontFamily "Cascadia Mono"
Set FontSize 18
Set Width 1000
Set Height 520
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

Type 'onomedit rename "*.jpg" -r --dry-run'
Sleep 600ms
Enter
Sleep 4000ms

# 一次替换给所有行加前缀。
Type ":%s/^/旅行-/"
Sleep 800ms
Enter
Sleep 1500ms

Type ":wq"
Sleep 400ms
Enter
Sleep 3500ms
