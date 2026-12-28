# 开发与打包

[返回 README](../README.md)

## 从源码运行

项目使用 Cargo workspace，声明的最低 Rust 版本为 1.88。以下命令以 Windows 上的 PowerShell 7 为例，仓库也保留 macOS 和 Linux 的实现

```powershell
git clone https://github.com/RepentStar/Onomeditpp.git
cd Onomeditpp

# 完整版，包含 egui 和 CLI
cargo build --locked -p onomedit --bin onomedit
.\target\debug\onomedit.exe version
.\target\debug\onomedit.exe gui

# CLI 版，跳过 GUI 依赖
cargo build --locked -p onomedit --no-default-features --bin onomedit-cli
.\target\debug\onomedit-cli.exe version
```

也可以用 `cargo run` 运行，程序参数放在 `--` 后

```powershell
cargo run -p onomedit --bin onomedit -- version
cargo run -p onomedit --bin onomedit -- gui
cargo run -p onomedit --no-default-features --bin onomedit-cli -- help rename
```

## 项目结构

| 目录 | 用途 |
| ---- | ---- |
| [`crates/onomedit-core`](../crates/onomedit-core/) | 路径、规则、收集、计划、执行、日志和恢复 |
| [`crates/onomedit-platform`](../crates/onomedit-platform/) | 剪贴板和外部编辑器协议 |
| [`apps/onomedit`](../apps/onomedit/) | CLI 分发、补全脚本和可选的 egui GUI |
| [`tests-rust/fixtures`](../tests-rust/fixtures/) | 共享兼容性和迁移快照 |

## 检查与测试

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo clippy --workspace --locked --no-default-features --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked --workspace --no-default-features
```

## Windows 本地构建

完整版和纯 GUI 版可以一起构建。纯 CLI 版单独关闭默认 feature，跳过 GUI 依赖

```powershell
cargo build --locked --release -p onomedit --bin onomedit --bin onomedit-gui
cargo build --locked --release -p onomedit --no-default-features --bin onomedit-cli
pwsh -NoProfile -File scripts/e2e_release.ps1
```

三个程序位于 `target\release\`。测试脚本使用临时目录、独立配置和模拟编辑器，检查改名、预览、冲突处理和恢复。纯 GUI 版只检查 Windows 子系统和程序资源，界面交互需要手动验证

准备 Windows 完整版的社区分发时，按 [WinGet 清单与验收](winget.md) 核对公开发行文件、生成清单并在隔离环境验证升级和卸载
