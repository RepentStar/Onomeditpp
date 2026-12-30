# Onomeditpp 开发规范

适用于整个 Cargo workspace。Onomeditpp 使用外部编辑器批量重命名文件和目录，主要发布平台为 Windows。

- **MUST** 必须遵守。用户已明确授权的变更按指定范围执行，无需重复确认。
- **SHOULD** 默认遵守，偏离时说明理由。
- **MAY** 按任务需要选择，不要求每次执行。

## 工作流程

1. **MUST** 先用 `git status --short --branch`、`git diff`、`git diff --cached` 区分已有改动。只读任务保持只读。
2. **MUST** 阅读相关实现、调用方、测试和 [用户文档](README.md)。文档与实现不一致时列出证据；除当前任务明确要求修复外，不改变现有行为和测试预期。确属缺陷修复时，同步更新测试与文档。
3. **MUST** 只修改本次任务需要的内容。若与用户改动重叠，保留其改动，无法安全分离时先确认。
4. **SHOULD** 为可复现缺陷补回归测试。用户可见行为变化时同步更新受影响的帮助、补全、快照和文档。
5. **MUST** 按下文验证并复查最终差异，包含新增文件和本次本地提交。交付时说明改动、实际检查结果、未验证项及原因。

## 架构与代码

**MUST** 保持以下职责和依赖方向。应用依赖两个库，platform 依赖 core，core 不反向依赖它们。

| 位置 | 职责 |
| --- | --- |
| [crates/onomedit-core/src](crates/onomedit-core/src/) | 收集、路径、配置、自动规则、模板、计划、原生文件操作、日志和恢复 |
| [crates/onomedit-platform/src](crates/onomedit-platform/src/) | 剪贴板、编辑器命令解析、启动、轮询和超时 |
| [apps/onomedit/src](apps/onomedit/src/) | CLI、GUI、交互确认、国际化、Shell 补全及三个程序入口 |

- **MUST** CLI 和 GUI 复用 core 的校验、执行和恢复逻辑。保持 Windows、Linux、macOS 的条件编译分支。
- **MUST** 保持默认 `gui` feature。完整版 `onomedit` 和 `onomedit-gui` 需要 GUI，`onomedit-cli` 必须可用 `--no-default-features` 构建。
- **MUST** 遵循 [Cargo.toml](Cargo.toml)、[rustfmt.toml](rustfmt.toml) 和 [.gitattributes](.gitattributes)，使用 Rust 2024，Rust 源文件使用 LF，Clippy 警告视为错误。
- **SHOULD** 优先复用 workspace 依赖、`Path` / `PathBuf`、`PathItem`、`RenamePair` 和现有错误类型。用 `Result` 传递可恢复错误。
- **SHOULD** 将必要的原生调用限制在对应平台分支，给 `unsafe` 块写明 `SAFETY` 前提。GUI 耗时操作沿用后台线程及消息通道。

最低 Rust 版本声明为 1.88，见 [Cargo.toml](Cargo.toml) 的 `workspace.package.rust-version`。
CI 使用 stable。**MUST** 区分声明与实测结果，未经验证不得承诺最低兼容版本或自行调整声明。

## 行为与数据安全

以下规则适用于相关改动。详细契约见 [路径与输入](docs/usage.md)、[模板](docs/templates.md)、[安全与恢复](docs/safety.md) 和 [命令参考](docs/commands.md)。

### 收集、编辑与计划

- **MUST** 区分递归匹配和匹配后的目录展开。保留 Git 忽略、排除、去重、重叠目录过滤和排序语义。编号顺序跟随编辑行序。
- **MUST** 保持 `respect_gitignore` 默认开启，`--no-gitignore` 仅影响本次调用。Git 不可用或检查失败时保留相应候选，不能依靠忽略规则保护数据。
- **MUST** 保持编辑文件 UTF-8 和文件头 BOM 兼容。普通编辑一项一行，行数不符即中止。部分恢复只允许从原记录中选取完整行。
- **MUST** 编辑器错误或超时后不得执行重命名。维护 Vim / Neovim 进程退出等待和多标签编辑器保存轮询的区别。
- **MUST** 普通 `full` 允许相对路径，严格模板 `full` 要求绝对目标。`--absolute` 要求生效的路径类型已为 `full`。
- **MUST** 启用的自动规则在严格模板求值前应用一次。保留旧 `enable_envvars` 配置兼容性，主流程不重新启用旧占位符。
- **MUST** 模板错误中止整批。含表达式的计划先预览，执行前确认并复核身份与目标。沿用冻结的值和落位目标，不重新编号或求值。
- **MUST** CLI 模板执行要求交互终端确认，管道输入不能代替确认。GUI 的 `skip_confirmation` 不得跳过模板确认。dry-run 不执行移动。

### 移动、日志与恢复

- **MUST** 修改执行逻辑时核对 `pipeline.rs` 的普通、模板及恢复路径和 `absolute_rename.rs` 的绝对路径计划。
- **MUST** 保留重复目标预检、外部占用编号、交换和环的暂存机制。沿用 `native_move.rs` 无覆盖移动与源身份核验，保留绝对路径计划的同卷检查和活动日志保护。
- **MUST** 正向日志记录实际落位路径。区分移动失败、移动后日志写入失败、撤销状态持久化失败。后两种情况必须保留已移动结果，禁止自动重试恢复。
- **MUST** 保留 `journal.rs` 的 `operation.lock`、恢复快照复核和 `undo.json` 原子更新。只消费成功或确认无变化的条目，保留失败和未选条目。
- **MUST** 恢复时拒绝移动身份不符的替代项。区分损坏的身份记录与缺少身份信息的旧日志，保留旧日志按路径恢复的警告。
- **MUST** GUI 恢复和清空历史均须确认。CLI 的 `restore`、`restore --all` 和 `history clear` 默认请求确认，`--yes` 可跳过提示。`restore --partial` 以编辑器筛选为准，优先于 `--all`。
- **MUST** 清空操作仅处理 `RenameLogger::clear_history` 指定的文件，保留日志目录和操作锁。
- **MUST** 配置写入复用 `config.rs` 的验证、加锁和原子保存。保留 v1 配置、未知字段、旧日志和 GUI 保存前的外部修改检查。

### 用户界面与兼容性

- **MUST** 保持简体中文和英文、退出码、stdout / stderr 分流及平台换行差异。补全脚本保持 LF。
- **SHOULD** 修改参数时联查 `cli.rs`、`i18n.rs`、`completion.rs`、GUI 对应入口和 bash、zsh、fish、pwsh、psc 五种补全。
- **MUST** 核对 [兼容性数据](tests-rust/fixtures/) 和 [模板样本](tests/fixtures/template_language.json) 中受影响的预期。快照变化须能解释具体行为差异。

## 验证

**MUST** 在仓库根目录按影响范围选择检查。仅改文档时核对路径、命令和差异即可。
下列构建和测试检查加用 `--locked` 防止意外改写锁文件。CI 范围见 [ci.yml](.github/workflows/ci.yml)，构建方法见 [开发文档](docs/development.md)。
部分测试调用 Git 和 rustc，Windows 补全测试还需要 pwsh。

| 改动 | 针对性检查 |
| --- | --- |
| 核心逻辑、配置、模板、恢复 | `cargo test --locked -p onomedit-core` |
| 剪贴板、编辑器 | `cargo test --locked -p onomedit-platform` |
| CLI、帮助、补全 | `cargo test --locked -p onomedit --no-default-features --lib --test cli_compatibility` |
| GUI | `cargo test --locked -p onomedit --lib gui::` |

- **MUST** 文件移动、身份核验和撤销改动覆盖成功及失败路径，断言文件树、实际落位和相关日志或撤销状态。
- **MUST** 跨模块或影响公共行为、文件安全、构建特性的改动，除针对性验证外还要运行当前平台现有的全部 CI 检查。已覆盖的用例无需重复执行。
- **MUST** 环境受限时报告缺口。使用测试名过滤时确认匹配到预期用例，不能将零用例视为通过。

Windows 完整检查覆盖默认和无默认 feature 两种组合。

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo clippy --workspace --locked --no-default-features --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked --workspace --no-default-features
```

Linux 和 macOS 现有的全部 CI 检查如下。

```sh
cargo test --locked -p onomedit-core
cargo test --locked -p onomedit --no-default-features --test cli_compatibility absolute_cli
cargo test --locked -p onomedit --no-default-features --test cli_compatibility partial_restore_only
```

**MAY** 按需运行手动性能基线。Windows 发布验收按开发文档先构建三种 release 程序，再运行 `pwsh -NoProfile -File scripts/e2e_release.ps1`。
GUI 冒烟检查仅覆盖 Windows 子系统和图标资源，不能替代交互验证。

## Windows 发布流程

**MUST** 按下方操作权限和用户授权范围执行。先核对目标版本、发布分支、提交、远端标签和已有 Release。检查失败时保留现场，报告阻塞点，勿覆盖已有标签或发行文件。

1. **准备版本**　在 [CHANGELOG.md](CHANGELOG.md) 的“待发布”下写入至少一条以 `- ` 开头的变更并提交。确认工作区和暂存区干净、标签已同步。在仓库根目录用 PowerShell 7.2+ 运行 `./scripts/test_release.ps1`，再用 `./scripts/release.ps1 -Version X.Y.Z -WhatIf` 预览目标数字版本，也可将 `-Version X.Y.Z` 换成 `-Bump` 加 `patch`、`minor` 或 `major`。
2. **验证并提交**　核对预览后去掉 `-WhatIf` 执行。确认五项 Windows 检查通过，复核 Cargo.toml、Cargo.lock、命令参考、CLI 样本和更新日志，单独提交版本变更。按[开发文档](docs/development.md#windows-本地构建)构建三个 release 程序并运行 `./scripts/e2e_release.ps1`。
3. **生成草稿**　推送已验收的发布提交，在该提交上创建并推送对应的 `vRX.Y.Z` 标签。跟踪 [Windows 工作流](.github/workflows/build-windows.yml)的跨平台 CI、构建、验收和草稿创建。手动触发仅生成测试产物。
4. **复验并公开**　核对草稿版本、说明、升级提示和下载链接。将三个 EXE 和原始 `SHA256SUMS.txt` 下载到独立目录，用 `./scripts/release-assets.ps1 -Directory <目录> -Platform Windows` 校验，勿加 `-WriteChecksums`。在隔离环境验收完整版和纯 GUI 的预览、确认与恢复。手动公开后，从 [README](README.md#安装) 的三个链接重新下载并比对已发布的校验清单。
5. **分发 WinGet**　正式版公开后按 [WinGet 指南](docs/winget.md)运行 `$manifest = & ./scripts/winget.ps1 -Version X.Y.Z` 和 `winget validate --manifest $manifest`。隔离验证安装、升级、卸载和 Python 版共存，复查重名包及待审 PR，仅向 `microsoft/winget-pkgs` 提交该正式版四份 YAML。合并并同步后复验公共源，首次上架通过后更新中英文 README 和排障文档。

## 操作权限

### MAY 自主执行

- 阅读项目、查看 Git 历史与差异，修改任务相关源码、测试和文档，格式化相关代码，执行本地构建和检查。
- 自主创建本地分支，暂存并提交本任务的改动。可在本任务新建的分支与起始分支之间安全切换。建分支和提交均为可选操作。
- 使用临时数据、模拟编辑器及现有标准测试。允许标准测试通过应用间接调用剪贴板接口。只清理确认由本任务创建的临时文件。

**MUST** 本地提交前复核 `git diff --cached`，只提交本任务的文件或代码块，保留用户原有暂存状态。
**SHOULD** 提交说明沿用英文 `type(scope): summary` 格式，scope 可省略。

**MUST** 文件操作测试隔离数据、配置和日志。手动运行应用时仅为测试进程重定向配置目录，Windows 用 `APPDATA`，macOS 用 `HOME`，Linux 用 `XDG_CONFIG_HOME` 及必要的 `HOME`。
即使使用 `--no-editor --dry-run`，应用仍可能创建配置和临时文件，并尝试读取系统剪贴板。

### MUST 事先取得明确授权

- 新增、删除或主动升级依赖，变更锁定版本、Rust 版本、Edition、resolver、feature 边界或 crate 依赖方向。任务范围外的 `Cargo.lock` 变化须先确认。
- 大范围重构、批量迁移，改变既有公共契约、配置或日志格式、文件安全和确认机制。
- 使用真实用户文件、配置或日志，启动真实 GUI 或交互式编辑器，安装工具、更改系统环境、进行正常构建和测试所需依赖下载以外的联网，或操作其他仓库。
- 改动 CI、发布流程、项目版本、许可证或批量替换二进制资源。录制演示会覆盖 GIF，跨实现对比需要外部 Python 仓库。
- 切换到本任务以外的其他分支、推送、创建标签、触发远程工作流或发布。推送 `v*` 标签可触发 [Windows 发布工作流](.github/workflows/build-windows.yml)。

### MUST 默认禁止

- 不得丢弃用户改动、清理未知归属文件、强制重置或推送、改写已有历史。破坏性操作须有明确指定目标和范围的单独指令。
- 不得用真实数据试跑批量移动、恢复、清空历史或重置配置。仅允许现有标准测试通过应用间接调用剪贴板接口；不得以其他方式读取真实剪贴板内容，不得提取凭据或上传私有数据。
- 不得绕过安全校验、伪造日志、削弱断言、刷新快照掩盖回归，或通过关闭 Clippy 检查规避错误。
