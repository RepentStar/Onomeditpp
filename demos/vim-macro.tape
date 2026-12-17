# 用 Vim 宏批量改名：录制一次修改，重复播放到其余行
# 由 scripts/make-demos.ps1 准备沙箱，演示目录中已有 photo 1.jpg、photo 2.jpg、photo 3.jpg

Output demos/vim-macro.gif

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

Type 'onomedit rename "*.jpg"'
Sleep 600ms
Enter
Hide
Sleep 1500ms
Show
Sleep 2500ms

# 录制宏 a：删掉 photo 前缀，行首插入 旅行-0，然后跳到下一行。
Type "qa"
Sleep 300ms
Type "0dwI旅行-0"
Escape
Sleep 800ms
Type "jq"
Sleep 800ms
# 对后两行重复播放同一个宏。
Type "2@a"
Sleep 1500ms

Type ":wq"
Sleep 400ms
Enter
Sleep 2500ms

Type "Get-ChildItem -Name"
Sleep 500ms
Enter
Sleep 2500ms
