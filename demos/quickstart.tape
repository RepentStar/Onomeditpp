# 快速上手：dry-run 预览 + 用 Ctrl+Q 块编辑批量改名（对应 README 表格 旅行-001/002/003）
# 由 scripts/make-demos.ps1 准备沙箱：
#   - PATH 中可调用 onomedit
#   - $env:ONOMEDIT_DEMO_DIR 指向空的演示目录
#   - APPDATA 已隔离，编辑器已配置为 nvim

Output demos/quickstart.gif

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

Type "New-Item photo-a.jpg, photo-b.jpg, photo-c.jpg | Out-Null"
Sleep 500ms
Enter
Sleep 1200ms

Type 'onomedit rename "*.jpg" --dry-run'
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

# stem 模式临时文件只有主文件名 photo-a / photo-b / photo-c。
# 块编辑一次把三行统一改成 旅行-000，再用 g Ctrl+A 按行递增末尾编号 → 001/002/003。
Type "gg0"
Ctrl+Q
Type "jj6l"
Type "c"
Sleep 300ms
Type "旅行-000"
Escape
Sleep 800ms
Type "gg0lll"
Ctrl+Q
Type "jj2l"
Type "g"
Ctrl+A
Escape
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 4000ms