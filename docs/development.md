# 开发与打包

[返回 README](../README.md)

## 从源码运行

项目是 Cargo workspace，最低 Rust 版本为 1.88。发布构建和验收以 Windows 为主，仓库也保留 macOS 和 Linux 的实现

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

## Windows 发布构建

```powershell
cargo build --locked --release --bin onomedit
cargo build --locked --release --no-default-features --bin onomedit-cli
cargo build --locked --release --bin onomedit-gui
pwsh scripts/e2e_release.ps1
```

产物位于 `target\release\`。发布物 E2E 使用隔离配置目录，可直接运行，无需 Python
