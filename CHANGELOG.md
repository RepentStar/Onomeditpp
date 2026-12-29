# 更新日志

## 待发布

## R0.4.1

### 本版亮点

- Zsh 和 Fish 现在也支持补全 `onomedit-cli`，纯命令行版可以直接使用原文件名

### 升级注意事项

- 已安装 Zsh 或 Fish 补全的用户需要重新生成脚本才能补全 `onomedit-cli`。Fish 用户可将脚本放在 `~/.config/fish/conf.d/onomedit.fish`，让两个命令名在新会话中都能补全

### 新功能和修复

- 在 Windows 文件属性中可以查看三个程序各自的说明、原始文件名和版本号
- 下载后可以用随附的 `SHA256SUMS.txt` 核对文件完整性
