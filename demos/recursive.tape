# 递归匹配：-r 收集“照片”目录及各层子目录中的 JPG，仍在原目录内改名（对应 README 示例）
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 照片\c.jpg、照片\sub\a.jpg、照片\sub\deep\b.jpg

Output demos/recursive.gif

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

# 先看清目录结构：照片 本身、sub、sub\deep 三层都有 JPG。
Type "Get-ChildItem -Recurse -Name"
Sleep 500ms
Enter
Sleep 2500ms

Type 'onomedit rename ".\照片\*.jpg" -r --dry-run'
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

# stem 模式临时文件只有主文件名 c / a / b，一次替换统一加前缀。
Type ":%s/^/旅行-/"
Sleep 800ms
Enter
Sleep 1500ms

Type ":wq"
Sleep 400ms
Enter
# 预览列出各层子目录中的完整相对路径，证明一次收集了所有层级。
Sleep 4500ms