use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

use clap::{Args, CommandFactory, Parser, Subcommand};
use onomedit_core::collection;
use onomedit_core::config::{self, Config};
use onomedit_core::journal::{RenameLogger, RestoreSnapshot, SEPARATOR, partial_indexes};
use onomedit_core::model::PipelineError;
use onomedit_core::path::PathType;
use onomedit_core::pipeline::{PipelineOutcome, RenamePipeline, RenameResult, restore_snapshot};
use onomedit_core::presets::{self, DuplicatePolicy, PresetError, PresetSource};
use onomedit_platform::{clipboard, editor};

use crate::completion;
use crate::i18n::{Language, current, set_current, translate_core_message};

fn write_platform_line(mut writer: impl Write, arguments: std::fmt::Arguments<'_>) {
    let text = arguments.to_string();
    if cfg!(windows) {
        let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let _ = writer.write_all(text.as_bytes());
    } else {
        let _ = writer.write_all(text.as_bytes());
    }
    let _ = writer.write_all(if cfg!(windows) { b"\r\n" } else { b"\n" });
}

macro_rules! output_line {
    ($($argument:tt)*) => {
        write_platform_line(io::stdout().lock(), format_args!($($argument)*))
    };
}

macro_rules! error_line {
    ($($argument:tt)*) => {
        write_platform_line(io::stderr().lock(), format_args!($($argument)*))
    };
}

#[derive(Debug, Parser)]
#[command(
    name = "onomedit",
    version,
    disable_version_flag = true,
    args_override_self = true,
    about = "结合外部编辑器进行批量文件重命名的工具",
    disable_help_subcommand = true,
    disable_help_flag = true
)]
struct Cli {
    #[arg(
        long,
        global = true,
        help = "启用调试日志（CLI 输出到 stderr，并追加写入配置目录 debug.log）"
    )]
    debug: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 显示帮助信息（可指定子命令）
    #[command(disable_help_flag = true)]
    Help { topic: Option<String> },
    /// 查看/设置配置
    #[command(disable_help_flag = true)]
    Config {
        #[command(subcommand)]
        action: Option<ConfigAction>,
    },
    /// 编辑器模式批量重命名
    #[command(disable_help_flag = true)]
    Rename(RenameArgs),
    /// 管理自动规则预设与收藏
    #[command(disable_help_flag = true)]
    Preset {
        #[arg(long)]
        favorites: bool,
        #[command(subcommand)]
        action: Option<PresetAction>,
    },
    /// 恢复重命名
    #[command(disable_help_flag = true)]
    Restore {
        #[arg(long)]
        all: bool,
        #[arg(long)]
        partial: bool,
        #[arg(long)]
        yes: bool,
    },
    /// 查看重命名日志
    #[command(disable_help_flag = true)]
    History {
        #[arg(long)]
        all: bool,
        #[command(subcommand)]
        action: Option<HistoryAction>,
    },
    /// 启动图形界面
    #[command(disable_help_flag = true)]
    Gui,
    /// 版本信息
    #[command(disable_help_flag = true)]
    Version,
    /// 生成 shell 补全脚本
    #[command(disable_help_flag = true)]
    Completion {
        #[arg(value_parser = completion::SHELLS)]
        shell: String,
    },
}

#[derive(Debug, Subcommand)]
enum HistoryAction {
    /// 清空重命名历史
    #[command(disable_help_flag = true)]
    Clear {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
enum PresetAction {
    /// 列出所有内置和自定义预设
    #[command(disable_help_flag = true)]
    List {
        #[arg(long)]
        favorites: bool,
    },
    /// 查看预设详情（JSON）
    #[command(disable_help_flag = true)]
    Show { preset: String },
    /// 将预设规则应用到配置（默认追加，--replace 替换）
    #[command(disable_help_flag = true)]
    Apply {
        preset: String,
        #[arg(long)]
        replace: bool,
    },
    /// 将当前配置的自动规则保存为新预设
    #[command(disable_help_flag = true)]
    Save {
        name: String,
        #[arg(long, default_value = "")]
        description: String,
        #[arg(long)]
        favorite: bool,
        #[arg(long)]
        enabled_only: bool,
        #[arg(long)]
        overwrite: bool,
    },
    /// 收藏或取消收藏预设
    #[command(disable_help_flag = true)]
    Favorite {
        preset: String,
        #[arg(long)]
        off: bool,
    },
    /// 删除自定义预设
    #[command(disable_help_flag = true)]
    Delete {
        preset: String,
        #[arg(long)]
        yes: bool,
    },
    /// 从 JSON 文件导入预设（重名自动另存副本）
    #[command(disable_help_flag = true)]
    Import { file: PathBuf },
    /// 导出预设到 JSON 文件
    #[command(disable_help_flag = true)]
    Export {
        file: PathBuf,
        #[arg(long)]
        preset: Option<String>,
    },
    /// 回退到上一次保存前的预设备份
    #[command(disable_help_flag = true)]
    Rollback {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigAction {
    /// 按 KEY 设置配置项
    #[command(disable_help_flag = true)]
    Set {
        key: String,
        #[arg(allow_negative_numbers = true)]
        value: String,
    },
    /// 设置编辑器命令
    #[command(disable_help_flag = true)]
    SetEditor {
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// 重置默认配置
    #[command(disable_help_flag = true)]
    Reset,
}

#[derive(Debug, Args)]
struct RenameArgs {
    /// 文件/目录路径（可含通配符）；缺省读剪贴板或 stdin 管道
    paths: Vec<String>,
    #[arg(long, help = "显示 rename 帮助")]
    help: bool,
    #[arg(long, help = "仅预览（差异/距离），不执行")]
    dry_run: bool,
    #[arg(long, help = "跳过编辑器（直接应用规则）")]
    no_editor: bool,
    #[arg(long, help = "包含 Git 忽略的路径")]
    no_gitignore: bool,
    #[arg(long, value_parser = PathType::ALL, help = "覆盖路径类型")]
    path_type: Option<String>,
    #[arg(long, help = "本次使用绝对路径编辑（默认启用 full 路径类型）")]
    absolute: bool,
    #[arg(long, help = "多标签编辑器：直接轮询等保存")]
    multi_tab: bool,
    #[arg(long, allow_negative_numbers = true, help = "编辑器等待超时（秒）")]
    timeout: Option<f64>,
    #[arg(long, value_parser = collection::SORT_BY_CHOICES, help = "临时重命名顺序")]
    sort_by: Option<String>,
    #[arg(long, help = "临时反转重命名顺序")]
    reverse: bool,
    #[arg(
        short,
        long,
        help = "在通配符模式的最后一个路径段前插入 **（已有独立 ** 时沿用原模式）"
    )]
    recursive: bool,
    #[arg(
        long,
        allow_negative_numbers = true,
        help = "指定匹配后的目录展开深度并开启展开（内建默认 0，保留目录本身）"
    )]
    depth: Option<i32>,
    #[arg(
        long,
        num_args = 1..,
        action = clap::ArgAction::Append,
        value_parser = config::EXCLUDE_CHOICES,
        help = "临时追加排除路径类型（可多次/多值）"
    )]
    exclude: Vec<String>,
    #[arg(long, help = "本次临时使用指定自动规则预设（名称或 ID）")]
    preset: Option<String>,
}

pub(crate) fn command_names() -> Vec<String> {
    let mut names: Vec<_> = Cli::command()
        .get_subcommands()
        .map(|command| command.get_name().to_owned())
        .collect();
    names.sort();
    names
}

struct DebugScan {
    debug: bool,
    stripped: Vec<OsString>,
    first_command: Option<String>,
    set_editor_index: Option<usize>,
}

fn scan_debug_args(arguments: &[OsString]) -> DebugScan {
    let mut debug = false;
    let mut stripped = Vec::with_capacity(arguments.len());
    let mut first_command: Option<String> = None;
    let mut config_action: Option<String> = None;
    let mut set_editor_index: Option<usize> = None;
    let mut stop_scanning = false;

    for (index, arg) in arguments.iter().enumerate() {
        if stop_scanning {
            stripped.push(arg.clone());
            continue;
        }
        if arg == "--" {
            stop_scanning = true;
            stripped.push(arg.clone());
            continue;
        }
        if arg == "--debug" {
            debug = true;
            continue;
        }
        if first_command.is_none() {
            first_command = Some(arg.to_string_lossy().into_owned());
        } else if first_command.as_deref() == Some("config") && config_action.is_none() {
            let token = arg.to_string_lossy().into_owned();
            if !token.starts_with('-') {
                if token == "set-editor" {
                    set_editor_index = Some(index);
                    stop_scanning = true;
                }
                config_action = Some(token);
            }
        }
        stripped.push(arg.clone());
    }

    DebugScan {
        debug,
        stripped,
        first_command,
        set_editor_index,
    }
}

fn prepare_clap_args(arguments: &[OsString], scan: &DebugScan) -> Vec<OsString> {
    let mut args = Vec::with_capacity(arguments.len() + 2);
    args.push(OsString::from("onomedit"));
    if let Some(index) = scan.set_editor_index
        && let Some(next) = arguments.get(index + 1)
        && next != "--"
    {
        args.extend(arguments[..=index].iter().cloned());
        args.push(OsString::from("--"));
        args.extend(arguments[index + 1..].iter().cloned());
    } else {
        args.extend(arguments.iter().cloned());
    }
    args
}

pub fn entry(arguments: impl IntoIterator<Item = OsString>, gui_available: bool) -> i32 {
    set_current(Language::from_code(&config::read_language()));
    let arguments: Vec<OsString> = arguments.into_iter().collect();
    let scan = scan_debug_args(&arguments);
    let binary = if gui_available {
        "onomedit"
    } else {
        "onomedit-cli"
    };
    let mode = if scan.stripped.is_empty() || scan.first_command.as_deref() == Some("gui") {
        "gui"
    } else {
        "cli"
    };
    let mut debug_guard = scan.debug.then(|| {
        onomedit_core::debug_log::start_session(onomedit_core::debug_log::DebugOptions {
            console_stderr: true,
            file_path: Some(onomedit_core::debug_log::default_debug_log_path()),
            binary: binary.to_owned(),
            mode: mode.to_owned(),
            args: arguments
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
        })
    });

    let code = run_entry(&arguments, &scan, gui_available);
    if let Some(guard) = debug_guard.as_mut() {
        guard.set_exit_code(code);
    }
    code
}

fn run_entry(arguments: &[OsString], scan: &DebugScan, gui_available: bool) -> i32 {
    if scan.stripped.is_empty() {
        if gui_available {
            onomedit_core::debug_event!(
                "cli.dispatch",
                "command=default_gui gui_available=true language={}",
                current().code()
            );
            match current() {
                Language::ZhCn => {
                    output_line!("启动 Onomedit 图形界面…");
                    output_line!(
                        "提示: 输入 onomedit help 查看全部子命令与用法；也可直接使用 CLI（如 onomedit rename *.txt --dry-run）"
                    );
                }
                Language::EnUs => {
                    output_line!("Starting the Onomedit graphical interface…");
                    output_line!(
                        "Tip: run onomedit help for commands and usage, or use the CLI directly (for example onomedit rename *.txt --dry-run)"
                    );
                }
            }
            return launch_gui();
        }
        onomedit_core::debug_warn!(
            "cli.dispatch",
            "command=default_gui gui_available=false error=cli_only"
        );
        error_line!(
            "{}",
            match current() {
                Language::ZhCn =>
                    "错误: 当前为 CLI-only 版本，不包含 GUI；请使用 onomedit.exe 或指定 CLI 子命令",
                Language::EnUs =>
                    "Error: this CLI-only build has no GUI; use onomedit.exe or specify a CLI command",
            }
        );
        return 1;
    }
    let args = prepare_clap_args(arguments, scan);
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() { 2 } else { 0 };
            if let Some(message) = compatible_parse_error(arguments) {
                let localized = localize_parse_error(&message);
                onomedit_core::debug_warn!(
                    "cli.parse",
                    "status=error exit_code={} source=compatible message={}",
                    code,
                    localized
                );
                error_line!("{localized}");
            } else {
                let message = localize_clap_fallback(&error.to_string());
                if error.use_stderr() {
                    onomedit_core::debug_warn!(
                        "cli.parse",
                        "status=error exit_code={} source=clap message={}",
                        code,
                        message
                    );
                    error_line!("{message}");
                } else {
                    onomedit_core::debug_event!(
                        "cli.parse",
                        "status=exit exit_code={} source=clap",
                        code
                    );
                    output_line!("{message}");
                }
            }
            return code;
        }
    };
    let _ = cli.debug;
    let command_label = match &cli.command {
        Command::Help { .. } => "help",
        Command::Config { .. } => "config",
        Command::Rename(_) => "rename",
        Command::Preset { .. } => "preset",
        Command::Restore { .. } => "restore",
        Command::History { .. } => "history",
        Command::Gui => "gui",
        Command::Version => "version",
        Command::Completion { .. } => "completion",
    };
    let informational = match &cli.command {
        Command::Help { .. }
        | Command::Version
        | Command::Completion { .. }
        | Command::Gui
        | Command::History { .. }
        | Command::Preset { .. } => true,
        Command::Config { action: Some(_) } => true,
        Command::Rename(args) => args.help,
        _ => false,
    };
    onomedit_core::debug_event!(
        "cli.dispatch",
        "command={} informational={} language={} debug={}",
        command_label,
        informational,
        current().code(),
        scan.debug
    );
    let settings = if informational {
        Config::default()
    } else {
        match config::try_load() {
            Ok(settings) => settings,
            Err(error) => {
                onomedit_core::debug_warn!("cli.config", "load status=error error={}", error);
                localized_config_error(&error);
                return 1;
            }
        }
    };
    match cli.command {
        Command::Help { topic } => command_help(topic.as_deref()),
        Command::Config { action } => command_config(action, settings),
        Command::Rename(args) if args.help => command_help(Some("rename")),
        Command::Rename(args) => command_rename(args, settings),
        Command::Preset { favorites, action } => command_preset(favorites, action),
        Command::Restore { all, partial, yes } => command_restore(all, partial, yes, &settings),
        Command::History { all, action } => {
            if all && action.is_some() {
                localized_error(&match current() {
                    Language::ZhCn => "--all 不能与 history clear 同时使用",
                    Language::EnUs => "--all cannot be used with history clear",
                });
                2
            } else {
                match action {
                    Some(HistoryAction::Clear { yes }) => command_history_clear(yes),
                    None => command_history(all),
                }
            }
        }
        Command::Gui => {
            if gui_available {
                launch_gui()
            } else {
                onomedit_core::debug_warn!("cli.gui", "launch_blocked reason=cli_only");
                error_line!(
                    "{}",
                    match current() {
                        Language::ZhCn => "错误: 当前为 CLI-only 版本，不包含 GUI",
                        Language::EnUs => "Error: this build does not include the GUI",
                    }
                );
                1
            }
        }
        Command::Version => {
            output_line!("onomedit R{}", env!("CARGO_PKG_VERSION"));
            0
        }
        Command::Completion { shell } => {
            onomedit_core::debug_event!("cli.completion", "shell={}", shell);
            print!("{}", completion::generate(&shell).expect("validated shell"));
            0
        }
    }
}

fn localize_parse_error(message: &str) -> String {
    localize_parse_error_for_language(message, current())
}

fn localize_parse_error_for_language(message: &str, language: Language) -> String {
    let Some(choice) = message.find("invalid choice: ") else {
        return localize_parse_error_fragment_for_language(message, language);
    };
    let value_start = choice + "invalid choice: ".len();
    let Some(quote) = message
        .as_bytes()
        .get(value_start)
        .copied()
        .filter(|&byte| matches!(byte, b'\'' | b'"'))
    else {
        return localize_parse_error_fragment_for_language(message, language);
    };
    let mut escaped = false;
    let value_end = message.as_bytes()[value_start + 1..]
        .iter()
        .enumerate()
        .find_map(|(offset, &byte)| {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == quote {
                return Some(value_start + 2 + offset);
            }
            None
        });
    let Some(value_end) = value_end.filter(|&end| {
        message.is_char_boundary(end) && message[end..].starts_with(" (choose from ")
    }) else {
        return localize_parse_error_fragment_for_language(message, language);
    };
    format!(
        "{}{}{}",
        localize_parse_error_fragment_for_language(&message[..value_start], language),
        &message[value_start..value_end],
        localize_parse_error_fragment_for_language(&message[value_end..], language),
    )
}

fn localize_parse_error_fragment_for_language(message: &str, language: Language) -> String {
    let mut message = message.to_owned();
    if language == Language::ZhCn {
        for (from, to) in [
            ("usage:", "用法:"),
            ("error:", "错误:"),
            ("argument <子命令>: invalid choice:", "未知子命令:"),
            ("argument <操作>: invalid choice:", "参数 <操作>: 无效选项:"),
            ("argument shell: invalid choice:", "参数 shell: 无效选项:"),
            ("argument ", "参数 "),
            ("invalid choice:", "无效选项:"),
            ("the following arguments are required:", "缺少必填参数:"),
            ("unrecognized arguments:", "无法识别的参数:"),
            ("expected at least one argument", "至少需要一个参数"),
            ("expected one argument", "需要一个参数"),
            ("invalid int value:", "无效整数值:"),
            ("invalid float value:", "无效数值:"),
        ] {
            message = message.replacen(from, to, 1);
        }
        if message.contains(" (choose from ") {
            message = message.replacen(" (choose from ", "（可选: ", 1);
            if let Some(prefix) = message.strip_suffix(')') {
                message = format!("{prefix}）");
            }
        }
    } else {
        for (from, to) in [
            ("argument <子命令>: invalid choice:", "invalid choice:"),
            (
                "argument <操作>: invalid choice:",
                "argument <action>: invalid choice:",
            ),
            ("<子命令>", "<command>"),
            ("<操作>", "<action>"),
        ] {
            message = message.replacen(from, to, 1);
        }
    }
    message
}

fn localize_clap_fallback(message: &str) -> String {
    let message = localize_parse_error(message)
        .replacen(
            "Usage:",
            if current() == Language::ZhCn {
                "用法:"
            } else {
                "usage:"
            },
            1,
        )
        .replacen("Error:", "error:", 1);
    if current() == Language::ZhCn {
        message
            .replacen("unexpected argument ", "无法识别的参数: ", 1)
            .replacen("unexpected 参数 ", "无法识别的参数: ", 1)
            .replacen(" found", "", 1)
            .replacen("tip:", "提示:", 1)
            .replacen("to pass ", "如需传入 ", 1)
            .replacen(", use '-- ", "，请使用 '-- ", 1)
            .replacen("' as a value", "' 作为参数", 1)
    } else {
        message
            .replacen("unexpected argument ", "unrecognized arguments: ", 1)
            .replacen(" found", "", 1)
    }
}

const ROOT_USAGE: &str = "usage: onomedit <子命令> ...";
const COMPLETION_USAGE: &str = "usage: onomedit completion {bash,zsh,pwsh,fish,psc}";
const CONFIG_USAGE: &str = "usage: onomedit config <操作> ...";
const CONFIG_SET_USAGE: &str = "usage: onomedit config set key value";
const CONFIG_SET_EDITOR_USAGE: &str = "usage: onomedit config set-editor command [command ...]";
const PRESET_USAGE: &str = "usage: onomedit preset <操作> ...";
const PRESET_SHOW_USAGE: &str = "usage: onomedit preset show preset";
const PRESET_APPLY_USAGE: &str = "usage: onomedit preset apply [--replace] preset";
const PRESET_SAVE_USAGE: &str = "usage: onomedit preset save [--description TEXT] [--favorite] [--enabled-only] [--overwrite] name";
const PRESET_FAVORITE_USAGE: &str = "usage: onomedit preset favorite [--off] preset";
const PRESET_DELETE_USAGE: &str = "usage: onomedit preset delete [--yes] preset";
const PRESET_IMPORT_USAGE: &str = "usage: onomedit preset import file";
const PRESET_EXPORT_USAGE: &str = "usage: onomedit preset export [--preset PRESET] file";
const RENAME_USAGE: &str = "usage: onomedit rename [--dry-run] [--no-editor] [--no-gitignore]\n                       [--path-type {full,name,stem,ext}] [--absolute] [--multi-tab]\n                       [--timeout TIMEOUT] [--sort-by KEY] [--reverse]\n                       [-r | --recursive] [--depth N] [--exclude TYPE [TYPE ...]]\n                       [--preset PRESET] [paths ...]";

fn compatible_parse_error(arguments: &[OsString]) -> Option<String> {
    let scan = scan_debug_args(arguments);
    let args: Vec<String> = scan
        .stripped
        .iter()
        .map(|value| value.to_string_lossy().into_owned())
        .collect();
    let command = args.first()?.as_str();
    if !command_names().iter().any(|known| known == command) {
        return Some(format!(
            "{ROOT_USAGE}\nonomedit: error: argument <子命令>: invalid choice: {} (choose from 'help', 'config', 'rename', 'preset', 'restore', 'history', 'gui', 'version', 'completion')",
            python_quote(command)
        ));
    }
    match command {
        "completion" => match args.get(1) {
            None => Some(format!(
                "{COMPLETION_USAGE}\nonomedit completion: error: the following arguments are required: shell"
            )),
            Some(shell) if !completion::SHELLS.contains(&shell.as_str()) => Some(format!(
                "{COMPLETION_USAGE}\nonomedit completion: error: argument shell: invalid choice: {} (choose from 'bash', 'zsh', 'pwsh', 'fish', 'psc')",
                python_quote(shell)
            )),
            _ => root_unrecognized(&args, 2),
        },
        "config" => compatible_config_parse_error(&args),
        "preset" => {
            let preset_args: Vec<String> = arguments
                .iter()
                .skip_while(|value| *value == "--debug")
                .map(|value| value.to_string_lossy().into_owned())
                .collect();
            compatible_preset_parse_error(&preset_args)
        }
        "rename" => {
            let rename_args: Vec<String> = arguments
                .iter()
                .skip_while(|value| *value == "--debug")
                .map(|value| value.to_string_lossy().into_owned())
                .collect();
            compatible_rename_parse_error(&rename_args)
        }
        "history" => {
            let mut unexpected = Vec::new();
            let mut in_clear = false;
            for argument in args.iter().skip(1) {
                if !in_clear && argument == "clear" {
                    in_clear = true;
                } else if (!in_clear && argument == "--all") || (in_clear && argument == "--yes") {
                } else {
                    unexpected.push(argument.as_str());
                }
            }
            (!unexpected.is_empty()).then(|| {
                format!(
                    "{ROOT_USAGE}\nonomedit: error: unrecognized arguments: {}",
                    unexpected.join(" ")
                )
            })
        }
        "help" => root_unrecognized(&args, 2),
        "restore" => {
            let unexpected = args
                .iter()
                .skip(1)
                .filter(|argument| !matches!(argument.as_str(), "--all" | "--partial" | "--yes"))
                .cloned()
                .collect::<Vec<_>>();
            (!unexpected.is_empty()).then(|| {
                format!(
                    "{ROOT_USAGE}\nonomedit: error: unrecognized arguments: {}",
                    unexpected.join(" ")
                )
            })
        }
        "gui" | "version" => root_unrecognized(&args, 1),
        _ => None,
    }
}

fn compatible_config_parse_error(args: &[String]) -> Option<String> {
    match args.get(1).map(String::as_str) {
        Some("set") => {
            let mut positionals = 0usize;
            let mut after_double_dash = false;
            for (offset, token) in args[2..].iter().enumerate() {
                if !after_double_dash {
                    if token == "--" {
                        after_double_dash = true;
                        continue;
                    }
                    let is_negative_value = positionals == 1
                        && token.strip_prefix('-').is_some_and(|rest| {
                            rest.as_bytes()
                                .first()
                                .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'.')
                                && rest.parse::<f64>().is_ok()
                        });
                    if token.starts_with('-') && token != "-" && !is_negative_value {
                        return None;
                    }
                }
                positionals += 1;
                if positionals > 2 {
                    return root_unrecognized(args, 2 + offset);
                }
            }
            match positionals {
                0 => Some(format!(
                    "{CONFIG_SET_USAGE}\nonomedit config set: error: the following arguments are required: key, value"
                )),
                1 => Some(format!(
                    "{CONFIG_SET_USAGE}\nonomedit config set: error: the following arguments are required: value"
                )),
                _ => None,
            }
        }
        Some("set-editor") => {
            if args.len() == 2 || (args.len() == 3 && args[2] == "--") {
                Some(format!(
                    "{CONFIG_SET_EDITOR_USAGE}\nonomedit config set-editor: error: the following arguments are required: command"
                ))
            } else {
                None
            }
        }
        Some("reset") => root_unrecognized(args, 2),
        Some(action) => Some(format!(
            "{CONFIG_USAGE}\nonomedit config: error: argument <操作>: invalid choice: {} (choose from 'set', 'set-editor', 'reset')",
            python_quote(action)
        )),
        None => None,
    }
}

fn compatible_preset_parse_error(args: &[String]) -> Option<String> {
    let mut action_idx = 1usize;
    while let Some(arg) = args.get(action_idx).map(String::as_str) {
        if matches!(arg, "--favorites" | "--debug") {
            action_idx += 1;
        } else {
            break;
        }
    }
    let rest = args.get(action_idx + 1..).unwrap_or(&[]);
    let count_positionals = |tokens: &[String], allowed_flags: &[&str]| -> usize {
        let mut count = 0usize;
        let mut after_double_dash = false;
        for token in tokens {
            let arg = token.as_str();
            if after_double_dash {
                count += 1;
                continue;
            }
            if arg == "--" {
                after_double_dash = true;
                continue;
            }
            if arg == "--debug" || allowed_flags.contains(&arg) {
                continue;
            }
            if !arg.starts_with('-') {
                count += 1;
            }
        }
        count
    };
    match args.get(action_idx).map(String::as_str) {
        Some("list") => {
            let unexpected: Vec<_> = rest
                .iter()
                .filter(|arg| !matches!(arg.as_str(), "--favorites" | "--debug"))
                .map(String::as_str)
                .collect();
            (!unexpected.is_empty()).then(|| {
                format!(
                    "{ROOT_USAGE}\nonomedit: error: unrecognized arguments: {}",
                    unexpected.join(" ")
                )
            })
        }
        Some("show") => {
            if count_positionals(rest, &[]) == 0 {
                Some(format!(
                    "{PRESET_SHOW_USAGE}\nonomedit preset show: error: the following arguments are required: preset"
                ))
            } else {
                None
            }
        }
        Some("apply") => {
            if count_positionals(rest, &["--replace"]) == 0 {
                Some(format!(
                    "{PRESET_APPLY_USAGE}\nonomedit preset apply: error: the following arguments are required: preset"
                ))
            } else {
                None
            }
        }
        Some("save") => {
            let mut positional = 0usize;
            let mut idx = 0usize;
            let mut after_double_dash = false;
            while idx < rest.len() {
                let arg = rest[idx].as_str();
                if after_double_dash {
                    positional += 1;
                    idx += 1;
                    continue;
                }
                if arg == "--" {
                    after_double_dash = true;
                    idx += 1;
                    continue;
                }
                if arg == "--description" {
                    if rest.get(idx + 1).is_none_or(|v| v.starts_with("--")) {
                        return Some(format!(
                            "{PRESET_SAVE_USAGE}\nonomedit preset save: error: argument --description: expected one argument"
                        ));
                    }
                    idx += 2;
                    continue;
                }
                if arg.starts_with("--description=")
                    || matches!(
                        arg,
                        "--favorite" | "--enabled-only" | "--overwrite" | "--debug"
                    )
                {
                    idx += 1;
                    continue;
                }
                if !arg.starts_with('-') {
                    positional += 1;
                }
                idx += 1;
            }
            if positional == 0 {
                Some(format!(
                    "{PRESET_SAVE_USAGE}\nonomedit preset save: error: the following arguments are required: name"
                ))
            } else {
                None
            }
        }
        Some("favorite") => {
            if count_positionals(rest, &["--off"]) == 0 {
                Some(format!(
                    "{PRESET_FAVORITE_USAGE}\nonomedit preset favorite: error: the following arguments are required: preset"
                ))
            } else {
                None
            }
        }
        Some("delete") => {
            if count_positionals(rest, &["--yes"]) == 0 {
                Some(format!(
                    "{PRESET_DELETE_USAGE}\nonomedit preset delete: error: the following arguments are required: preset"
                ))
            } else {
                None
            }
        }
        Some("import") => {
            if count_positionals(rest, &[]) == 0 {
                Some(format!(
                    "{PRESET_IMPORT_USAGE}\nonomedit preset import: error: the following arguments are required: file"
                ))
            } else {
                None
            }
        }
        Some("export") => {
            let mut positional = 0usize;
            let mut idx = 0usize;
            let mut after_double_dash = false;
            while idx < rest.len() {
                let arg = rest[idx].as_str();
                if after_double_dash {
                    positional += 1;
                    idx += 1;
                    continue;
                }
                if arg == "--" {
                    after_double_dash = true;
                    idx += 1;
                    continue;
                }
                if arg == "--preset" {
                    if rest.get(idx + 1).is_none_or(|v| v.starts_with("--")) {
                        return Some(format!(
                            "{PRESET_EXPORT_USAGE}\nonomedit preset export: error: argument --preset: expected one argument"
                        ));
                    }
                    idx += 2;
                    continue;
                }
                if arg.starts_with("--preset=") || arg == "--debug" {
                    idx += 1;
                    continue;
                }
                if !arg.starts_with('-') {
                    positional += 1;
                }
                idx += 1;
            }
            if positional == 0 {
                Some(format!(
                    "{PRESET_EXPORT_USAGE}\nonomedit preset export: error: the following arguments are required: file"
                ))
            } else {
                None
            }
        }
        Some("rollback") => {
            let unexpected: Vec<_> = rest
                .iter()
                .filter(|arg| !matches!(arg.as_str(), "--yes" | "--debug"))
                .map(String::as_str)
                .collect();
            (!unexpected.is_empty()).then(|| {
                format!(
                    "{ROOT_USAGE}\nonomedit: error: unrecognized arguments: {}",
                    unexpected.join(" ")
                )
            })
        }
        Some(action) if !action.starts_with('-') => Some(format!(
            "{PRESET_USAGE}\nonomedit preset: error: argument <操作>: invalid choice: {} (choose from 'list', 'show', 'apply', 'save', 'favorite', 'delete', 'import', 'export', 'rollback')",
            python_quote(action)
        )),
        _ => None,
    }
}

fn root_unrecognized(args: &[String], allowed: usize) -> Option<String> {
    (args.len() > allowed).then(|| {
        format!(
            "{ROOT_USAGE}\nonomedit: error: unrecognized arguments: {}",
            args[allowed..].join(" ")
        )
    })
}

fn resolve_rename_option_value<'a>(
    args: &'a [String],
    index: usize,
    inline_value: Option<&'a str>,
    allow_negative: bool,
) -> Option<&'a str> {
    if let Some(value) = inline_value {
        return Some(value);
    }
    let next = args.get(index + 1).map(String::as_str)?;
    if next.starts_with("--") {
        return None;
    }
    if next.starts_with('-') && next != "-" {
        let is_negative_number = allow_negative
            && next.strip_prefix('-').is_some_and(|rest| {
                rest.as_bytes()
                    .first()
                    .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'.')
                    && rest.parse::<f64>().is_ok()
            });
        if !is_negative_number {
            return None;
        }
    }
    Some(next)
}

fn compatible_rename_parse_error(args: &[String]) -> Option<String> {
    const PATH_TYPES: [&str; 4] = PathType::ALL;
    const SORT_KEYS: [&str; 6] = collection::SORT_BY_CHOICES;
    const EXCLUDE_TYPES: [&str; 12] = config::EXCLUDE_CHOICES;
    let mut index = 1;
    while index < args.len() {
        let raw_option = args[index].as_str();
        if raw_option == "--" {
            break;
        }
        let (option, inline_value) = raw_option
            .split_once('=')
            .map_or((raw_option, None), |(option, value)| (option, Some(value)));
        let consumed = if inline_value.is_some() { 1 } else { 2 };
        match option {
            "--path-type" => {
                let Some(value) = resolve_rename_option_value(args, index, inline_value, false)
                else {
                    return Some(format!(
                        "{RENAME_USAGE}\nonomedit rename: error: argument --path-type: expected one argument"
                    ));
                };
                if !PATH_TYPES.contains(&value) {
                    return Some(format!(
                        "{RENAME_USAGE}\nonomedit rename: error: argument --path-type: invalid choice: {} (choose from 'full', 'name', 'stem', 'ext')",
                        python_quote(value)
                    ));
                }
                index += consumed;
            }
            "--sort-by" => {
                let Some(value) = resolve_rename_option_value(args, index, inline_value, false)
                else {
                    return Some(format!(
                        "{RENAME_USAGE}\nonomedit rename: error: argument --sort-by: expected one argument"
                    ));
                };
                if !SORT_KEYS.contains(&value) {
                    return Some(format!(
                        "{RENAME_USAGE}\nonomedit rename: error: argument --sort-by: invalid choice: {} (choose from 'default', 'name', 'path', 'mtime', 'ctime', 'size')",
                        python_quote(value)
                    ));
                }
                index += consumed;
            }
            "--exclude" => {
                if let Some(value) = inline_value {
                    if !EXCLUDE_TYPES.contains(&value) {
                        return Some(format!(
                            "{RENAME_USAGE}\nonomedit rename: error: argument --exclude: invalid choice: {} (choose from 'f', 'file', 'd', 'dir', 'l', 'link', 'r', 'readonly', 'h', 'hidden', 's', 'system')",
                            python_quote(value)
                        ));
                    }
                    index += 1;
                    continue;
                }
                let mut value_index = index + 1;
                if value_index == args.len() || args[value_index].starts_with('-') {
                    return Some(format!(
                        "{RENAME_USAGE}\nonomedit rename: error: argument --exclude: expected at least one argument"
                    ));
                }
                while value_index < args.len() && !args[value_index].starts_with('-') {
                    let value = &args[value_index];
                    if !EXCLUDE_TYPES.contains(&value.as_str()) {
                        return Some(format!(
                            "{RENAME_USAGE}\nonomedit rename: error: argument --exclude: invalid choice: {} (choose from 'f', 'file', 'd', 'dir', 'l', 'link', 'r', 'readonly', 'h', 'hidden', 's', 'system')",
                            python_quote(value)
                        ));
                    }
                    value_index += 1;
                }
                index = value_index;
            }
            "--depth" => {
                let Some(value) = resolve_rename_option_value(args, index, inline_value, true)
                else {
                    return Some(format!(
                        "{RENAME_USAGE}\nonomedit rename: error: argument --depth: expected one argument"
                    ));
                };
                if value.parse::<i32>().is_err() {
                    return Some(format!(
                        "{RENAME_USAGE}\nonomedit rename: error: argument --depth: invalid int value: {}",
                        python_quote(value)
                    ));
                }
                index += consumed;
            }
            "--timeout" => {
                let Some(value) = resolve_rename_option_value(args, index, inline_value, true)
                else {
                    return Some(format!(
                        "{RENAME_USAGE}\nonomedit rename: error: argument --timeout: expected one argument"
                    ));
                };
                if value.parse::<f64>().is_err() {
                    return Some(format!(
                        "{RENAME_USAGE}\nonomedit rename: error: argument --timeout: invalid float value: {}",
                        python_quote(value)
                    ));
                }
                index += consumed;
            }
            "--preset" => {
                if resolve_rename_option_value(args, index, inline_value, false).is_none() {
                    return Some(format!(
                        "{RENAME_USAGE}\nonomedit rename: error: argument --preset: expected one argument"
                    ));
                }
                index += consumed;
            }
            _ => index += 1,
        }
    }
    None
}

fn python_quote(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn command_help(topic: Option<&str>) -> i32 {
    if let Some(help) = help_text(topic) {
        output_line!("{help}");
        return 0;
    }
    if let Some(topic) = topic {
        match current() {
            Language::ZhCn => error_line!("未知子命令: {topic}（可执行 onomedit help 查看全部）"),
            Language::EnUs => {
                error_line!("Unknown command: {topic} (run onomedit help to list commands)")
            }
        }
        return 2;
    }
    unreachable!("root help is always defined")
}

fn help_text(topic: Option<&str>) -> Option<&'static str> {
    help_text_for_language(topic, current())
}

fn help_text_for_language(topic: Option<&str>, language: Language) -> Option<&'static str> {
    if language == Language::EnUs {
        return help_text_en(topic);
    }
    Some(match topic {
        None => {
            r#"usage: onomedit <子命令> ...

结合外部编辑器进行批量文件重命名的工具

positional arguments:
  <子命令>
    help      显示帮助信息（可指定子命令）
    config    查看/设置配置
    rename    编辑器模式批量重命名
    preset    管理自动规则预设与收藏
    restore   恢复重命名
    history   查看重命名日志（最近一次）
    gui       启动图形界面
    version   版本信息
    completion
              生成 shell 补全脚本（pipe 到文件后配置）

options:
  --debug     启用调试日志（输出到 stderr，并追加写入配置目录 debug.log）

示例:
  onomedit help                     查看本帮助
  onomedit help rename              查看 rename 子命令帮助
  onomedit config set-editor notepad  配置编辑器后即可开始
  onomedit rename *.jpg --dry-run   预览（差异/距离），不执行
  onomedit restore                  恢复上一次重命名"#
        }
        Some("completion") => {
            r#"usage: onomedit completion {bash,zsh,pwsh,fish,psc}

输出指定 shell 的补全脚本到 stdout；把 stdout 重定向到文件后配置到 shell。
支持: bash, zsh, pwsh, fish, psc。
脚本同时支持 onomedit 和 onomedit-cli。纯 CLI 用户可用 onomedit-cli 生成脚本。

positional arguments:
  {bash,zsh,pwsh,fish,psc}
                        目标 shell（bash / zsh / pwsh / fish / psc）

示例:
  onomedit completion bash > ~/.local/share/bash-completion/completions/onomedit
  onomedit completion zsh  > ~/.zfunc/_onomedit
  onomedit completion pwsh > "$HOME\Documents\PowerShell\onomedit.ps1"
  onomedit completion fish > ~/.config/fish/conf.d/onomedit.fish
  onomedit completion psc  > "$HOME\Documents\PowerShell\onomedit.psc.ps1""#
        }
        Some("config") => {
            r#"usage: onomedit config <操作> ...

查看配置、按 KEY 设置任意项、设置编辑器、重置默认。

positional arguments:
  <操作>
    set       按 KEY 设置配置项（config set KEY VALUE）
    set-editor
              设置编辑器命令
    reset     重置默认配置

示例:
  onomedit config
  onomedit config set path_type name
  onomedit config set exclude.hidden false
  onomedit config set-editor notepad
  onomedit config reset"#
        }
        Some("gui") => {
            r#"usage: onomedit gui [--debug]

启动 Rust 图形界面（需要包含 GUI 的构建）。

options:
  --debug  启用调试日志（onomedit gui 输出到 stderr 并追加写入 debug.log；onomedit-gui 仅写入 debug.log）

示例:
  onomedit gui
  onomedit gui --debug"#
        }
        Some("help") => {
            r#"usage: onomedit help [topic]

positional arguments:
  topic  子命令名（如 rename / restore）"#
        }
        Some("history") => {
            r#"usage: onomedit history [--all]
       onomedit history clear [--yes]

显示重命名记录；clear 清空重命名历史。

options:
  --all  查看全部历史
  clear  清空历史
  --yes  跳过清空确认

示例:
  onomedit history
  onomedit history --all
  onomedit history clear
  onomedit history clear --yes"#
        }
        Some("preset") => {
            r#"usage: onomedit preset [--favorites]
       onomedit preset <操作> ...

管理内置与自定义自动规则预设、收藏、导入导出与回退。

positional arguments:
  <操作>
    list      列出全部预设（--favorites 仅显示收藏）
    show      查看指定预设的 JSON 内容
    apply     应用预设到配置（默认追加，--replace 替换）
    save      保存当前配置的 auto_rules 为自定义预设
    favorite  收藏或取消收藏预设（--off 取消收藏）
    delete    删除自定义预设（--yes 跳过确认）
    import    从 JSON 文件导入预设（重名自动另存副本）
    export    导出预设到 JSON 文件（--preset 导出单个预设）
    rollback  回退到上一次保存前的预设备份（--yes 跳过确认）

示例:
  onomedit preset
  onomedit preset list --favorites
  onomedit preset show space_to_hyphen_lower
  onomedit rename "*.jpg" --preset taken_at_prefix --no-editor --dry-run
  onomedit rename "*.jpg" --preset taken_at_daily_seq --sort-by name --no-editor --dry-run
  onomedit preset apply space_to_hyphen_lower
  onomedit preset apply space_to_hyphen_lower --replace
  onomedit preset save "我的规则" --enabled-only --favorite
  onomedit preset favorite space_to_hyphen_lower
  onomedit preset export presets.json
  onomedit preset import presets.json
  onomedit preset rollback --yes"#
        }
        Some("rename") => {
            r#"usage: onomedit rename [--dry-run] [--no-editor] [--no-gitignore]
                       [--path-type {full,name,stem,ext}] [--absolute] [--multi-tab]
                       [--timeout TIMEOUT] [--sort-by KEY] [--reverse]
                       [-r | --recursive] [--depth N] [--exclude TYPE [TYPE ...]]
                       [--preset PRESET] [paths ...]

把文件名列表写入临时文件并拉起编辑器；用户修改保存后读回并批量重命名。
路径可含通配符。* 匹配单个路径段内的名称，独立的 ** 匹配零层或任意多层目录。
省略路径时从剪贴板或 stdin 管道读取。

在编辑器中可用以下模板添加日期。
  ${date(taken_at, "yyyyMMdd")}-${stem}  JPEG/TIFF 的 EXIF 拍摄日期，按相机当地时间显示
  ${date(mtime, "yyyyMMdd")}-${stem}     文件修改日期
  无法读取有效拍摄时间时，taken_at 回退到 mtime。

positional arguments:
  paths                 文件/目录路径（可含通配符）；缺省读剪贴板或 stdin 管道

options:
  --dry-run             仅预览（差异/距离），不执行
  --no-editor           跳过编辑器（直接应用规则）
  --no-gitignore        包含 Git 忽略的路径（仅本次运行）
  --path-type {full,name,stem,ext}
                        覆盖路径类型
  --absolute            本次使用绝对路径编辑（默认启用 full 路径类型）
  --multi-tab           多标签编辑器：直接轮询等保存
  --timeout TIMEOUT     编辑器等待超时（秒）
  --sort-by KEY         临时重命名顺序：default 原顺序、name 名称、path 路径、mtime 修改时间、ctime
                        创建时间、size 大小
  --reverse             临时反转重命名顺序：与 --sort-by 组合时按排序键降序，否则反转原顺序
  -r, --recursive       在通配符模式的最后一个路径段前插入 **（已有独立 ** 时沿用原模式）
  --depth N             覆盖配置并开启匹配后的目录展开。内建默认 0，保留目录本身
                        1 用直接子项替换目录，N 用第 1 到第 N 层的子项替换目录
  --exclude TYPE [TYPE ...]
                        临时排除路径类型（可多次/多值）：f/file 文件、d/dir 目录、l/link
                        符号链接、r/readonly 只读、h/hidden 隐藏、s/system 系统；在现有配置
                        exclude.* 基础上追加
  --preset PRESET       本次临时使用指定自动规则预设（名称或 ID），不写入配置
  --debug               启用调试日志（输出到 stderr，并追加写入配置目录 debug.log）

示例:
  onomedit rename a.txt b.txt
  onomedit rename *.jpg --dry-run
  onomedit rename --absolute --dry-run *.jpg
  onomedit rename "照片/*.jpg" -r --dry-run  递归匹配子目录
  onomedit rename --no-editor --path-type name  仅应用规则不拉起编辑器
  onomedit rename *.txt --exclude h d --dry-run  临时排除隐藏文件与目录
  dir /b *.jpg | onomedit rename  从管道读入路径（编辑模式下重命名）"#
        }
        Some("restore") => {
            r#"usage: onomedit restore [--all] [--partial] [--yes]

按日志反向恢复：默认恢复最近一次；--all 恢复全部历史；--partial 在编辑器中筛选日志行。
无参数和 --all 在执行前显示条数并请求 [y/N] 确认；--yes 跳过确认。

options:
  --all      恢复全部历史
  --partial  恢复部分（编辑器筛选日志行）
  --yes      跳过恢复确认

示例:
  onomedit restore
  onomedit restore --all
  onomedit restore --all --yes
  onomedit restore --partial"#
        }
        Some("version") => {
            r#"usage: onomedit version

显示版本号。

示例:
  onomedit version"#
        }
        Some(_) => return None,
    })
}

fn localized_error(error: &impl std::fmt::Display) {
    let text = translate_core_message(&error.to_string(), current());
    match current() {
        Language::ZhCn => error_line!("错误: {text}"),
        Language::EnUs => error_line!("Error: {text}"),
    }
}

fn localized_preset_error(error: &PresetError) {
    let message = format_preset_error(error, current());
    match current() {
        Language::ZhCn => error_line!("错误: {message}"),
        Language::EnUs => error_line!("Error: {message}"),
    }
}

fn format_preset_error(error: &PresetError, language: Language) -> String {
    match (language, error) {
        (Language::ZhCn, PresetError::Io(err)) => format!("预设 I/O 错误: {err}"),
        (Language::EnUs, PresetError::Io(err)) => format!("Preset I/O error: {err}"),
        (Language::ZhCn, PresetError::Json(err)) => format!("预设 JSON 错误: {err}"),
        (Language::EnUs, PresetError::Json(err)) => format!("Preset JSON error: {err}"),
        (Language::ZhCn, PresetError::NotFound(query)) => format!("未找到预设: {query}"),
        (Language::EnUs, PresetError::NotFound(query)) => format!("Preset not found: {query}"),
        (Language::ZhCn, PresetError::Ambiguous(query)) => {
            format!("预设名称或标识存在歧义: {query}")
        }
        (Language::EnUs, PresetError::Ambiguous(query)) => {
            format!("Ambiguous preset name or ID: {query}")
        }
        (Language::ZhCn, PresetError::DuplicateName(name)) => {
            format!("已存在同名预设: {name}")
        }
        (Language::EnUs, PresetError::DuplicateName(name)) => {
            format!("A preset with this name already exists: {name}")
        }
        (Language::ZhCn, PresetError::ReadOnlyBuiltin(id)) => {
            format!("内置预设为只读，不能修改或删除: {id}")
        }
        (Language::EnUs, PresetError::ReadOnlyBuiltin(id)) => {
            format!("Built-in presets are read-only and cannot be modified or deleted: {id}")
        }
        (Language::ZhCn, PresetError::Invalid(message)) => message.clone(),
        (Language::EnUs, PresetError::Invalid(message)) => localize_preset_invalid_en(message),
        (Language::ZhCn, PresetError::ExternalChange) => {
            "预设文件已被外部修改，请重新加载后再保存".into()
        }
        (Language::EnUs, PresetError::ExternalChange) => {
            "The preset file changed externally; reload and try again".into()
        }
        (Language::ZhCn, PresetError::NoPreviousBackup) => "没有可回退的上一次预设备份".into(),
        (Language::EnUs, PresetError::NoPreviousBackup) => {
            "No previous preset backup is available to roll back to".into()
        }
        (Language::ZhCn, PresetError::ImportTooLarge { actual, max }) => {
            format!("导入文件过大（{actual} 字节，上限 {max} 字节）")
        }
        (Language::EnUs, PresetError::ImportTooLarge { actual, max }) => {
            format!("Import file is too large ({actual} bytes; maximum is {max} bytes)")
        }
    }
}

fn localize_preset_invalid_en(message: &str) -> String {
    match message {
        "预设名称不能为空" => "Preset name cannot be empty".into(),
        "预设至少需要包含一条规则" => "A preset must contain at least one rule".into(),
        "导入文件不包含任何预设" => "The import file does not contain any presets".into(),
        "预设文件根节点必须是 JSON 对象" => "Preset file root must be a JSON object".into(),
        "presets 字段必须是 JSON 数组" => "The 'presets' field must be a JSON array".into(),
        "rules 字段必须是 JSON 数组" => "The 'rules' field must be a JSON array".into(),
        "导入的规则数组不能为空" => "The imported rule array cannot be empty".into(),
        "无法识别的预设导入格式，需要包含 presets 或 rules 的 JSON 对象或规则数组" => {
            "Unrecognized preset import format; expected a JSON object with 'presets' or 'rules', or a rule array".into()
        }
        value if value.starts_with("预设文件不是有效的 UTF-8 文本: ") => {
            format!(
                "Preset file is not valid UTF-8 text: {}",
                &value["预设文件不是有效的 UTF-8 文本: ".len()..]
            )
        }
        value if value.starts_with("导入文件不是有效的 UTF-8 文本: ") => {
            format!(
                "Import file is not valid UTF-8 text: {}",
                &value["导入文件不是有效的 UTF-8 文本: ".len()..]
            )
        }
        value if value.starts_with("第 ") && value.contains(" 条规则无效: ") => {
            let rest = &value["第 ".len()..];
            if let Some((index, reason)) = rest.split_once(" 条规则无效: ") {
                let localized_reason =
                    localize_config_validation_message_for_language(reason, Language::EnUs);
                format!(
                    "Rule {index} is invalid: {}",
                    translate_core_message(&localized_reason, Language::EnUs)
                )
            } else {
                translate_core_message(value, Language::EnUs)
            }
        }
        other => translate_core_message(other, Language::EnUs),
    }
}

fn localized_config_error(error: &config::ConfigError) {
    let message = match error {
        config::ConfigError::Io(error) => match current() {
            Language::ZhCn => format!("配置 I/O 错误: {error}"),
            Language::EnUs => format!("Configuration I/O error: {error}"),
        },
        config::ConfigError::Json(error) => match current() {
            Language::ZhCn => format!("配置 JSON 错误: {error}"),
            Language::EnUs => format!("Configuration JSON error: {error}"),
        },
        config::ConfigError::UnknownKey(key) => match current() {
            Language::ZhCn => format!("未知配置键 '{key}'"),
            Language::EnUs => format!("Unknown configuration key '{key}'"),
        },
        config::ConfigError::InvalidValue(message) => localize_config_validation_message(message),
    };
    localized_error(&message);
}

fn localize_config_validation_message(message: &str) -> String {
    localize_config_validation_message_for_language(message, current())
}

fn localize_config_validation_message_for_language(message: &str, language: Language) -> String {
    match language {
        Language::EnUs => match message {
            "需要布尔值（true/false/1/0）" => "expected a boolean (true/false/1/0)".into(),
            "subdirs_depth 必须是大于或等于 0 的整数" | "subdirs_depth must be an integer >= 0" => {
                "subdirs_depth must be an integer >= 0".into()
            }
            "editor_timeout 必须是大于 0 的有限数值"
            | "editor_timeout must be a finite number greater than 0" => {
                "editor_timeout must be a finite number greater than 0".into()
            }
            "editor_timeout is out of range" => message.into(),
            "sort_by must be one of default, name, path, mtime, ctime, size" => message.into(),
            value if value.starts_with("未知规则种类: ") => {
                format!("Unknown rule kind: {}", &value["未知规则种类: ".len()..])
            }
            value if value.contains(" 未知规则种类: ") => {
                let (key, kind) = value.split_once(" 未知规则种类: ").unwrap();
                format!(
                    "{key}: {}",
                    language
                        .text("未知规则种类: {kind}")
                        .replace("{kind}", kind)
                )
            }
            value if value.starts_with("未知插入位置: ") => format!(
                "Unknown insertion position: {}",
                &value["未知插入位置: ".len()..]
            ),
            value if value.contains(" 未知插入位置: ") => {
                let (key, position) = value.split_once(" 未知插入位置: ").unwrap();
                format!(
                    "{key}: {}",
                    language
                        .text("未知插入位置: {position}")
                        .replace("{position}", position)
                )
            }
            value if value.starts_with("未知配置键 '") => {
                let key = value
                    .trim_start_matches("未知配置键 '")
                    .trim_end_matches('\'');
                format!("Unknown configuration key '{key}'")
            }
            value if value.starts_with("unsupported language ") => value.to_owned(),
            _ => message.to_owned(),
        },
        Language::ZhCn => match message {
            "expected a boolean (true/false/1/0)" => "需要布尔值（true/false/1/0）".into(),
            "subdirs_depth must be an integer >= 0" => {
                "subdirs_depth 必须是大于或等于 0 的整数".into()
            }
            "editor_timeout must be a number" => "等待超时必须是数字".into(),
            "editor_timeout must be a finite number greater than 0" => {
                "editor_timeout 必须是大于 0 的有限数值".into()
            }
            "editor_timeout is out of range" => "editor_timeout 超出范围".into(),
            "Configuration changed externally; reopen Settings before saving" => {
                "配置文件已被外部修改，请重试".into()
            }
            "sort_by must be one of default, name, path, mtime, ctime, size" => {
                "sort_by 必须是以下值之一: default, name, path, mtime, ctime, size".into()
            }
            value
                if value.ends_with(
                    " contains an unsupported legacy value; update it with config set",
                ) =>
            {
                let key = value.trim_end_matches(
                    " contains an unsupported legacy value; update it with config set",
                );
                format!("{key} 包含不支持的旧配置值；请使用 config set 更新")
            }
            value if value.starts_with("unsupported language ") => value.to_owned(),
            _ => message.to_owned(),
        },
    }
}

fn localized_pipeline_error(error: &PipelineError, language: Language) -> String {
    match error {
        PipelineError::NoFiles => match language {
            Language::ZhCn => "没有可处理的文件（路径不存在或剪贴板为空）".into(),
            Language::EnUs => {
                "No files to process (paths do not exist or the clipboard is empty)".into()
            }
        },
        PipelineError::NoFilesAfterExclude => match language {
            Language::ZhCn => "应用排除规则后没有可处理的文件".into(),
            Language::EnUs => "No files remain after applying exclusion rules".into(),
        },
        PipelineError::NonUtf8Path => match language {
            Language::ZhCn => "路径包含不能无损表示的非 UTF-8 名称，未执行任何移动".into(),
            Language::EnUs => {
                "A path contains a non-UTF-8 name that cannot be represented losslessly; no files were moved".into()
            }
        },
        PipelineError::AbsoluteRequiresFull => match language {
            Language::ZhCn => "--absolute 仅适用于 full 路径类型".into(),
            Language::EnUs => "--absolute requires the full path type".into(),
        },
        PipelineError::EditFile(onomedit_core::edit_file::EditFileError::LineCount {
            actual,
            expected,
        }) => match language {
            Language::ZhCn => format!("临时文件行数 {actual} 与文件数 {expected} 不一致，已中止（防止错位改名）"),
            Language::EnUs => format!("The edit file has {actual} lines for {expected} files; operation cancelled to prevent mismatched renames"),
        },
        PipelineError::DuplicateTarget(error) => {
            let mut message = match language {
                Language::ZhCn => "检测到目标重名，已中止（未执行任何重命名）:\n".to_owned(),
                Language::EnUs => "Duplicate targets detected; operation cancelled before any rename:\n".to_owned(),
            };
            for (target, sources) in &error.conflicts {
                match language {
                    Language::ZhCn => message.push_str(&format!("  目标: {}\n", target.display())),
                    Language::EnUs => message.push_str(&format!("  Target: {}\n", target.display())),
                }
                for source in sources {
                    message.push_str(&format!("    <- {}\n", source.display()));
                }
            }
            message.pop();
            message
        }
        PipelineError::Absolute(message) => translate_core_message(message, language),
        PipelineError::Template(message) => translate_core_message(message, language),
        PipelineError::EditFile(onomedit_core::edit_file::EditFileError::Io(error))
        | PipelineError::Io(error) => translate_core_message(&error.to_string(), language),
    }
}

fn editor_error_text(error: &editor::EditorError) -> String {
    match (current(), error) {
        (Language::ZhCn, editor::EditorError::EmptyCommand) => {
            "编辑器命令为空，请先配置（config set-editor / config set editor）".into()
        }
        (Language::EnUs, editor::EditorError::EmptyCommand) => {
            "The editor command is empty; configure it first (config set-editor / config set editor)".into()
        }
        (Language::ZhCn, editor::EditorError::UnclosedQuote) => "编辑器命令中的引号未闭合".into(),
        (Language::EnUs, editor::EditorError::UnclosedQuote) => "The editor command contains an unclosed quote".into(),
        (Language::ZhCn, editor::EditorError::NotFound(command)) => {
            format!(
                "找不到可执行文件: {}，请检查 PATH 或配置编辑器完整路径",
                python_quote(command)
            )
        }
        (Language::EnUs, editor::EditorError::NotFound(command)) => {
            format!(
                "Executable not found: {}; check PATH or configure the full editor path",
                python_quote(command)
            )
        }
        (Language::ZhCn, editor::EditorError::Launch { command, source }) => {
            format!("无法启动编辑器 {command:?}: {source}")
        }
        (Language::EnUs, editor::EditorError::Launch { command, source }) => {
            format!("Could not launch editor {command:?}: {source}")
        }
        (Language::ZhCn, editor::EditorError::Signature(error)) => {
            format!("无法检查临时文件: {error}")
        }
        (Language::EnUs, editor::EditorError::Signature(error)) => {
            format!("Could not inspect the edit file: {error}")
        }
        (Language::ZhCn, editor::EditorError::Exit(status)) => {
            format!("编辑器异常退出: {status}")
        }
        (Language::EnUs, editor::EditorError::Exit(status)) => {
            format!("Editor exited unsuccessfully: {status}")
        }
        (Language::ZhCn, editor::EditorError::Timeout) => "等待编辑器超时，操作已中止".into(),
        (Language::EnUs, editor::EditorError::Timeout) => "Editor wait timed out; operation cancelled".into(),
    }
}

fn localized_editor_status(message: &str) -> &str {
    if current() == Language::ZhCn {
        return message;
    }
    match message {
        "编辑器已启动（多标签模式），等待文件保存…" => {
            "Editor started in multi-tab mode; waiting for the file to be saved…"
        }
        "检测到单实例/标签式编辑器，等待文件保存…" => {
            "Detected a single-instance/tabbed editor; waiting for the file to be saved…"
        }
        "等待编辑器超时，操作已中止" => "Editor wait timed out; operation cancelled",
        "等待保存超时，已中止" => "Save wait timed out; operation cancelled",
        "检测到启动器型编辑器，等待文件保存（超时后放弃）…" => {
            "Detected a launcher-style editor; waiting for the file to be saved (will give up on timeout)…"
        }
        _ => message,
    }
}

fn help_text_en(topic: Option<&str>) -> Option<&'static str> {
    Some(match topic {
        None => {
            r#"usage: onomedit <command> ...

Batch rename files with your external editor

commands:
  help        Show help (optionally for a command)
  config      View or change configuration
  rename      Batch rename in editor mode
  preset      Manage auto-rule presets and favorites
  restore     Restore renames
  history     View rename history
  gui         Start the graphical interface
  version     Show version information
  completion  Generate a shell completion script

options:
  --debug     Enable debug logging (writes to stderr and appends to debug.log in the config directory)

Examples:
  onomedit help
  onomedit help rename
  onomedit config set language en-US
  onomedit rename *.jpg --dry-run
  onomedit restore"#
        }
        Some("completion") => {
            r#"usage: onomedit completion {bash,zsh,pwsh,fish,psc}

Write a completion script to stdout and redirect it to your shell's completion directory.
Supported shells: bash, zsh, pwsh, fish, and psc.
Scripts support both onomedit and onomedit-cli. Use onomedit-cli to generate them with the CLI-only build.

Examples:
  onomedit completion bash > ~/.local/share/bash-completion/completions/onomedit
  onomedit completion zsh > ~/.zfunc/_onomedit
  onomedit completion pwsh > "$HOME\Documents\PowerShell\onomedit.ps1"
  onomedit completion fish > ~/.config/fish/conf.d/onomedit.fish
  onomedit completion psc > "$HOME\Documents\PowerShell\onomedit.psc.ps1""#
        }
        Some("config") => {
            r#"usage: onomedit config <action> ...

View configuration, set any key, configure the editor, or reset defaults.

actions:
  set         Set a value (config set KEY VALUE)
  set-editor  Set the editor command
  reset       Reset configuration defaults

Examples:
  onomedit config
  onomedit config set language en-US
  onomedit config set-editor notepad"#
        }
        Some("gui") => {
            r#"usage: onomedit gui [--debug]

Start the graphical interface.

options:
  --debug  Enable debug logging (onomedit gui writes to stderr and debug.log; onomedit-gui writes only to debug.log)

Examples:
  onomedit gui
  onomedit gui --debug"#
        }
        Some("help") => {
            "usage: onomedit help [topic]\n\ntopic  Command name (for example rename or restore)"
        }
        Some("history") => {
            "usage: onomedit history [--all]\n       onomedit history clear [--yes]\n\nShow rename records; clear removes rename history.\n\nOptions:\n  --all  Show all history\n  clear  Clear history\n  --yes  Skip clear confirmation\n\nExamples:\n  onomedit history\n  onomedit history --all\n  onomedit history clear\n  onomedit history clear --yes"
        }
        Some("preset") => {
            r#"usage: onomedit preset [--favorites]
       onomedit preset <action> ...

Manage built-in and user auto-rule presets, favorites, import/export, and rollback.

actions:
  list      List all presets (--favorites shows only favorites)
  show      Print a preset definition as JSON
  apply     Apply a preset to config.json (appends by default; --replace replaces)
  save      Save current auto_rules from config.json as a user preset
  favorite  Mark or unmark a preset as favorite (--off removes favorite)
  delete    Delete a user preset (--yes skips confirmation)
  import    Import presets from a JSON file (duplicates are saved as copies)
  export    Export presets to a JSON file (--preset exports one preset)
  rollback  Restore the previous preset backup (--yes skips confirmation)

Examples:
  onomedit preset
  onomedit preset list --favorites
  onomedit preset show space_to_hyphen_lower
  onomedit rename "*.jpg" --preset taken_at_prefix --no-editor --dry-run
  onomedit rename "*.jpg" --preset taken_at_daily_seq --sort-by name --no-editor --dry-run
  onomedit preset apply space_to_hyphen_lower
  onomedit preset apply space_to_hyphen_lower --replace
  onomedit preset save "My rules" --enabled-only --favorite
  onomedit preset favorite space_to_hyphen_lower
  onomedit preset export presets.json
  onomedit preset import presets.json
  onomedit preset rollback --yes"#
        }
        Some("rename") => {
            r#"usage: onomedit rename [--dry-run] [--no-editor] [--no-gitignore]
                       [--path-type {full,name,stem,ext}] [--absolute] [--multi-tab]
                       [--timeout TIMEOUT] [--sort-by KEY] [--reverse]
                       [-r | --recursive] [--depth N] [--exclude TYPE [TYPE ...]]
                       [--preset PRESET] [paths ...]

Write names to an edit file, open it in your editor, then apply the saved names.
In globs, * matches within one path segment and a standalone ** matches zero or more directory levels.
Input defaults to the clipboard or piped stdin.

Use these templates in the editor to add a date.
  ${date(taken_at, "yyyyMMdd")}-${stem}  JPEG/TIFF EXIF capture date in the camera's local time
  ${date(mtime, "yyyyMMdd")}-${stem}     File modification date
  If no valid capture time is available, taken_at falls back to mtime.

options:
  --dry-run      Preview without applying
  --no-editor    Apply rules without opening the editor
  --no-gitignore Include Git-ignored paths for this invocation
  --path-type    Override the path type
  --absolute     Edit absolute paths for this run (defaults to full)
  --multi-tab    Poll a multi-tab editor for saves
  --timeout      Editor wait timeout in seconds
  --sort-by      Temporary rename order: default, name, path, mtime, ctime, size
  --reverse      Reverse the rename order, or sort in descending order with --sort-by
  -r, --recursive  Insert ** before the final segment of globs without a standalone **
  --depth N      Override the configured depth and expand matched directories
                 The built-in default is 0, which keeps the directory itself.
                 Depth N replaces the directory with entries at levels 1 through N.
  --exclude      Temporarily exclude path types: f/file files, d/dir directories,
                  l/link symbolic links, r/readonly read-only, h/hidden, s/system;
                  exclusions are added to the configured exclude.* values.
  --preset PRESET  Temporarily apply an auto-rule preset (name or ID) for this run
  --debug        Enable debug logging (writes to stderr and appends to debug.log in the config directory)

Examples:
  onomedit rename a.txt b.txt
  onomedit rename *.jpg --dry-run
  onomedit rename --absolute --dry-run *.jpg
  onomedit rename "photos/*.jpg" -r --dry-run
  onomedit rename --no-editor --path-type name
  onomedit rename *.txt --exclude h d --dry-run
  find /some/dir -maxdepth 1 | onomedit rename"#
        }
        Some("restore") => {
            "usage: onomedit restore [--all] [--partial] [--yes]\n\nRestore the latest rename, all history, or entries selected in an editor.\nDefault and --all modes show the entry count and ask for [y/N] confirmation; --yes skips confirmation.\n\nExamples:\n  onomedit restore\n  onomedit restore --all\n  onomedit restore --all --yes\n  onomedit restore --partial"
        }
        Some("version") => "usage: onomedit version\n\nShow the version.",
        Some(_) => return None,
    })
}

fn command_config(action: Option<ConfigAction>, settings: Config) -> i32 {
    match action {
        None => {
            let config = settings;
            onomedit_core::debug_event!(
                "cli.config",
                "action=show config_path={}",
                config::config_path().display()
            );
            match serde_json::to_string_pretty(&config) {
                Ok(json) => {
                    match current() {
                        Language::ZhCn => {
                            output_line!("{json}\n\n配置文件: {}", config::config_path().display())
                        }
                        Language::EnUs => output_line!(
                            "{json}\n\nConfiguration file: {}",
                            config::config_path().display()
                        ),
                    }
                    0
                }
                Err(error) => {
                    onomedit_core::debug_warn!(
                        "cli.config",
                        "action=show status=error error={}",
                        error
                    );
                    localized_error(&error);
                    1
                }
            }
        }
        Some(ConfigAction::Set { key, value }) => {
            onomedit_core::debug_event!("cli.config", "action=set key={}", key);
            match config::update_at(&config::config_path(), &key, &value) {
                Ok((settings, description)) => {
                    onomedit_core::debug_event!("cli.config", "action=set key={} status=ok", key);
                    if key == "language" {
                        set_current(Language::from_code(&settings.language));
                    }
                    output_line!("{description}");
                    0
                }
                Err(error) => {
                    let error = compatible_config_set_error(&key, &value, &error);
                    onomedit_core::debug_warn!(
                        "cli.config",
                        "action=set key={} status=error error={}",
                        key,
                        error
                    );
                    match current() {
                        Language::ZhCn => error_line!("错误: {error}"),
                        Language::EnUs => error_line!("Error: {error}"),
                    }
                    1
                }
            }
        }
        Some(ConfigAction::SetEditor { command }) => {
            let formatted = format_editor_command(&command);
            onomedit_core::debug_event!(
                "cli.config",
                "action=set_editor parts={} formatted={:?}",
                command.len(),
                formatted
            );
            match config::update_at(&config::config_path(), "editor", &formatted) {
                Ok((settings, _)) => {
                    onomedit_core::debug_event!("cli.config", "action=set_editor status=ok");
                    match current() {
                        Language::ZhCn => output_line!("编辑器已设置为: {}", settings.editor),
                        Language::EnUs => output_line!("Editor set to: {}", settings.editor),
                    }
                    0
                }
                Err(error) => {
                    onomedit_core::debug_warn!(
                        "cli.config",
                        "action=set_editor status=error error={}",
                        error
                    );
                    localized_config_error(&error);
                    1
                }
            }
        }
        Some(ConfigAction::Reset) => {
            onomedit_core::debug_event!("cli.config", "action=reset");
            match config::save(&Config::default()) {
                Ok(()) => {
                    onomedit_core::debug_event!("cli.config", "action=reset status=ok");
                    match current() {
                        Language::ZhCn => output_line!("配置已重置为默认值"),
                        Language::EnUs => output_line!("Configuration reset to defaults"),
                    }
                    0
                }
                Err(error) => {
                    onomedit_core::debug_warn!(
                        "cli.config",
                        "action=reset status=error error={}",
                        error
                    );
                    localized_config_error(&error);
                    1
                }
            }
        }
    }
}

fn compatible_config_set_error(key: &str, raw: &str, error: &config::ConfigError) -> String {
    compatible_config_set_error_for_language(key, raw, error, current())
}

fn compatible_config_set_error_for_language(
    key: &str,
    raw: &str,
    error: &config::ConfigError,
    language: Language,
) -> String {
    let value = raw.trim();
    let english = language == Language::EnUs;
    if matches!(error, config::ConfigError::UnknownKey(_)) {
        return if english {
            format!("Unknown configuration key '{key}'")
        } else {
            format!("未知配置键 '{key}'")
        };
    }
    if key == "subdirs_depth" && value.parse::<i64>().is_err() {
        return if english {
            format!(
                "Configuration value {key} must be an integer: {}",
                python_quote(raw)
            )
        } else {
            format!("配置项 {key} 需要整数值: {}", python_quote(raw))
        };
    }
    if key == "editor_timeout" && value.parse::<f64>().is_err() {
        return if english {
            format!(
                "Configuration value {key} must be a number: {}",
                python_quote(raw)
            )
        } else {
            format!("配置项 {key} 需要数值: {}", python_quote(raw))
        };
    }
    if matches!(key, "auto_rules" | "shell_props")
        && serde_json::from_str::<serde_json::Value>(raw).is_err()
    {
        return if english {
            format!(
                "Configuration value {key} must be valid JSON: {}",
                python_quote(raw)
            )
        } else {
            format!("配置项 {key} 需要有效 JSON: {}", python_quote(raw))
        };
    }
    if key == "auto_rules"
        && let Some(message) = localized_rule_validation_error(raw, english)
    {
        return message;
    }
    if key == "language"
        && matches!(error, config::ConfigError::InvalidValue(message) if message.starts_with("unsupported language "))
    {
        return if english {
            format!(
                "unsupported language {}; choose from: zh-CN, en-US",
                python_quote(value)
            )
        } else {
            format!("不支持的语言 {}；可选: zh-CN, en-US", python_quote(value))
        };
    }
    if matches!(error, config::ConfigError::InvalidValue(message) if message == "需要布尔值（true/false/1/0）")
    {
        return if english {
            format!(
                "expected a boolean (true/false/1/0): {}",
                python_quote(value)
            )
        } else {
            format!("需要布尔值（true/false/1/0）: {}", python_quote(value))
        };
    }
    if key == "path_type" && !PathType::ALL.contains(&value) {
        return if english {
            format!(
                "path_type {} is not supported; choose from: full, name, stem, ext",
                python_quote(value)
            )
        } else {
            format!(
                "path_type {} 不受支持；可选值: full, name, stem, ext",
                python_quote(value)
            )
        };
    }
    if key == "sort_by" && !collection::SORT_BY_CHOICES.contains(&value) {
        return if english {
            format!(
                "sort_by {} is not supported; choose from: default, name, path, mtime, ctime, size",
                python_quote(value)
            )
        } else {
            format!(
                "sort_by {} 不受支持；可选值: default, name, path, mtime, ctime, size",
                python_quote(value)
            )
        };
    }
    if key == "subdirs_depth" && value.parse::<i64>().is_ok_and(|depth| depth < 0) {
        return if english {
            "subdirs_depth must be an integer >= 0".into()
        } else {
            "subdirs_depth 必须是大于或等于 0 的整数".into()
        };
    }
    if key == "editor_timeout"
        && value
            .parse::<f64>()
            .is_ok_and(|seconds| !seconds.is_finite() || seconds <= 0.0)
    {
        return if english {
            "editor_timeout must be a finite number greater than 0".into()
        } else {
            "editor_timeout 必须是大于 0 的有限数值".into()
        };
    }
    match error {
        config::ConfigError::Io(io_error) => {
            if english {
                format!("Configuration I/O error: {io_error}")
            } else {
                format!("配置 I/O 错误: {io_error}")
            }
        }
        config::ConfigError::Json(json_error) => {
            if english {
                format!("Configuration JSON error: {json_error}")
            } else {
                format!("配置 JSON 错误: {json_error}")
            }
        }
        config::ConfigError::UnknownKey(_) => {
            if english {
                format!("Unknown configuration key '{key}'")
            } else {
                format!("未知配置键 '{key}'")
            }
        }
        config::ConfigError::InvalidValue(message) => {
            if let Some(legacy_key) = message.strip_prefix("unsupported legacy value for key ") {
                let legacy_key = legacy_key.trim_matches('\'');
                return if english {
                    format!(
                        "{legacy_key} contains an unsupported legacy value; update it with config set"
                    )
                } else {
                    format!("{legacy_key} 包含不支持的旧配置值；请使用 config set 更新")
                };
            }
            localize_config_validation_message_for_language(message, language)
        }
    }
}

fn format_editor_command(parts: &[String]) -> String {
    parts
        .iter()
        .map(|part| quote_editor_arg(part, cfg!(windows)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn quote_editor_arg(arg: &str, windows: bool) -> String {
    let needs_quoting = arg.is_empty()
        || arg
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '"' | '\'') || (!windows && ch == '\\'));
    if !needs_quoting {
        return arg.to_owned();
    }
    if !windows {
        let mut out = String::with_capacity(arg.len() + 2);
        out.push('"');
        for ch in arg.chars() {
            if matches!(ch, '\\' | '"') {
                out.push('\\');
            }
            out.push(ch);
        }
        out.push('"');
        return out;
    }
    if !arg.contains('"') {
        return format!("\"{arg}\"");
    }
    if !arg.contains('\'') {
        return format!("'{arg}'");
    }
    let mut out = String::with_capacity(arg.len() + 4);
    let mut in_double = false;
    for ch in arg.chars() {
        if ch == '"' {
            if in_double {
                out.push('"');
                in_double = false;
            }
            out.push_str("'\"'");
        } else {
            if !in_double {
                out.push('"');
                in_double = true;
            }
            out.push(ch);
        }
    }
    if in_double {
        out.push('"');
    }
    out
}

fn localized_rule_validation_error(raw: &str, english: bool) -> Option<String> {
    let value = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    let rules = value.as_array()?;
    for rule in rules {
        let fields = rule.as_object()?;
        let scope = fields
            .get("scope")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("name");
        let reason = if !PathType::ALL.contains(&scope) {
            Some(if english {
                format!("Unknown rule scope: {scope}")
            } else {
                format!("未知作用字段: {scope}")
            })
        } else {
            let kind = fields
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("replace");
            if ![
                "replace",
                "replace_icase",
                "regex",
                "convert",
                "insert",
                "env",
            ]
            .contains(&kind)
            {
                Some(if english {
                    format!("Unknown rule kind: {kind}")
                } else {
                    format!("未知规则种类: {kind}")
                })
            } else {
                let insert_at = fields
                    .get("insert_at")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("start");
                (!matches!(insert_at, "start" | "end")).then(|| {
                    if english {
                        format!("Unknown insertion position: {insert_at}")
                    } else {
                        format!("未知插入位置: {insert_at}")
                    }
                })
            }
        };
        if let Some(reason) = reason {
            return Some(if english {
                format!("auto_rules contains an invalid rule: {reason}; original JSON: {raw}")
            } else {
                format!("auto_rules 包含无效规则: {reason}; 原始 JSON: {raw}")
            });
        }
    }
    None
}

fn command_rename(args: RenameArgs, mut settings: Config) -> i32 {
    if args.no_gitignore {
        settings.respect_gitignore = false;
    }
    if let Some(path_type) = args.path_type {
        settings.path_type = path_type.parse::<PathType>().expect("validated path type");
        settings.legacy_values.remove("path_type");
        if args.absolute && settings.path_type != PathType::Full {
            onomedit_core::debug_warn!(
                "cli.rename",
                "rejected --absolute with path_type={}",
                settings.path_type
            );
            localized_error(&match current() {
                Language::ZhCn => "--absolute 仅适用于 full 路径类型",
                Language::EnUs => "--absolute requires the full path type",
            });
            return 2;
        }
    } else if args.absolute {
        settings.path_type = PathType::Full;
        settings.legacy_values.remove("path_type");
    }
    if args.multi_tab {
        settings.multi_tab = true;
    }
    if let Some(timeout) = args.timeout {
        settings.editor_timeout = timeout;
        settings.legacy_values.remove("editor_timeout");
    }
    if args.no_editor {
        settings.open_editor = false;
    }
    if let Some(sort_by) = args.sort_by {
        settings.sort_by = sort_by;
        settings.legacy_values.remove("sort_by");
    }
    if args.reverse {
        settings.sort_reverse = true;
    }
    if let Some(depth) = args.depth {
        settings.subdirs_depth = depth;
        settings.expand_subdirs = true;
        settings.legacy_values.remove("subdirs_depth");
    }
    if !args.exclude.is_empty() {
        settings.exclude = config::merge_exclude_tags(&settings.exclude, &args.exclude);
    }
    if let Some(preset_query) = args.preset {
        if !settings.apply_rules {
            onomedit_core::debug_warn!("cli.rename", "rejected --preset because apply_rules=false");
            localized_error(&match current() {
                Language::ZhCn => "当前已关闭 apply_rules，无法应用预设；请先开启 apply_rules",
                Language::EnUs => {
                    "apply_rules is disabled; enable apply_rules before using --preset"
                }
            });
            return 2;
        }
        let store = match presets::try_load() {
            Ok(store) => store,
            Err(error) => {
                onomedit_core::debug_warn!("cli.rename", "preset load error={}", error);
                localized_preset_error(&error);
                return 1;
            }
        };
        let entry = match store.resolve(&preset_query, current().code()) {
            Ok(entry) => entry,
            Err(error) => {
                onomedit_core::debug_warn!(
                    "cli.rename",
                    "preset resolve query={:?} error={}",
                    preset_query,
                    error
                );
                localized_preset_error(&error);
                return 1;
            }
        };
        onomedit_core::debug_event!(
            "cli.rename",
            "preset_override id={} rules={}",
            entry.preset.id,
            entry.preset.rules.len()
        );
        settings.auto_rules = entry.preset.rules;
        settings.enable_auto_rules = true;
        settings.legacy_values.remove("auto_rules");
    }

    if let Err(error) = config::validate(&settings) {
        onomedit_core::debug_warn!("cli.rename", "validate status=error error={}", error);
        localized_config_error(&error);
        return 2;
    }

    onomedit_core::debug_event!(
        "cli.rename",
        "start dry_run={} open_editor={} path_type={} absolute={} multi_tab={} recursive={} sort_by={} reverse={} depth={} expand_subdirs={} respect_gitignore={}",
        args.dry_run,
        settings.open_editor,
        settings.path_type,
        args.absolute,
        settings.multi_tab,
        args.recursive,
        settings.sort_by,
        settings.sort_reverse,
        settings.subdirs_depth,
        settings.expand_subdirs,
        settings.respect_gitignore
    );

    let from_pipe = args.paths.is_empty() && !io::stdin().is_terminal();
    let (paths, source) = if from_pipe {
        let paths = match collection::read_stream_paths(io::stdin().lock()) {
            Ok(paths) => paths,
            Err(error) => {
                onomedit_core::debug_warn!(
                    "cli.rename",
                    "input_source=pipe status=error error={}",
                    error
                );
                match current() {
                    Language::ZhCn => error_line!("错误: 无法读取管道: {error}"),
                    Language::EnUs => error_line!("Error: could not read stdin: {error}"),
                }
                return 1;
            }
        };
        onomedit_core::debug_event!("cli.rename", "input_source=pipe paths={}", paths.len());
        if paths.is_empty() {
            onomedit_core::debug_warn!("cli.rename", "input_source=pipe status=empty");
            error_line!(
                "{}",
                match current() {
                    Language::ZhCn => "错误: 管道未提供任何路径",
                    Language::EnUs => "Error: stdin did not provide any paths",
                }
            );
            return 1;
        }
        (paths, collection::PathSource::Patterns)
    } else if args.paths.is_empty() {
        let (paths, source) = clipboard::get_path_input();
        onomedit_core::debug_event!("cli.rename", "input_source=clipboard paths={}", paths.len());
        (paths, source)
    } else {
        onomedit_core::debug_event!("cli.rename", "input_source=args paths={}", args.paths.len());
        (args.paths, collection::PathSource::Patterns)
    };
    let pipeline = RenamePipeline::new(settings.clone())
        .with_clipboard_loader(clipboard::get_text)
        .with_recursive(args.recursive)
        .with_absolute(args.absolute);
    let outcome = (|| {
        let session = pipeline
            .prepare_with_source(&paths, source)
            .map_err(|error| localized_pipeline_error(&error, current()))?;
        if settings.open_editor {
            if settings.editor.trim().is_empty() {
                return Err(match current() {
                    Language::ZhCn => "未配置编辑器，请先运行: onomedit config set-editor <命令>\n（或使用 --no-editor 跳过编辑器）".to_owned(),
                    Language::EnUs => "No editor is configured. Run: onomedit config set-editor <command>\n(or use --no-editor to skip the editor)".to_owned(),
                });
            }
            onomedit_core::debug_event!(
                "cli.rename",
                "editor_invoke command={:?} edit_path={} multi_tab={} timeout_s={}",
                settings.editor,
                session.edit_path().display(),
                settings.multi_tab,
                settings.editor_timeout
            );
            match current() {
                Language::ZhCn => output_line!(
                    "已写入临时文件: {}\n请在编辑器中修改后保存并退出…",
                    session.edit_path().display()
                ),
                Language::EnUs => output_line!(
                    "Edit file created: {}\nEdit it, save, and close the editor…",
                    session.edit_path().display()
                ),
            }
            let signature = session.signature().map_err(|error| error.to_string())?;
            editor::launch_and_wait(
                &settings.editor,
                session.edit_path(),
                signature,
                settings.multi_tab,
                config::editor_timeout(settings.editor_timeout)
                    .map_err(|error| localize_config_validation_message(&error.to_string()))?,
                |message| output_line!("{}", localized_editor_status(message)),
            )
            .map_err(|error| editor_error_text(&error))?;
            onomedit_core::debug_event!("cli.rename", "editor_done status=ok");
        }
        pipeline
            .complete(
                session,
                args.dry_run,
                Some(RenameLogger::new(config::log_dir())),
            )
            .map_err(|error| localized_pipeline_error(&error, current()))
    })();
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            onomedit_core::debug_warn!(
                "cli.rename",
                "status=error from_pipe={} error={}",
                from_pipe,
                error
            );
            localized_error(&error);
            if from_pipe {
                error_line!("{}", pipe_hint());
            }
            return 1;
        }
    };
    if let Some(plan) = outcome.pending_template {
        for row in &plan.rows {
            output_line!(
                "{}  [{}]  requested: {}  actual: {}  ({})",
                row.original,
                row.edited,
                row.requested_target.display(),
                row.actual_target.display(),
                row.status
            );
        }
        output_line!(
            "{}",
            match current() {
                Language::ZhCn => "模板计划已冻结，尚未修改文件。",
                Language::EnUs => "Frozen template plan; no files have been changed.",
            }
        );
        let result = confirm_and_execute_template(
            &pipeline,
            &plan,
            args.dry_run,
            !from_pipe && io::stdin().is_terminal(),
            io::stdin().lock(),
            Some(RenameLogger::new(config::log_dir())),
        );
        return match result {
            Ok(Some(result)) => print_result(&result, false),
            Ok(None) => 0,
            Err(error) => {
                localized_error(&localized_pipeline_error(&error, current()));
                1
            }
        };
    }
    print_outcome(outcome)
}

fn template_confirmation_answer(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn read_template_confirmation(mut input: impl std::io::BufRead, terminal: bool) -> bool {
    if !terminal {
        return false;
    }
    let mut answer = String::new();
    matches!(input.read_line(&mut answer), Ok(count) if count > 0)
        && template_confirmation_answer(&answer)
}

fn confirm_and_execute_template(
    pipeline: &RenamePipeline,
    plan: &onomedit_core::pipeline::TemplatePlan,
    dry_run: bool,
    terminal: bool,
    input: impl std::io::BufRead,
    logger: Option<RenameLogger>,
) -> Result<Option<RenameResult>, PipelineError> {
    if dry_run {
        onomedit_core::debug_event!("cli.template", "decision=dry_run rows={}", plan.rows.len());
        return Ok(None);
    }
    if !pipeline.config.open_editor && !terminal {
        onomedit_core::debug_warn!(
            "cli.template",
            "decision=rejected reason=noninteractive_no_editor rows={}",
            plan.rows.len()
        );
        return Err(PipelineError::Template(match current() {
            Language::ZhCn => "非交互模板执行不可用，请使用 --dry-run".into(),
            Language::EnUs => {
                "Noninteractive template execution is unavailable; use --dry-run".into()
            }
        }));
    }
    if !terminal {
        onomedit_core::debug_warn!(
            "cli.template",
            "decision=rejected reason=noninteractive rows={}",
            plan.rows.len()
        );
        return Err(PipelineError::Template(match current() {
            Language::ZhCn => "模板计划需要终端确认；请在交互终端运行或使用 --dry-run".into(),
            Language::EnUs => "Template plans require terminal confirmation; use an interactive terminal or --dry-run".into(),
        }));
    }
    output_line!(
        "{}",
        match current() {
            Language::ZhCn => "执行此计划？[y/N]",
            Language::EnUs => "Execute this plan? [y/N]",
        }
    );
    if !read_template_confirmation(input, terminal) {
        onomedit_core::debug_event!(
            "cli.template",
            "decision=cancelled rows={}",
            plan.rows.len()
        );
        return Ok(None);
    }
    onomedit_core::debug_event!(
        "cli.template",
        "decision=confirmed rows={}",
        plan.rows.len()
    );
    let indexes: Vec<_> = (0..plan.pairs.len()).collect();
    pipeline
        .execute_template_plan(plan, &indexes, logger)
        .map(Some)
}

fn print_outcome(outcome: PipelineOutcome) -> i32 {
    if outcome.dry_run {
        if let Some(preview) = outcome.preview {
            for row in preview {
                let mut extra = String::new();
                if !row.diff.is_empty() {
                    extra.push_str(&match current() {
                        Language::ZhCn => format!("  差异: {}", row.diff),
                        Language::EnUs => format!("  Difference: {}", row.diff),
                    });
                }
                if row.distance != 0 {
                    extra.push_str(&match current() {
                        Language::ZhCn => format!("  距离: {}", row.distance),
                        Language::EnUs => format!("  Distance: {}", row.distance),
                    });
                }
                output_line!("{}  →  {}{extra}", row.old.display(), row.new.display());
            }
        } else {
            for pair in &outcome.pairs {
                output_line!(
                    "{}  →  {}",
                    pair.old.display(),
                    pair.requested_new.display()
                );
            }
        }
        match current() {
            Language::ZhCn => {
                output_line!("（dry-run 预览，共 {} 项，未执行）", outcome.pairs.len())
            }
            Language::EnUs => output_line!(
                "(dry-run preview: {} items; not applied)",
                outcome.pairs.len()
            ),
        }
        onomedit_core::debug_event!(
            "cli.result",
            "operation=rename dry_run=true pairs={}",
            outcome.pairs.len()
        );
        return 0;
    }
    print_result(&outcome.result, false)
}

fn print_result(result: &RenameResult, restoring: bool) -> i32 {
    onomedit_core::debug_event!(
        "cli.result",
        "operation={} success={} failed={} skipped={} log_errors={} state_errors={} warnings={}",
        if restoring { "restore" } else { "rename" },
        result.success.len(),
        result.failed.len(),
        result.skipped.len(),
        result.log_errors.len(),
        result.state_errors.len(),
        result.identity_warnings.len()
    );
    let state_failure = restoring && !result.state_errors.is_empty();
    let label = match (current(), restoring, state_failure) {
        (Language::ZhCn, true, true) => "恢复部分完成（撤销状态更新失败）",
        (Language::EnUs, true, true) => "Restore partially completed (undo state update failed)",
        (Language::ZhCn, false, _) => "重命名完成",
        (Language::ZhCn, true, false) => "恢复完成",
        (Language::EnUs, false, _) => "Rename complete",
        (Language::EnUs, true, false) => "Restore complete",
    };
    match current() {
        Language::ZhCn => output_line!(
            "{label}: 成功 {} / 失败 {} / 无变化 {} / 总计 {}",
            result.success.len(),
            result.failed.len(),
            result.skipped.len(),
            result.total()
        ),
        Language::EnUs => output_line!(
            "{label}: {} succeeded / {} failed / {} unchanged / {} total",
            result.success.len(),
            result.failed.len(),
            result.skipped.len(),
            result.total()
        ),
    }
    if state_failure {
        for (old, new) in &result.success {
            match current() {
                Language::ZhCn => {
                    output_line!("文件已移动: {} -> {}", old.display(), new.display())
                }
                Language::EnUs => {
                    output_line!("File moved: {} -> {}", old.display(), new.display())
                }
            }
        }
        match current() {
            Language::ZhCn => error_line!(
                "再次恢复前请核对文件当前位置和撤销状态；日志中可能仍保留已完成记录。核对后由用户发起重试。"
            ),
            Language::EnUs => error_line!(
                "Before retrying, check current file locations and undo state; the log may still contain completed entries. Retry manually after checking."
            ),
        }
    }
    for (old, new, error) in &result.failed {
        let error = translate_core_message(error, current());
        match current() {
            Language::ZhCn => error_line!("失败: {} -> {}: {error}", old.display(), new.display()),
            Language::EnUs => {
                error_line!("Failed: {} -> {}: {error}", old.display(), new.display())
            }
        }
    }
    for error in &result.log_errors {
        let error = translate_core_message(error, current());
        match current() {
            Language::ZhCn => error_line!("日志写入失败: {error}"),
            Language::EnUs => error_line!("Log write failed: {error}"),
        }
    }
    for error in &result.state_errors {
        let error = translate_core_message(error, current());
        match current() {
            Language::ZhCn => error_line!("撤销状态持久化失败: {error}"),
            Language::EnUs => error_line!("Failed to persist undo state: {error}"),
        }
    }
    for warning in &result.identity_warnings {
        let warning = translate_core_message(warning, current());
        match current() {
            Language::ZhCn => error_line!("提示: {warning}"),
            Language::EnUs => error_line!("Warning: {warning}"),
        }
    }
    i32::from(
        !result.failed.is_empty()
            || !result.log_errors.is_empty()
            || !result.state_errors.is_empty(),
    )
}

fn command_preset(favorites: bool, action: Option<PresetAction>) -> i32 {
    if favorites && !matches!(action, None | Some(PresetAction::List { .. })) {
        localized_error(&match current() {
            Language::ZhCn => "--favorites 仅适用于 preset list",
            Language::EnUs => "--favorites can only be used with preset list",
        });
        return 2;
    }
    match action {
        None => command_preset_list(favorites),
        Some(PresetAction::List {
            favorites: list_favorites,
        }) => command_preset_list(favorites || list_favorites),
        Some(PresetAction::Show { preset }) => command_preset_show(&preset),
        Some(PresetAction::Apply { preset, replace }) => command_preset_apply(&preset, replace),
        Some(PresetAction::Save {
            name,
            description,
            favorite,
            enabled_only,
            overwrite,
        }) => command_preset_save(&name, &description, favorite, enabled_only, overwrite),
        Some(PresetAction::Favorite { preset, off }) => command_preset_favorite(&preset, off),
        Some(PresetAction::Delete { preset, yes }) => command_preset_delete(&preset, yes),
        Some(PresetAction::Import { file }) => command_preset_import(&file),
        Some(PresetAction::Export { file, preset }) => {
            command_preset_export(&file, preset.as_deref())
        }
        Some(PresetAction::Rollback { yes }) => command_preset_rollback(yes),
    }
}

fn command_preset_list(favorites_only: bool) -> i32 {
    onomedit_core::debug_event!("cli.preset", "action=list favorites={}", favorites_only);
    let store = match presets::try_load() {
        Ok(store) => store,
        Err(error) => {
            onomedit_core::debug_warn!("cli.preset", "action=list status=error error={}", error);
            localized_preset_error(&error);
            return 1;
        }
    };
    let mut entries = store.all_entries(current().code());
    if favorites_only {
        entries.retain(|entry| entry.preset.favorite);
    }
    if entries.is_empty() {
        output_line!(
            "{}",
            match (current(), favorites_only) {
                (Language::ZhCn, true) => "暂无收藏预设",
                (Language::EnUs, true) => "No favorite presets",
                (Language::ZhCn, false) => "暂无预设",
                (Language::EnUs, false) => "No presets",
            }
        );
        return 0;
    }
    for entry in entries {
        let star = if entry.preset.favorite { "★" } else { " " };
        let source_label = match (current(), entry.source) {
            (Language::ZhCn, PresetSource::Builtin) => "内置",
            (Language::ZhCn, PresetSource::User) => "自定义",
            (Language::EnUs, PresetSource::Builtin) => "builtin",
            (Language::EnUs, PresetSource::User) => "user",
        };
        let rule_count = entry.preset.rules.len();
        let rules_label = match current() {
            Language::ZhCn => format!("{rule_count} 条规则"),
            Language::EnUs => {
                if rule_count == 1 {
                    "1 rule".to_owned()
                } else {
                    format!("{rule_count} rules")
                }
            }
        };
        let desc = if entry.preset.description.is_empty() {
            String::new()
        } else {
            format!(" - {}", entry.preset.description)
        };
        output_line!(
            "[{star}] {}  {}  ({source_label}, {rules_label}){desc}",
            entry.preset.id,
            entry.preset.name
        );
    }
    0
}

fn command_preset_show(query: &str) -> i32 {
    onomedit_core::debug_event!("cli.preset", "action=show query={:?}", query);
    let store = match presets::try_load() {
        Ok(store) => store,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    let entry = match store.resolve(query, current().code()) {
        Ok(entry) => entry,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    match serde_json::to_string_pretty(&entry.preset) {
        Ok(json) => {
            output_line!("{json}");
            0
        }
        Err(error) => {
            localized_preset_error(&PresetError::Json(error));
            1
        }
    }
}

fn format_preset_apply_commit_error(
    error: &config::ConfigError,
    language: Language,
) -> Option<&'static str> {
    match error {
        config::ConfigError::InvalidValue(message)
            if message == "Configuration changed externally; reopen Settings before saving" =>
        {
            Some(match language {
                Language::ZhCn => "配置文件已被外部修改，请重试",
                Language::EnUs => "Configuration changed externally; retry the command",
            })
        }
        _ => None,
    }
}

fn command_preset_apply(query: &str, replace: bool) -> i32 {
    onomedit_core::debug_event!(
        "cli.preset",
        "action=apply query={:?} replace={}",
        query,
        replace
    );
    let store = match presets::try_load() {
        Ok(store) => store,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    let entry = match store.resolve(query, current().code()) {
        Ok(entry) => entry,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    let mut cfg = match config::try_load() {
        Ok(cfg) => cfg,
        Err(error) => {
            localized_config_error(&error);
            return 1;
        }
    };
    cfg.auto_rules = presets::apply_preset_rules(&cfg.auto_rules, &entry.preset.rules, replace);
    let total = cfg.auto_rules.len();
    if let Err(error) = config::validate_user_update(&mut cfg, &["auto_rules"]) {
        localized_config_error(&error);
        return 1;
    }
    if let Err(error) = config::commit_candidate_at(cfg, &config::config_path()) {
        if let Some(message) = format_preset_apply_commit_error(&error, current()) {
            localized_error(&message);
        } else {
            localized_config_error(&error);
        }
        return 1;
    }
    match current() {
        Language::ZhCn => {
            let mode = if replace { "替换" } else { "追加" };
            output_line!(
                "已应用预设「{}」（{mode}），当前共 {total} 条自动规则",
                entry.preset.name
            );
        }
        Language::EnUs => {
            let mode = if replace { "replaced" } else { "appended" };
            output_line!(
                "Applied preset '{}' ({mode}); total auto rules: {total}",
                entry.preset.name
            );
        }
    }
    0
}

fn command_preset_save(
    name: &str,
    description: &str,
    favorite: bool,
    enabled_only: bool,
    overwrite: bool,
) -> i32 {
    onomedit_core::debug_event!(
        "cli.preset",
        "action=save name={:?} favorite={} enabled_only={} overwrite={}",
        name,
        favorite,
        enabled_only,
        overwrite
    );
    let cfg = match config::try_load() {
        Ok(cfg) => cfg,
        Err(error) => {
            localized_config_error(&error);
            return 1;
        }
    };
    let selected_rules: Vec<_> = if enabled_only {
        cfg.auto_rules
            .into_iter()
            .filter(|rule| rule.enabled)
            .collect()
    } else {
        cfg.auto_rules
    };
    if selected_rules.is_empty() {
        match current() {
            Language::ZhCn => error_line!(
                "错误: 当前配置没有可保存的{}自动规则",
                if enabled_only { "已启用" } else { "" }
            ),
            Language::EnUs => error_line!(
                "Error: no{} auto rules in current configuration to save",
                if enabled_only { " enabled" } else { "" }
            ),
        }
        return 1;
    }
    let mut store = match presets::try_load() {
        Ok(store) => store,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    let policy = if overwrite {
        DuplicatePolicy::Overwrite
    } else {
        DuplicatePolicy::SaveCopy
    };
    let outcome = match store.save_user_preset(name, description, selected_rules, favorite, policy)
    {
        Ok(outcome) => outcome,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    if let Err(error) = presets::commit(store, outcome.overwritten) {
        localized_preset_error(&error);
        return 1;
    }
    let count = outcome.preset.rules.len();
    match (current(), outcome.overwritten, outcome.renamed_from) {
        (Language::ZhCn, true, _) => output_line!(
            "已覆盖预设「{}」（{}，{count} 条规则）",
            outcome.preset.name,
            outcome.preset.id
        ),
        (Language::EnUs, true, _) => output_line!(
            "Overwrote preset '{}' ({}, {count} rule{})",
            outcome.preset.name,
            outcome.preset.id,
            if count == 1 { "" } else { "s" }
        ),
        (Language::ZhCn, false, Some(original)) => output_line!(
            "已另存副本「{}」（原名「{original}」，{}，{count} 条规则）",
            outcome.preset.name,
            outcome.preset.id
        ),
        (Language::EnUs, false, Some(original)) => output_line!(
            "Saved copy '{}' (from '{original}', {}, {count} rule{})",
            outcome.preset.name,
            outcome.preset.id,
            if count == 1 { "" } else { "s" }
        ),
        (Language::ZhCn, false, None) => output_line!(
            "已保存预设「{}」（{}，{count} 条规则）",
            outcome.preset.name,
            outcome.preset.id
        ),
        (Language::EnUs, false, None) => output_line!(
            "Saved preset '{}' ({}, {count} rule{})",
            outcome.preset.name,
            outcome.preset.id,
            if count == 1 { "" } else { "s" }
        ),
    }
    0
}

fn command_preset_favorite(query: &str, off: bool) -> i32 {
    onomedit_core::debug_event!(
        "cli.preset",
        "action=favorite query={:?} off={}",
        query,
        off
    );
    let mut store = match presets::try_load() {
        Ok(store) => store,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    let entry = match store.set_favorite(query, !off, current().code()) {
        Ok(entry) => entry,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    if let Err(error) = presets::commit(store, false) {
        localized_preset_error(&error);
        return 1;
    }
    match (current(), off) {
        (Language::ZhCn, false) => {
            output_line!("已收藏预设「{}」（{}）", entry.preset.name, entry.preset.id)
        }
        (Language::EnUs, false) => output_line!(
            "Favorited preset '{}' ({})",
            entry.preset.name,
            entry.preset.id
        ),
        (Language::ZhCn, true) => output_line!(
            "已取消收藏预设「{}」（{}）",
            entry.preset.name,
            entry.preset.id
        ),
        (Language::EnUs, true) => output_line!(
            "Removed favorite from preset '{}' ({})",
            entry.preset.name,
            entry.preset.id
        ),
    }
    0
}

fn command_preset_delete(query: &str, yes: bool) -> i32 {
    onomedit_core::debug_event!("cli.preset", "action=delete query={:?} yes={}", query, yes);
    let mut store = match presets::try_load() {
        Ok(store) => store,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    let entry = match store.resolve(query, current().code()) {
        Ok(entry) => entry,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    if entry.source == PresetSource::Builtin {
        localized_preset_error(&PresetError::ReadOnlyBuiltin(entry.preset.id));
        return 1;
    }
    if !yes {
        match current() {
            Language::ZhCn => print!(
                "将删除自定义预设「{}」（{}）。确认继续? [y/N] ",
                entry.preset.name, entry.preset.id
            ),
            Language::EnUs => print!(
                "Delete user preset '{}' ({})? [y/N] ",
                entry.preset.name, entry.preset.id
            ),
        }
        if let Err(error) = io::stdout().flush() {
            localized_error(&error);
            return 1;
        }
        let mut response = String::new();
        if let Err(error) = io::stdin().read_line(&mut response) {
            localized_error(&error);
            return 1;
        }
        if !matches!(response.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            onomedit_core::debug_event!("cli.preset", "action=delete confirmation=cancelled");
            match current() {
                Language::ZhCn => output_line!("已取消删除预设"),
                Language::EnUs => output_line!("Preset deletion cancelled"),
            }
            return 0;
        }
    }
    let removed = match store.delete_user_preset(&entry.preset.id, current().code()) {
        Ok(removed) => removed,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    if let Err(error) = presets::commit(store, true) {
        localized_preset_error(&error);
        return 1;
    }
    match current() {
        Language::ZhCn => output_line!("已删除预设「{}」（{}）", removed.name, removed.id),
        Language::EnUs => output_line!("Deleted preset '{}' ({})", removed.name, removed.id),
    }
    0
}

fn command_preset_import(file: &std::path::Path) -> i32 {
    onomedit_core::debug_event!("cli.preset", "action=import file={:?}", file.display());
    let mut store = match presets::try_load() {
        Ok(store) => store,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    let report = match presets::import_from_file(&mut store, file) {
        Ok(report) => report,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    if let Err(error) = presets::commit(store, true) {
        localized_preset_error(&error);
        return 1;
    }
    match current() {
        Language::ZhCn => output_line!("已导入 {} 个预设:", report.items.len()),
        Language::EnUs => output_line!("Imported {} preset(s):", report.items.len()),
    }
    for item in &report.items {
        let count = item.rule_count;
        if item.saved_name != item.original_name {
            match current() {
                Language::ZhCn => output_line!(
                    "  {} -> {} ({}, {count} 条规则)",
                    item.original_name,
                    item.saved_name,
                    item.id
                ),
                Language::EnUs => output_line!(
                    "  {} -> {} ({}, {count} rule{})",
                    item.original_name,
                    item.saved_name,
                    item.id,
                    if count == 1 { "" } else { "s" }
                ),
            }
        } else {
            match current() {
                Language::ZhCn => {
                    output_line!("  {} ({}, {count} 条规则)", item.saved_name, item.id)
                }
                Language::EnUs => output_line!(
                    "  {} ({}, {count} rule{})",
                    item.saved_name,
                    item.id,
                    if count == 1 { "" } else { "s" }
                ),
            }
        }
        if !item.regex_warning_rules.is_empty() {
            let indices = item
                .regex_warning_rules
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            match current() {
                Language::ZhCn => error_line!(
                    "提示: 预设「{}」包含无效正则表达式（规则 {indices}）",
                    item.saved_name
                ),
                Language::EnUs => error_line!(
                    "Warning: preset '{}' contains invalid regex pattern(s) (rule {indices})",
                    item.saved_name
                ),
            }
        }
    }
    0
}

fn command_preset_export(file: &std::path::Path, preset_query: Option<&str>) -> i32 {
    onomedit_core::debug_event!(
        "cli.preset",
        "action=export file={:?} preset={:?}",
        file.display(),
        preset_query
    );
    let store = match presets::try_load() {
        Ok(store) => store,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    if let Some(query) = preset_query {
        let entry = match store.resolve(query, current().code()) {
            Ok(entry) => entry,
            Err(error) => {
                localized_preset_error(&error);
                return 1;
            }
        };
        if let Err(error) = presets::export_to_file(file, std::slice::from_ref(&entry.preset)) {
            localized_preset_error(&error);
            return 1;
        }
        match current() {
            Language::ZhCn => {
                output_line!("已导出预设「{}」到 {}", entry.preset.name, file.display())
            }
            Language::EnUs => output_line!(
                "Exported preset '{}' to {}",
                entry.preset.name,
                file.display()
            ),
        }
        return 0;
    }
    if store.presets.is_empty() {
        match current() {
            Language::ZhCn => {
                error_line!("错误: 当前没有可导出的自定义预设（如需导出内置预设，请指定 --preset）")
            }
            Language::EnUs => error_line!(
                "Error: no user presets to export (use --preset to export a specific built-in preset)"
            ),
        }
        return 1;
    }
    if let Err(error) = presets::export_to_file(file, &store.presets) {
        localized_preset_error(&error);
        return 1;
    }
    match current() {
        Language::ZhCn => output_line!(
            "已导出 {} 个自定义预设到 {}",
            store.presets.len(),
            file.display()
        ),
        Language::EnUs => output_line!(
            "Exported {} user preset(s) to {}",
            store.presets.len(),
            file.display()
        ),
    }
    0
}

fn command_preset_rollback(yes: bool) -> i32 {
    onomedit_core::debug_event!("cli.preset", "action=rollback yes={}", yes);
    if !presets::has_previous_backup(&presets::presets_path()) {
        localized_preset_error(&PresetError::NoPreviousBackup);
        return 1;
    }
    if !yes {
        match current() {
            Language::ZhCn => print!("将回退预设文件到上一次保存前的备份。确认继续? [y/N] "),
            Language::EnUs => print!("Roll back presets to the previous backup? [y/N] "),
        }
        if let Err(error) = io::stdout().flush() {
            localized_error(&error);
            return 1;
        }
        let mut response = String::new();
        if let Err(error) = io::stdin().read_line(&mut response) {
            localized_error(&error);
            return 1;
        }
        if !matches!(response.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            onomedit_core::debug_event!("cli.preset", "action=rollback confirmation=cancelled");
            match current() {
                Language::ZhCn => output_line!("已取消回退预设"),
                Language::EnUs => output_line!("Preset rollback cancelled"),
            }
            return 0;
        }
    }
    let restored = match presets::restore_previous() {
        Ok(restored) => restored,
        Err(error) => {
            localized_preset_error(&error);
            return 1;
        }
    };
    match current() {
        Language::ZhCn => output_line!(
            "已回退到上一次预设备份（当前 {} 个自定义预设）",
            restored.presets.len()
        ),
        Language::EnUs => output_line!(
            "Rolled back to previous preset backup ({} user preset(s))",
            restored.presets.len()
        ),
    }
    0
}

fn command_restore(all: bool, partial: bool, yes: bool, settings: &Config) -> i32 {
    onomedit_core::debug_event!(
        "cli.restore",
        "start all={} partial={} yes={}",
        all,
        partial,
        yes
    );
    let logger = RenameLogger::new(config::log_dir());
    let snapshot = match logger.snapshot(all && !partial) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            onomedit_core::debug_warn!("cli.restore", "snapshot status=error error={}", error);
            localized_error(&error);
            return 1;
        }
    };
    onomedit_core::debug_event!(
        "cli.restore",
        "snapshot entries={}",
        snapshot.entries().len()
    );
    if !partial && snapshot.entries().is_empty() {
        match current() {
            Language::ZhCn => output_line!("没有可恢复的记录"),
            Language::EnUs => output_line!("Nothing to restore"),
        }
        return 0;
    }
    let selected_lines = if partial {
        match edit_restore_lines(&snapshot, settings) {
            Ok(lines) => {
                onomedit_core::debug_event!(
                    "cli.restore",
                    "partial_selected entries={}",
                    lines.len()
                );
                Some(lines)
            }
            Err(error) => {
                onomedit_core::debug_warn!(
                    "cli.restore",
                    "partial_editor status=error error={}",
                    error
                );
                error_line!("{}", translate_core_message(&error, current()));
                return 1;
            }
        }
    } else {
        None
    };
    if !partial && !yes {
        let count = snapshot.entries().len();
        match current() {
            Language::ZhCn => output_line!("本次将恢复 {count} 条记录"),
            Language::EnUs => output_line!("Entries to restore: {count}"),
        }
        match current() {
            Language::ZhCn => print!("确认执行恢复? [y/N] "),
            Language::EnUs => print!("Proceed with restore? [y/N] "),
        }
        if let Err(error) = io::stdout().flush() {
            localized_error(&error);
            return 1;
        }
        let mut response = String::new();
        if let Err(error) = io::stdin().read_line(&mut response) {
            localized_error(&error);
            return 1;
        }
        if !matches!(response.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            onomedit_core::debug_event!("cli.restore", "confirmation=cancelled entries={}", count);
            match current() {
                Language::ZhCn => output_line!("已取消恢复"),
                Language::EnUs => output_line!("Restore cancelled"),
            }
            return 0;
        }
        onomedit_core::debug_event!("cli.restore", "confirmation=confirmed entries={}", count);
    } else if !partial && yes {
        onomedit_core::debug_event!(
            "cli.restore",
            "confirmation=skipped_yes entries={}",
            snapshot.entries().len()
        );
    }
    match restore_snapshot(&logger, &snapshot, selected_lines.as_deref()) {
        Ok(result) => print_result(&result, true),
        Err(error) => {
            onomedit_core::debug_warn!("cli.restore", "execute status=error error={}", error);
            localized_error(&error);
            1
        }
    }
}

fn edit_restore_lines(
    snapshot: &RestoreSnapshot,
    settings: &Config,
) -> Result<Vec<String>, String> {
    let pairs = snapshot.entries();
    if pairs.is_empty() {
        return Err(match current() {
            Language::ZhCn => "没有可恢复的记录（最近一次日志为空）",
            Language::EnUs => "Nothing to restore (the latest log is empty)",
        }
        .into());
    }
    if settings.editor.trim().is_empty() {
        return Err(match current() {
            Language::ZhCn => "未配置编辑器，无法进行部分恢复（先 config set-editor）",
            Language::EnUs => {
                "An editor is required for partial restore (run config set-editor first)"
            }
        }
        .into());
    }
    let mut file = tempfile::Builder::new()
        .prefix("onomedit_restore_")
        .suffix(".txt")
        .tempfile_in(if settings.temp_dir.is_empty() {
            std::env::temp_dir()
        } else {
            PathBuf::from(&settings.temp_dir)
        })
        .map_err(|error| error.to_string())?;
    let mut initial_contents = String::new();
    for (old, new) in pairs {
        initial_contents.push_str(&format!("{}{SEPARATOR}{}\n", old.display(), new.display()));
    }
    file.write_all(initial_contents.as_bytes())
        .map_err(|error| error.to_string())?;
    file.flush().map_err(|error| error.to_string())?;
    let path = file.into_temp_path();
    let signature =
        onomedit_core::edit_file::signature(&path).map_err(|error| error.to_string())?;
    onomedit_core::debug_event!(
        "cli.restore",
        "partial_editor_invoke command={:?} path={} entries={} multi_tab={} timeout_s={}",
        settings.editor,
        path.display(),
        pairs.len(),
        settings.multi_tab,
        settings.editor_timeout
    );
    match current() {
        Language::ZhCn => output_line!(
            "请在编辑器中删去不想恢复的行，保存后退出…（{}）",
            path.display()
        ),
        Language::EnUs => output_line!(
            "Delete entries you do not want to restore, then save and close the editor… ({})",
            path.display()
        ),
    }
    editor::launch_and_wait(
        &settings.editor,
        &path,
        signature,
        settings.multi_tab,
        config::editor_timeout(settings.editor_timeout)
            .map_err(|error| localize_config_validation_message(&error.to_string()))?,
        |message| output_line!("{}", localized_editor_status(message)),
    )
    .map_err(|error| editor_error_text(&error))?;
    let contents =
        onomedit_core::edit_file::read_utf8_text(&path).map_err(|error| error.to_string())?;
    let lines = parse_restore_lines(pairs, &initial_contents, &contents);
    validate_partial_restore_lines(pairs, &lines)
}

fn is_uniform_crlf(contents: &str) -> bool {
    let bytes = contents.as_bytes();
    let mut saw_lf = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' {
            saw_lf = true;
            if index == 0 || bytes[index - 1] != b'\r' {
                return false;
            }
        }
    }
    saw_lf
}

fn parse_restore_lines(
    original: &[(PathBuf, PathBuf)],
    initial_contents: &str,
    contents: &str,
) -> Vec<String> {
    let has_cr_originals = initial_contents.contains('\r');
    if !has_cr_originals {
        return contents.lines().map(str::to_owned).collect();
    }
    let lf_lines = || -> Vec<String> {
        if contents.is_empty() {
            Vec::new()
        } else {
            contents
                .strip_suffix('\n')
                .unwrap_or(contents)
                .split('\n')
                .map(str::to_owned)
                .collect()
        }
    };
    if initial_contents == contents || !is_uniform_crlf(contents) {
        return lf_lines();
    }
    let crlf_lines: Vec<String> = contents.lines().map(str::to_owned).collect();
    if partial_indexes(original, &crlf_lines).is_ok() {
        return crlf_lines;
    }
    let preserved = lf_lines();
    if partial_indexes(original, &preserved).is_ok() {
        return preserved;
    }
    crlf_lines
}

fn validate_partial_restore_lines(
    original: &[(PathBuf, PathBuf)],
    lines: &[String],
) -> Result<Vec<String>, String> {
    if lines.len() > original.len() {
        return Err(match current() {
            Language::ZhCn => "错误: 筛选后的行数超过原始行数，已中止".into(),
            Language::EnUs => {
                "Error: the filtered list has more entries than the original; operation cancelled"
                    .into()
            }
        });
    }
    partial_indexes(original, lines).map_err(|_| match current() {
        Language::ZhCn => "错误: 部分恢复只能删除原始记录整行，已中止".to_owned(),
        Language::EnUs => {
            "Error: partial restore may only delete original rows; operation cancelled".to_owned()
        }
    })?;
    Ok(lines.to_vec())
}

fn command_history(all: bool) -> i32 {
    onomedit_core::debug_event!("cli.history", "action=show all={}", all);
    let logger = RenameLogger::new(config::log_dir());
    let pairs = match logger.read_checked(all) {
        Ok(pairs) => pairs,
        Err(error) => {
            onomedit_core::debug_warn!(
                "cli.history",
                "action=show all={} status=error error={}",
                all,
                error
            );
            localized_error(&error);
            return 1;
        }
    };
    onomedit_core::debug_event!(
        "cli.history",
        "action=show all={} entries={}",
        all,
        pairs.len()
    );
    if pairs.is_empty() {
        output_line!(
            "{}",
            match current() {
                Language::ZhCn => "（空）",
                Language::EnUs => "(empty)",
            }
        );
    } else {
        for (old, new) in pairs {
            output_line!("{}{SEPARATOR}{}", old.display(), new.display());
        }
    }
    0
}

fn command_history_clear(yes: bool) -> i32 {
    onomedit_core::debug_event!("cli.history", "action=clear yes={}", yes);
    if !yes {
        match current() {
            Language::ZhCn => print!(
                "将清除当前及轮转历史日志、错误日志、身份侧车和撤销/恢复数据。确认继续? [y/N] "
            ),
            Language::EnUs => print!(
                "This clears current and rotated history logs, error logs, the identity sidecar, and undo/restore data. Continue? [y/N] "
            ),
        }
        if let Err(error) = io::stdout().flush() {
            localized_error(&error);
            return 1;
        }
        let mut response = String::new();
        if let Err(error) = io::stdin().read_line(&mut response) {
            localized_error(&error);
            return 1;
        }
        if !matches!(response.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            onomedit_core::debug_event!("cli.history", "action=clear confirmation=cancelled");
            match current() {
                Language::ZhCn => output_line!("已取消清空历史"),
                Language::EnUs => output_line!("History clear cancelled"),
            }
            return 0;
        }
        onomedit_core::debug_event!("cli.history", "action=clear confirmation=confirmed");
    } else {
        onomedit_core::debug_event!("cli.history", "action=clear confirmation=skipped_yes");
    }
    let logger = RenameLogger::new(config::log_dir());
    match logger.clear_history() {
        Ok(()) => {
            onomedit_core::debug_event!("cli.history", "action=clear status=ok");
            match current() {
                Language::ZhCn => output_line!("历史记录已清空"),
                Language::EnUs => output_line!("History cleared"),
            }
            0
        }
        Err(error) => {
            onomedit_core::debug_warn!("cli.history", "action=clear status=error error={}", error);
            localized_error(&error);
            1
        }
    }
}

fn pipe_hint() -> &'static str {
    if current() == Language::EnUs && cfg!(windows) {
        "Tip: piped relative paths are resolved from the current directory.\n  · Pipe full paths: Get-ChildItem C:\\dir | ForEach-Object FullName | onomedit rename …\n  · Or change directory first: cd C:\\dir; Get-ChildItem -Name | onomedit rename …\n  · Do not pipe PowerShell file objects directly; their table formatting cannot be parsed"
    } else if current() == Language::EnUs {
        "Tip: piped relative paths are resolved from the current directory.\n  · Pipe full paths: find /some/dir -maxdepth 1 | onomedit rename …\n  · Or change directory first: cd /some/dir; ls | onomedit rename …"
    } else if cfg!(windows) {
        "提示: 管道里的路径解析失败——相对路径会按当前目录查找。\n  · 提供完整路径：Get-ChildItem C:\\dir | ForEach-Object FullName | onomedit rename …\n  · 或先 cd 到目标目录：cd C:\\dir; Get-ChildItem -Name | onomedit rename …\n  · 直接传 PowerShell 文件对象会渲染成带表头表格，无法解析"
    } else {
        "提示: 管道里的路径解析失败——相对路径会按当前目录查找。\n  · 提供完整路径：find /some/dir -maxdepth 1 | onomedit rename …\n  · 或先 cd 到目标目录：cd /some/dir; ls | onomedit rename …"
    }
}

fn launch_gui() -> i32 {
    #[cfg(feature = "gui")]
    {
        onomedit_core::debug_event!("cli.gui", "launch_start");
        match crate::gui::run() {
            Ok(()) => {
                onomedit_core::debug_event!("cli.gui", "launch_done status=ok");
                0
            }
            Err(error) => {
                onomedit_core::debug_warn!("cli.gui", "launch_failed error={}", error);
                match current() {
                    Language::ZhCn => error_line!("错误: 无法启动 GUI: {error}"),
                    Language::EnUs => error_line!("Error: could not start the GUI: {error}"),
                }
                1
            }
        }
    }
    #[cfg(not(feature = "gui"))]
    {
        onomedit_core::debug_warn!("cli.gui", "launch_blocked reason=no_gui_feature");
        error_line!(
            "{}",
            match current() {
                Language::ZhCn => "错误: 当前构建不包含 GUI",
                Language::EnUs => "Error: this build does not include the GUI",
            }
        );
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_confirmation_accepts_only_y_or_yes() {
        for answer in ["y", "Y", " yes ", "YES"] {
            assert!(template_confirmation_answer(answer));
        }
        for answer in ["", "n", "no", "yeah", "y\nmore"] {
            assert!(!template_confirmation_answer(answer));
        }
        assert!(!read_template_confirmation(&b"yes\n"[..], false));
        assert!(!read_template_confirmation(&b""[..], true));
        assert!(!read_template_confirmation(&b"no\n"[..], true));
        assert!(read_template_confirmation(&b" YES \n"[..], true));
    }

    #[test]
    fn template_confirmation_rejects_eof_blank_and_nonaffirmative_input() {
        assert!(!read_template_confirmation(&b""[..], true));
        assert!(!read_template_confirmation(&b"\n"[..], true));
        assert!(!read_template_confirmation(&b"no\n"[..], true));
        assert!(!read_template_confirmation(&b"yes\n"[..], false));
    }

    #[test]
    fn template_cli_gate_executes_frozen_plan_only_for_terminal_y_or_yes() {
        for answer in ["y\n", " YES \n", "", "\n", "no\n", "yeah\n"] {
            for (terminal, dry_run) in [(true, false), (false, false), (true, true)] {
                let root = tempfile::tempdir().unwrap();
                let source = root.path().join("a.txt");
                std::fs::write(&source, "payload").unwrap();
                let pipeline = RenamePipeline::new(Config {
                    open_editor: true,
                    expand_subdirs: false,
                    auto_rules: vec![onomedit_core::rules::Rule {
                        scope: PathType::Stem,
                        kind: "insert".into(),
                        insert: "${seq()}-".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                });
                let outcome = pipeline
                    .run_direct(&[source.to_string_lossy().into_owned()], false, None)
                    .unwrap();
                let plan = outcome.pending_template.unwrap();
                let result = confirm_and_execute_template(
                    &pipeline,
                    &plan,
                    dry_run,
                    terminal,
                    answer.as_bytes(),
                    None,
                );
                let execute = terminal && !dry_run && matches!(answer, "y\n" | " YES \n");
                assert_eq!(
                    source.exists(),
                    !execute,
                    "{answer:?}, terminal={terminal}, dry_run={dry_run}"
                );
                assert_eq!(root.path().join("1-a.txt").exists(), execute);
                assert_eq!(result.is_ok(), terminal || dry_run);
                if terminal || dry_run {
                    assert_eq!(result.as_ref().unwrap().is_some(), execute);
                }
                if execute {
                    assert_eq!(result.unwrap().unwrap().success.len(), 1);
                }
            }
        }
    }

    #[test]
    fn template_cli_no_editor_allows_interactive_confirmation_but_cancels_safely() {
        for (answer, execute) in [
            ("y\n", true),
            (" YES \n", true),
            ("", false),
            ("\n", false),
            ("no\n", false),
        ] {
            let root = tempfile::tempdir().unwrap();
            let source = root.path().join("a.txt");
            std::fs::write(&source, "payload").unwrap();
            let occupied = root.path().join("1-a.txt");
            let frozen_target = root.path().join("1-a (1).txt");
            std::fs::write(&occupied, "existing").unwrap();
            let pipeline = RenamePipeline::new(Config {
                open_editor: false,
                expand_subdirs: false,
                auto_rules: vec![onomedit_core::rules::Rule {
                    scope: PathType::Stem,
                    kind: "insert".into(),
                    insert: "${seq()}-".into(),
                    ..Default::default()
                }],
                ..Default::default()
            });
            let outcome = pipeline
                .run_direct(&[source.to_string_lossy().into_owned()], false, None)
                .unwrap();
            let plan = outcome.pending_template.unwrap();
            assert_eq!(plan.pairs[0].requested_new, frozen_target);
            let result = confirm_and_execute_template(
                &pipeline,
                &plan,
                false,
                true,
                answer.as_bytes(),
                None,
            );
            let result = result.expect("interactive --no-editor must reach confirmation");
            assert_eq!(result.is_some(), execute);
            assert_eq!(source.exists(), !execute);
            assert_eq!(frozen_target.exists(), execute);
            assert_eq!(std::fs::read(&occupied).unwrap(), b"existing");
            if execute {
                assert_eq!(result.unwrap().success, [(source, frozen_target)]);
            }
        }
    }

    #[test]
    fn recursive_flags_default_to_false_and_accept_both_spellings() {
        for flag in [None, Some("-r"), Some("--recursive")] {
            let mut arguments = vec!["onomedit", "rename", "*.docx"];
            arguments.extend(flag);
            let Command::Rename(args) = Cli::try_parse_from(arguments).unwrap().command else {
                panic!()
            };
            assert_eq!(args.recursive, flag.is_some());
        }
    }

    #[test]
    fn cli_surface_parses_rename_options() {
        let cli = Cli::try_parse_from([
            "onomedit",
            "rename",
            "a.txt",
            "--exclude",
            "f",
            "h",
            "--sort-by",
            "mtime",
            "--depth",
            "3",
            "--reverse",
        ])
        .unwrap();
        let Command::Rename(args) = cli.command else {
            panic!()
        };
        assert_eq!(args.exclude, ["f", "h"]);
        assert_eq!(args.sort_by.as_deref(), Some("mtime"));
        assert_eq!(args.depth, Some(3));
        assert!(args.reverse);
    }

    #[test]
    fn invalid_choices_are_rejected() {
        assert!(Cli::try_parse_from(["onomedit", "rename", "a", "--path-type", "bad"]).is_err());
        assert!(Cli::try_parse_from(["onomedit", "completion", "bad"]).is_err());
        assert!(Cli::try_parse_from(["onomedit", "--help"]).is_err());
    }

    #[test]
    fn core_business_errors_localize_templates_and_preserve_paths_and_counts() {
        let line_count =
            PipelineError::EditFile(onomedit_core::edit_file::EditFileError::LineCount {
                actual: 3,
                expected: 2,
            });
        assert_eq!(
            localized_pipeline_error(&line_count, Language::EnUs),
            "The edit file has 3 lines for 2 files; operation cancelled to prevent mismatched renames"
        );
        let target = PathBuf::from("C:/Temp/target.txt");
        let source = PathBuf::from("C:/Temp/source.txt");
        let duplicate =
            PipelineError::DuplicateTarget(onomedit_core::model::DuplicateTargetError {
                conflicts: vec![(target, vec![source])],
            });
        let message = localized_pipeline_error(&duplicate, Language::EnUs);
        assert!(message.starts_with(
            "Duplicate targets detected; operation cancelled before any rename:\n  Target: C:/Temp/target.txt\n"
        ));
        assert!(message.contains("C:/Temp/source.txt"));
    }

    #[test]
    fn absolute_errors_localize_templates_and_windows_namespace_reason() {
        let error = PipelineError::Absolute(
            r#"第 4 行: "C:\source.txt" -> "\\?\C:\bad.txt": 路径使用了 Windows 设备或扩展命名空间"#.into(),
        );

        assert_eq!(
            localized_pipeline_error(&error, Language::EnUs),
            r#"Line 4: "C:\source.txt" -> "\\?\C:\bad.txt": Path uses a Windows device or extended namespace"#
        );
    }

    #[test]
    fn repeated_options_and_negative_numeric_values_follow_python_parsing() {
        let Command::Rename(args) = Cli::try_parse_from([
            "onomedit",
            "rename",
            "a.txt",
            "--dry-run",
            "--dry-run",
            "--depth",
            "-1",
            "--path-type",
            "name",
            "--path-type",
            "stem",
            "--timeout",
            "-0.5",
        ])
        .unwrap()
        .command
        else {
            panic!()
        };
        assert!(args.dry_run);
        assert_eq!(args.depth, Some(-1));
        assert_eq!(args.timeout, Some(-0.5));
        assert_eq!(args.path_type.as_deref(), Some("stem"));
        assert!(Cli::try_parse_from(["onomedit", "config", "set", "subdirs_depth", "-1"]).is_ok());
    }

    #[test]
    fn partial_restore_allows_only_a_submultiset_of_original_rows() {
        let original = vec![
            (PathBuf::from("a.txt"), PathBuf::from("b.txt")),
            (PathBuf::from("c.txt"), PathBuf::from("d.txt")),
        ];
        let lines = vec!["a.txt<-->b.txt".to_owned()];
        assert_eq!(
            validate_partial_restore_lines(&original, &lines).unwrap(),
            lines
        );
        assert!(
            validate_partial_restore_lines(&original, &[])
                .unwrap()
                .is_empty()
        );
        for invalid in [
            vec!["a.txt<-->./b.txt".to_owned()],
            vec!["x.txt<-->y.txt".to_owned()],
            vec!["a.txt<-->changed.txt".to_owned()],
            vec!["a.txt<->b.txt".to_owned()],
            vec![
                "a.txt<-->b.txt".to_owned(),
                "a.txt<-->b.txt".to_owned(),
                "a.txt<-->b.txt".to_owned(),
            ],
        ] {
            assert!(validate_partial_restore_lines(&original, &invalid).is_err());
        }
        let duplicate = vec![
            (PathBuf::from("same.txt"), PathBuf::from("same (1).txt")),
            (PathBuf::from("same.txt"), PathBuf::from("same (1).txt")),
        ];
        assert!(
            validate_partial_restore_lines(
                &duplicate,
                &[
                    "same.txt<-->same (1).txt".into(),
                    "same.txt<-->same (1).txt".into(),
                    "same.txt<-->same (1).txt".into(),
                ],
            )
            .is_err()
        );
    }

    #[test]
    fn format_editor_command_requotes_whitespace_and_quotes_and_round_trips() {
        assert_eq!(format_editor_command(&["nvim".into()]), "nvim");
        assert_eq!(
            format_editor_command(&["code".into(), "-w".into()]),
            "code -w"
        );
        let parts = vec![
            r"C:\Program Files\Notepad++\notepad++.exe".to_owned(),
            "-multiInst".to_owned(),
            String::new(),
        ];
        let formatted = format_editor_command(&parts);
        #[cfg(windows)]
        assert_eq!(
            formatted,
            r#""C:\Program Files\Notepad++\notepad++.exe" -multiInst """#
        );
        #[cfg(not(windows))]
        assert_eq!(
            formatted,
            r#""C:\\Program Files\\Notepad++\\notepad++.exe" -multiInst """#
        );
        assert_eq!(editor::split_command(&formatted).unwrap(), parts);

        // Windows & Unix embedded quote cases.
        assert_eq!(quote_editor_arg(r#"a"b"#, true), r#"'a"b'"#);
        assert_eq!(quote_editor_arg(r#"a"b'c"#, true), r#""a"'"'"b'c""#);
        assert_eq!(quote_editor_arg(r#"a"b\c"#, false), r#""a\"b\\c""#);
    }

    #[test]
    fn compatible_parse_error_handles_history_clear_inline_exclude_and_double_dash() {
        let history_clear_bad = compatible_parse_error(&[
            OsString::from("history"),
            OsString::from("clear"),
            OsString::from("--bad"),
        ])
        .unwrap();
        assert!(
            history_clear_bad.ends_with("unrecognized arguments: --bad"),
            "{history_clear_bad}"
        );
        assert!(!history_clear_bad.contains("clear --bad"));

        let inline_bad =
            compatible_parse_error(&[OsString::from("rename"), OsString::from("--exclude=bad")])
                .unwrap();
        assert!(
            inline_bad.contains("onomedit rename: error:"),
            "{inline_bad}"
        );
        assert!(!inline_bad.contains("omonedit"), "{inline_bad}");

        // Valid inline --exclude=h followed by positional file and unknown flag must not misread file as choice.
        assert!(
            compatible_parse_error(&[
                OsString::from("rename"),
                OsString::from("--exclude=h"),
                OsString::from("file.txt"),
                OsString::from("--bogus"),
            ])
            .is_none()
        );

        // Option scanning stops at `--`.
        assert!(
            compatible_parse_error(&[
                OsString::from("rename"),
                OsString::from("--bogus"),
                OsString::from("--"),
                OsString::from("--path-type=bad"),
            ])
            .is_none()
        );
    }

    #[test]
    fn compatible_config_set_error_localizes_io_and_json_errors() {
        let io_err = config::ConfigError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        ));
        assert_eq!(
            compatible_config_set_error_for_language("editor", "vim", &io_err, Language::EnUs),
            "Configuration I/O error: denied"
        );
        assert_eq!(
            compatible_config_set_error_for_language("editor", "vim", &io_err, Language::ZhCn),
            "配置 I/O 错误: denied"
        );

        let json_err =
            config::ConfigError::Json(serde_json::from_str::<serde_json::Value>("{").unwrap_err());
        assert!(
            compatible_config_set_error_for_language("editor", "vim", &json_err, Language::EnUs)
                .starts_with("Configuration JSON error: ")
        );
        assert!(
            compatible_config_set_error_for_language("editor", "vim", &json_err, Language::ZhCn)
                .starts_with("配置 JSON 错误: ")
        );
    }

    #[test]
    fn debug_flag_parses_before_and_after_subcommands_and_respects_literal_boundaries() {
        // Prefix and suffix across subcommands.
        for argv in [
            vec!["onomedit", "--debug", "rename", "a.txt", "--dry-run"],
            vec!["onomedit", "rename", "a.txt", "--debug", "--dry-run"],
            vec!["onomedit", "--debug", "version"],
            vec!["onomedit", "version", "--debug"],
            vec!["onomedit", "--debug", "restore", "--yes"],
            vec!["onomedit", "restore", "--debug", "--yes"],
            vec!["onomedit", "--debug", "history", "clear", "--yes"],
            vec!["onomedit", "history", "clear", "--debug", "--yes"],
            vec!["onomedit", "--debug", "completion", "pwsh"],
            vec!["onomedit", "completion", "pwsh", "--debug"],
            vec!["onomedit", "--debug", "gui"],
            vec!["onomedit", "gui", "--debug"],
        ] {
            let cli = Cli::try_parse_from(&argv).unwrap_or_else(|e| panic!("{argv:?}: {e}"));
            assert!(cli.debug, "{argv:?}");
            let os_args: Vec<OsString> = argv[1..].iter().map(OsString::from).collect();
            let scan = scan_debug_args(&os_args);
            assert!(scan.debug, "{argv:?}");
            assert!(!scan.stripped.is_empty(), "{argv:?}");
        }

        // `onomedit --debug` (no subcommand).
        let no_sub = scan_debug_args(&[OsString::from("--debug")]);
        assert!(no_sub.debug);
        assert!(no_sub.stripped.is_empty());
        assert!(no_sub.first_command.is_none());

        // `rename -- --debug` treats `--debug` as literal filename and does NOT enable debug.
        let literal_args = [
            OsString::from("rename"),
            OsString::from("--"),
            OsString::from("--debug"),
        ];
        let literal_scan = scan_debug_args(&literal_args);
        assert!(!literal_scan.debug);
        assert_eq!(literal_scan.stripped, literal_args);
        let cli = Cli::try_parse_from(["onomedit", "rename", "--", "--debug"]).unwrap();
        assert!(!cli.debug);
        let Command::Rename(rename_args) = cli.command else {
            panic!()
        };
        assert_eq!(rename_args.paths, ["--debug"]);

        // `config set-editor myed --debug` and `config set-editor --debug myed` keep `--debug`
        // as part of the editor command without enabling debug mode.
        for (raw, expected_cmd) in [
            (
                vec!["config", "set-editor", "myed", "--debug"],
                vec!["myed", "--debug"],
            ),
            (
                vec!["config", "set-editor", "--debug", "myed"],
                vec!["--debug", "myed"],
            ),
        ] {
            let os_args: Vec<OsString> = raw.iter().map(OsString::from).collect();
            let scan = scan_debug_args(&os_args);
            assert!(!scan.debug, "{raw:?}");
            assert_eq!(scan.stripped, os_args, "{raw:?}");
            let cli = Cli::try_parse_from(prepare_clap_args(&os_args, &scan))
                .unwrap_or_else(|e| panic!("{raw:?}: {e}"));
            assert!(!cli.debug, "{raw:?}");
            let Command::Config {
                action: Some(ConfigAction::SetEditor { command }),
            } = cli.command
            else {
                panic!()
            };
            assert_eq!(command, expected_cmd, "{raw:?}");
        }

        // `--debug config set-editor ...` and `config --debug set-editor ...`
        // enable debug AND preserve literal arguments (including leading `--debug`) after `set-editor`.
        for (raw, expected_cmd) in [
            (
                vec!["--debug", "config", "set-editor", "myed", "--debug"],
                vec!["myed", "--debug"],
            ),
            (
                vec!["config", "--debug", "set-editor", "myed", "--debug"],
                vec!["myed", "--debug"],
            ),
            (
                vec!["--debug", "config", "set-editor", "--debug", "myed"],
                vec!["--debug", "myed"],
            ),
            (
                vec!["config", "--debug", "set-editor", "myed"],
                vec!["myed"],
            ),
        ] {
            let os_args: Vec<OsString> = raw.iter().map(OsString::from).collect();
            let scan = scan_debug_args(&os_args);
            assert!(scan.debug, "{raw:?}");
            let cli = Cli::try_parse_from(prepare_clap_args(&os_args, &scan))
                .unwrap_or_else(|e| panic!("{raw:?}: {e}"));
            assert!(cli.debug, "{raw:?}");
            let Command::Config {
                action: Some(ConfigAction::SetEditor { command }),
            } = cli.command
            else {
                panic!()
            };
            assert_eq!(command, expected_cmd, "{raw:?}");
        }

        // `config set-editor` with no command still fails clap parse and triggers the compatible error.
        for raw in [
            vec!["config", "set-editor"],
            vec!["--debug", "config", "set-editor"],
            vec!["config", "--debug", "set-editor"],
        ] {
            let os_args: Vec<OsString> = raw.iter().map(OsString::from).collect();
            let scan = scan_debug_args(&os_args);
            assert!(
                Cli::try_parse_from(prepare_clap_args(&os_args, &scan)).is_err(),
                "{raw:?}"
            );
            let msg = compatible_parse_error(&os_args).unwrap_or_else(|| panic!("{raw:?}"));
            assert!(
                msg.contains("the following arguments are required: command"),
                "{raw:?}: {msg}"
            );
        }

        // `config set editor set-editor --debug` enables debug and sets `editor = "set-editor"`.
        let set_val_args: Vec<OsString> = ["config", "set", "editor", "set-editor", "--debug"]
            .iter()
            .map(OsString::from)
            .collect();
        let set_val_scan = scan_debug_args(&set_val_args);
        assert!(set_val_scan.debug);
        assert!(set_val_scan.set_editor_index.is_none());
        let cli = Cli::try_parse_from(prepare_clap_args(&set_val_args, &set_val_scan)).unwrap();
        assert!(cli.debug);
        let Command::Config {
            action: Some(ConfigAction::Set { key, value }),
        } = cli.command
        else {
            panic!()
        };
        assert_eq!(key, "editor");
        assert_eq!(value, "set-editor");
    }

    #[test]
    fn compatible_parse_error_strips_global_debug_flag() {
        let bogus =
            compatible_parse_error(&[OsString::from("--debug"), OsString::from("bogus")]).unwrap();
        assert!(
            bogus.contains("argument <子命令>: invalid choice: 'bogus'"),
            "{bogus}"
        );

        let bad_path_type = compatible_parse_error(&[
            OsString::from("--debug"),
            OsString::from("rename"),
            OsString::from("--path-type"),
            OsString::from("bad"),
        ])
        .unwrap();
        assert!(
            bad_path_type.contains("argument --path-type: invalid choice: 'bad'"),
            "{bad_path_type}"
        );

        let standalone_debug_in_rename = compatible_parse_error(&[
            OsString::from("rename"),
            OsString::from("--debug"),
            OsString::from("--path-type"),
            OsString::from("bad"),
        ])
        .unwrap();
        assert!(
            standalone_debug_in_rename.contains("argument --path-type: invalid choice: 'bad'"),
            "{standalone_debug_in_rename}"
        );

        // `--debug` immediately after a value-taking option in `rename` must report missing argument.
        for (raw, expected) in [
            (
                vec!["rename", "--path-type", "--debug", "full"],
                "argument --path-type: expected one argument",
            ),
            (
                vec!["--debug", "rename", "--path-type", "--debug", "full"],
                "argument --path-type: expected one argument",
            ),
            (
                vec!["rename", "--sort-by", "--debug", "name"],
                "argument --sort-by: expected one argument",
            ),
            (
                vec!["rename", "--depth", "--debug", "1"],
                "argument --depth: expected one argument",
            ),
            (
                vec!["rename", "--timeout", "--debug", "10"],
                "argument --timeout: expected one argument",
            ),
            (
                vec!["rename", "--exclude", "--debug", "h"],
                "argument --exclude: expected at least one argument",
            ),
        ] {
            let os_args: Vec<OsString> = raw.iter().map(OsString::from).collect();
            let msg = compatible_parse_error(&os_args).unwrap_or_else(|| panic!("{raw:?}"));
            assert!(msg.contains(expected), "{raw:?}: {msg}");
        }

        let restore_bogus = compatible_parse_error(&[
            OsString::from("restore"),
            OsString::from("--debug"),
            OsString::from("--bogus"),
        ])
        .unwrap();
        assert!(
            restore_bogus.ends_with("unrecognized arguments: --bogus"),
            "{restore_bogus}"
        );
        assert!(!restore_bogus.contains("--debug"), "{restore_bogus}");
    }

    #[test]
    fn help_texts_document_debug_and_english_has_no_cjk() {
        assert!(
            help_text_for_language(None, Language::ZhCn)
                .unwrap()
                .contains("--debug")
        );
        assert!(
            help_text_for_language(Some("gui"), Language::ZhCn)
                .unwrap()
                .contains("--debug")
        );
        assert!(
            help_text_for_language(Some("rename"), Language::ZhCn)
                .unwrap()
                .contains("--debug")
        );

        for topic in [
            None,
            Some("completion"),
            Some("config"),
            Some("gui"),
            Some("help"),
            Some("history"),
            Some("preset"),
            Some("rename"),
            Some("restore"),
            Some("version"),
        ] {
            let text = help_text_en(topic).unwrap();
            assert!(
                !text
                    .chars()
                    .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch)),
                "CJK found in en-US help for {topic:?}: {text}"
            );
        }
        assert!(help_text_en(None).unwrap().contains("--debug"));
        assert!(help_text_en(Some("gui")).unwrap().contains("--debug"));
        assert!(help_text_en(Some("rename")).unwrap().contains("--debug"));
        assert!(help_text_en(Some("rename")).unwrap().contains("--preset"));
        assert!(help_text_en(Some("preset")).unwrap().contains("rollback"));
    }

    #[test]
    fn cli_surface_parses_preset_subcommands_and_rename_preset() {
        let Command::Rename(args) = Cli::try_parse_from([
            "onomedit",
            "rename",
            "a.txt",
            "--preset",
            "space_to_hyphen_lower",
        ])
        .unwrap()
        .command
        else {
            panic!()
        };
        assert_eq!(args.preset.as_deref(), Some("space_to_hyphen_lower"));

        assert!(Cli::try_parse_from(["onomedit", "preset"]).is_ok());
        assert!(Cli::try_parse_from(["onomedit", "preset", "--favorites"]).is_ok());
        assert!(Cli::try_parse_from(["onomedit", "preset", "list", "--favorites"]).is_ok());
        assert!(Cli::try_parse_from(["onomedit", "preset", "show", "seq_suffix"]).is_ok());
        assert!(
            Cli::try_parse_from(["onomedit", "preset", "apply", "seq_suffix", "--replace"]).is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "onomedit",
                "preset",
                "save",
                "My preset",
                "--description",
                "Desc",
                "--favorite",
                "--enabled-only",
                "--overwrite",
            ])
            .is_ok()
        );
        assert!(
            Cli::try_parse_from(["onomedit", "preset", "favorite", "seq_suffix", "--off"]).is_ok()
        );
        assert!(Cli::try_parse_from(["onomedit", "preset", "delete", "foo", "--yes"]).is_ok());
        assert!(Cli::try_parse_from(["onomedit", "preset", "import", "in.json"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "onomedit",
                "preset",
                "export",
                "out.json",
                "--preset",
                "seq_suffix"
            ])
            .is_ok()
        );
        assert!(Cli::try_parse_from(["onomedit", "preset", "rollback", "--yes"]).is_ok());

        let missing_preset = compatible_parse_error(&[
            OsString::from("rename"),
            OsString::from("--preset"),
            OsString::from("--debug"),
            OsString::from("seq_suffix"),
        ])
        .unwrap();
        assert!(
            missing_preset.contains("argument --preset: expected one argument"),
            "{missing_preset}"
        );
    }

    #[test]
    fn localize_parse_error_handles_multibyte_utf8_without_panicking() {
        let raw = "error: unexpected argument '--invalid choice: 中中' found";
        let localized = localize_parse_error(raw);
        assert!(localized.contains("中中"), "{localized}");
        let fallback = localize_clap_fallback(raw);
        assert!(fallback.contains("中中"), "{fallback}");
    }

    #[test]
    fn compatible_config_parse_error_handles_set_editor_double_dash_and_set_flags() {
        for raw in [
            vec!["config", "set-editor", "--"],
            vec!["--debug", "config", "set-editor", "--"],
            vec!["config", "--debug", "set-editor", "--"],
        ] {
            let os_args: Vec<OsString> = raw.iter().map(OsString::from).collect();
            let msg = compatible_parse_error(&os_args).unwrap_or_else(|| panic!("{raw:?}"));
            assert!(
                msg.contains("the following arguments are required: command"),
                "{raw:?}: {msg}"
            );
            assert!(!msg.contains("invalid choice"), "{raw:?}: {msg}");
        }

        for raw in [
            vec!["config", "set", "--bad"],
            vec!["config", "set", "--bad", "k", "v"],
            vec!["config", "set", "k", "--bad", "v"],
            vec!["config", "set", "k", "v", "--bad"],
        ] {
            let os_args: Vec<OsString> = raw.iter().map(OsString::from).collect();
            assert!(
                compatible_parse_error(&os_args).is_none(),
                "{raw:?} should fall back to clap"
            );
        }

        let extra = compatible_parse_error(&[
            OsString::from("config"),
            OsString::from("set"),
            OsString::from("editor"),
            OsString::from("code"),
            OsString::from("extra"),
        ])
        .unwrap();
        assert!(extra.ends_with("unrecognized arguments: extra"), "{extra}");
    }

    #[test]
    fn parse_restore_lines_preserves_literal_cr_in_filenames() {
        let icon_pair = (PathBuf::from("/tmp/old"), PathBuf::from("/tmp/Icon\r"));
        let normal_pair = (PathBuf::from("/tmp/a.txt"), PathBuf::from("/tmp/b.txt"));
        let single_pairs = vec![icon_pair.clone()];
        let single_initial = format!("/tmp/old{SEPARATOR}/tmp/Icon\r\n");

        // Single entry unchanged with literal trailing CR.
        let parsed = parse_restore_lines(&single_pairs, &single_initial, &single_initial);
        assert_eq!(parsed, [format!("/tmp/old{SEPARATOR}/tmp/Icon\r")]);
        assert!(validate_partial_restore_lines(&single_pairs, &parsed).is_ok());

        // Multi-entry batch where user keeps both or deletes either row in LF or CRLF editor.
        let multi_pairs = vec![icon_pair, normal_pair];
        let multi_initial =
            format!("/tmp/old{SEPARATOR}/tmp/Icon\r\n/tmp/a.txt{SEPARATOR}/tmp/b.txt\n");
        let parsed_all = parse_restore_lines(&multi_pairs, &multi_initial, &multi_initial);
        assert_eq!(
            parsed_all,
            [
                format!("/tmp/old{SEPARATOR}/tmp/Icon\r"),
                format!("/tmp/a.txt{SEPARATOR}/tmp/b.txt"),
            ]
        );
        assert!(validate_partial_restore_lines(&multi_pairs, &parsed_all).is_ok());

        // Deleting the non-CR row in an LF editor leaves only the CR-ending row (`...\r\n`).
        let only_icon_lf = format!("/tmp/old{SEPARATOR}/tmp/Icon\r\n");
        let parsed_only_icon = parse_restore_lines(&multi_pairs, &multi_initial, &only_icon_lf);
        assert_eq!(
            parsed_only_icon,
            [format!("/tmp/old{SEPARATOR}/tmp/Icon\r")]
        );
        assert!(validate_partial_restore_lines(&multi_pairs, &parsed_only_icon).is_ok());

        // CRLF editor saving the non-CR row or double-CR icon row still parses cleanly.
        let only_normal_crlf = format!("/tmp/a.txt{SEPARATOR}/tmp/b.txt\r\n");
        let parsed_normal_crlf =
            parse_restore_lines(&multi_pairs, &multi_initial, &only_normal_crlf);
        assert_eq!(
            parsed_normal_crlf,
            [format!("/tmp/a.txt{SEPARATOR}/tmp/b.txt")]
        );
        assert!(validate_partial_restore_lines(&multi_pairs, &parsed_normal_crlf).is_ok());

        let both_crlf =
            format!("/tmp/old{SEPARATOR}/tmp/Icon\r\r\n/tmp/a.txt{SEPARATOR}/tmp/b.txt\r\n");
        let parsed_both_crlf = parse_restore_lines(&multi_pairs, &multi_initial, &both_crlf);
        assert_eq!(
            parsed_both_crlf,
            [
                format!("/tmp/old{SEPARATOR}/tmp/Icon\r"),
                format!("/tmp/a.txt{SEPARATOR}/tmp/b.txt"),
            ]
        );
        assert!(validate_partial_restore_lines(&multi_pairs, &parsed_both_crlf).is_ok());

        // Empty file returns empty list; altered line is rejected.
        assert!(parse_restore_lines(&multi_pairs, &multi_initial, "").is_empty());
        let altered = parse_restore_lines(
            &multi_pairs,
            &multi_initial,
            &format!("/tmp/old{SEPARATOR}/tmp/edited\r\n"),
        );
        assert!(validate_partial_restore_lines(&multi_pairs, &altered).is_err());
    }

    #[test]
    fn compatible_rename_parse_error_distinguishes_inline_values_from_flags() {
        let to_os = |slice: &[&str]| slice.iter().map(OsString::from).collect::<Vec<_>>();

        // Inline `--opt=val` values starting with `-` or `--` are explicit values, not missing args.
        for (argv, expected) in [
            (
                vec!["rename", "--path-type=--foo"],
                "argument --path-type: invalid choice: '--foo'",
            ),
            (
                vec!["rename", "--path-type=-r"],
                "argument --path-type: invalid choice: '-r'",
            ),
            (
                vec!["rename", "--path-type="],
                "argument --path-type: invalid choice: ''",
            ),
            (
                vec!["rename", "--sort-by=--foo"],
                "argument --sort-by: invalid choice: '--foo'",
            ),
            (
                vec!["rename", "--depth=--foo"],
                "argument --depth: invalid int value: '--foo'",
            ),
            (
                vec!["rename", "--timeout=--foo"],
                "argument --timeout: invalid float value: '--foo'",
            ),
            (
                vec!["rename", "--depth", "-1.5"],
                "argument --depth: invalid int value: '-1.5'",
            ),
            // Separate short/long flags report missing argument.
            (
                vec!["rename", "--path-type", "-r"],
                "argument --path-type: expected one argument",
            ),
            (
                vec!["rename", "--path-type", "-h"],
                "argument --path-type: expected one argument",
            ),
            (
                vec!["rename", "--sort-by", "-r"],
                "argument --sort-by: expected one argument",
            ),
            (
                vec!["rename", "--depth", "-r"],
                "argument --depth: expected one argument",
            ),
            (
                vec!["rename", "--timeout", "-r"],
                "argument --timeout: expected one argument",
            ),
            (
                vec!["rename", "--preset", "-r"],
                "argument --preset: expected one argument",
            ),
        ] {
            let msg = compatible_parse_error(&to_os(&argv)).unwrap_or_else(|| panic!("{argv:?}"));
            assert!(msg.contains(expected), "{argv:?}: {msg}");
        }

        // Inline `--preset=--foo` is accepted as the preset name, not treated as missing argument.
        assert!(compatible_parse_error(&to_os(&["rename", "--preset=--foo", "--bogus"])).is_none());
        // Negative numbers for `--depth` and `--timeout` are consumed as values, not missing args.
        assert!(compatible_parse_error(&to_os(&["rename", "--depth", "-1", "--bogus"])).is_none());
        assert!(
            compatible_parse_error(&to_os(&["rename", "--timeout", "-0.5", "--bogus"])).is_none()
        );
    }

    #[test]
    fn localize_parse_error_preserves_trailing_paren_without_choose_from() {
        let unrecognized = localize_parse_error_for_language(
            "usage: onomedit <子命令> ...\nonomedit: error: unrecognized arguments: foo)",
            Language::ZhCn,
        );
        assert!(unrecognized.ends_with("foo)"), "{unrecognized}");
        assert!(!unrecognized.ends_with("foo）"), "{unrecognized}");

        let choice = localize_parse_error_for_language(
            "usage: onomedit completion {bash,zsh,pwsh,fish,psc}\nonomedit completion: error: argument shell: invalid choice: 'bad)' (choose from 'bash', 'zsh', 'pwsh', 'fish', 'psc')",
            Language::ZhCn,
        );
        assert!(choice.contains("'bad)'"), "{choice}");
        assert!(
            choice.ends_with("（可选: 'bash', 'zsh', 'pwsh', 'fish', 'psc'）"),
            "{choice}"
        );
    }

    #[test]
    fn non_finite_editor_timeout_and_external_config_change_localize_cleanly() {
        let err = config::ConfigError::InvalidValue("editor_timeout must be a number".into());
        for raw in ["NaN", "inf", "-inf"] {
            let zh = compatible_config_set_error_for_language(
                "editor_timeout",
                raw,
                &err,
                Language::ZhCn,
            );
            assert_eq!(zh, "editor_timeout 必须是大于 0 的有限数值", "{raw}");
            let en = compatible_config_set_error_for_language(
                "editor_timeout",
                raw,
                &err,
                Language::EnUs,
            );
            assert_eq!(
                en, "editor_timeout must be a finite number greater than 0",
                "{raw}"
            );
        }
        assert_eq!(
            localize_config_validation_message_for_language(
                "editor_timeout must be a number",
                Language::ZhCn
            ),
            "等待超时必须是数字"
        );

        let ext_err = config::ConfigError::InvalidValue(
            "Configuration changed externally; reopen Settings before saving".into(),
        );
        assert_eq!(
            format_preset_apply_commit_error(&ext_err, Language::ZhCn),
            Some("配置文件已被外部修改，请重试")
        );
        assert_eq!(
            format_preset_apply_commit_error(&ext_err, Language::EnUs),
            Some("Configuration changed externally; retry the command")
        );
        assert_eq!(
            localize_config_validation_message_for_language(
                "Configuration changed externally; reopen Settings before saving",
                Language::ZhCn
            ),
            "配置文件已被外部修改，请重试"
        );
    }
}
