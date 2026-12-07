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
        assert_eq!(
            output.stderr.len(),
            expected_len,
            "{} stderr byte length",
            snapshot.name
        );
        assert_eq!(
            fnv1a64(&output.stderr),
            expected_hash.as_str(),
            "{} stderr bytes",
            snapshot.name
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
        (&["-r", "./sub/*.txt"], &["sub/one.txt", "sub/deep/two.txt"]),
        (&["-r", "./**/sub/*.txt"], &["sub/one.txt"]),
        (&["./**/*.txt", "--depth", "0"], all_text),
        (&["-r", "./sub"], &["sub"]),
        (&["./sub", "--depth", "1"], direct_children),
        (
            &["./sub/**"],
            &["sub", "sub/one.txt", "sub/deep", "sub/deep/two.txt"],
        ),
        (
            &["**"],
            &[
                "root.txt",
                "notes.md",
                "sub",
                "sub/one.txt",
                "sub/deep",
                "sub/deep/two.txt",
            ],
        ),
    ];
    for &(args, paths) in cases {
        check(args, paths);
    }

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
        &["sub/one.txt", "sub/deep", "sub/deep/two.txt"],
    );
    check(&["./sub"], &["sub"]);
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
        assert!(messages.contains("timed out"), "{messages}");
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
