use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde::Deserialize;

#[cfg(windows)]
#[path = "support/restore_failure.rs"]
mod restore_failure;

#[cfg(windows)]
#[test]
fn restore_state_write_failure_reports_partial_completion_and_actual_moves() {
    let tools = tempfile::tempdir().unwrap();
    let editor = tools.path().join("partial-editor.exe");
    assert!(
        Command::new("rustc")
            .args(["--edition=2024", "-o"])
            .arg(&editor)
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/support/partial_editor.rs"
            ))
            .status()
            .unwrap()
            .success()
    );
    for args in [
        vec!["restore", "--yes"],
        vec!["restore", "--all", "--yes"],
        vec!["restore", "--partial"],
    ] {
        for (count, failed) in [(1, false), (3, false), (2, true)] {
            let root = tempfile::tempdir().unwrap();
            let config_dir = root.path().join("Onomedit");
            let logger = onomedit_core::journal::RenameLogger::new(config_dir.join("log"));
            let _lock = restore_failure::prepare(root.path(), &logger, count, failed);
            fs::write(config_dir.join("config.json"), serde_json::to_vec(&serde_json::json!({
                "language": "en-US", "editor": format!("\"{}\" keep", editor.display()), "multi_tab": false,
            })).unwrap()).unwrap();
            let before = fs::read(&logger.undo_path).unwrap();
            let output = run(&args, root.path(), None);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "{stdout}\n{stderr}");
            assert!(stdout.contains("Restore partially completed"), "{stdout}");
            assert!(stdout.contains(&format!("{count} succeeded")), "{stdout}");
            assert!(
                stderr.contains("undo state") && stderr.contains("Before retrying"),
                "{stderr}"
            );
            for index in 0..count {
                let old = root.path().join(format!("old-{index}"));
                let new = root.path().join(format!("new-{index}"));
                assert_eq!(
                    fs::read(&old).unwrap(),
                    format!("payload-{index}").as_bytes()
                );
                assert!(!new.exists());
                assert!(
                    stdout.contains(old.to_str().unwrap())
                        && stdout.contains(new.to_str().unwrap()),
                    "{stdout}"
                );
            }
            if failed {
                assert!(stderr.contains("Failed:"), "{stderr}");
                assert_eq!(
                    fs::read(root.path().join(format!("new-{count}"))).unwrap(),
                    b"replacement"
                );
            }
            assert_eq!(fs::read(&logger.undo_path).unwrap(), before);
        }
    }
}

#[derive(Debug, Deserialize)]
struct Fixture {
    cases: Vec<Case>,
    snapshots: Vec<Snapshot>,
    error_snapshots: Vec<ErrorSnapshot>,
    config_scenarios: Vec<ConfigScenario>,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    args: Vec<String>,
    stdin: Option<String>,
    exit_code: i32,
    stdout: Option<String>,
    stdout_windows: Option<String>,
    stderr: Option<String>,
    stderr_windows: Option<String>,
    #[serde(default)]
    stdout_contains: Vec<String>,
    #[serde(default)]
    stderr_contains: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Snapshot {
    name: String,
    args: Vec<String>,
    #[serde(default)]
    normalize_config_path: bool,
    #[serde(default)]
    normalize_editor: bool,
    stdout_len: usize,
    stdout_fnv1a64: String,
    stdout_windows_len: Option<usize>,
    stdout_windows_fnv1a64: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ErrorSnapshot {
    name: String,
    args: Vec<String>,
    exit_code: i32,
    stderr_len: usize,
    stderr_fnv1a64: String,
    stderr_windows_len: usize,
    stderr_windows_fnv1a64: String,
}

#[derive(Debug, Deserialize)]
struct ConfigScenario {
    name: String,
    initial: String,
    args: Vec<String>,
    normalize_config_path: bool,
    normalize_editor: bool,
    stdout_len: usize,
    stdout_fnv1a64: String,
    stdout_windows_len: usize,
    stdout_windows_fnv1a64: String,
    backup_equals_initial: bool,
    config_unchanged: bool,
}

fn fixture() -> Fixture {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests-rust/fixtures/cli.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn run(args: &[impl AsRef<std::ffi::OsStr>], config_root: &Path, stdin: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_onomedit-cli"));
    command
        .env("APPDATA", config_root)
        .env("HOME", config_root)
        .env("XDG_CONFIG_HOME", config_root);
    run_command(command.args(args), stdin)
}

fn run_command(command: &mut Command, stdin: Option<&str>) -> Output {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    if let Some(input) = stdin {
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    drop(child.stdin.take());
    child.wait_with_output().unwrap()
}

fn localized_config(root: &Path, language: &str, extra: serde_json::Value) -> PathBuf {
    let directory = if cfg!(target_os = "macos") {
        root.join("Library/Application Support/Onomedit")
    } else {
        root.join("Onomedit")
    };
    fs::create_dir_all(&directory).unwrap();
    let mut config = serde_json::json!({"language": language, "editor": "configured-editor"});
    config
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    fs::write(
        directory.join("config.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    directory
}

#[test]
fn history_clear_confirms_cancels_handles_eof_and_supports_yes() {
    for (language, prompt, cancelled, success) in [
        (
            "zh-CN",
            "将清除当前及轮转历史日志、错误日志、身份侧车和撤销/恢复数据。确认继续? [y/N]",
            "已取消清空历史",
            "历史记录已清空",
        ),
        (
            "en-US",
            "This clears current and rotated history logs, error logs, the identity sidecar, and undo/restore data. Continue? [y/N]",
            "History clear cancelled",
            "History cleared",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let config_dir = localized_config(root.path(), language, serde_json::json!({}));
        let log_dir = config_dir.join("log");
        fs::create_dir_all(&log_dir).unwrap();
        fs::write(log_dir.join("last.log"), "old<-->new\n").unwrap();

        let cancelled_output = run(&["history", "clear"], root.path(), Some("n\n"));
        assert_eq!(cancelled_output.status.code(), Some(0));
        assert!(String::from_utf8_lossy(&cancelled_output.stdout).contains(prompt));
        assert!(String::from_utf8_lossy(&cancelled_output.stdout).contains(cancelled));
        assert!(log_dir.join("last.log").exists());

        let eof_output = run(&["history", "clear"], root.path(), None);
        assert_eq!(eof_output.status.code(), Some(0));
        assert!(String::from_utf8_lossy(&eof_output.stdout).contains(cancelled));
        assert!(log_dir.join("last.log").exists());

        let yes_output = run(&["history", "clear", "--yes"], root.path(), None);
        assert_eq!(yes_output.status.code(), Some(0));
        assert!(String::from_utf8_lossy(&yes_output.stdout).contains(success));
        assert!(!log_dir.join("last.log").exists());
    }
}

#[test]
fn history_and_history_all_keep_existing_behavior() {
    let root = tempfile::tempdir().unwrap();
    let config_dir = localized_config(root.path(), "en-US", serde_json::json!({}));
    let log_dir = config_dir.join("log");
    fs::create_dir_all(&log_dir).unwrap();
    fs::write(log_dir.join("last.log"), "recent<-->rename\n").unwrap();
    fs::write(
        log_dir.join("history.log"),
        "older<-->rename\nrecent<-->rename\n",
    )
    .unwrap();

    let recent = run(&["history"], root.path(), None);
    let all = run(&["history", "--all"], root.path(), None);
    assert_eq!(
        String::from_utf8_lossy(&recent.stdout).trim(),
        "recent<-->rename"
    );
    assert_eq!(
        String::from_utf8_lossy(&all.stdout)
            .replace("\r\n", "\n")
            .trim(),
        "older<-->rename\nrecent<-->rename"
    );
}

#[test]
fn localized_parser_errors_cover_compatibility_and_clap_fallback_without_rewriting_values() {
    for (language, usage, error, unknown, missing, choice) in [
        (
            "zh-CN",
            "用法:",
            "错误:",
            "未知子命令",
            "缺少必填参数",
            "无效选项",
        ),
        (
            "en-US",
            "usage:",
            "error:",
            "invalid choice",
            "the following arguments are required",
            "invalid choice",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        localized_config(root.path(), language, serde_json::json!({}));
        for (args, detail, preserved) in [
            (vec!["未知-command"], unknown, "未知-command"),
            (vec!["completion"], missing, "shell"),
            (vec!["config", "set", "editor"], missing, "value"),
            (
                vec!["rename", "--path-type", "bad-错误-value"],
                choice,
                "bad-错误-value",
            ),
            (
                vec!["rename", "--path-type=bad-错误-value"],
                choice,
                "bad-错误-value",
            ),
            (
                vec!["rename", "--bogus-错误"],
                if language == "en-US" {
                    "unrecognized arguments"
                } else {
                    "无法识别的参数"
                },
                "--bogus-错误",
            ),
        ] {
            let output = run(&args, root.path(), None);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
            assert!(output.stdout.is_empty());
            for text in [usage, error, detail, preserved] {
                assert!(stderr.contains(text), "{args:?} omitted {text}: {stderr}");
            }
            if language == "en-US" {
                assert!(
                    !stderr.contains("<子命令>") && !stderr.contains("<操作>"),
                    "{stderr}"
                );
            }
        }
        let output = run(&["help", "unknown-topic"], root.path(), None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains(if language == "en-US" {
            "Unknown command: unknown-topic"
        } else {
            "未知子命令: unknown-topic"
        }));
        let output = run(
            &["config", "set", "editor_timeout", "not-a-number"],
            root.path(),
            None,
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains(if language == "en-US" {
            "Configuration value editor_timeout must be a number: 'not-a-number'"
        } else {
            "配置项 editor_timeout 需要数值: 'not-a-number'"
        }));

        let unknown_command = run(&["bogus"], root.path(), None);
        let stderr = String::from_utf8_lossy(&unknown_command.stderr);
        assert_eq!(unknown_command.status.code(), Some(2));
        assert!(
            stderr.contains(if language == "en-US" {
                "invalid choice: 'bogus'"
            } else {
                "未知子命令: 'bogus'"
            }),
            "{stderr}"
        );
        assert!(
            !stderr.contains("无效选项")
                || language == "zh-CN" && !stderr.contains("未知子命令: 无效选项"),
            "{stderr}"
        );
        let output = run(&["config", "bogus"], root.path(), None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2));
        if language == "en-US" {
            assert!(!stderr.contains("<操作>"), "{stderr}");
            assert!(
                stderr.contains("argument <action>: invalid choice:"),
                "{stderr}"
            );
        }
    }
}

#[test]
fn config_set_validation_errors_match_localized_python_input_semantics() {
    for (language, expected) in [
        (
            "zh-CN",
            [
                "错误: 配置项 subdirs_depth 需要整数值: 'abc'",
                "错误: 配置项 editor_timeout 需要数值: 'bad'",
                "错误: 配置项 auto_rules 需要有效 JSON: '{bad'",
                "错误: 配置项 shell_props 需要有效 JSON: '{bad'",
                "错误: auto_rules 包含无效规则: 未知规则种类: unknown; 原始 JSON: [{\"kind\":\"unknown\"}]",
                "错误: auto_rules 包含无效规则: 未知插入位置: middle; 原始 JSON: [{\"kind\":\"insert\",\"insert_at\":\"middle\"}]",
                "错误: auto_rules 包含无效规则: 未知作用字段: unknown; 原始 JSON: [{\"scope\":\"unknown\"}]",
            ],
        ),
        (
            "en-US",
            [
                "Error: Configuration value subdirs_depth must be an integer: 'abc'",
                "Error: Configuration value editor_timeout must be a number: 'bad'",
                "Error: Configuration value auto_rules must be valid JSON: '{bad'",
                "Error: Configuration value shell_props must be valid JSON: '{bad'",
                "Error: auto_rules contains an invalid rule: Unknown rule kind: unknown; original JSON: [{\"kind\":\"unknown\"}]",
                "Error: auto_rules contains an invalid rule: Unknown insertion position: middle; original JSON: [{\"kind\":\"insert\",\"insert_at\":\"middle\"}]",
                "Error: auto_rules contains an invalid rule: Unknown rule scope: unknown; original JSON: [{\"scope\":\"unknown\"}]",
            ],
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        localized_config(root.path(), language, serde_json::json!({}));
        let cases = [
            ("subdirs_depth", "abc"),
            ("editor_timeout", "bad"),
            ("auto_rules", "{bad"),
            ("shell_props", "{bad"),
            ("auto_rules", r#"[{"kind":"unknown"}]"#),
            ("auto_rules", r#"[{"kind":"insert","insert_at":"middle"}]"#),
            ("auto_rules", r#"[{"scope":"unknown"}]"#),
        ];
        for ((key, raw), expected) in cases.into_iter().zip(expected) {
            let output = run(&["config", "set", key, raw], root.path(), None);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{key}={raw}: {stderr}");
            assert!(output.stdout.is_empty());
            assert_eq!(stderr.trim_end(), expected, "{key}={raw}");
        }
    }
}

#[test]
fn chinese_completion_choice_preserves_clap_phrases_inside_the_user_value() {
    let root = tempfile::tempdir().unwrap();
    localized_config(root.path(), "zh-CN", serde_json::json!({}));
    let value = "invalid choice argument usage: error:";
    let output = run(&["completion", value], root.path(), None);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains(value), "user value was changed: {stderr}");
    assert!(stderr.contains("无效选项"), "{stderr}");
    assert!(stderr.contains("用法:"), "{stderr}");
    assert!(stderr.contains("错误:"), "{stderr}");
}

#[test]
fn rule_validation_errors_are_localized_in_both_languages_and_preserve_values() {
    for (language, kind_error, insert_error) in [
        (
            "en-US",
            "Unknown rule kind: unknown",
            "Unknown insertion position: middle",
        ),
        ("zh-CN", "未知规则种类: unknown", "未知插入位置: middle"),
    ] {
        let root = tempfile::tempdir().unwrap();
        localized_config(root.path(), language, serde_json::json!({}));

        for (value, expected) in [
            (r#"[{"kind":"unknown"}]"#, kind_error),
            (
                r#"[{"kind":"insert","insert":"x","insert_at":"middle"}]"#,
                insert_error,
            ),
        ] {
            let output = run(&["config", "set", "auto_rules", value], root.path(), None);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{stderr}");
            assert!(stderr.contains(expected), "{stderr}");
            assert_eq!(
                stderr
                    .chars()
                    .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch)),
                language == "zh-CN",
                "{stderr}"
            );
        }
    }
}

#[test]
fn localized_business_errors_and_config_validation_preserve_dynamic_content() {
    for (language, no_files, excluded, boolean, depth, timeout) in [
        (
            "en-US",
            "No files to process (paths do not exist or the clipboard is empty)",
            "No files remain after applying exclusion rules",
            "expected a boolean (true/false/1/0)",
            "subdirs_depth must be an integer >= 0",
            "editor_timeout must be a finite number greater than 0",
        ),
        (
            "zh-CN",
            "没有可处理的文件",
            "应用排除规则后没有可处理的文件",
            "需要布尔值",
            "subdirs_depth 必须是大于或等于 0 的整数",
            "editor_timeout 必须是大于 0 的有限数值",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        localized_config(root.path(), language, serde_json::json!({}));
        let file = root.path().join("错误-file.txt");
        fs::write(&file, "payload").unwrap();
        for (args, expected) in [
            (vec!["rename", "missing-path", "--no-editor"], no_files),
            (
                vec![
                    "rename",
                    file.to_str().unwrap(),
                    "--no-editor",
                    "--exclude",
                    "f",
                ],
                excluded,
            ),
            (vec!["config", "set", "open_editor", "bad"], boolean),
            (vec!["config", "set", "subdirs_depth", "-1"], depth),
            (vec!["config", "set", "editor_timeout", "0"], timeout),
        ] {
            let output = run(&args, root.path(), None);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{args:?}: {stderr}");
            assert!(stderr.contains(expected), "{args:?}: {stderr}");
            if args.get(2) == Some(&"open_editor") {
                assert!(stderr.contains("'bad'"), "{stderr}");
            }
        }
        let path_type = run(&["config", "set", "path_type", "bad"], root.path(), None);
        let stderr = String::from_utf8_lossy(&path_type.stderr);
        assert_eq!(path_type.status.code(), Some(1));
        assert!(
            stderr.contains(if language == "en-US" {
                "path_type 'bad' is not supported; choose from: full, name, stem, ext"
            } else {
                "path_type 'bad' 不受支持；可选值: full, name, stem, ext"
            }),
            "{stderr}"
        );
        let sort_by = run(&["config", "set", "sort_by", "bad"], root.path(), None);
        let stderr = String::from_utf8_lossy(&sort_by.stderr);
        assert_eq!(sort_by.status.code(), Some(1));
        assert!(stderr.contains(if language == "en-US" {
            "sort_by 'bad' is not supported; choose from: default, name, path, mtime, ctime, size"
        } else {
            "sort_by 'bad' 不受支持；可选值: default, name, path, mtime, ctime, size"
        }), "{stderr}");
        localized_config(
            root.path(),
            language,
            serde_json::json!({"editor":"missing-错误-editor"}),
        );
        let output = run(&["rename", file.to_str().unwrap()], root.path(), None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr.contains("missing-错误-editor"), "{stderr}");
        assert!(
            stderr.contains(if language == "en-US" {
                "Executable not found: 'missing-错误-editor'; check PATH or configure the full editor path"
            } else {
                "找不到可执行文件: 'missing-错误-editor'，请检查 PATH 或配置编辑器完整路径"
            }),
            "{stderr}"
        );
    }
}

#[test]
fn localized_completion_covers_all_shell_comments_descriptions_and_labels() {
    for language in ["zh-CN", "en-US"] {
        let root = tempfile::tempdir().unwrap();
        localized_config(root.path(), language, serde_json::json!({}));
        for shell in ["bash", "zsh", "pwsh", "fish", "psc"] {
            let output = run(&["completion", shell], root.path(), None);
            let script = String::from_utf8(output.stdout).unwrap();
            assert!(output.status.success() && output.stderr.is_empty());
            assert!(!script.contains('\r') && !script.contains("@@"), "{shell}");
            let registration = match shell {
                "bash" => {
                    "complete -o default -F _onomedit onomedit onomedit.exe onomedit-cli onomedit-cli.exe"
                }
                "zsh" => "#compdef onomedit onomedit-cli\n",
                "fish" => "complete -c onomedit-cli -w onomedit\n",
                "pwsh" | "psc" => {
                    "-CommandName onomedit, onomedit.exe, onomedit-cli, onomedit-cli.exe"
                }
                _ => unreachable!(),
            };
            assert!(script.contains(registration), "{shell}: {script}");
            if language == "en-US" {
                assert!(
                    !script
                        .chars()
                        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch)),
                    "{shell}: {script}"
                );
            } else {
                assert!(script.contains("生成"), "{shell}");
            }
        }
    }
}

#[test]
fn localized_cli_progress_restore_pipes_and_gui_keep_streams_and_exit_codes() {
    for (
        language,
        dry_run,
        empty_restore,
        entry_count,
        prompt,
        cancelled,
        no_args_error,
        gui_error,
        pipe_error,
    ) in [
        (
            "zh-CN",
            "（dry-run 预览，共 1 项，未执行）",
            "没有可恢复的记录",
            "本次将恢复 1 条记录",
            "确认执行恢复? [y/N]",
            "已取消恢复",
            "错误: 当前为 CLI-only",
            "CLI-only",
            "管道未提供任何路径",
        ),
        (
            "en-US",
            "(dry-run preview: 1 items; not applied)",
            "Nothing to restore",
            "Entries to restore: 1",
            "Proceed with restore? [y/N]",
            "Restore cancelled",
            "Error: this CLI-only build",
            "this build does not include the GUI",
            "stdin did not provide any paths",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let config_dir = localized_config(root.path(), language, serde_json::json!({}));
        let source = root.path().join("dynamic-source.txt");
        fs::write(&source, "payload").unwrap();

        let preview = run(
            &[
                "rename",
                source.to_str().unwrap(),
                "--no-editor",
                "--dry-run",
            ],
            root.path(),
            None,
        );
        assert_eq!(preview.status.code(), Some(0));
        assert!(preview.stderr.is_empty());
        assert!(String::from_utf8_lossy(&preview.stdout).contains(dry_run));

        let empty = run(&["restore", "--yes"], root.path(), None);
        assert_eq!(empty.status.code(), Some(0));
        assert!(empty.stderr.is_empty());
        assert!(String::from_utf8_lossy(&empty.stdout).contains(empty_restore));

        fs::create_dir_all(config_dir.join("log")).unwrap();
        fs::write(
            config_dir.join("log/last.log"),
            format!(
                "{}<-->{}\n",
                root.path().join("old-name").display(),
                root.path().join("new-name").display()
            ),
        )
        .unwrap();
        let cancelled_restore = run(&["restore"], root.path(), Some("n\n"));
        assert_eq!(cancelled_restore.status.code(), Some(0));
        assert!(cancelled_restore.stderr.is_empty());
        let stdout = String::from_utf8_lossy(&cancelled_restore.stdout);
        for expected in [entry_count, prompt, cancelled] {
            assert!(stdout.contains(expected), "{language}: {stdout}");
        }

        let piped_empty = run(&["rename"], root.path(), Some(""));
        assert_eq!(piped_empty.status.code(), Some(1));
        assert!(piped_empty.stdout.is_empty());
        assert!(String::from_utf8_lossy(&piped_empty.stderr).contains(pipe_error));

        let no_args = run(&Vec::<&str>::new(), root.path(), None);
        assert_eq!(no_args.status.code(), Some(1));
        assert!(no_args.stdout.is_empty());
        assert!(String::from_utf8_lossy(&no_args.stderr).contains(no_args_error));
        let gui = run(&["gui"], root.path(), None);
        assert_eq!(gui.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&gui.stderr).contains(gui_error));

        let editor_set = run(&["config", "set-editor", "my-editor"], root.path(), None);
        assert_eq!(editor_set.status.code(), Some(0));
        assert!(editor_set.stderr.is_empty());
        assert!(
            String::from_utf8_lossy(&editor_set.stdout).contains(if language == "en-US" {
                "Editor set to: my-editor"
            } else {
                "编辑器已设置为: my-editor"
            })
        );
    }
}

#[test]
fn english_help_retains_examples_sort_choices_exclusion_and_restore_details() {
    let root = tempfile::tempdir().unwrap();
    localized_config(root.path(), "en-US", serde_json::json!({}));
    for (topic, required) in [
        (
            "rename",
            vec![
                "mtime",
                "ctime",
                r#"${date(taken_at, "yyyyMMdd")}-${stem}"#,
                r#"${date(mtime, "yyyyMMdd")}-${stem}"#,
                "taken_at falls back to mtime",
                "readonly",
                "exclude.*",
                "Examples:",
                "paths",
                "descending",
            ],
        ),
        (
            "completion",
            vec![
                "completion fish >",
                "completion psc",
                "Supported shells: bash, zsh, pwsh, fish, and psc.",
                "onomedit-cli",
            ],
        ),
        ("restore", vec!["--all", "--partial", "--yes", "Examples:"]),
    ] {
        let output = run(&["help", topic], root.path(), None);
        assert!(output.status.success() && output.stderr.is_empty());
        let stdout = String::from_utf8_lossy(&output.stdout);
        for text in required {
            assert!(stdout.contains(text), "{topic} omitted {text}: {stdout}");
        }
    }
}

#[test]
fn partial_restore_only_deletes_rows_and_preserves_normal_editor_line_counts() {
    let tools = tempfile::tempdir().unwrap();
    let editor = tools
        .path()
        .join(format!("partial_editor{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new("rustc")
        .args(["--edition=2024", "-o"])
        .arg(&editor)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/support/partial_editor.rs"
        ))
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    for (mode, expected_count, success) in [
        ("one", 1, true),
        ("atomic-one", 1, true),
        ("bom-one", 1, true),
        ("empty", 0, true),
        ("keep", 2, true),
        ("add", 0, false),
        ("duplicate", 0, false),
        ("alter", 0, false),
        ("separator", 0, false),
        ("invalid", 0, false),
        ("blank", 0, false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let edit_dir = root.path().join("edit-temp");
        fs::create_dir(&edit_dir).unwrap();
        let config_root = root.path().join("config");
        let config_dir = if cfg!(target_os = "macos") {
            config_root.join("Library/Application Support/Onomedit")
        } else {
            config_root.join("Onomedit")
        };
        fs::create_dir_all(config_dir.join("log")).unwrap();
        fs::write(
            config_dir.join("config.json"),
            serde_json::to_vec(&serde_json::json!({
                "language": "en-US", "editor": format!("\"{}\" {mode}", editor.display()),
                "multi_tab": false,
                "temp_dir": edit_dir.to_str().unwrap(),
            }))
            .unwrap(),
        )
        .unwrap();
        let old = [root.path().join("old-a"), root.path().join("old-b")];
        let new = [root.path().join("new-a"), root.path().join("new-b")];
        for path in &new {
            fs::write(path, "payload").unwrap();
        }
        let log = format!(
            "{}<-->{}\n{}<-->{}\n",
            old[0].display(),
            new[0].display(),
            old[1].display(),
            new[1].display()
        );
        fs::write(config_dir.join("log/last.log"), &log).unwrap();
        let output = run(&["restore", "--partial", "--all"], &config_root, None);
        assert_eq!(
            fs::read_dir(&edit_dir).unwrap().count(),
            0,
            "{mode}: temporary files leaked"
        );
        assert_eq!(
            output.status.success(),
            success,
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            !stdout.contains("Proceed with restore?"),
            "{mode}: {stdout}"
        );
        assert_eq!(
            old.iter().filter(|path| path.exists()).count(),
            expected_count,
            "{mode}"
        );
        assert_eq!(
            new.iter().filter(|path| path.exists()).count(),
            2 - expected_count,
            "{mode}"
        );
        assert_eq!(
            fs::read_to_string(config_dir.join("log/last.log")).unwrap(),
            log,
            "{mode}: restore changed the forward log"
        );
    }

    let root = tempfile::tempdir().unwrap();
    let config_root = root.path().join("config");
    let config_dir = if cfg!(target_os = "macos") {
        config_root.join("Library/Application Support/Onomedit")
    } else {
        config_root.join("Onomedit")
    };
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(
        config_dir.join("config.json"),
        serde_json::to_vec(&serde_json::json!({
            "editor": format!("\"{}\" one", editor.display()), "multi_tab": false,
            "expand_subdirs": false,
        }))
        .unwrap(),
    )
    .unwrap();
    let a = root.path().join("a.txt");
    let b = root.path().join("b.txt");
    fs::write(&a, "A").unwrap();
    fs::write(&b, "B").unwrap();
    let output = run(
        &["rename", a.to_str().unwrap(), b.to_str().unwrap()],
        &config_root,
        None,
    );
    assert!(!output.status.success());
    assert_eq!(fs::read(a).unwrap(), b"A");
    assert_eq!(fs::read(b).unwrap(), b"B");
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[test]
fn absolute_cli_edit_move_and_restore_from_another_directory() {
    let dir = tempfile::tempdir().unwrap();
    let origin = dir.path().join("source");
    let config_root = dir.path().join("config");
    let config_dir = if cfg!(target_os = "macos") {
        config_root.join("Library/Application Support/Onomedit")
    } else {
        config_root.join("Onomedit")
    };
    fs::create_dir(&origin).unwrap();
    fs::create_dir_all(&config_dir).unwrap();
    let source = origin.join("original.txt");
    let target = dir.path().join("archive/first file.txt");
    fs::write(&source, "payload").unwrap();

    let fake_editor = dir
        .path()
        .join(format!("fake editor{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new("rustc")
        .args(["--edition=2024", "-o"])
        .arg(&fake_editor)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/onomedit-platform/tests/support/fake_editor.rs"
        ))
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let config = serde_json::to_vec(&serde_json::json!({
        "language": "en-US",
        "editor": format!("\"{}\" set 1 \"{}\"", fake_editor.display(), target.display()),
        "path_type": "full",
    }))
    .unwrap();
    let config_path = config_dir.join("config.json");
    fs::write(&config_path, &config).unwrap();
    let cli = |cwd: &Path, args: &[&str], stdin| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_onomedit-cli"));
        command
            .current_dir(cwd)
            .args(args)
            .env("APPDATA", &config_root)
            .env("XDG_CONFIG_HOME", &config_root)
            .env("HOME", &config_root);
        run_command(&mut command, stdin)
    };
    let invalid = cli(
        &origin,
        &["rename", "--absolute", "--path-type", "stem"],
        None,
    );
    assert_eq!(invalid.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("--absolute requires the full path type")
    );
    let preview = cli(
        &origin,
        &["rename", "--absolute", "--dry-run"],
        Some("original.txt\n"),
    );
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    let stdout = String::from_utf8_lossy(&preview.stdout);
    assert!(stdout.contains(source.to_str().unwrap()), "{stdout}");
    let target_text = target
        .to_str()
        .unwrap()
        .replace('/', std::path::MAIN_SEPARATOR_STR);
    assert!(stdout.contains(&target_text), "{stdout}");
    assert!(!target.parent().unwrap().exists());
    assert!(!config_dir.join("log").exists());

    let applied = cli(&origin, &["rename", "--absolute", "original.txt"], None);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "payload");
    let restored = cli(dir.path(), &["restore", "--yes"], None);
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );
    assert_eq!(fs::read_to_string(&source).unwrap(), "payload");
    assert!(!target.exists());
    assert_eq!(fs::read(config_path).unwrap(), config);

    // Ordinary full mode keeps the relative source in history, but undo must
    // resolve it against the original directory, including after archival.
    for archive in [false, true] {
        let applied = cli(&origin, &["rename", "original.txt"], None);
        assert!(applied.status.success(), "{applied:?}");
        assert_eq!(fs::read(&target).unwrap(), b"payload");
        let logger = onomedit_core::journal::RenameLogger::new(config_dir.join("log"));
        assert_eq!(
            logger.read_last(),
            [(PathBuf::from("original.txt"), target.clone())]
        );
        if archive {
            logger.begin_session().unwrap();
            let saved = origin.join("saved.txt");
            fs::rename(&target, &saved).unwrap();
            fs::write(&target, b"replacement").unwrap();
            let rejected = cli(dir.path(), &["restore", "--all", "--yes"], None);
            assert!(!rejected.status.success(), "{rejected:?}");
            assert_eq!(fs::read(&target).unwrap(), b"replacement");
            assert!(!source.exists() && !dir.path().join("original.txt").exists());
            assert_eq!(logger.snapshot(true).unwrap().entries().len(), 1);
            fs::remove_file(&target).unwrap();
            fs::rename(&saved, &target).unwrap();
        }
        let restored = cli(dir.path(), &["restore", "--yes"], None);
        assert!(restored.status.success(), "{restored:?}");
        assert_eq!(fs::read(&source).unwrap(), b"payload");
        assert!(!dir.path().join("original.txt").exists());
        assert!(!target.exists());
        assert!(logger.snapshot(true).unwrap().entries().is_empty());
    }
}

fn fnv1a64(data: &[u8]) -> String {
    let mut value = 0xcbf2_9ce4_8422_2325_u64;
    for byte in data {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{value:016x}")
}

fn normalize_snapshot_stdout(
    stdout: Vec<u8>,
    config_root: &Path,
    normalize_config_path: bool,
    normalize_editor: bool,
) -> String {
    let mut stdout = String::from_utf8(stdout).unwrap();
    if normalize_config_path {
        let config_path = config_root.join("Onomedit").join("config.json");
        let config_path = config_path.to_string_lossy();
        assert!(stdout.contains(config_path.as_ref()));
        stdout = stdout.replace(config_path.as_ref(), "<CONFIG_PATH>");
    }
    if normalize_editor {
        let prefix = "  \"editor\": ";
        let value_start = stdout.find(prefix).expect("editor line") + prefix.len();
        let line_end = value_start
            + stdout[value_start..]
                .find('\n')
                .expect("editor line terminator");
        let value_end = value_start
            + stdout[value_start..line_end]
                .rfind(',')
                .expect("editor value terminator");
        stdout.replace_range(value_start..value_end, "\"<EDITOR>\"");
    }
    stdout
}

#[test]
fn shared_cli_golden_cases_match() {
    for case in fixture().cases {
        let directory = tempfile::tempdir().unwrap();
        let output = run(
            &case.args,
            &directory.path().join("config"),
            case.stdin.as_deref(),
        );
        assert_eq!(
            output.status.code(),
            Some(case.exit_code),
            "{} code",
            case.name
        );
        let expected_stdout = if cfg!(windows) {
            case.stdout_windows.as_ref().or(case.stdout.as_ref())
        } else {
            case.stdout.as_ref()
        };
        let expected_stderr = if cfg!(windows) {
            case.stderr_windows.as_ref().or(case.stderr.as_ref())
        } else {
            case.stderr.as_ref()
        };
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        if let Some(expected) = expected_stdout {
            assert_eq!(stdout, expected.as_str(), "{} stdout", case.name);
        }
        if let Some(expected) = expected_stderr {
            assert_eq!(stderr, expected.as_str(), "{} stderr", case.name);
        }
        for value in case.stdout_contains {
            assert!(
                stdout.contains(&value),
                "{} stdout omitted {value:?}",
                case.name
            );
        }
        for value in case.stderr_contains {
            assert!(
                stderr.contains(&value),
                "{} stderr omitted {value:?}",
                case.name
            );
        }
    }
}

#[test]
fn shared_cli_byte_snapshots_match() {
    for snapshot in fixture().snapshots {
        let directory = tempfile::tempdir().unwrap();
        let config_root = directory.path().join("config");
        let output = run(&snapshot.args, &config_root, None);
        assert_eq!(output.status.code(), Some(0), "{} code", snapshot.name);
        assert!(output.stderr.is_empty(), "{} stderr", snapshot.name);

        let stdout = normalize_snapshot_stdout(
            output.stdout,
            &config_root,
            snapshot.normalize_config_path,
            snapshot.normalize_editor,
        );
        let bytes = stdout.as_bytes();
        let expected_len = if cfg!(windows) {
            snapshot.stdout_windows_len.unwrap_or(snapshot.stdout_len)
        } else {
            snapshot.stdout_len
        };
        let expected_hash = if cfg!(windows) {
            snapshot
                .stdout_windows_fnv1a64
                .as_deref()
                .unwrap_or(&snapshot.stdout_fnv1a64)
        } else {
            &snapshot.stdout_fnv1a64
        };
        assert_eq!(bytes.len(), expected_len, "{} byte length", snapshot.name);
        assert_eq!(fnv1a64(bytes), expected_hash, "{} bytes", snapshot.name);
    }
}

#[test]
fn shared_cli_error_byte_snapshots_match() {
    for snapshot in fixture().error_snapshots {
        let directory = tempfile::tempdir().unwrap();
        let output = run(&snapshot.args, &directory.path().join("config"), None);
        assert_eq!(
            output.status.code(),
            Some(snapshot.exit_code),
            "{} code",
            snapshot.name
        );
        assert!(output.stdout.is_empty(), "{} stdout", snapshot.name);
        let expected_len = if cfg!(windows) {
            snapshot.stderr_windows_len
        } else {
            snapshot.stderr_len
        };
        let expected_hash = if cfg!(windows) {
            &snapshot.stderr_windows_fnv1a64
        } else {
            &snapshot.stderr_fnv1a64
        };
        let mut normalized_lf = Vec::new();
        let mut index = 0;
        while index < output.stderr.len() {
            if output.stderr[index..].starts_with(b"\r\n") {
                normalized_lf.push(b'\n');
                index += 2;
            } else {
                normalized_lf.push(output.stderr[index]);
                index += 1;
            }
        }
        assert_eq!(
            output.stderr.len(),
            expected_len,
            "{} stderr byte length: {:?}",
            snapshot.name,
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fnv1a64(&output.stderr),
            expected_hash.as_str(),
            "{} stderr bytes: {:?} ({:02x?}), LF {} {}",
            snapshot.name,
            String::from_utf8_lossy(&output.stderr),
            output.stderr,
            normalized_lf.len(),
            fnv1a64(&normalized_lf)
        );
    }
}

#[test]
fn shared_cli_config_file_scenarios_match() {
    for scenario in fixture().config_scenarios {
        let directory = tempfile::tempdir().unwrap();
        let config_root = directory.path().join("config");
        let config_path = config_root.join("Onomedit").join("config.json");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(&config_path, scenario.initial.as_bytes()).unwrap();

        let output = run(&scenario.args, &config_root, None);
        assert_eq!(output.status.code(), Some(0), "{} code", scenario.name);
        assert!(output.stderr.is_empty(), "{} stderr", scenario.name);
        let stdout = normalize_snapshot_stdout(
            output.stdout,
            &config_root,
            scenario.normalize_config_path,
            scenario.normalize_editor,
        );
        let expected_len = if cfg!(windows) {
            scenario.stdout_windows_len
        } else {
            scenario.stdout_len
        };
        let expected_hash = if cfg!(windows) {
            &scenario.stdout_windows_fnv1a64
        } else {
            &scenario.stdout_fnv1a64
        };
        assert_eq!(
            stdout.len(),
            expected_len,
            "{} stdout length",
            scenario.name
        );
        assert_eq!(
            fnv1a64(stdout.as_bytes()),
            expected_hash.as_str(),
            "{} stdout bytes",
            scenario.name
        );

        let backup = config_path.with_extension("json.bak");
        assert_eq!(
            backup.exists(),
            scenario.backup_equals_initial,
            "{} backup presence",
            scenario.name
        );
        if scenario.backup_equals_initial {
            assert_eq!(fs::read(&backup).unwrap(), scenario.initial.as_bytes());
            serde_json::from_slice::<serde_json::Value>(&fs::read(&config_path).unwrap()).unwrap();
        }
        if scenario.config_unchanged {
            assert_eq!(fs::read(&config_path).unwrap(), scenario.initial.as_bytes());
        }
    }
}

#[test]
fn cli_only_entrypoints_report_gui_is_unavailable() {
    let directory = tempfile::tempdir().unwrap();
    for args in [Vec::<&str>::new(), vec!["gui"]] {
        let output = run(&args, directory.path(), None);
        assert_eq!(output.status.code(), Some(1));
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .contains("CLI-only")
        );
    }
}

#[test]
fn recursive_rename_matches_reports_independently_of_depth_without_saving_config() {
    for flag in ["-r", "--recursive"] {
        let directory = tempfile::tempdir().unwrap();
        let config_root = directory.path().join("config");
        let root = directory.path().join("test_files");
        let sub = root.join("subdir").join("nested");
        fs::create_dir_all(&sub).unwrap();
        let reports = [root.join("report1.docx"), sub.join("report2.docx")];
        let other = sub.join("other.docx");
        for path in reports.iter().chain([&other]) {
            fs::write(path, "original").unwrap();
        }
        assert!(
            run(&["config", "set", "editor", "nvim"], &config_root, None)
                .status
                .success()
        );
        let config_path = config_root.join("Onomedit/config.json");
        let config_before = fs::read(&config_path).unwrap();
        let pattern = root.join("report*.docx").to_string_lossy().into_owned();
        let output = run(
            &[
                "rename",
                &pattern,
                flag,
                "--no-editor",
                "--dry-run",
                "--depth",
                "0",
            ],
            &config_root,
            None,
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        for report in &reports {
            assert!(stdout.contains(report.to_str().unwrap()), "{stdout}");
        }
        assert!(!stdout.contains(other.to_str().unwrap()));
        for path in reports.iter().chain([&other]) {
            assert_eq!(fs::read_to_string(path).unwrap(), "original");
        }
        assert_eq!(fs::read(&config_path).unwrap(), config_before);
    }
}

#[test]
fn rename_globs_and_depth_select_the_expected_paths() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("files");
    let config_root = directory.path().join("config");
    fs::create_dir_all(root.join("sub/deep")).unwrap();
    for path in ["root.txt", "notes.md", "sub/one.txt", "sub/deep/two.txt"] {
        fs::write(root.join(path), "original").unwrap();
    }

    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_onomedit-cli"));
        command
            .current_dir(&root)
            .env("APPDATA", &config_root)
            .env("XDG_CONFIG_HOME", &config_root)
            .env("HOME", &config_root);
        command
    };
    let check = |args: &[&str], expected: &[&str]| {
        let output = run_command(
            command()
                .args(["rename", "--no-editor", "--dry-run"])
                .args(args),
            None,
        );
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        let mut paths: Vec<_> = stdout
            .lines()
            .filter_map(|line| line.split_once("  →  "))
            .map(|(path, _)| {
                let path = Path::new(path);
                path.strip_prefix(".").unwrap_or(path)
            })
            .collect();
        paths.sort();
        let mut expected: Vec<_> = expected.iter().map(Path::new).collect();
        expected.sort();
        assert_eq!(paths, expected, "{args:?}: {stdout}");
    };

    let all_text = &["root.txt", "sub/one.txt", "sub/deep/two.txt"];
    let direct_children = &["sub/one.txt", "sub/deep"];
    let cases: &[(&[&str], &[&str])] = &[
        (&["./*"], &["root.txt", "notes.md", "sub"]),
        (&["./*.txt"], &["root.txt"]),
        (&["./**/*.txt"], all_text),
        (&["./**.txt"], &["root.txt"]),
        (&["-r", "*.txt"], all_text),
        (&["--recursive", "*.txt"], all_text),
        (&["-r", "./sub/*.txt"], &["sub/one.txt", "sub/deep/two.txt"]),
        (&["-r", "./**/sub/*.txt"], &["sub/one.txt"]),
        (&["./**/*.txt", "--depth", "0"], all_text),
        (&["-r", "./sub"], &["sub"]),
        (&["./sub", "--depth", "1"], direct_children),
        (&["./sub/**"], &["sub/one.txt", "sub/deep/two.txt"]),
        (
            &["**"],
            &["root.txt", "notes.md", "sub/one.txt", "sub/deep/two.txt"],
        ),
    ];
    for &(args, paths) in cases {
        check(args, paths);
    }
    assert!(root.join("sub").is_dir());
    assert!(root.join("sub/deep").is_dir());

    for (key, value) in [("subdirs_depth", "2"), ("expand_subdirs", "false")] {
        assert!(
            run_command(command().args(["config", "set", key, value]), None)
                .status
                .success()
        );
    }
    check(&["./sub"], &["sub"]);
    check(&["./sub", "--depth", "1"], direct_children);
    check(
        &["./sub", "--depth", "2"],
        &["sub/one.txt", "sub/deep/two.txt"],
    );
    check(&["./sub"], &["sub"]);
}

#[test]
fn rename_respects_gitignore_for_explicit_glob_and_expanded_candidates() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("repo");
    let config_root = directory.path().join("config");
    let config_path = config_root.join("Onomedit/config.json");
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    let initial_config = br#"{"language":"en-US","respect_gitignore":true}"#;
    fs::write(&config_path, initial_config).unwrap();
    fs::create_dir_all(root.join("folder")).unwrap();
    let git = Command::new("git")
        .args(["init", "--quiet"])
        .arg(&root)
        .status()
        .unwrap();
    assert!(git.success());
    fs::write(
        root.join(".gitignore"),
        "ignored*.txt\nfolder/ignored.txt\n",
    )
    .unwrap();
    fs::write(root.join("ignored-explicit.txt"), "ignored").unwrap();
    fs::write(root.join("ignored-glob.txt"), "ignored").unwrap();
    fs::write(root.join("folder/ignored.txt"), "ignored").unwrap();
    fs::write(root.join("folder/kept.txt"), "kept").unwrap();

    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_onomedit-cli"));
        command
            .current_dir(&root)
            .env("APPDATA", &config_root)
            .env("XDG_CONFIG_HOME", &config_root)
            .env("HOME", &config_root);
        command
    };
    let run_from_repo = |args: &[&str]| run_command(command().args(args), None);

    for args in [
        vec!["rename", "ignored-explicit.txt", "--no-editor", "--dry-run"],
        vec!["rename", "ignored-glob*.txt", "--no-editor", "--dry-run"],
    ] {
        let output = run_from_repo(&args);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("No files remain"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    for candidate in ["ignored-explicit.txt", "ignored-glob*.txt"] {
        let before = fs::read(&config_path).unwrap();
        let output = run_from_repo(&[
            "rename",
            candidate,
            "--no-editor",
            "--dry-run",
            "--no-gitignore",
        ]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let expected = if candidate.contains('*') {
            "ignored-glob.txt"
        } else {
            candidate
        };
        assert!(
            String::from_utf8_lossy(&output.stdout).contains(expected),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert_eq!(
            fs::read(&config_path).unwrap(),
            before,
            "--no-gitignore persisted"
        );
    }

    let expanded = run_from_repo(&[
        "rename",
        "folder",
        "--depth",
        "1",
        "--no-editor",
        "--dry-run",
    ]);
    assert!(
        expanded.status.success(),
        "{}",
        String::from_utf8_lossy(&expanded.stderr)
    );
    let expanded_stdout = String::from_utf8_lossy(&expanded.stdout).replace('\\', "/");
    assert!(
        expanded_stdout.contains("folder/kept.txt"),
        "{expanded_stdout}"
    );
    assert!(
        !expanded_stdout.contains("folder/ignored.txt"),
        "{expanded_stdout}"
    );

    fs::write(
        &config_path,
        br#"{"language":"en-US","respect_gitignore":false}"#,
    )
    .unwrap();
    let retained_by_config =
        run_from_repo(&["rename", "ignored-explicit.txt", "--no-editor", "--dry-run"]);
    assert!(
        retained_by_config.status.success(),
        "{}",
        String::from_utf8_lossy(&retained_by_config.stderr)
    );
    assert!(String::from_utf8_lossy(&retained_by_config.stdout).contains("ignored-explicit.txt"));
}

#[test]
fn no_gitignore_is_in_rename_help_and_all_shell_completions() {
    for language in ["zh-CN", "en-US"] {
        let root = tempfile::tempdir().unwrap();
        localized_config(root.path(), language, serde_json::json!({}));
        let help = run(&["help", "rename"], root.path(), None);
        assert!(String::from_utf8_lossy(&help.stdout).contains("--no-gitignore"));

        for shell in ["bash", "zsh", "pwsh", "fish", "psc"] {
            let output = run(&["completion", shell], root.path(), None);
            let script = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success(),
                "{shell}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(script.contains("no-gitignore"), "{shell}: {script}");
        }
    }

    let root = tempfile::tempdir().unwrap();
    localized_config(root.path(), "en-US", serde_json::json!({}));
    let parsed = run(
        &[
            "rename",
            "candidate.txt",
            "--no-gitignore",
            "--no-editor",
            "--dry-run",
        ],
        root.path(),
        None,
    );
    assert!(!String::from_utf8_lossy(&parsed.stderr).contains("unrecognized arguments"));
}

#[test]
fn rust_cli_rename_history_restore_workflow() {
    let directory = tempfile::tempdir().unwrap();
    let config_root = directory.path().join("config");
    let source = directory.path().join("a.txt");
    let renamed = directory.path().join("renamed.txt");
    fs::write(&source, "payload").unwrap();

    let rules = r#"[{"scope":"stem","kind":"replace","find":"a","replace":"renamed"}]"#;
    for (key, value) in [
        ("open_editor", "false"),
        ("expand_subdirs", "false"),
        ("exclude.hidden", "false"),
        ("auto_rules", rules),
    ] {
        let output = run(&["config", "set", key, value], &config_root, None);
        assert!(
            output.status.success(),
            "setting {key} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let source_arg = source.to_string_lossy().into_owned();
    let output = run(
        &["rename", source_arg.as_str(), "--no-editor"],
        &config_root,
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .replace("\r\n", "\n"),
        "重命名完成: 成功 1 / 失败 0 / 无变化 0 / 总计 1\n"
    );
    assert!(!source.exists());
    assert_eq!(fs::read_to_string(&renamed).unwrap(), "payload");

    let history = run(&["history"], &config_root, None);
    assert_eq!(
        String::from_utf8(history.stdout).unwrap().trim(),
        format!("{}<-->{}", source.display(), renamed.display())
    );

    let cancelled = run(&["restore"], &config_root, None);
    assert!(cancelled.status.success());
    assert_eq!(
        String::from_utf8(cancelled.stdout)
            .unwrap()
            .replace("\r\n", "\n"),
        "本次将恢复 1 条记录\n确认执行恢复? [y/N] 已取消恢复\n"
    );
    assert!(!source.exists());
    assert_eq!(fs::read_to_string(&renamed).unwrap(), "payload");

    let restored = run(&["restore", "--all"], &config_root, Some("y\n"));
    assert!(restored.status.success());
    assert_eq!(
        String::from_utf8(restored.stdout)
            .unwrap()
            .replace("\r\n", "\n"),
        "本次将恢复 1 条记录\n确认执行恢复? [y/N] 恢复完成: 成功 1 / 失败 0 / 无变化 0 / 总计 1\n"
    );
    assert_eq!(fs::read_to_string(&source).unwrap(), "payload");
    assert!(!renamed.exists());
    let history_after = run(&["history"], &config_root, None);
    assert_eq!(
        String::from_utf8(history_after.stdout).unwrap().trim(),
        format!("{}<-->{}", source.display(), renamed.display())
    );
    let empty = run(&["restore", "--yes"], &config_root, None);
    assert!(empty.status.success());
    assert_eq!(
        String::from_utf8(empty.stdout).unwrap().trim(),
        "没有可恢复的记录"
    );

    let preview = run(
        &["rename", source_arg.as_str(), "--no-editor", "--dry-run"],
        &config_root,
        None,
    );
    assert!(preview.status.success());
    assert!(
        String::from_utf8(preview.stdout)
            .unwrap()
            .contains("（dry-run 预览，共 1 项，未执行）")
    );
    assert!(source.exists());
    assert!(!renamed.exists());
}

#[test]
fn template_cli_dry_run_and_noninteractive_gates_keep_sources_unchanged() {
    for piped_paths in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let config_dir = localized_config(
            root.path(),
            "en-US",
            serde_json::json!({
                "open_editor": false,
                "expand_subdirs": false,
                "exclude": {"hidden": false, "system": false, "symlinks": false},
                "auto_rules": [{"scope":"stem", "kind":"insert", "insert":"${seq(width=2)}-", "insert_at":"start"}]
            }),
        );
        let source = root.path().join("a.txt");
        let target = root.path().join("01-a.txt");
        fs::write(&source, "payload").unwrap();

        let output = if piped_paths {
            run(
                &["rename", "--dry-run"],
                root.path(),
                Some(&format!("{}\n", source.display())),
            )
        } else {
            run(
                &[
                    "rename",
                    source.to_str().unwrap(),
                    "--no-editor",
                    "--dry-run",
                ],
                root.path(),
                None,
            )
        };
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("Frozen template plan") && stdout.contains("01-a.txt"),
            "{stdout}"
        );
        assert!(source.exists() && !target.exists());

        let output = if piped_paths {
            run(
                &["rename"],
                root.path(),
                Some(&format!("{}\n", source.display())),
            )
        } else {
            run(
                &["rename", source.to_str().unwrap(), "--no-editor"],
                root.path(),
                None,
            )
        };
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("use --dry-run"), "{stderr}");
        assert!(source.exists() && !target.exists());
        assert!(config_dir.join("config.json").exists());
    }
}

#[test]
fn template_cli_never_treats_piped_stdin_as_confirmation() {
    let tools = tempfile::tempdir().unwrap();
    let editor = tools
        .path()
        .join(format!("template_editor{}", std::env::consts::EXE_SUFFIX));
    let rustc = Command::new("rustc")
        .args(["--edition=2024", "-o"])
        .arg(&editor)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/support/partial_editor.rs"
        ))
        .status()
        .unwrap();
    assert!(rustc.success());
    for answer in ["\n", "no\n", "yes\n"] {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("a.txt");
        let target = root.path().join("A-new.txt");
        fs::write(&source, "payload").unwrap();
        localized_config(
            root.path(),
            "en-US",
            serde_json::json!({
                "open_editor": true,
                "editor": format!("\"{}\" template", editor.display()),
                "expand_subdirs": false,
                "exclude": {"hidden": false, "system": false, "symlinks": false}
            }),
        );
        let output = run(
            &["rename", source.to_str().unwrap()],
            root.path(),
            Some(answer),
        );
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("require terminal confirmation"));
        assert!(source.exists() && !target.exists());
        assert_eq!(fs::read(&source).unwrap(), b"payload");
    }
}

#[test]
fn consecutive_cli_restores_step_back_through_sessions_then_report_empty() {
    let directory = tempfile::tempdir().unwrap();
    let config_root = directory.path().join("config");
    let source = directory.path().join("a.txt");
    let middle = directory.path().join("x.txt");
    let last = directory.path().join("y.txt");
    fs::write(&source, "payload").unwrap();
    for (key, value) in [
        ("open_editor", "false"),
        ("expand_subdirs", "false"),
        (
            "auto_rules",
            r#"[{"scope":"stem","kind":"replace","find":"a","replace":"x"}]"#,
        ),
    ] {
        assert!(
            run(&["config", "set", key, value], &config_root, None)
                .status
                .success()
        );
    }
    assert!(
        run(
            &["rename", source.to_str().unwrap(), "--no-editor"],
            &config_root,
            None,
        )
        .status
        .success()
    );
    assert!(
        run(
            &[
                "config",
                "set",
                "auto_rules",
                r#"[{"scope":"stem","kind":"replace","find":"x","replace":"y"}]"#,
            ],
            &config_root,
            None,
        )
        .status
        .success()
    );
    assert!(
        run(
            &["rename", middle.to_str().unwrap(), "--no-editor"],
            &config_root,
            None,
        )
        .status
        .success()
    );
    assert!(last.exists());
    let history_before = run(&["history", "--all"], &config_root, None).stdout;

    let first = run(&["restore", "--yes"], &config_root, None);
    assert!(first.status.success());
    assert!(middle.exists() && !source.exists() && !last.exists());
    let second = run(&["restore", "--yes"], &config_root, None);
    assert!(second.status.success());
    assert!(source.exists() && !middle.exists() && !last.exists());
    let third = run(&["restore", "--yes"], &config_root, None);
    assert!(third.status.success());
    assert_eq!(
        String::from_utf8(third.stdout).unwrap().trim(),
        "没有可恢复的记录"
    );
    assert_eq!(
        run(&["history", "--all"], &config_root, None).stdout,
        history_before
    );
}

#[test]
fn invalid_user_updates_preserve_existing_config_bytes() {
    let directory = tempfile::tempdir().unwrap();
    assert!(
        run(
            &["config", "set", "editor", "configured-editor"],
            directory.path(),
            None
        )
        .status
        .success()
    );
    let path = if cfg!(target_os = "macos") {
        directory
            .path()
            .join("Library/Application Support/Onomedit/config.json")
    } else {
        directory.path().join("Onomedit/config.json")
    };
    let before = fs::read(&path).unwrap();
    for (key, value) in [
        ("sort_by", "invalid"),
        ("subdirs_depth", "-1"),
        ("editor_timeout", "0"),
        ("editor_timeout", "inf"),
        ("editor_timeout", "1e300"),
        ("auto_rules", r#"[{"kind":"unknown"}]"#),
    ] {
        let output = run(&["config", "set", key, value], directory.path(), None);
        assert_eq!(output.status.code(), Some(1), "{key}={value}");
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[test]
fn restore_refuses_a_different_log_after_confirmation() {
    use std::io::Read;
    let root = tempfile::tempdir().unwrap();
    let cfg = if cfg!(target_os = "macos") {
        root.path().join("Library/Application Support/Onomedit")
    } else {
        root.path().join("Onomedit")
    };
    fs::create_dir_all(cfg.join("log")).unwrap();
    fs::write(
        cfg.join("config.json"),
        r#"{"editor":"configured-editor","language":"en-US"}"#,
    )
    .unwrap();
    let old_a = root.path().join("old-a");
    let new_a = root.path().join("new-a");
    let old_b = root.path().join("old-b");
    let new_b = root.path().join("new-b");
    fs::write(&new_a, "A").unwrap();
    fs::write(&new_b, "B").unwrap();
    let log = cfg.join("log/last.log");
    fs::write(
        &log,
        format!("{}<-->{}\n", old_a.display(), new_a.display()),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_onomedit-cli"))
        .arg("restore")
        .env("APPDATA", root.path())
        .env("HOME", root.path())
        .env("XDG_CONFIG_HOME", root.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut prompt = Vec::new();
    while !prompt.ends_with(b"[y/N] ") {
        let mut byte = [0];
        assert_eq!(stdout.read(&mut byte).unwrap(), 1);
        prompt.push(byte[0]);
    }
    fs::write(
        &log,
        format!("{}<-->{}\n", old_b.display(), new_b.display()),
    )
    .unwrap();
    child.stdin.take().unwrap().write_all(b"y\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(fs::read(new_a).unwrap(), b"A");
    assert_eq!(fs::read(new_b).unwrap(), b"B");
    assert!(!old_a.exists() && !old_b.exists());
}

#[test]
fn unreadable_history_reports_an_error() {
    let root = tempfile::tempdir().unwrap();
    let cfg = if cfg!(target_os = "macos") {
        root.path().join("Library/Application Support/Onomedit")
    } else {
        root.path().join("Onomedit")
    };
    fs::create_dir_all(cfg.join("log/last.log")).unwrap();
    fs::write(cfg.join("config.json"), r#"{"editor":"configured-editor"}"#).unwrap();
    for args in [vec!["history"], vec!["restore", "--yes"]] {
        let output = run(&args, root.path(), None);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn invalid_rename_overrides_fail_before_editor_or_file_changes() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("a.txt");
    fs::write(&source, "A").unwrap();
    for value in [
        "--timeout=inf",
        "--timeout=NaN",
        "--timeout=1e300",
        "--timeout=0",
        "--depth=-1",
    ] {
        let output = run(
            &[
                "rename",
                source.to_str().unwrap(),
                "--no-editor",
                "--dry-run",
                value,
            ],
            root.path(),
            None,
        );
        assert_eq!(output.status.code(), Some(2), "{value}");
        assert_eq!(fs::read(&source).unwrap(), b"A");
    }
}

#[test]
fn informational_commands_leave_missing_and_corrupt_config_untouched() {
    for initial in [None, Some("{broken")] {
        let root = tempfile::tempdir().unwrap();
        let cfg = if cfg!(target_os = "macos") {
            root.path()
                .join("Library/Application Support/Onomedit/config.json")
        } else {
            root.path().join("Onomedit/config.json")
        };
        if let Some(raw) = initial {
            fs::create_dir_all(cfg.parent().unwrap()).unwrap();
            fs::write(&cfg, raw).unwrap();
        }
        for args in [
            vec!["help"],
            vec!["version"],
            vec!["completion", "bash"],
            vec!["rename", "--help"],
        ] {
            assert!(run(&args, root.path(), None).status.success());
            match initial {
                Some(raw) => assert_eq!(fs::read(&cfg).unwrap(), raw.as_bytes()),
                None => assert!(!cfg.exists()),
            }
            assert!(!cfg.with_extension("json.bak").exists());
        }
    }
}

#[test]
fn rejected_update_preserves_config_that_needs_editor_detection() {
    let root = tempfile::tempdir().unwrap();
    let cfg = if cfg!(target_os = "macos") {
        root.path()
            .join("Library/Application Support/Onomedit/config.json")
    } else {
        root.path().join("Onomedit/config.json")
    };
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    let original = br#"{"editor":"","path_type":"legacy-custom"}"#;
    fs::write(&cfg, original).unwrap();
    let output = run(&["config", "set", "sort_by", "invalid"], root.path(), None);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(fs::read(&cfg).unwrap(), original);
}

#[test]
fn editor_utf8_with_and_without_bom_produces_exact_unicode_names() {
    let tools = tempfile::tempdir().unwrap();
    let editor = tools
        .path()
        .join(format!("fake_editor{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new("rustc")
        .args(["--edition=2024", "-o"])
        .arg(&editor)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/onomedit-platform/tests/support/fake_editor.rs"
        ))
        .output()
        .unwrap();
    assert!(build.status.success());

    for (mode, path_type, source_name, edited, target_name) in [
        ("set", "stem", "photo-a.jpg", "旅行-001", "旅行-001.jpg"),
        ("set-bom", "stem", "photo-b.jpg", "旅行-002", "旅行-002.jpg"),
        ("set-bom", "ext", "report.zip", ".rar", "report.rar"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let config_root = root.path().join("config");
        let config_dir = if cfg!(target_os = "macos") {
            config_root.join("Library/Application Support/Onomedit")
        } else {
            config_root.join("Onomedit")
        };
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("config.json"),
            serde_json::to_vec(&serde_json::json!({
                "editor": format!("\"{}\" {mode} 1 \"{edited}\"", editor.display()),
                "path_type": path_type,
                "expand_subdirs": false,
            }))
            .unwrap(),
        )
        .unwrap();
        let source = root.path().join(source_name);
        let target = root.path().join(target_name);
        fs::write(&source, "payload").unwrap();

        let output = run(&["rename", source.to_str().unwrap()], &config_root, None);
        assert!(
            output.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!source.exists());
        assert_eq!(fs::read(&target).unwrap(), b"payload");
    }
}

#[test]
fn editor_failure_and_timeout_preserve_sources_and_cleanup_edit_files() {
    let root = tempfile::tempdir().unwrap();
    let editor = root
        .path()
        .join(format!("fake_editor{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new("rustc")
        .args(["--edition=2024", "-o"])
        .arg(&editor)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/onomedit-platform/tests/support/fake_editor.rs"
        ))
        .output()
        .unwrap();
    assert!(build.status.success());
    let cfg = if cfg!(target_os = "macos") {
        root.path().join("Library/Application Support/Onomedit")
    } else {
        root.path().join("Onomedit")
    };
    fs::create_dir_all(&cfg).unwrap();
    let edit_dir = root.path().join("edit-temp");
    fs::create_dir(&edit_dir).unwrap();
    let source = root.path().join("a.txt");
    fs::write(&source, "payload").unwrap();
    for (command, timeout) in [
        (format!("\"{}\" save-fail", editor.display()), 2.0),
        (format!("\"{}\" launcher", editor.display()), 0.1),
        (format!("\"{}\" sleep 1", editor.display()), 0.1),
        ("\"\"".into(), 0.1),
    ] {
        let data = serde_json::json!({ "editor": command, "editor_timeout": timeout,
            "temp_dir": edit_dir, "auto_rules": [{"scope":"stem", "find":"a", "replace":"rule"}] });
        fs::write(cfg.join("config.json"), serde_json::to_vec(&data).unwrap()).unwrap();
        let process_timeout = command.contains(" sleep ");
        let output = run(&["rename", source.to_str().unwrap()], root.path(), None);
        assert_eq!(output.status.code(), Some(1));
        if process_timeout {
            let messages = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(messages.contains("等待编辑器超时"), "{messages}");
        }
        assert_eq!(fs::read(&source).unwrap(), b"payload");
        assert!(!root.path().join("rule.txt").exists());
        assert!(!root.path().join("changed.txt").exists());
        assert_eq!(fs::read_dir(&edit_dir).unwrap().count(), 0);
    }

    let logger = onomedit_core::journal::RenameLogger::new(cfg.join("log"));
    let renamed = root.path().join("b.txt");
    onomedit_core::pipeline::Renamer::run_checked(
        &[onomedit_core::pipeline::RenamePair::new(&source, &renamed)],
        Some(logger.clone()),
    )
    .unwrap();
    let last = fs::read(&logger.last_path).unwrap();
    let undo = fs::read(&logger.undo_path).unwrap();
    for multi_tab in [false, true] {
        fs::write(
            cfg.join("config.json"),
            serde_json::to_vec(&serde_json::json!({
                "editor": format!("\"{}\" sleep 1", editor.display()),
                "editor_timeout": 0.1, "multi_tab": multi_tab, "temp_dir": edit_dir,
            }))
            .unwrap(),
        )
        .unwrap();
        let output = run(&["restore", "--partial"], root.path(), None);
        assert!(!output.status.success());
        let messages = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(messages.contains("超时"), "{messages}");
        assert_eq!(fs::read(&renamed).unwrap(), b"payload");
        assert!(!source.exists());
        assert_eq!(fs::read(&logger.last_path).unwrap(), last);
        assert_eq!(fs::read(&logger.undo_path).unwrap(), undo);
        assert_eq!(fs::read_dir(&edit_dir).unwrap().count(), 0);
    }
}

#[test]
fn identity_validation_failure_aborts_cli_restore_in_every_mode() {
    for flags in [vec!["--yes"], vec!["--all", "--yes"], vec!["--partial"]] {
        for corruption in ["json", "read", "version"] {
            let root = tempfile::tempdir().unwrap();
            let cfg = if cfg!(target_os = "macos") {
                root.path().join("Library/Application Support/Onomedit")
            } else {
                root.path().join("Onomedit")
            };
            let logger = onomedit_core::journal::RenameLogger::new(cfg.join("log"));
            let old = root.path().join("old");
            let new = root.path().join("new");
            let saved = root.path().join("saved");
            fs::write(&old, "original").unwrap();
            onomedit_core::pipeline::Renamer::run_checked(
                &[onomedit_core::pipeline::RenamePair::new(&old, &new)],
                Some(logger.clone()),
            )
            .unwrap();
            fs::rename(&new, &saved).unwrap();
            fs::write(&new, "replacement").unwrap();
            let before = fs::read(&logger.undo_path).unwrap();
            match corruption {
                "read" => {
                    fs::remove_file(&logger.identity_path).unwrap();
                    fs::create_dir(&logger.identity_path).unwrap();
                }
                "version" => fs::write(&logger.identity_path, "{\"version\":99}\n").unwrap(),
                _ => fs::write(&logger.identity_path, "{truncated").unwrap(),
            }
            let mut args = vec!["restore"];
            args.extend(flags.iter().copied());
            let output = run(&args, root.path(), None);
            assert!(!output.status.success());
            let messages = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                messages.contains("身份校验失败")
                    && messages.contains("中止")
                    && messages.contains("移动数 0"),
                "{messages}"
            );
            assert!(!old.exists());
            assert_eq!(fs::read(&new).unwrap(), b"replacement");
            assert_eq!(fs::read(saved).unwrap(), b"original");
            assert_eq!(fs::read(&logger.undo_path).unwrap(), before);
        }
    }
}

#[cfg(windows)]
#[test]
fn powershell_completion_works_for_cli_executable_and_config_keys() {
    let root = tempfile::tempdir().unwrap();
    let output = run(&["completion", "pwsh"], root.path(), None);
    assert!(output.status.success());
    let completion = root.path().join("completion.ps1");
    fs::write(&completion, output.stdout).unwrap();
    let probe = root.path().join("probe.ps1");
    fs::write(&probe, r#"param([string]$CompletionPath)
. $CompletionPath
foreach ($line in @('onomedit-cli re', 'onomedit-cli.exe config set excl')) {
    [System.Management.Automation.CommandCompletion]::CompleteInput($line, $line.Length, $null).CompletionMatches | ForEach-Object CompletionText
}
"#).unwrap();
    let result = Command::new("pwsh")
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(&probe)
        .arg(&completion)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(text.lines().any(|line| line.trim() == "rename"), "{text}");
    assert!(
        text.lines().any(|line| line.trim() == "exclude.hidden"),
        "{text}"
    );
}

#[test]
fn config_set_editor_requotes_paths_with_spaces_and_round_trips() {
    let root = tempfile::tempdir().unwrap();
    let editor_path = r"C:\Program Files\Notepad++\notepad++.exe";
    let output = run(
        &["config", "set-editor", editor_path, "-multiInst"],
        root.path(),
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let config_path = if cfg!(target_os = "macos") {
        root.path()
            .join("Library/Application Support/Onomedit/config.json")
    } else {
        root.path().join("Onomedit/config.json")
    };
    let parsed: serde_json::Value =
        serde_json::from_slice(&fs::read(config_path).unwrap()).unwrap();
    let saved = parsed["editor"].as_str().unwrap();
    assert_eq!(
        onomedit_platform::editor::split_command(saved).unwrap(),
        [editor_path, "-multiInst"]
    );
}

#[test]
fn history_commands_leave_missing_and_corrupt_config_untouched() {
    for initial in [None, Some("{broken")] {
        let root = tempfile::tempdir().unwrap();
        let cfg = if cfg!(target_os = "macos") {
            root.path()
                .join("Library/Application Support/Onomedit/config.json")
        } else {
            root.path().join("Onomedit/config.json")
        };
        if let Some(raw) = initial {
            fs::create_dir_all(cfg.parent().unwrap()).unwrap();
            fs::write(&cfg, raw).unwrap();
        }
        for args in [
            vec!["history"],
            vec!["history", "--all"],
            vec!["history", "clear", "--yes"],
        ] {
            let output = run(&args, root.path(), None);
            assert!(
                output.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            match initial {
                Some(raw) => assert_eq!(fs::read(&cfg).unwrap(), raw.as_bytes()),
                None => assert!(!cfg.exists()),
            }
            assert!(!cfg.with_extension("json.bak").exists());
        }
    }
}

#[test]
fn parse_errors_handle_history_clear_inline_exclude_and_double_dash() {
    let root = tempfile::tempdir().unwrap();
    localized_config(root.path(), "en-US", serde_json::json!({}));

    let history_bad = run(&["history", "clear", "--bad"], root.path(), None);
    let stderr = String::from_utf8_lossy(&history_bad.stderr);
    assert_eq!(history_bad.status.code(), Some(2));
    assert!(stderr.contains("unrecognized arguments: --bad"), "{stderr}");
    assert!(!stderr.contains("clear --bad"), "{stderr}");

    let inline_bad = run(&["rename", "--exclude=bad"], root.path(), None);
    let stderr = String::from_utf8_lossy(&inline_bad.stderr);
    assert_eq!(inline_bad.status.code(), Some(2));
    assert!(stderr.contains("onomedit rename: error:"), "{stderr}");
    assert!(!stderr.contains("omonedit"), "{stderr}");

    let inline_ok_then_bogus = run(
        &["rename", "--exclude=h", "notes.txt", "--bogus"],
        root.path(),
        None,
    );
    let stderr = String::from_utf8_lossy(&inline_ok_then_bogus.stderr);
    assert_eq!(inline_ok_then_bogus.status.code(), Some(2));
    assert!(stderr.contains("--bogus"), "{stderr}");
    assert!(!stderr.contains("notes.txt"), "{stderr}");

    let after_double_dash = run(
        &["rename", "--bogus", "--", "--path-type=bad"],
        root.path(),
        None,
    );
    let stderr = String::from_utf8_lossy(&after_double_dash.stderr);
    assert_eq!(after_double_dash.status.code(), Some(2));
    assert!(stderr.contains("--bogus"), "{stderr}");
    assert!(!stderr.contains("invalid choice"), "{stderr}");
}

#[test]
fn en_us_restore_and_history_errors_and_warnings_contain_no_cjk() {
    let has_cjk = |text: &str| {
        text.chars()
            .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch))
    };

    // 1. Corrupted identity sidecar on restore.
    {
        let root = tempfile::tempdir().unwrap();
        let cfg = localized_config(root.path(), "en-US", serde_json::json!({}));
        let logger = onomedit_core::journal::RenameLogger::new(cfg.join("log"));
        let old = root.path().join("old.txt");
        let new = root.path().join("new.txt");
        fs::write(&old, "payload").unwrap();
        onomedit_core::pipeline::Renamer::run_checked(
            &[onomedit_core::pipeline::RenamePair::new(&old, &new)],
            Some(logger.clone()),
        )
        .unwrap();
        fs::write(&logger.identity_path, "{broken").unwrap();
        let output = run(&["restore", "--yes"], root.path(), None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr.contains("Identity validation failed"), "{stderr}");
        assert!(stderr.contains("Identity sidecar is corrupted"), "{stderr}");
        assert!(!has_cjk(&stderr), "CJK leaked into en-US stderr: {stderr}");
    }

    // 2. Legacy log without identity sidecar warning on restore.
    {
        let root = tempfile::tempdir().unwrap();
        let cfg = localized_config(root.path(), "en-US", serde_json::json!({}));
        let log_dir = cfg.join("log");
        fs::create_dir_all(&log_dir).unwrap();
        let old = root.path().join("old.txt");
        let new = root.path().join("new.txt");
        fs::write(&new, "payload").unwrap();
        fs::write(
            log_dir.join("last.log"),
            format!("{}<-->{}\n", old.display(), new.display()),
        )
        .unwrap();
        let output = run(&["restore", "--yes"], root.path(), None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert!(
            stderr.contains("Some log entries have no identity data"),
            "{stderr}"
        );
        assert!(!has_cjk(&stderr), "CJK leaked into en-US warning: {stderr}");
    }

    // 3. Identity mismatch failure on restore.
    {
        let root = tempfile::tempdir().unwrap();
        let cfg = localized_config(root.path(), "en-US", serde_json::json!({}));
        let logger = onomedit_core::journal::RenameLogger::new(cfg.join("log"));
        let old = root.path().join("old.txt");
        let new = root.path().join("new.txt");
        fs::write(&old, "payload").unwrap();
        onomedit_core::pipeline::Renamer::run_checked(
            &[onomedit_core::pipeline::RenamePair::new(&old, &new)],
            Some(logger.clone()),
        )
        .unwrap();
        // Keep the original alive so the filesystem cannot reuse its inode.
        let saved = root.path().join("saved.txt");
        fs::rename(&new, &saved).unwrap();
        fs::write(&new, "replacement").unwrap();
        let output = run(&["restore", "--yes"], root.path(), None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1));
        assert!(
            stderr.contains("Source entry identity changed; skipped"),
            "{stderr}"
        );
        assert!(!has_cjk(&stderr), "CJK leaked into en-US failure: {stderr}");
        assert!(!old.exists());
        assert_eq!(fs::read(&new).unwrap(), b"replacement");
        assert_eq!(fs::read(saved).unwrap(), b"payload");
        assert_eq!(logger.snapshot(false).unwrap().entries(), &[(old, new)]);
    }

    // 4. Unparseable log line on history.
    {
        let root = tempfile::tempdir().unwrap();
        let cfg = localized_config(root.path(), "en-US", serde_json::json!({}));
        let log_dir = cfg.join("log");
        fs::create_dir_all(&log_dir).unwrap();
        fs::write(log_dir.join("last.log"), "malformed-line-without-sep\n").unwrap();
        let output = run(&["history"], root.path(), None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr.contains("Could not parse log line"), "{stderr}");
        assert!(!has_cjk(&stderr), "CJK leaked into en-US history: {stderr}");
    }
}

#[cfg(windows)]
#[test]
fn powershell_and_psc_completions_enforce_slot_and_flag_guards() {
    for shell in ["pwsh", "psc"] {
        let root = tempfile::tempdir().unwrap();
        let output = run(&["completion", shell], root.path(), None);
        assert!(output.status.success());
        let completion = root.path().join(format!("completion_{shell}.ps1"));
        fs::write(&completion, output.stdout).unwrap();
        let probe = root.path().join(format!("probe_{shell}.ps1"));
        fs::write(
            &probe,
            r#"param([string]$CompletionPath)
. $CompletionPath
$cases = @(
    @{ name='cli_rename';       line='onomedit-cli re' },
    @{ name='config_key';       line='onomedit config set excl' },
    @{ name='config_lang';      line='onomedit config set language ' },
    @{ name='config_other_val'; line='onomedit config set editor ' },
    @{ name='exclude_multi';    line='onomedit rename --exclude f ' },
    @{ name='exclude_flag';     line='onomedit rename --exclude f -' },
    @{ name='restore_exclude';  line='onomedit restore --exclude ' },
    @{ name='completion_extra'; line='onomedit completion bash ' },
    @{ name='help_extra';       line='onomedit help rename ' }
)
foreach ($case in $cases) {
    $matches = [System.Management.Automation.CommandCompletion]::CompleteInput($case.line, $case.line.Length, $null).CompletionMatches | ForEach-Object CompletionText
    Write-Output ("$($case.name)=" + ($matches -join ','))
}
"#,
        )
        .unwrap();
        let result = Command::new("pwsh")
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(&probe)
            .arg(&completion)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{shell}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8(result.stdout).unwrap();
        let map: std::collections::HashMap<_, _> = stdout
            .lines()
            .filter_map(|line| line.trim().split_once('='))
            .collect();

        assert!(
            map["cli_rename"].split(',').any(|cmd| cmd == "rename"),
            "{shell}: {stdout}"
        );
        assert!(
            map["config_key"].contains("exclude.hidden"),
            "{shell}: {stdout}"
        );
        assert!(
            map["config_lang"].contains("zh-CN") && map["config_lang"].contains("en-US"),
            "{shell}: {stdout}"
        );
        assert!(
            !map["config_lang"].contains("exclude.hidden"),
            "{shell}: {stdout}"
        );
        assert!(
            !map["config_other_val"].contains("exclude.hidden"),
            "{shell}: {stdout}"
        );
        assert!(map["exclude_multi"].contains("hidden"), "{shell}: {stdout}");
        assert!(
            map["exclude_flag"].contains("--dry-run"),
            "{shell}: {stdout}"
        );
        assert!(
            !map["restore_exclude"].contains("hidden"),
            "{shell}: {stdout}"
        );
        assert!(
            !map["completion_extra"].contains("zsh"),
            "{shell}: {stdout}"
        );
        assert!(!map["help_extra"].contains("restore"), "{shell}: {stdout}");
    }
}

#[test]
fn apply_rules_false_allows_piped_noninteractive_literal_template_and_double_dollar_renames() {
    let tools = tempfile::tempdir().unwrap();
    let editor = tools
        .path()
        .join(format!("literal_editor{}", std::env::consts::EXE_SUFFIX));
    let rustc = Command::new("rustc")
        .args(["--edition=2024", "-o"])
        .arg(&editor)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/onomedit-platform/tests/support/fake_editor.rs"
        ))
        .status()
        .unwrap();
    assert!(rustc.success());

    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("a.txt");
    let target = root.path().join("${seq()}-$$100.txt");
    fs::write(&source, "payload").unwrap();
    localized_config(
        root.path(),
        "en-US",
        serde_json::json!({
            "open_editor": true,
            "editor": format!("\"{}\" set 1 \"${{seq()}}-$$100\"", editor.display()),
            "apply_rules": false,
            "enable_auto_rules": true,
            "auto_rules": [{"scope": "stem", "kind": "replace", "find": "a", "replace": "RULED"}],
            "expand_subdirs": false,
            "exclude": {"hidden": false, "system": false, "symlinks": false}
        }),
    );

    let output = run(&["rename", source.to_str().unwrap()], root.path(), Some(""));
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!source.exists());
    assert!(
        target.exists(),
        "expected literal target {}",
        target.display()
    );
    assert_eq!(fs::read(&target).unwrap(), b"payload");
}

fn test_config_dir(root: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        root.join("Library/Application Support/Onomedit")
    } else {
        root.join("Onomedit")
    }
}

#[test]
fn debug_mode_off_creates_no_log_and_keeps_stderr_clean() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("sample.txt");
    fs::write(&source, "payload").unwrap();
    let config_root = root.path().join("cfg");
    let debug_log = test_config_dir(&config_root).join("debug.log");

    for args in [
        vec!["version"],
        vec!["history"],
        vec!["completion", "pwsh"],
        vec![
            "rename",
            source.to_str().unwrap(),
            "--no-editor",
            "--dry-run",
        ],
    ] {
        let output = run(&args, &config_root, None);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty(), "{args:?} wrote to stderr");
        assert!(!debug_log.exists(), "{args:?} created debug.log");
    }
}

#[test]
fn debug_flag_works_prefix_and_suffix_keeps_stdout_pure_and_appends_sessions() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("sample.txt");
    fs::write(&source, "payload").unwrap();
    let config_root = root.path().join("cfg");
    let config_dir = localized_config(
        &config_root,
        "en-US",
        serde_json::json!({
            "expand_subdirs": false,
            "exclude": {"hidden": false, "system": false, "symlinks": false}
        }),
    );
    let debug_log = config_dir.join("debug.log");

    // Baseline pure stdout for `completion pwsh` and `version`.
    let baseline_completion = run(&["completion", "pwsh"], &config_root, None);
    assert!(baseline_completion.status.success());
    let baseline_version = run(&["version"], &config_root, None);
    assert!(baseline_version.status.success());
    assert!(!debug_log.exists());

    // Prefix and suffix across subcommands.
    let invocations: &[(&str, Vec<&str>)] = &[
        (
            "rename_prefix",
            vec![
                "--debug",
                "rename",
                source.to_str().unwrap(),
                "--no-editor",
                "--dry-run",
            ],
        ),
        (
            "rename_suffix",
            vec![
                "rename",
                source.to_str().unwrap(),
                "--no-editor",
                "--dry-run",
                "--debug",
            ],
        ),
        ("config_prefix", vec!["--debug", "config"]),
        ("config_suffix", vec!["config", "--debug"]),
        ("history_prefix", vec!["--debug", "history"]),
        ("history_suffix", vec!["history", "--debug"]),
        ("restore_prefix", vec!["--debug", "restore", "--yes"]),
        ("restore_suffix", vec!["restore", "--yes", "--debug"]),
        ("completion_suffix", vec!["completion", "pwsh", "--debug"]),
        ("completion_prefix", vec!["--debug", "completion", "pwsh"]),
        ("version_prefix", vec!["--debug", "version"]),
        ("version_suffix", vec!["version", "--debug"]),
    ];

    for (label, args) in invocations {
        let output = run(args, &config_root, None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{label}: {stderr}");
        assert!(
            stderr.contains("=== session start:")
                && stderr.contains("[DEBUG]")
                && stderr.contains("=== session end: exit_code=0 "),
            "{label} missing debug markers on stderr:\n{stderr}"
        );
        if label.starts_with("completion_") {
            assert_eq!(
                output.stdout, baseline_completion.stdout,
                "{label} stdout was polluted"
            );
            assert!(
                !output.stdout.windows(2).any(|w| w == b"\r\n"),
                "{label} stdout must stay pure LF"
            );
        }
        if label.starts_with("version_") {
            assert_eq!(
                output.stdout, baseline_version.stdout,
                "{label} stdout was polluted"
            );
        }
        let stdout_text = String::from_utf8_lossy(&output.stdout);
        assert!(
            !stdout_text.contains("[DEBUG]") && !stdout_text.contains("=== session start:"),
            "{label} leaked debug output to stdout:\n{stdout_text}"
        );
    }

    // Verify debug.log appended all consecutive sessions with LF endings.
    let log_bytes = fs::read(&debug_log).unwrap();
    assert!(
        !log_bytes.windows(2).any(|w| w == b"\r\n"),
        "debug.log must use LF endings"
    );
    let log_text = String::from_utf8(log_bytes).unwrap();
    let starts = log_text
        .lines()
        .filter(|line| line.contains("=== session start:"))
        .count();
    let ends = log_text
        .lines()
        .filter(|line| line.contains("=== session end: exit_code=0 "))
        .count();
    assert_eq!(starts, invocations.len());
    assert_eq!(ends, invocations.len());

    // Parse error with `--debug` still records session start, warning, and exit_code=2.
    let bad = run(
        &["--debug", "rename", "--path-type", "bad"],
        &config_root,
        None,
    );
    assert_eq!(bad.status.code(), Some(2));
    assert!(bad.stdout.is_empty());
    let bad_stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(bad_stderr.contains("invalid choice: 'bad'"), "{bad_stderr}");
    assert!(
        bad_stderr.contains("=== session end: exit_code=2 "),
        "{bad_stderr}"
    );
    let updated_log = fs::read_to_string(&debug_log).unwrap();
    assert!(updated_log.contains("=== session end: exit_code=2 "));
}

#[test]
fn debug_literal_boundaries_for_double_dash_and_set_editor() {
    let root = tempfile::tempdir().unwrap();
    let config_root = root.path().join("cfg");
    let config_dir = localized_config(
        &config_root,
        "en-US",
        serde_json::json!({
            "expand_subdirs": false,
            "exclude": {"hidden": false, "system": false, "symlinks": false}
        }),
    );
    let debug_log = config_dir.join("debug.log");

    // 1. `rename -- --debug` treats `--debug` as a literal filename without enabling debug.
    let work = root.path().join("work");
    fs::create_dir(&work).unwrap();
    let literal_file = work.join("--debug");
    fs::write(&literal_file, "payload").unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_onomedit-cli"));
    cmd.current_dir(&work)
        .args(["rename", "--no-editor", "--dry-run", "--", "--debug"])
        .env("APPDATA", &config_root)
        .env("HOME", &config_root)
        .env("XDG_CONFIG_HOME", &config_root);
    let output = run_command(&mut cmd, None);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    assert!(stdout.contains("--debug"), "{stdout}");
    assert!(
        !debug_log.exists(),
        "rename -- --debug must not create debug.log"
    );

    // 2. `config set-editor myed --debug` and `config set-editor --debug myed` keep `--debug`
    // as editor args without enabling debug.
    for (args, expected) in [
        (
            vec!["config", "set-editor", "myed", "--debug"],
            "myed --debug",
        ),
        (
            vec!["config", "set-editor", "--debug", "myed"],
            "--debug myed",
        ),
    ] {
        let set_ed = run(&args, &config_root, None);
        assert!(
            set_ed.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&set_ed.stderr)
        );
        assert!(set_ed.stderr.is_empty(), "{args:?}");
        assert!(!debug_log.exists(), "{args:?}");
        let parsed: serde_json::Value =
            serde_json::from_slice(&fs::read(config_dir.join("config.json")).unwrap()).unwrap();
        assert_eq!(parsed["editor"].as_str(), Some(expected), "{args:?}");
    }

    // 3. `--debug config set-editor ...` and `config --debug set-editor ...`
    // enable debug AND preserve literal arguments (including leading `--debug`).
    for (args, expected) in [
        (
            vec!["--debug", "config", "set-editor", "myed", "--debug"],
            "myed --debug",
        ),
        (
            vec!["config", "--debug", "set-editor", "myed", "--debug"],
            "myed --debug",
        ),
        (
            vec!["--debug", "config", "set-editor", "--debug", "myed"],
            "--debug myed",
        ),
        (vec!["config", "--debug", "set-editor", "myed"], "myed"),
    ] {
        let out = run(&args, &config_root, None);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {stderr}");
        assert!(stderr.contains("=== session start:"), "{args:?}: {stderr}");
        let parsed: serde_json::Value =
            serde_json::from_slice(&fs::read(config_dir.join("config.json")).unwrap()).unwrap();
        assert_eq!(parsed["editor"].as_str(), Some(expected), "{args:?}");
    }
    assert!(debug_log.exists());

    // 4. `config set-editor` with no args still exits 2 with missing command error.
    for args in [
        vec!["config", "set-editor"],
        vec!["--debug", "config", "set-editor"],
    ] {
        let out = run(&args, &config_root, None);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(
            stderr.contains("the following arguments are required: command"),
            "{args:?}: {stderr}"
        );
    }

    // 5. `config set editor set-editor --debug` enables debug and sets `editor = "set-editor"`.
    let set_val_root = root.path().join("cfg_set_val");
    let set_val_dir = localized_config(&set_val_root, "en-US", serde_json::json!({}));
    let set_val_log = set_val_dir.join("debug.log");
    let set_val = run(
        &["config", "set", "editor", "set-editor", "--debug"],
        &set_val_root,
        None,
    );
    let set_val_stderr = String::from_utf8_lossy(&set_val.stderr);
    assert!(set_val.status.success(), "{set_val_stderr}");
    assert!(
        set_val_stderr.contains("=== session start:"),
        "{set_val_stderr}"
    );
    assert!(set_val_log.exists());
    let parsed: serde_json::Value =
        serde_json::from_slice(&fs::read(set_val_dir.join("config.json")).unwrap()).unwrap();
    assert_eq!(parsed["editor"].as_str(), Some("set-editor"));
}

#[test]
fn rename_value_option_followed_by_debug_reports_localized_missing_argument() {
    let root = tempfile::tempdir().unwrap();
    for (lang, path_type_needle, exclude_needle) in [
        (
            "zh-CN",
            "参数 --path-type: 需要一个参数",
            "参数 --exclude: 至少需要一个参数",
        ),
        (
            "en-US",
            "argument --path-type: expected one argument",
            "argument --exclude: expected at least one argument",
        ),
    ] {
        let cfg_root = root.path().join(lang);
        localized_config(&cfg_root, lang, serde_json::json!({}));

        let out_pt = run(
            &["rename", "--path-type", "--debug", "full"],
            &cfg_root,
            None,
        );
        let stderr_pt = String::from_utf8_lossy(&out_pt.stderr);
        assert_eq!(out_pt.status.code(), Some(2), "{lang}: {stderr_pt}");
        assert!(stderr_pt.contains(path_type_needle), "{lang}: {stderr_pt}");
        assert!(!stderr_pt.contains("try '--help'"), "{lang}: {stderr_pt}");

        let out_ex = run(&["rename", "--exclude", "--debug", "h"], &cfg_root, None);
        let stderr_ex = String::from_utf8_lossy(&out_ex.stderr);
        assert_eq!(out_ex.status.code(), Some(2), "{lang}: {stderr_ex}");
        assert!(stderr_ex.contains(exclude_needle), "{lang}: {stderr_ex}");
        assert!(!stderr_ex.contains("try '--help'"), "{lang}: {stderr_ex}");
    }
}

#[test]
fn cli_only_no_subcommand_with_debug_logs_error_and_exits_one() {
    let root = tempfile::tempdir().unwrap();
    let config_root = root.path().join("cfg");
    let debug_log = test_config_dir(&config_root).join("debug.log");

    let output = run(&["--debug"], &config_root, None);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("CLI-only"), "{stderr}");
    assert!(stderr.contains("=== session start:"), "{stderr}");
    assert!(stderr.contains("=== session end: exit_code=1 "), "{stderr}");

    let log_text = fs::read_to_string(&debug_log).unwrap();
    assert!(log_text.contains("bin=onomedit-cli mode=gui"), "{log_text}");
    assert!(log_text.contains("error=cli_only"), "{log_text}");
    assert!(
        log_text.contains("=== session end: exit_code=1 "),
        "{log_text}"
    );
}

#[cfg(feature = "gui")]
#[test]
fn onomedit_gui_smoke_with_debug_writes_file_only_without_console_output() {
    let root = tempfile::tempdir().unwrap();
    let config_root = root.path().join("cfg");
    let debug_log = test_config_dir(&config_root).join("debug.log");

    // Without `--debug`: no debug.log, no stdout/stderr.
    let mut cmd_off = Command::new(env!("CARGO_BIN_EXE_onomedit-gui"));
    cmd_off
        .env("ONOMEDIT_GUI_SMOKE", "1")
        .env("APPDATA", &config_root)
        .env("HOME", &config_root)
        .env("XDG_CONFIG_HOME", &config_root);
    let out_off = run_command(&mut cmd_off, None);
    assert_eq!(out_off.status.code(), Some(0));
    assert!(out_off.stdout.is_empty());
    assert!(out_off.stderr.is_empty());
    assert!(!debug_log.exists());

    // With `--debug`: writes debug.log with session markers, nothing to stdout/stderr.
    let mut cmd_on = Command::new(env!("CARGO_BIN_EXE_onomedit-gui"));
    cmd_on
        .arg("--debug")
        .env("ONOMEDIT_GUI_SMOKE", "1")
        .env("APPDATA", &config_root)
        .env("HOME", &config_root)
        .env("XDG_CONFIG_HOME", &config_root);
    let out_on = run_command(&mut cmd_on, None);
    assert_eq!(out_on.status.code(), Some(0));
    assert!(
        out_on.stdout.is_empty(),
        "onomedit-gui must not write stdout"
    );
    assert!(
        out_on.stderr.is_empty(),
        "onomedit-gui must not write stderr"
    );

    let log_bytes = fs::read(&debug_log).unwrap();
    assert!(!log_bytes.windows(2).any(|w| w == b"\r\n"));
    let log_text = String::from_utf8(log_bytes).unwrap();
    assert!(
        log_text.contains("bin=onomedit-gui mode=gui")
            && log_text.contains("console=false")
            && log_text.contains("[gui.smoke] icon_ok=true exit_code=0")
            && log_text.contains("=== session end: exit_code=0 "),
        "{log_text}"
    );
}

#[cfg(windows)]
#[test]
fn powershell_and_psc_completions_support_global_debug_flag() {
    for shell in ["pwsh", "psc"] {
        let root = tempfile::tempdir().unwrap();
        let output = run(&["completion", shell], root.path(), None);
        assert!(output.status.success());
        let completion = root.path().join(format!("completion_debug_{shell}.ps1"));
        fs::write(&completion, output.stdout).unwrap();
        let probe = root.path().join(format!("probe_debug_{shell}.ps1"));
        fs::write(
            &probe,
            r#"param([string]$CompletionPath)
. $CompletionPath
$cases = @(
    @{ name='root_debug';           line='onomedit --d' },
    @{ name='after_leading_debug';  line='onomedit --debug re' },
    @{ name='debug_rename_opts';    line='onomedit --debug rename --' },
    @{ name='debug_config_set';     line='onomedit --debug config set excl' },
    @{ name='debug_history_clear';  line='onomedit --debug history clear --' },
    @{ name='gui_debug';            line='onomedit gui --' },
    @{ name='version_debug';        line='onomedit version --' }
)
foreach ($case in $cases) {
    $matches = [System.Management.Automation.CommandCompletion]::CompleteInput($case.line, $case.line.Length, $null).CompletionMatches | ForEach-Object CompletionText
    Write-Output ("$($case.name)=" + ($matches -join ','))
}
"#,
        )
        .unwrap();
        let result = Command::new("pwsh")
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(&probe)
            .arg(&completion)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{shell}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8(result.stdout).unwrap();
        let map: std::collections::HashMap<_, _> = stdout
            .lines()
            .filter_map(|line| line.trim().split_once('='))
            .collect();

        assert!(map["root_debug"].contains("--debug"), "{shell}: {stdout}");
        assert!(
            map["after_leading_debug"].contains("rename")
                && map["after_leading_debug"].contains("restore"),
            "{shell}: {stdout}"
        );
        assert!(
            map["debug_rename_opts"].contains("--dry-run")
                && map["debug_rename_opts"].contains("--debug"),
            "{shell}: {stdout}"
        );
        assert!(
            map["debug_config_set"].contains("exclude.hidden"),
            "{shell}: {stdout}"
        );
        assert!(
            map["debug_history_clear"].contains("--yes")
                && map["debug_history_clear"].contains("--debug"),
            "{shell}: {stdout}"
        );
        assert!(map["gui_debug"].contains("--debug"), "{shell}: {stdout}");
        assert!(
            map["version_debug"].contains("--debug"),
            "{shell}: {stdout}"
        );
    }
}

#[test]
fn preset_list_and_show_support_both_languages_and_do_not_create_config() {
    // Running `onomedit preset` without config.json must not create config.json.
    let fresh = tempfile::tempdir().unwrap();
    let fresh_out = run(&["preset"], fresh.path(), None);
    assert!(
        fresh_out.status.success(),
        "{}",
        String::from_utf8_lossy(&fresh_out.stderr)
    );
    assert!(fresh_out.stderr.is_empty());
    assert!(
        !test_config_dir(fresh.path()).join("config.json").exists(),
        "preset list must not create config.json"
    );

    for (language, expected_source, expected_empty_fav, expected_name) in [
        ("zh-CN", "内置", "暂无收藏预设", "空格转连字符并小写"),
        (
            "en-US",
            "builtin",
            "No favorite presets",
            "Spaces to hyphens & lowercase",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        localized_config(root.path(), language, serde_json::json!({}));

        for args in [vec!["preset"], vec!["preset", "list"]] {
            let out = run(&args, root.path(), None);
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{language} {args:?}: {stdout}");
            assert!(out.stderr.is_empty());
            assert!(
                stdout.contains("builtin.space_to_hyphen_lower")
                    && stdout.contains(expected_name)
                    && stdout.contains(expected_source),
                "{language}: {stdout}"
            );
            if language == "en-US" {
                assert!(
                    !stdout
                        .chars()
                        .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch)),
                    "CJK leaked into en-US preset list: {stdout}"
                );
            }
        }

        for args in [
            vec!["preset", "--favorites"],
            vec!["preset", "list", "--favorites"],
        ] {
            let out = run(&args, root.path(), None);
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{language} {args:?}");
            assert!(stdout.contains(expected_empty_fav), "{language}: {stdout}");
        }

        // `preset show` resolves by short slug, full ID, zh name, and en name.
        for query in [
            "space_to_hyphen_lower",
            "builtin.space_to_hyphen_lower",
            "空格转连字符并小写",
            "Spaces to hyphens & lowercase",
        ] {
            let out = run(&["preset", "show", query], root.path(), None);
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success(),
                "{language} {query}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let parsed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
            assert_eq!(parsed["id"], "builtin.space_to_hyphen_lower");
            assert_eq!(parsed["name"], expected_name);
            assert_eq!(parsed["rules"].as_array().unwrap().len(), 2);
        }
    }
}

#[test]
fn preset_save_apply_favorite_delete_and_rollback_workflow() {
    let root = tempfile::tempdir().unwrap();
    let config_dir = localized_config(
        root.path(),
        "zh-CN",
        serde_json::json!({
            "version": 1,
            "unknown_extension_field": "keep-me",
            "auto_rules": [
                {"scope": "stem", "kind": "replace", "find": "foo", "replace": "bar", "enabled": true},
                {"scope": "stem", "kind": "replace", "find": "disabled", "replace": "nope", "enabled": false}
            ]
        }),
    );
    let config_path = config_dir.join("config.json");
    let presets_path = config_dir.join("rule_presets.json");
    let prev_path = presets_path.with_extension("json.prev");

    // 1. Rollback fails when no backup exists yet.
    let no_backup = run(&["preset", "rollback", "--yes"], root.path(), None);
    assert_eq!(no_backup.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&no_backup.stderr).contains("没有可回退"));

    // 2. Save with --enabled-only keeps only the enabled rule; first save does not write .prev.
    let saved = run(
        &[
            "preset",
            "save",
            "My Pack",
            "--description",
            "Only enabled",
            "--enabled-only",
            "--favorite",
        ],
        root.path(),
        None,
    );
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert!(String::from_utf8_lossy(&saved.stdout).contains("已保存预设「My Pack」"));
    assert!(!prev_path.exists());

    let shown = run(&["preset", "show", "My Pack"], root.path(), None);
    let parsed_saved: serde_json::Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(parsed_saved["name"], "My Pack");
    assert_eq!(parsed_saved["description"], "Only enabled");
    assert_eq!(parsed_saved["favorite"], true);
    assert_eq!(parsed_saved["rules"].as_array().unwrap().len(), 1);

    // 3. Duplicate save without --overwrite creates a copy ("My Pack (2)").
    let saved_copy = run(&["preset", "save", "My Pack"], root.path(), None);
    assert!(
        saved_copy.status.success(),
        "{}",
        String::from_utf8_lossy(&saved_copy.stderr)
    );
    let copy_stdout = String::from_utf8_lossy(&saved_copy.stdout);
    assert!(
        copy_stdout.contains("已另存副本「My Pack (2)」"),
        "{copy_stdout}"
    );
    let shown_copy = run(&["preset", "show", "My Pack (2)"], root.path(), None);
    let parsed_copy: serde_json::Value = serde_json::from_slice(&shown_copy.stdout).unwrap();
    assert_eq!(parsed_copy["rules"].as_array().unwrap().len(), 2);

    // 4. Duplicate save with --overwrite overwrites and creates .prev backup.
    let overwritten = run(
        &[
            "preset",
            "save",
            "My Pack",
            "--description",
            "Updated desc",
            "--overwrite",
        ],
        root.path(),
        None,
    );
    assert!(
        overwritten.status.success(),
        "{}",
        String::from_utf8_lossy(&overwritten.stderr)
    );
    assert!(String::from_utf8_lossy(&overwritten.stdout).contains("已覆盖预设「My Pack」"));
    assert!(prev_path.exists());

    // 5. Apply preset: default append, then --replace; verify version: 1 and unknown fields preserved!
    let appended = run(&["preset", "apply", "lowercase_ext"], root.path(), None);
    assert!(
        appended.status.success(),
        "{}",
        String::from_utf8_lossy(&appended.stderr)
    );
    assert!(String::from_utf8_lossy(&appended.stdout).contains("追加"));
    let cfg_after_append: serde_json::Value =
        serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    assert_eq!(cfg_after_append["version"], 1);
    assert_eq!(cfg_after_append["unknown_extension_field"], "keep-me");
    assert_eq!(cfg_after_append["auto_rules"].as_array().unwrap().len(), 3);

    let replaced = run(
        &["preset", "apply", "space_to_hyphen_lower", "--replace"],
        root.path(),
        None,
    );
    assert!(
        replaced.status.success(),
        "{}",
        String::from_utf8_lossy(&replaced.stderr)
    );
    assert!(String::from_utf8_lossy(&replaced.stdout).contains("替换"));
    let cfg_after_replace: serde_json::Value =
        serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    assert_eq!(cfg_after_replace["version"], 1);
    assert_eq!(cfg_after_replace["unknown_extension_field"], "keep-me");
    assert_eq!(cfg_after_replace["auto_rules"].as_array().unwrap().len(), 2);

    // 6. Favorite and --off on both built-in and user presets (idempotent).
    let fav_builtin = run(&["preset", "favorite", "lowercase_ext"], root.path(), None);
    assert!(fav_builtin.status.success());
    let fav_builtin_again = run(&["preset", "favorite", "lowercase_ext"], root.path(), None);
    assert!(fav_builtin_again.status.success());
    let fav_user = run(&["preset", "favorite", "My Pack"], root.path(), None);
    assert!(fav_user.status.success());

    let fav_list = run(&["preset", "list", "--favorites"], root.path(), None);
    let fav_stdout = String::from_utf8_lossy(&fav_list.stdout);
    assert!(
        fav_stdout.contains("[★] builtin.lowercase_ext") && fav_stdout.contains("My Pack"),
        "{fav_stdout}"
    );

    let unfav_builtin = run(
        &["preset", "favorite", "lowercase_ext", "--off"],
        root.path(),
        None,
    );
    assert!(unfav_builtin.status.success());
    let fav_list_after = run(&["preset", "list", "--favorites"], root.path(), None);
    let fav_after_stdout = String::from_utf8_lossy(&fav_list_after.stdout);
    assert!(!fav_after_stdout.contains("builtin.lowercase_ext"));
    assert!(fav_after_stdout.contains("My Pack"));

    // 7. Delete: built-in rejected; user preset confirmation cancel / EOF / --yes.
    let del_builtin = run(
        &["preset", "delete", "lowercase_ext", "--yes"],
        root.path(),
        None,
    );
    assert_eq!(del_builtin.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&del_builtin.stderr).contains("只读"));

    let del_cancel = run(&["preset", "delete", "My Pack"], root.path(), Some("n\n"));
    assert_eq!(del_cancel.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&del_cancel.stdout).contains("已取消删除预设"));
    assert!(
        run(&["preset", "show", "My Pack"], root.path(), None)
            .status
            .success()
    );

    let del_eof = run(&["preset", "delete", "My Pack"], root.path(), None);
    assert_eq!(del_eof.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&del_eof.stdout).contains("已取消删除预设"));
    assert!(
        run(&["preset", "show", "My Pack"], root.path(), None)
            .status
            .success()
    );

    let del_yes = run(&["preset", "delete", "My Pack", "--yes"], root.path(), None);
    assert!(del_yes.status.success());
    assert!(String::from_utf8_lossy(&del_yes.stdout).contains("已删除预设「My Pack」"));
    assert_eq!(
        run(&["preset", "show", "My Pack"], root.path(), None)
            .status
            .code(),
        Some(1)
    );

    // 8. Rollback: cancel keeps deletion; --yes restores deleted preset from .prev!
    let rb_cancel = run(&["preset", "rollback"], root.path(), Some("n\n"));
    assert_eq!(rb_cancel.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&rb_cancel.stdout).contains("已取消回退预设"));
    assert_eq!(
        run(&["preset", "show", "My Pack"], root.path(), None)
            .status
            .code(),
        Some(1)
    );

    let rb_yes = run(&["preset", "rollback", "--yes"], root.path(), None);
    assert!(
        rb_yes.status.success(),
        "{}",
        String::from_utf8_lossy(&rb_yes.stderr)
    );
    assert!(String::from_utf8_lossy(&rb_yes.stdout).contains("已回退到上一次预设备份"));
    assert!(
        run(&["preset", "show", "My Pack"], root.path(), None)
            .status
            .success()
    );

    // 9. Save fails cleanly when current auto_rules is empty.
    let empty_root = tempfile::tempdir().unwrap();
    localized_config(
        empty_root.path(),
        "en-US",
        serde_json::json!({"auto_rules": []}),
    );
    let empty_save = run(&["preset", "save", "Empty"], empty_root.path(), None);
    assert_eq!(empty_save.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&empty_save.stderr)
            .contains("no auto rules in current configuration to save")
    );
}

#[test]
fn preset_import_and_export_cover_all_formats_copies_warnings_and_limits() {
    let root = tempfile::tempdir().unwrap();
    localized_config(root.path(), "en-US", serde_json::json!({}));
    let files_dir = root.path().join("io");
    fs::create_dir(&files_dir).unwrap();

    // 1. Export all fails when no user presets exist, but --preset exports a built-in preset.
    let empty_export = run(
        &[
            "preset",
            "export",
            files_dir.join("empty.json").to_str().unwrap(),
        ],
        root.path(),
        None,
    );
    assert_eq!(empty_export.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&empty_export.stderr).contains("no user presets to export"));

    let single_export_path = files_dir.join("exported_builtin.json");
    let single_export = run(
        &[
            "preset",
            "export",
            single_export_path.to_str().unwrap(),
            "--preset",
            "lowercase_ext",
        ],
        root.path(),
        None,
    );
    assert!(
        single_export.status.success(),
        "{}",
        String::from_utf8_lossy(&single_export.stderr)
    );
    assert!(single_export_path.exists());

    // 2. Import Format A: bundle (`{version, presets: [...]}`), twice to verify duplicate saved as copy.
    let imp_bundle1 = run(
        &["preset", "import", single_export_path.to_str().unwrap()],
        root.path(),
        None,
    );
    assert!(
        imp_bundle1.status.success(),
        "{}",
        String::from_utf8_lossy(&imp_bundle1.stderr)
    );
    assert!(String::from_utf8_lossy(&imp_bundle1.stdout).contains("Imported 1 preset(s):"));

    let imp_bundle2 = run(
        &["preset", "import", single_export_path.to_str().unwrap()],
        root.path(),
        None,
    );
    assert!(imp_bundle2.status.success());
    assert!(
        String::from_utf8_lossy(&imp_bundle2.stdout)
            .contains("Lowercase extension -> Lowercase extension (2)"),
        "{}",
        String::from_utf8_lossy(&imp_bundle2.stdout)
    );

    // 3. Import Format B: single preset object (with invalid regex warning on stderr).
    let single_obj_path = files_dir.join("single.json");
    fs::write(
        &single_obj_path,
        serde_json::to_vec(&serde_json::json!({
            "name": "Regex Warn",
            "description": "Single object",
            "rules": [
                {"scope": "stem", "kind": "regex", "find": "[unclosed", "replace": "", "enabled": true}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let imp_single = run(
        &["preset", "import", single_obj_path.to_str().unwrap()],
        root.path(),
        None,
    );
    assert!(
        imp_single.status.success(),
        "{}",
        String::from_utf8_lossy(&imp_single.stderr)
    );
    assert!(String::from_utf8_lossy(&imp_single.stdout).contains("Regex Warn"));
    let warn_stderr = String::from_utf8_lossy(&imp_single.stderr);
    assert!(
        warn_stderr
            .contains("Warning: preset 'Regex Warn' contains invalid regex pattern(s) (rule 1)"),
        "{warn_stderr}"
    );

    // 4. Import Format C: bare `auto_rules` array (name falls back to filename stem).
    let bare_array_path = files_dir.join("bare_rules_pack.json");
    fs::write(
        &bare_array_path,
        serde_json::to_vec(&serde_json::json!([
            {"scope": "stem", "kind": "convert", "convert": "upper", "enabled": true}
        ]))
        .unwrap(),
    )
    .unwrap();
    let imp_array = run(
        &["preset", "import", bare_array_path.to_str().unwrap()],
        root.path(),
        None,
    );
    assert!(
        imp_array.status.success(),
        "{}",
        String::from_utf8_lossy(&imp_array.stderr)
    );
    assert!(String::from_utf8_lossy(&imp_array.stdout).contains("bare_rules_pack"));

    // 5. Export all user presets now succeeds and writes all 4 user presets.
    let all_export_path = files_dir.join("all_user.json");
    let export_all = run(
        &["preset", "export", all_export_path.to_str().unwrap()],
        root.path(),
        None,
    );
    assert!(
        export_all.status.success(),
        "{}",
        String::from_utf8_lossy(&export_all.stderr)
    );
    assert!(String::from_utf8_lossy(&export_all.stdout).contains("Exported 4 user preset(s)"));
    let exported_doc: serde_json::Value =
        serde_json::from_slice(&fs::read(&all_export_path).unwrap()).unwrap();
    assert_eq!(exported_doc["presets"].as_array().unwrap().len(), 4);

    // 6. Reject >1 MiB file and invalid JSON.
    let huge_path = files_dir.join("huge.json");
    fs::write(&huge_path, vec![b' '; 1024 * 1024 + 16]).unwrap();
    let imp_huge = run(
        &["preset", "import", huge_path.to_str().unwrap()],
        root.path(),
        None,
    );
    assert_eq!(imp_huge.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&imp_huge.stderr).contains("too large"),
        "{}",
        String::from_utf8_lossy(&imp_huge.stderr)
    );

    let invalid_path = files_dir.join("invalid.json");
    fs::write(&invalid_path, "{ not valid json").unwrap();
    let imp_invalid = run(
        &["preset", "import", invalid_path.to_str().unwrap()],
        root.path(),
        None,
    );
    assert_eq!(imp_invalid.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&imp_invalid.stderr).contains("Preset JSON error"),
        "{}",
        String::from_utf8_lossy(&imp_invalid.stderr)
    );
}

#[test]
fn rename_with_preset_transforms_without_mutating_config_and_enforces_safety_gates() {
    let root = tempfile::tempdir().unwrap();
    let files_dir = root.path().join("files");
    fs::create_dir(&files_dir).unwrap();
    let sample = files_dir.join("My Photo Final.TXT");
    fs::write(&sample, "payload").unwrap();

    // 1. `--preset space_to_hyphen_lower --no-editor --dry-run` transforms preview without touching config.json.
    let cfg_root = root.path().join("cfg1");
    let cfg_dir = localized_config(
        &cfg_root,
        "en-US",
        serde_json::json!({
            "apply_rules": true,
            "enable_auto_rules": false,
            "auto_rules": [],
            "expand_subdirs": false,
            "exclude": {"hidden": false, "system": false, "symlinks": false}
        }),
    );
    let cfg_path = cfg_dir.join("config.json");
    let cfg_before = fs::read(&cfg_path).unwrap();

    let preview = run(
        &[
            "rename",
            sample.to_str().unwrap(),
            "--preset",
            "space_to_hyphen_lower",
            "--no-editor",
            "--dry-run",
        ],
        &cfg_root,
        None,
    );
    let preview_stdout = String::from_utf8_lossy(&preview.stdout);
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    assert!(
        preview_stdout.contains("my-photo-final.TXT"),
        "{preview_stdout}"
    );
    assert!(sample.exists(), "--dry-run must not move source file");
    assert_eq!(
        fs::read(&cfg_path).unwrap(),
        cfg_before,
        "--preset must not mutate config.json"
    );

    // 2. `--preset` is rejected with exit 2 when `apply_rules = false` (both languages).
    for (lang, expected_err) in [
        ("zh-CN", "当前已关闭 apply_rules，无法应用预设"),
        (
            "en-US",
            "apply_rules is disabled; enable apply_rules before using --preset",
        ),
    ] {
        let off_root = root.path().join(format!("cfg_off_{lang}"));
        localized_config(
            &off_root,
            lang,
            serde_json::json!({
                "apply_rules": false,
                "expand_subdirs": false
            }),
        );
        let blocked = run(
            &[
                "rename",
                sample.to_str().unwrap(),
                "--preset",
                "space_to_hyphen_lower",
                "--no-editor",
                "--dry-run",
            ],
            &off_root,
            None,
        );
        assert_eq!(blocked.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&blocked.stderr).contains(expected_err),
            "{lang}: {}",
            String::from_utf8_lossy(&blocked.stderr)
        );
    }

    // 3. Template preset (`seq_suffix`) enters frozen template preview under --dry-run
    //    and rejects non-interactive execution without --dry-run!
    let tpl_dry = run(
        &[
            "rename",
            sample.to_str().unwrap(),
            "--preset",
            "seq_suffix",
            "--no-editor",
            "--dry-run",
        ],
        &cfg_root,
        None,
    );
    let tpl_dry_stdout = String::from_utf8_lossy(&tpl_dry.stdout);
    assert!(
        tpl_dry.status.success(),
        "{}",
        String::from_utf8_lossy(&tpl_dry.stderr)
    );
    assert!(
        tpl_dry_stdout.contains("My Photo Final-001.TXT")
            && tpl_dry_stdout.contains("Frozen template plan"),
        "{tpl_dry_stdout}"
    );
    assert!(sample.exists());

    let tpl_noninteractive = run(
        &[
            "rename",
            sample.to_str().unwrap(),
            "--preset",
            "seq_suffix",
            "--no-editor",
        ],
        &cfg_root,
        Some("yes\n"),
    );
    assert_eq!(tpl_noninteractive.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&tpl_noninteractive.stderr).contains("--dry-run"),
        "{}",
        String::from_utf8_lossy(&tpl_noninteractive.stderr)
    );
    assert!(
        sample.exists(),
        "noninteractive template preset must not move file"
    );
}

#[test]
fn practical_presets_preview_stems_without_changing_extensions_or_files() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("reports");
    fs::create_dir(&folder).unwrap();
    let sample = folder.join("May__ - Final.v2.PDF");
    fs::write(&sample, "payload").unwrap();
    localized_config(root.path(), "en-US", serde_json::json!({}));

    for (preset, expected) in [
        ("parent_prefix", "reports-May__ - Final.v2.PDF"),
        ("seq_prefix", "001-May__ - Final.v2.PDF"),
        ("normalize_separators", "May-Final.v2.PDF"),
    ] {
        let output = run(
            &[
                "rename",
                sample.to_str().unwrap(),
                "--preset",
                preset,
                "--no-editor",
                "--dry-run",
            ],
            root.path(),
            None,
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout.contains(expected), "{preset}: {stdout}");
        assert!(sample.exists() && !folder.join(expected).exists());
    }
}

#[test]
fn preset_and_rename_preset_appear_in_all_five_shell_completions_in_both_languages() {
    for language in ["zh-CN", "en-US"] {
        let root = tempfile::tempdir().unwrap();
        localized_config(root.path(), language, serde_json::json!({}));

        let help_preset = run(&["help", "preset"], root.path(), None);
        assert!(help_preset.status.success() && help_preset.stderr.is_empty());
        let help_stdout = String::from_utf8_lossy(&help_preset.stdout);
        for word in [
            "list",
            "show",
            "apply",
            "save",
            "favorite",
            "delete",
            "import",
            "export",
            "rollback",
            "taken_at_prefix",
            "taken_at_daily_seq",
        ] {
            assert!(
                help_stdout.contains(word),
                "{language} help preset omitted {word}: {help_stdout}"
            );
        }

        for shell in ["bash", "zsh", "pwsh", "fish", "psc"] {
            let output = run(&["completion", shell], root.path(), None);
            assert!(output.status.success() && output.stderr.is_empty());
            let script = String::from_utf8(output.stdout).unwrap();
            assert!(!script.contains('\r') && !script.contains("@@"), "{shell}");
            for token in [
                "preset",
                "list",
                "show",
                "apply",
                "save",
                "favorite",
                "delete",
                "import",
                "export",
                "rollback",
                "space_to_hyphen_lower",
                "seq_suffix",
                "taken_at_prefix",
                "taken_at_daily_seq",
                "parent_prefix",
                "seq_prefix",
                "normalize_separators",
            ] {
                assert!(
                    script.contains(token),
                    "{shell} ({language}) omitted {token}"
                );
            }
            if shell == "fish" {
                assert!(script.contains("-l preset"), "{shell} ({language})");
                assert!(script.contains("-l favorites"), "{shell} ({language})");
                assert!(script.contains("-l replace"), "{shell} ({language})");
                assert!(script.contains("-l enabled-only"), "{shell} ({language})");
            } else {
                assert!(script.contains("--preset"), "{shell} ({language})");
                assert!(script.contains("--favorites"), "{shell} ({language})");
                assert!(script.contains("--replace"), "{shell} ({language})");
                assert!(script.contains("--enabled-only"), "{shell} ({language})");
            }
            if language == "en-US" {
                assert!(
                    !script
                        .chars()
                        .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch)),
                    "{shell} en-US contains CJK:\n{script}"
                );
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn powershell_and_psc_completions_cover_preset_subcommands_and_rename_preset() {
    for shell in ["pwsh", "psc"] {
        let root = tempfile::tempdir().unwrap();
        let output = run(&["completion", shell], root.path(), None);
        assert!(output.status.success());
        let completion = root.path().join(format!("completion_preset_{shell}.ps1"));
        fs::write(&completion, output.stdout).unwrap();
        let probe = root.path().join(format!("probe_preset_{shell}.ps1"));
        fs::write(
            &probe,
            r#"param([string]$CompletionPath)
. $CompletionPath
$cases = @(
    @{ name='root_preset';       line='onomedit pr' },
    @{ name='rename_preset_opt'; line='onomedit rename --pr' },
    @{ name='rename_preset_val'; line='onomedit rename --preset ' },
    @{ name='preset_actions';    line='onomedit preset ' },
    @{ name='preset_favorites';  line='onomedit preset --favorites ' },
    @{ name='preset_list';       line='onomedit preset list ' },
    @{ name='favorites_list';    line='onomedit preset --favorites list ' },
    @{ name='list_favorites';    line='onomedit preset list --favorites ' },
    @{ name='preset_apply';      line='onomedit preset apply ' },
    @{ name='preset_save';       line='onomedit preset save --' },
    @{ name='preset_export_val'; line='onomedit preset export out.json --preset ' }
)
foreach ($case in $cases) {
    $matches = [System.Management.Automation.CommandCompletion]::CompleteInput($case.line, $case.line.Length, $null).CompletionMatches | ForEach-Object CompletionText
    Write-Output ("$($case.name)=" + ($matches -join ','))
}
"#,
        )
        .unwrap();
        let result = Command::new("pwsh")
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(&probe)
            .arg(&completion)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{shell}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8(result.stdout).unwrap();
        let map: std::collections::HashMap<_, _> = stdout
            .lines()
            .filter_map(|line| line.trim().split_once('='))
            .collect();

        assert!(map["root_preset"].contains("preset"), "{shell}: {stdout}");
        assert!(
            map["rename_preset_opt"].contains("--preset"),
            "{shell}: {stdout}"
        );
        assert!(
            map["rename_preset_val"].contains("space_to_hyphen_lower")
                && map["rename_preset_val"].contains("seq_suffix"),
            "{shell}: {stdout}"
        );
        for action in [
            "rollback",
            "import",
            "list",
            "show",
            "--favorites",
            "--debug",
        ] {
            assert!(
                map["preset_actions"].split(',').any(|item| item == action),
                "{shell}: {stdout}"
            );
        }
        for (case, option) in [("preset_favorites", "list"), ("preset_list", "--favorites")] {
            let mut matches: Vec<_> = map[case].split(',').collect();
            matches.sort_unstable();
            assert_eq!(matches, ["--debug", option], "{shell}: {stdout}");
        }
        for case in ["favorites_list", "list_favorites"] {
            assert_eq!(map[case], "--debug", "{shell}: {stdout}");
        }
        assert!(
            map["preset_apply"].contains("--replace")
                && map["preset_apply"].contains("space_to_hyphen_lower"),
            "{shell}: {stdout}"
        );
        assert!(
            map["preset_save"].contains("--enabled-only")
                && map["preset_save"].contains("--overwrite"),
            "{shell}: {stdout}"
        );
        assert!(
            map["preset_export_val"].contains("space_to_hyphen_lower"),
            "{shell}: {stdout}"
        );
    }
}

#[test]
fn preset_parse_errors_handle_debug_double_dash_and_favorites_scope() {
    let root = tempfile::tempdir().unwrap();
    localized_config(root.path(), "en-US", serde_json::json!({}));

    // `--favorites` is rejected on non-list actions.
    let bad_fav = run(
        &["preset", "--favorites", "show", "seq_suffix"],
        root.path(),
        None,
    );
    assert_eq!(bad_fav.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&bad_fav.stderr)
            .contains("--favorites can only be used with preset list"),
        "{}",
        String::from_utf8_lossy(&bad_fav.stderr)
    );

    // Value-taking `--preset` immediately followed by `--debug` reports missing argument.
    let bad_export_debug = run(
        &["preset", "export", "--preset", "--debug", "out.json"],
        root.path(),
        None,
    );
    assert_eq!(bad_export_debug.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&bad_export_debug.stderr)
            .contains("argument --preset: expected one argument"),
        "{}",
        String::from_utf8_lossy(&bad_export_debug.stderr)
    );

    // `--` treats subsequent hyphenated tokens as positional arguments, not missing preset.
    let double_dash = run(&["preset", "show", "--", "-a", "-b"], root.path(), None);
    assert_eq!(double_dash.status.code(), Some(2));
    assert!(
        !String::from_utf8_lossy(&double_dash.stderr)
            .contains("the following arguments are required: preset"),
        "{}",
        String::from_utf8_lossy(&double_dash.stderr)
    );
}

#[test]
fn multibyte_invalid_choice_argument_exits_2_without_panic() {
    for language in ["zh-CN", "en-US"] {
        let root = tempfile::tempdir().unwrap();
        localized_config(root.path(), language, serde_json::json!({}));
        let output = run(&["rename", "--invalid choice: 中中"], root.path(), None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{language}: {stderr}");
        assert!(output.stdout.is_empty());
        assert!(stderr.contains("中中"), "{language}: {stderr}");
        assert!(!stderr.contains("panicked"), "{language}: {stderr}");
    }
}

#[test]
fn history_all_with_clear_is_rejected_and_preserves_history() {
    for (language, expected_err) in [
        ("zh-CN", "--all 不能与 history clear 同时使用"),
        ("en-US", "--all cannot be used with history clear"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let config_dir = localized_config(root.path(), language, serde_json::json!({}));
        let log_dir = config_dir.join("log");
        fs::create_dir_all(&log_dir).unwrap();
        let last_log = log_dir.join("last.log");
        let history_log = log_dir.join("history.log");
        fs::write(&last_log, "old<-->new\n").unwrap();
        fs::write(&history_log, "old<-->new\n").unwrap();

        for args in [
            vec!["history", "--all", "clear"],
            vec!["history", "--all", "clear", "--yes"],
        ] {
            let output = run(&args, root.path(), None);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                output.status.code(),
                Some(2),
                "{language} {args:?}: {stderr}"
            );
            assert!(output.stdout.is_empty());
            assert!(
                stderr.contains(expected_err),
                "{language} {args:?}: {stderr}"
            );
            assert_eq!(fs::read_to_string(&last_log).unwrap(), "old<-->new\n");
            assert_eq!(fs::read_to_string(&history_log).unwrap(), "old<-->new\n");
        }
    }
}

#[test]
fn config_parse_errors_handle_set_editor_double_dash_and_invalid_set_flags() {
    for (language, missing_cmd, unrecognized) in [
        ("zh-CN", "缺少必填参数: command", "无法识别的参数"),
        (
            "en-US",
            "the following arguments are required: command",
            "unrecognized arguments",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        localized_config(root.path(), language, serde_json::json!({}));

        let set_editor_dd = run(&["config", "set-editor", "--"], root.path(), None);
        let stderr = String::from_utf8_lossy(&set_editor_dd.stderr);
        assert_eq!(set_editor_dd.status.code(), Some(2), "{language}: {stderr}");
        assert!(stderr.contains(missing_cmd), "{language}: {stderr}");
        assert!(
            !stderr.contains("invalid choice") && !stderr.contains("无效选项"),
            "{language}: {stderr}"
        );

        let set_bad = run(&["config", "set", "--bad"], root.path(), None);
        let stderr = String::from_utf8_lossy(&set_bad.stderr);
        assert_eq!(set_bad.status.code(), Some(2), "{language}: {stderr}");
        assert!(stderr.contains(unrecognized), "{language}: {stderr}");
        assert!(stderr.contains("--bad"), "{language}: {stderr}");
        assert!(
            !stderr.contains("required: value") && !stderr.contains("缺少必填参数: value"),
            "{language}: {stderr}"
        );

        for bad_args in [
            ["config", "set", "--bad", "k", "v"],
            ["config", "set", "k", "--bad", "v"],
        ] {
            let set_bad_kv = run(&bad_args, root.path(), None);
            let stderr = String::from_utf8_lossy(&set_bad_kv.stderr);
            assert_eq!(
                set_bad_kv.status.code(),
                Some(2),
                "{language} {bad_args:?}: {stderr}"
            );
            assert!(
                stderr.contains("--bad"),
                "{language} {bad_args:?}: {stderr}"
            );
            assert!(
                !stderr.ends_with("unrecognized arguments: v\n")
                    && !stderr.ends_with("unrecognized arguments: v\r\n")
                    && !stderr.ends_with("无法识别的参数: v\n")
                    && !stderr.ends_with("无法识别的参数: v\r\n"),
                "{language} {bad_args:?}: {stderr}"
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn powershell_and_psc_completions_treat_wildcards_literally() {
    for shell in ["pwsh", "psc"] {
        let root = tempfile::tempdir().unwrap();
        let output = run(&["completion", shell], root.path(), None);
        assert!(output.status.success());
        let completion = root.path().join(format!("completion_wc_{shell}.ps1"));
        fs::write(&completion, output.stdout).unwrap();
        let probe = root.path().join(format!("probe_wc_{shell}.ps1"));
        fs::write(
            &probe,
            r#"param([string]$CompletionPath)
$ErrorActionPreference = 'Stop'
. $CompletionPath
$cases = @(
    @{ name='star';    line='onomedit rename *' },
    @{ name='bracket'; line='onomedit rename [a' },
    @{ name='normal';  line='onomedit rename --dry' }
)
foreach ($case in $cases) {
    $matches = [System.Management.Automation.CommandCompletion]::CompleteInput($case.line, $case.line.Length, $null).CompletionMatches | ForEach-Object CompletionText
    Write-Output ("$($case.name)=" + ($matches -join ','))
}
"#,
        )
        .unwrap();
        let result = Command::new("pwsh")
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(&probe)
            .arg(&completion)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{shell}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8(result.stdout).unwrap();
        let map: std::collections::HashMap<_, _> = stdout
            .lines()
            .filter_map(|line| line.trim().split_once('='))
            .collect();
        assert!(
            !map["star"].contains("--dry-run") && !map["star"].contains("--debug"),
            "{shell} wildcard '*' matched flags: {stdout}"
        );
        assert!(
            !map["bracket"].contains("--dry-run"),
            "{shell} bracket '[a' matched flags: {stdout}"
        );
        assert!(
            map["normal"].contains("--dry-run"),
            "{shell} normal prefix '--dry' failed: {stdout}"
        );
    }
}

#[test]
fn absolute_cli_defaults_to_full_when_path_type_omitted_and_rejects_explicit_non_full() {
    for (language, expected_err, expected_help) in [
        (
            "zh-CN",
            "--absolute 仅适用于 full 路径类型",
            "本次使用绝对路径编辑（默认启用 full 路径类型）",
        ),
        (
            "en-US",
            "--absolute requires the full path type",
            "Edit absolute paths for this run (defaults to full)",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("work");
        let config_root = dir.path().join("config");
        let config_dir = localized_config(
            &config_root,
            language,
            serde_json::json!({
                "path_type": "stem",
                "expand_subdirs": false,
                "exclude": {"hidden": false, "system": false, "symlinks": false}
            }),
        );
        let config_path = config_dir.join("config.json");
        let config_before = fs::read(&config_path).unwrap();
        fs::create_dir(&origin).unwrap();
        let source = origin.join("sample.txt");
        fs::write(&source, "payload").unwrap();

        let cli = |args: &[&str]| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_onomedit-cli"));
            command
                .current_dir(&origin)
                .args(args)
                .env("APPDATA", &config_root)
                .env("XDG_CONFIG_HOME", &config_root)
                .env("HOME", &config_root);
            run_command(&mut command, None)
        };

        // 1. Omitting `--path-type` with `--absolute` defaults to `full` even when config has `stem`.
        let preview = cli(&[
            "rename",
            "--absolute",
            "--no-editor",
            "--dry-run",
            "sample.txt",
        ]);
        let stdout = String::from_utf8_lossy(&preview.stdout);
        let stderr = String::from_utf8_lossy(&preview.stderr);
        assert!(preview.status.success(), "{language}: {stderr}");
        assert!(stderr.is_empty(), "{language}: {stderr}");
        assert!(
            stdout.contains(source.to_str().unwrap()),
            "{language} should preview absolute path: {stdout}"
        );
        assert_eq!(
            fs::read(&config_path).unwrap(),
            config_before,
            "{language}: --absolute must not mutate config.json"
        );

        // 2. Explicit non-full `--path-type` with `--absolute` still fails with exit code 2.
        for path_type in ["stem", "name", "ext"] {
            let invalid = cli(&[
                "rename",
                "--absolute",
                "--path-type",
                path_type,
                "--no-editor",
                "--dry-run",
                "sample.txt",
            ]);
            let err = String::from_utf8_lossy(&invalid.stderr);
            assert_eq!(
                invalid.status.code(),
                Some(2),
                "{language} {path_type}: {err}"
            );
            assert!(err.contains(expected_err), "{language} {path_type}: {err}");
        }

        // 3. Help text reflects the updated default-to-full contract.
        let help = cli(&["help", "rename"]);
        assert!(help.status.success());
        assert!(
            String::from_utf8_lossy(&help.stdout).contains(expected_help),
            "{language} help missing {expected_help:?}"
        );
    }
}

#[test]
fn config_set_non_finite_timeout_and_rename_inline_flag_errors_localize_properly() {
    let root = tempfile::tempdir().unwrap();
    localized_config(root.path(), "zh-CN", serde_json::json!({}));

    for args in [
        &["config", "set", "editor_timeout", "NaN"][..],
        &["config", "set", "editor_timeout", "inf"][..],
        &["config", "set", "editor_timeout", "--", "-inf"][..],
    ] {
        let out = run(args, root.path(), None);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let label = args.last().copied().unwrap_or("");
        assert_eq!(out.status.code(), Some(1), "{label}: {stderr}");
        assert!(
            stderr.contains("editor_timeout 必须是大于 0 的有限数值"),
            "{label}: {stderr}"
        );
        assert!(!stderr.contains("must be a number"), "{label}: {stderr}");
    }

    let inline_dash = run(&["rename", "--path-type=--foo"], root.path(), None);
    let stderr = String::from_utf8_lossy(&inline_dash.stderr);
    assert_eq!(inline_dash.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("无效选项: '--foo'"), "{stderr}");

    let short_flag = run(&["rename", "--path-type", "-r"], root.path(), None);
    let stderr = String::from_utf8_lossy(&short_flag.stderr);
    assert_eq!(short_flag.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("需要一个参数"), "{stderr}");

    let trailing_paren = run(&["history", "foo)"], root.path(), None);
    let stderr = String::from_utf8_lossy(&trailing_paren.stderr);
    assert_eq!(trailing_paren.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("foo)"), "{stderr}");
    assert!(!stderr.contains("foo）"), "{stderr}");
}
