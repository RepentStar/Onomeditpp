# 路径类型：--path-type ext 只把扩展名写进编辑器
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 a.tar.gz、b.tar.gz

Output demos/path-types.gif

Require onomedit

Set Shell pwsh
Set FontFamily "Cascadia Mono"
Set FontSize 18
Set Width 1000
Set Height 460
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

Type 'onomedit rename "*.tar.gz" --path-type ext --dry-run'
Sleep 600ms
Enter
Sleep 4000ms

Type "ggcc"
Sleep 500ms
Type ".zip"
Escape
Sleep 400ms
Type "jcc"
Type ".zip"
Escape
Sleep 1200ms

Type ":wq"
Sleep 400ms
Enter
Sleep 3500ms
