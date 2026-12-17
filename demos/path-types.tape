# 路径类型：--path-type ext 只把扩展名写进编辑器，.jpeg 改 .jpg（对应 README 示例）
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 photo-a.jpeg、photo-b.jpeg、photo-c.jpeg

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

Type 'onomedit rename "*.jpeg" --path-type ext --dry-run'
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

# 编辑器里每行只有 .jpeg，统一改成 .jpg，主文件名保持不变。
Type ":%s/jpeg/jpg/"
Sleep 800ms
Enter
Sleep 1500ms

Type ":wq"
Sleep 400ms
Enter
Sleep 4000ms