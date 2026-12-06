# 五分钟快速上手：dry-run 预览 + 在编辑器里逐行改名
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
Sleep 4000ms

Type ":%s/photo-a/旅行-001/"
Sleep 400ms
Enter
Sleep 800ms
Type ":%s/photo-b/旅行-002/"
Sleep 400ms
Enter
Sleep 800ms
Type ":%s/photo-c/旅行-003/"
Sleep 400ms
Enter
Sleep 1500ms

Type ":wq"
Sleep 400ms
Enter
Sleep 3500ms
