# 自动规则：配置 auto_rules 后用 --no-editor 直接应用（对应 README 的 My Photo.JPG → my-photo.JPG）
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 My Photo.JPG、My Holiday.JPG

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

# 两条规则：主文件名空格换 -，再整体转小写；扩展名不动。
Type "onomedit config set auto_rules '["
Sleep 400ms
Enter
Sleep 400ms
Type '{"scope":"stem","kind":"replace","find":" ","replace":"-"},'
Sleep 300ms
Enter
Sleep 400ms
Type '{"scope":"stem","kind":"convert","convert":"lower"}'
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
Sleep 4000ms