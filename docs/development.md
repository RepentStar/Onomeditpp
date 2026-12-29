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

## 验证发布下载

将同一版本的原始 `SHA256SUMS.txt` 和所选平台的全部文件下载到独立目录。按下载内容选择一条命令，勿加 `-WriteChecksums`，以免覆盖原始清单

```powershell
./scripts/release-assets.ps1 -Directory <目录> -Platform Windows  # 三个 EXE
./scripts/release-assets.ps1 -Directory <目录> -Platform Linux    # 两个 Linux 归档
./scripts/release-assets.ps1 -Directory <目录> -Platform All      # 默认，全部五项
```

单平台验证接受统一五项清单或对应平台的独立清单。脚本检查整份清单的格式、文件名和顺序，只对所选平台的文件计算哈希。所选文件缺失、为空或哈希不符都会导致验证失败

## Linux 静态 CLI 本地构建与验收

在 Linux 上可使用 musl 目标构建无 glibc 依赖的纯 CLI 静态归档（Debian/Ubuntu 需先安装 `musl-tools`，补全验收需要 `zsh` 和 `fish`）：

```bash
rustup target add x86_64-unknown-linux-musl
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=musl-gcc \
  cargo build --locked --release --target x86_64-unknown-linux-musl -p onomedit --no-default-features --bin onomedit-cli
mkdir -p dist stage
cp target/x86_64-unknown-linux-musl/release/onomedit-cli stage/onomedit-cli
chmod 0755 stage/onomedit-cli
cp LICENSE stage/LICENSE
chmod 0644 stage/LICENSE
tar --sort=name --owner=0 --group=0 --numeric-owner -czf dist/onomedit-cli-linux-x86_64.tar.gz -C stage onomedit-cli LICENSE
EXPECT_STATIC=1 bash scripts/e2e_release_unix.sh dist/onomedit-cli-linux-x86_64.tar.gz
```

`EXPECT_STATIC=1` 会检查可执行文件确为静态链接，验收脚本还会验证归档权限与 `LICENSE`、`onomedit-cli gui` 报错退出、隔离配置下的中英文改名/模板/冲突/绝对路径/恢复以及 bash、zsh、fish 补全。构建 ARM64 归档时将目标和文件名分别替换为 `aarch64-unknown-linux-musl` 与 `onomedit-cli-linux-aarch64.tar.gz`
