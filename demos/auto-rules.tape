# 自动规则：配置 auto_rules 后用 --no-editor 直接应用
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 IMG_0001.JPG、IMG_0002.JPG、IMG_0003.JPG

Output demos/auto-rules.gif

Require onomedit

Set Shell pwsh
Set FontFamily "Cascadia Mono"
Set FontSize 18
Set Width 1000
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

Type "onomedit config set auto_rules '["
Sleep 400ms
Enter
Sleep 400ms
Type '{"scope":"stem","kind":"replace","find":"IMG_","replace":"photo-"},'
Sleep 300ms
Enter
Sleep 400ms
Type '{"scope":"ext","kind":"convert","convert":"lower"}'
Sleep 300ms
Enter
Sleep 400ms
Type "]'"
Sleep 300ms
Enter
Sleep 2000ms

Type 'onomedit rename "*.JPG" --no-editor --dry-run'
Sleep 600ms
Enter
Sleep 3500ms
