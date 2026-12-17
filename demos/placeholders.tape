# 占位符：在编辑器里写模板，保存后展开为日期、编号等实际值
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 a.jpg、b.jpg、c.jpg

Output demos/placeholders.gif

Require onomedit

Set Shell pwsh
Set FontFamily "Cascadia Mono"
Set FontSize 16
Set Width 1200
Set Height 480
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

Type 'onomedit rename "*.jpg" --dry-run'
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

Type ':%s/.*/${date(mtime, "yyyyMMdd")}-${upper(stem)}/'
Sleep 800ms
Enter
Sleep 1500ms

Type ":wq"
Sleep 400ms
Enter
Sleep 3500ms
