# 排序决定编号顺序：--sort-by mtime 让行序按修改时间排列，${seq()} 依此编号
# 由 scripts/make-demos.ps1 准备沙箱，按 c、a、b 的顺序创建了 c.jpg、a.jpg、b.jpg

Output demos/sort-seq.gif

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

Type "Get-ChildItem -Name"
Sleep 500ms
Enter
Sleep 1500ms

Type 'onomedit rename "*.jpg" --sort-by mtime'
Sleep 600ms
Enter
Sleep 4000ms

# 一次替换把所有行换成同一个模板，编号由程序按行序生成。
Type ":%s/.*/旅行-${seq(width=3)}/"
Sleep 800ms
Enter
Sleep 1500ms

Type ":wq"
Sleep 400ms
Enter
Sleep 3500ms

# 模板批次先冻结计划，确认后才执行。
Type "y"
Sleep 400ms
Enter
Sleep 2500ms

Type "Get-ChildItem -Name"
Sleep 500ms
Enter
Sleep 2500ms
