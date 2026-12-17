# 排序决定编号顺序：--sort-by name 让行序按名称排列，${seq()} 依此编号；模板计划冻结后确认执行
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 a.jpg、b.jpg、c.jpg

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

Type 'onomedit rename "*.jpg" --sort-by name'
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

# 每行都写成同一个模板，编号由程序按编辑器行序（名称序）生成 001/002/003。
Type ":%s/.*/旅行-${seq(width=3)}/"
Sleep 800ms
Enter
Sleep 1500ms

Type ":wq"
Sleep 400ms
Enter
Sleep 3500ms

# 模板批次先冻结计划，提示“执行此计划？[y/N]”，确认后才执行。
Type "y"
Sleep 400ms
Enter
Sleep 2500ms

Type "Get-ChildItem -Name"
Sleep 500ms
Enter
Sleep 2500ms