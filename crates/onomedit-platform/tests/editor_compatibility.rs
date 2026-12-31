use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(windows)]
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::Duration;

use serde::Deserialize;

#[cfg(windows)]
static ENVIRONMENT_LOCK: Mutex<()> = Mutex::new(());

struct TestEditor {
    _directory: tempfile::TempDir,
    executable: PathBuf,
}

static TEST_EDITOR: OnceLock<TestEditor> = OnceLock::new();

#[derive(Debug, Deserialize)]
struct Fixture {
    split_cases: Vec<SplitCase>,
    launch_cases: Vec<LaunchCase>,
    #[cfg(windows)]
    windows_launch_cases: Vec<WindowsLaunchCase>,
}

#[derive(Debug, Deserialize)]
struct SplitCase {
    name: String,
    command: String,
    expected: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct LaunchCase {
    name: String,
    mode: String,
    #[serde(default)]
    args: Vec<String>,
    initial: String,
    multi_tab: bool,
    timeout_ms: u64,
    expected_changed: bool,
    #[serde(default)]
    expected_timeout: bool,
    expected_content: Option<String>,
    #[serde(default)]
    expected_status_contains: Vec<String>,
}

#[cfg(windows)]
#[derive(Debug, Deserialize)]
struct WindowsLaunchCase {
    name: String,
    extension: String,
    lookup: String,
    executable: String,
    pathext: Option<String>,
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn test_editor() -> &'static Path {
    &TEST_EDITOR
        .get_or_init(|| {
            let directory = tempfile::tempdir().expect("create fake editor build directory");
            let source =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/support/fake_editor.rs");
            let executable = directory.path().join(if cfg!(windows) {
                "fake editor.exe"
            } else {
                "fake editor"
            });
            let output = Command::new("rustc")
                .arg("--edition=2024")
                .arg("-O")
                .arg(&source)
                .arg("-o")
                .arg(&executable)
                .output()
                .expect("launch rustc for fake editor");
            assert!(
                output.status.success(),
                "failed to compile {}:\n{}",
                source.display(),
                String::from_utf8_lossy(&output.stderr)
            );
            TestEditor {
                _directory: directory,
                executable,
            }
        })
        .executable
}

fn named_test_editor(directory: &Path, name: &str) -> PathBuf {
    let executable = directory.join(name);
    // A parallel spawn can inherit a copy's write handle until exec, causing
    // ETXTBSY on Linux. Give the compiled binary another name without writing it.
    #[cfg(unix)]
    fs::hard_link(test_editor(), &executable).expect("link fake editor");
    #[cfg(not(unix))]
    fs::copy(test_editor(), &executable).expect("copy fake editor");
    executable
}

fn command_arg(value: &str) -> String {
    if value.chars().any(char::is_whitespace) {
        format!("\"{}\"", value.replace('"', "\\\""))
    } else {
        value.to_owned()
    }
}

fn load_fixture() -> Fixture {
    let fixture_path = repo_root().join("tests-rust/fixtures/editor.json");
    serde_json::from_str(
        &fs::read_to_string(&fixture_path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", fixture_path.display())),
    )
    .unwrap_or_else(|error| panic!("failed to parse {}: {error}", fixture_path.display()))
}

#[test]
fn shared_editor_split_cases_match_expected_behavior() {
    for case in load_fixture().split_cases {
        assert_eq!(
            onomedit_platform::editor::split_command(&case.command)
                .unwrap_or_else(|error| panic!("case {} failed to split: {error}", case.name)),
            case.expected,
            "case {} split mismatch",
            case.name
        );
    }
}

#[test]
fn launcher_and_save_polling_share_the_original_timeout() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("edit.txt");
    fs::write(&path, "original").unwrap();
    let before = onomedit_core::edit_file::signature(&path).unwrap();
    let command = format!(
        "{} sleep 0.45",
        command_arg(&test_editor().to_string_lossy())
    );
    let started = std::time::Instant::now();
    let result = onomedit_platform::editor::launch_and_wait(
        &command,
        &path,
        before,
        false,
        Duration::from_millis(650),
        |_| {},
    );
    let elapsed = started.elapsed();
    assert!(matches!(
        result,
        Err(onomedit_platform::editor::EditorError::Timeout)
    ));
    assert!(
        elapsed < Duration::from_millis(1000),
        "wait restarted at stage change: {elapsed:?}"
    );
    eprintln!("T-03 total wait: {elapsed:?}, configured: 650ms");
}

#[test]
fn closing_graphical_vim_without_edits_returns_on_process_exit() {
    let root = tempfile::tempdir().unwrap();
    let editor = named_test_editor(root.path(), if cfg!(windows) { "gvim.exe" } else { "gvim" });
    let file = root.path().join("edit.txt");
    fs::write(&file, "unchanged").unwrap();

    // With only the injected -f flag, the fake editor exits without saving.
    onomedit_platform::editor::launch_and_wait(
        &command_arg(&editor.to_string_lossy()),
        &file,
        onomedit_core::edit_file::signature(&file).unwrap(),
        false,
        Duration::from_secs(5),
        |status| panic!("unexpected polling or timeout: {status}"),
    )
    .unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "unchanged");
}

#[test]
fn graphical_vim_stays_in_foreground_and_waits_past_first_save() {
    let root = tempfile::tempdir().unwrap();
    let executable = named_test_editor(root.path(), "vim.exe");
    let edit_path = root.path().join("edit.txt");
    for flags in ["-g", "-g -f"] {
        fs::write(&edit_path, "original").unwrap();
        let before = onomedit_core::edit_file::signature(&edit_path).unwrap();
        onomedit_platform::editor::launch_and_wait(
            &format!("{} {flags}", command_arg(&executable.to_string_lossy())),
            &edit_path,
            before,
            true,
            Duration::from_secs(5),
            |_| panic!("Vim must not switch to save polling"),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&edit_path).unwrap(), "exited");
    }
}

#[test]
fn vim_and_neovim_use_process_exit_even_after_quick_exit() {
    let root = tempfile::tempdir().unwrap();
    let executable = named_test_editor(root.path(), "Nvim.EXE");

    for (mode, multi_tab, expected_content) in [
        ("exit", false, "original"),
        ("exit", true, "original"),
        ("set", false, "edited\n"),
    ] {
        let edit_path = root.path().join(format!("{mode}-{multi_tab}.txt"));
        fs::write(&edit_path, "original").unwrap();
        let before = onomedit_core::edit_file::signature(&edit_path).unwrap();
        let command = if mode == "set" {
            format!(
                "{} set 1 edited",
                command_arg(&executable.to_string_lossy())
            )
        } else {
            format!("{} exit", command_arg(&executable.to_string_lossy()))
        };

        onomedit_platform::editor::launch_and_wait(
            &command,
            &edit_path,
            before,
            multi_tab,
            // Keep the deadline below QUICK_EXIT while allowing the fake
            // process to start under the load of the full workspace suite.
            Duration::from_millis(1500),
            |_| {},
        )
        .unwrap_or_else(|error| panic!("{mode} multi_tab={multi_tab}: {error}"));

        assert_eq!(
            fs::read_to_string(&edit_path).unwrap(),
            expected_content,
            "{mode} multi_tab={multi_tab}"
        );
    }
}

#[test]
fn save_first_observed_after_the_deadline_is_rejected() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("edit.txt");
    fs::write(&path, "original").unwrap();
    let before = onomedit_core::edit_file::signature(&path).unwrap();
    let command = format!("{} launcher", command_arg(&test_editor().to_string_lossy()));
    let result = onomedit_platform::editor::launch_and_wait(
        &command,
        &path,
        before,
        true,
        Duration::from_millis(30),
        |_| {
            // The callback deliberately holds the observer past the deadline.
            std::thread::sleep(Duration::from_millis(60));
            fs::write(&path, "late save").unwrap();
        },
    );
    assert!(
        matches!(result, Err(onomedit_platform::editor::EditorError::Timeout)),
        "{result:?}"
    );
}

#[test]
fn editor_errors_abort_empty_commands_nonzero_exits_and_timeouts() {
    for (mode, multi_tab) in [
        ("save-fail", false),
        ("fail", true),
        ("sleep", false),
        ("launcher", true),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("edit.txt");
        fs::write(&path, "original\n").unwrap();
        let signature = onomedit_core::edit_file::signature(&path).unwrap();
        let command = format!("{} {mode}", command_arg(&test_editor().to_string_lossy()));
        let result = onomedit_platform::editor::launch_and_wait(
            &command,
            &path,
            signature,
            multi_tab,
            if matches!(mode, "save-fail" | "fail") {
                Duration::from_secs(2)
            } else {
                Duration::from_millis(100)
            },
            |_| {},
        );
        assert!(result.is_err(), "{mode} must abort");
    }
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("edit.txt");
    fs::write(&path, "original\n").unwrap();
    let signature = onomedit_core::edit_file::signature(&path).unwrap();
    assert!(
        onomedit_platform::editor::launch_and_wait(
            "\"\"",
            &path,
            signature,
            false,
            Duration::from_millis(100),
            |_| {},
        )
        .is_err()
    );
}

#[test]
fn shared_editor_launch_cases_match_expected_behavior() {
    #[cfg(windows)]
    let _environment_guard = ENVIRONMENT_LOCK.lock().expect("lock process environment");
    let fake_editor = test_editor();

    for case in load_fixture().launch_cases {
        let temp = tempfile::tempdir().expect("create temporary directory");
        let edit_path = temp.path().join("edit.txt");
        fs::write(&edit_path, &case.initial).expect("write initial edit file");
        let before = onomedit_core::edit_file::signature(&edit_path)
            .expect("read initial edit file signature");

        let mut parts = vec![
            command_arg(&fake_editor.to_string_lossy()),
            command_arg(&case.mode),
        ];
        parts.extend(case.args.iter().map(|arg| command_arg(arg)));
        let command = parts.join(" ");
        let mut statuses = Vec::new();

        let result = onomedit_platform::editor::launch_and_wait(
            &command,
            &edit_path,
            before,
            case.multi_tab,
            Duration::from_millis(case.timeout_ms),
            |status| statuses.push(status.to_owned()),
        );
        if case.expected_timeout {
            assert!(
                matches!(result, Err(onomedit_platform::editor::EditorError::Timeout)),
                "{}: {result:?}",
                case.name
            );
        } else {
            result.unwrap_or_else(|error| panic!("case {} failed to launch: {error}", case.name));
        }

        let after = onomedit_core::edit_file::signature(&edit_path)
            .expect("read final edit file signature");
        assert_eq!(
            after != before,
            case.expected_changed,
            "case {} change detection mismatch; statuses: {statuses:?}",
            case.name
        );
        if let Some(expected) = &case.expected_content {
            assert_eq!(
                fs::read_to_string(&edit_path).expect("read edited file"),
                *expected,
                "case {} content mismatch",
                case.name
            );
        }
        for expected in &case.expected_status_contains {
            assert!(
                statuses.iter().any(|status| status.contains(expected)),
                "case {} expected status containing {expected:?}, got {statuses:?}",
                case.name
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn shared_windows_editor_command_cases_match_expected_behavior() {
    let _environment_guard = ENVIRONMENT_LOCK.lock().expect("lock process environment");
    for case in load_fixture().windows_launch_cases {
        let temp = tempfile::tempdir().expect("create temporary directory");
        let edit_path = temp.path().join("names with spaces.txt");
        fs::write(&edit_path, "line1\n").expect("write initial edit file");
        let before = onomedit_core::edit_file::signature(&edit_path)
            .expect("read initial edit file signature");
        let tools_dir = temp.path().join("editor tools");
        fs::create_dir(&tools_dir).expect("create editor tools directory");
        let script = tools_dir.join(format!("{}.{}", case.executable, case.extension));
        fs::write(&script, "@echo off\r\necho saved>> \"%~1\"\r\n").expect("write batch editor");

        let old_path = std::env::var_os("PATH");
        let old_pathext = std::env::var_os("PATHEXT");
        let command = match case.lookup.as_str() {
            "direct" => command_arg(&script.to_string_lossy()),
            "path" => {
                let mut paths = vec![tools_dir];
                if let Some(path) = &old_path {
                    paths.extend(std::env::split_paths(path));
                }
                let path = std::env::join_paths(paths).expect("join PATH entries");
                // This integration-test binary runs these cases serially in one test,
                // and restores the process environment before checking the result.
                unsafe {
                    std::env::set_var("PATH", path);
                    std::env::set_var(
                        "PATHEXT",
                        case.pathext.as_deref().expect("path case requires PATHEXT"),
                    );
                }
                case.executable.clone()
            }
            lookup => panic!("case {} has unknown lookup {lookup:?}", case.name),
        };

        let result = onomedit_platform::editor::launch_and_wait(
            &command,
            &edit_path,
            before,
            false,
            Duration::from_secs(5),
            |_| {},
        );
        unsafe {
            match old_path {
                Some(path) => std::env::set_var("PATH", path),
                None => std::env::remove_var("PATH"),
            }
            match old_pathext {
                Some(value) => std::env::set_var("PATHEXT", value),
                None => std::env::remove_var("PATHEXT"),
            }
        }
        result.unwrap_or_else(|error| panic!("case {} failed to launch: {error}", case.name));

        let after = onomedit_core::edit_file::signature(&edit_path)
            .expect("read final edit file signature");
        assert_ne!(after, before, "case {} did not edit the file", case.name);
    }
}

#[cfg(windows)]
#[test]
fn known_single_instance_editor_waits_after_a_slow_launcher_exit() {
    let _environment_guard = ENVIRONMENT_LOCK.lock().expect("lock process environment");
    let fake_editor = test_editor();
    let temp = tempfile::tempdir().expect("create temporary directory");
    let edit_path = temp.path().join("edit.txt");
    fs::write(&edit_path, "line1\n").expect("write initial edit file");
    let before =
        onomedit_core::edit_file::signature(&edit_path).expect("read initial edit file signature");
    let script = temp.path().join("notepad.cmd");
    fs::write(
        &script,
        format!(
            "@echo off\r\n\"{}\" slow-launcher-delay 2.1 0.2 \"%~1\"\r\n",
            fake_editor.display()
        ),
    )
    .expect("write notepad launcher");
    let mut statuses = Vec::new();

    onomedit_platform::editor::launch_and_wait(
        &command_arg(&script.to_string_lossy()),
        &edit_path,
        before,
        false,
        Duration::from_secs(5),
        |status| statuses.push(status.to_owned()),
    )
    .expect("wait for delayed save from known single-instance editor");

    let after =
        onomedit_core::edit_file::signature(&edit_path).expect("read final edit file signature");
    assert_ne!(after, before, "returned before the delegated editor saved");
    assert!(statuses.iter().any(|status| status.contains("单实例")));
}

#[test]
fn explicit_wait_flag_uses_process_exit_unless_multi_tab_is_requested() {
    let root = tempfile::tempdir().unwrap();
    let executable =
        named_test_editor(root.path(), if cfg!(windows) { "code.exe" } else { "code" });

    // code -w without multi_tab waits for process exit even when exiting quickly with no edits.
    let unchanged_path = root.path().join("unchanged.txt");
    fs::write(&unchanged_path, "original").unwrap();
    let before = onomedit_core::edit_file::signature(&unchanged_path).unwrap();
    let mut statuses = Vec::new();
    onomedit_platform::editor::launch_and_wait(
        &format!("{} exit -w", command_arg(&executable.to_string_lossy())),
        &unchanged_path,
        before,
        false,
        Duration::from_millis(1500),
        |status| statuses.push(status.to_owned()),
    )
    .expect("code -w should finish on process exit");
    assert!(
        statuses.is_empty(),
        "code -w should not enter save polling: {statuses:?}"
    );

    // code --wait with edits waits for process exit and preserves edits.
    let edited_path = root.path().join("edited.txt");
    fs::write(&edited_path, "original\n").unwrap();
    let before = onomedit_core::edit_file::signature(&edited_path).unwrap();
    let mut statuses = Vec::new();
    onomedit_platform::editor::launch_and_wait(
        &format!(
            "{} set 1 updated --wait",
            command_arg(&executable.to_string_lossy())
        ),
        &edited_path,
        before,
        false,
        Duration::from_secs(2),
        |status| statuses.push(status.to_owned()),
    )
    .expect("code --wait should finish on process exit");
    assert_eq!(fs::read_to_string(&edited_path).unwrap(), "updated\n");
    assert!(statuses.is_empty(), "{statuses:?}");

    // code -w WITH multi_tab still uses save polling.
    let multi_path = root.path().join("multi.txt");
    fs::write(&multi_path, "original\n").unwrap();
    let before = onomedit_core::edit_file::signature(&multi_path).unwrap();
    let mut statuses = Vec::new();
    onomedit_platform::editor::launch_and_wait(
        &format!(
            "{} delay 0.2 -w",
            command_arg(&executable.to_string_lossy())
        ),
        &multi_path,
        before,
        true,
        Duration::from_secs(2),
        |status| statuses.push(status.to_owned()),
    )
    .expect("code -w with multi_tab should poll for saves");
    assert!(
        statuses.iter().any(|status| status.contains("多标签模式")),
        "{statuses:?}"
    );
}

#[test]
fn poll_save_retries_transient_missing_file_during_atomic_save() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("atomic.txt");
    fs::write(&path, "original\n").unwrap();
    let before = onomedit_core::edit_file::signature(&path).unwrap();
    let command = format!("{} launcher", command_arg(&test_editor().to_string_lossy()));
    let path_for_thread = path.clone();
    let mut triggered = false;

    onomedit_platform::editor::launch_and_wait(
        &command,
        &path,
        before,
        true,
        Duration::from_secs(3),
        |_| {
            if !triggered {
                triggered = true;
                let target = path_for_thread.clone();
                std::thread::spawn(move || {
                    let _ = fs::remove_file(&target);
                    std::thread::sleep(Duration::from_millis(150));
                    fs::write(&target, "atomically saved\n").unwrap();
                });
            }
        },
    )
    .expect("transient NotFound during atomic save should be retried");

    assert_eq!(fs::read_to_string(&path).unwrap(), "atomically saved\n");
}

#[test]
fn launch_and_wait_handles_huge_timeout_without_panicking() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("edit.txt");
    fs::write(&path, "original\n").unwrap();
    let before = onomedit_core::edit_file::signature(&path).unwrap();
    let command = format!("{} save", command_arg(&test_editor().to_string_lossy()));

    onomedit_platform::editor::launch_and_wait(
        &command,
        &path,
        before,
        false,
        Duration::from_secs_f64(1e15),
        |_| {},
    )
    .expect("huge finite timeout must not panic");
    assert_ne!(onomedit_core::edit_file::signature(&path).unwrap(), before);
}

#[cfg(windows)]
#[test]
fn windows_pathext_beats_extensionless_script_and_blocks_cwd_shadowing() {
    let _environment_guard = ENVIRONMENT_LOCK.lock().expect("lock process environment");
    let root = tempfile::tempdir().unwrap();
    let bin_dir = root.path().join("bin");
    let cwd_dir = root.path().join("cwd");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::create_dir_all(&cwd_dir).unwrap();

    // VS Code ships an extensionless POSIX script `bin\code` alongside `bin\code.cmd`.
    fs::write(bin_dir.join("code"), "#!/bin/sh\nexit 1\n").unwrap();
    fs::write(
        bin_dir.join("code.cmd"),
        "@echo off\r\necho saved>> \"%~1\"\r\n",
    )
    .unwrap();
    // Extensionless direct path should also resolve via PATHEXT.
    fs::write(
        bin_dir.join("direct_ed.cmd"),
        "@echo off\r\necho direct>> \"%~1\"\r\n",
    )
    .unwrap();
    // Bare name present only in CWD must NOT shadow PATH.
    fs::write(
        cwd_dir.join("cwd_only_ed.cmd"),
        "@echo off\r\necho cwd>> \"%~1\"\r\n",
    )
    .unwrap();

    let edit_path = root.path().join("edit.txt");
    fs::write(&edit_path, "line1\n").unwrap();
    let before = onomedit_core::edit_file::signature(&edit_path).unwrap();

    let old_path = std::env::var_os("PATH");
    let old_pathext = std::env::var_os("PATHEXT");
    let old_cwd = std::env::current_dir().unwrap();
    let mut paths = vec![bin_dir.clone()];
    if let Some(path) = &old_path {
        paths.extend(std::env::split_paths(path));
    }
    unsafe {
        std::env::set_var("PATH", std::env::join_paths(paths).unwrap());
        std::env::set_var("PATHEXT", ".COM;.EXE;.BAT;.CMD");
    }
    std::env::set_current_dir(&cwd_dir).unwrap();

    let code_result = onomedit_platform::editor::launch_and_wait(
        "code",
        &edit_path,
        before,
        false,
        Duration::from_secs(5),
        |_| {},
    );
    let direct_edit = root.path().join("direct.txt");
    fs::write(&direct_edit, "line1\n").unwrap();
    let direct_before = onomedit_core::edit_file::signature(&direct_edit).unwrap();
    let direct_result = onomedit_platform::editor::launch_and_wait(
        &command_arg(&bin_dir.join("direct_ed").to_string_lossy()),
        &direct_edit,
        direct_before,
        false,
        Duration::from_secs(5),
        |_| {},
    );
    let cwd_result = onomedit_platform::editor::launch_and_wait(
        "cwd_only_ed",
        &edit_path,
        before,
        false,
        Duration::from_secs(2),
        |_| {},
    );

    std::env::set_current_dir(old_cwd).unwrap();
    unsafe {
        match old_path {
            Some(path) => std::env::set_var("PATH", path),
            None => std::env::remove_var("PATH"),
        }
        match old_pathext {
            Some(value) => std::env::set_var("PATHEXT", value),
            None => std::env::remove_var("PATHEXT"),
        }
    }

    code_result.expect("PATHEXT .cmd must beat extensionless POSIX bin\\code");
    assert!(fs::read_to_string(&edit_path).unwrap().contains("saved"));
    direct_result.expect("direct path without extension must resolve via PATHEXT");
    assert!(fs::read_to_string(&direct_edit).unwrap().contains("direct"));
    assert!(
        matches!(
            cwd_result,
            Err(onomedit_platform::editor::EditorError::NotFound(_))
        ),
        "bare command must not resolve from CWD: {cwd_result:?}"
    );
}

#[cfg(windows)]
#[test]
fn windows_batch_metacharacters_in_paths_and_args_do_not_inject_commands() {
    let root = tempfile::tempdir().unwrap();
    let amp_dir = root.path().join("A&B");
    fs::create_dir_all(&amp_dir).unwrap();
    let edit_path = amp_dir.join("edit.txt");
    fs::write(&edit_path, "line1\n").unwrap();
    let before = onomedit_core::edit_file::signature(&edit_path).unwrap();
    let sentinel = root.path().join("pwned.txt");

    let script = root.path().join("editor.cmd");
    fs::write(&script, "@echo off\r\necho saved>> \"%~2\"\r\n").unwrap();

    // 1. Arguments containing embedded `"` must be safely rejected before spawning cmd.exe.
    let quoted_injection = format!(
        "{} 'safe\"&echo pwned>{}'",
        command_arg(&script.to_string_lossy()),
        sentinel.display()
    );
    let rejected = onomedit_platform::editor::launch_and_wait(
        &quoted_injection,
        &edit_path,
        before,
        false,
        Duration::from_secs(5),
        |_| {},
    );
    assert!(
        matches!(
            rejected,
            Err(onomedit_platform::editor::EditorError::Launch { ref source, .. })
                if source.kind() == std::io::ErrorKind::InvalidInput
        ),
        "expected InvalidInput launch rejection for embedded quote, got: {rejected:?}"
    );
    assert!(!sentinel.exists(), "cmd metacharacter injection occurred!");
    assert_eq!(fs::read_to_string(&edit_path).unwrap(), "line1\n");

    // 2. Arguments and paths containing `& | < > ^ ( ) %` without `"` still execute safely.
    let safe_meta_command = format!(
        "{} 'safe&|<>^()%TEMP%echo pwned>{}'",
        command_arg(&script.to_string_lossy()),
        sentinel.display()
    );
    onomedit_platform::editor::launch_and_wait(
        &safe_meta_command,
        &edit_path,
        before,
        false,
        Duration::from_secs(5),
        |_| {},
    )
    .expect("batch editor with cmd metacharacters (without quotes) should succeed safely");

    assert!(!sentinel.exists(), "cmd metacharacter injection occurred!");
    assert!(fs::read_to_string(&edit_path).unwrap().contains("saved"));
}

#[cfg(windows)]
#[test]
fn windows_batch_editor_with_forward_slash_path_launches_successfully() {
    let root = tempfile::tempdir().unwrap();
    let tools_dir = root.path().join("editor tools");
    fs::create_dir_all(&tools_dir).unwrap();
    let script = tools_dir.join("forward_editor.cmd");
    fs::write(&script, "@echo off\r\necho saved>> \"%~1\"\r\n").unwrap();

    let edit_path = root.path().join("edit.txt");
    fs::write(&edit_path, "line1\n").unwrap();
    let before = onomedit_core::edit_file::signature(&edit_path).unwrap();

    let forward_slash_script = script.to_string_lossy().replace('\\', "/");
    assert!(forward_slash_script.contains('/'));
    let command = command_arg(&forward_slash_script);

    onomedit_platform::editor::launch_and_wait(
        &command,
        &edit_path,
        before,
        false,
        Duration::from_secs(5),
        |_| {},
    )
    .expect("batch editor configured with forward slashes should succeed");

    assert!(fs::read_to_string(&edit_path).unwrap().contains("saved"));
}

#[cfg(windows)]
#[test]
fn windows_batch_arguments_preserve_exclamation_vars_without_delayed_expansion() {
    let _environment_guard = ENVIRONMENT_LOCK.lock().expect("lock process environment");
    let fake_editor = test_editor();
    let root = tempfile::tempdir().unwrap();
    let edit_path = root.path().join("edit.txt");
    fs::write(&edit_path, "line1\n").unwrap();
    let before = onomedit_core::edit_file::signature(&edit_path).unwrap();

    let script = root.path().join("wrap.cmd");
    fs::write(
        &script,
        format!("@echo off\r\n\"{}\" %*\r\n", fake_editor.display()),
    )
    .unwrap();

    let previous = std::env::var_os("ONOMEDIT_DELAYED_TEST");
    unsafe {
        std::env::set_var("ONOMEDIT_DELAYED_TEST", "expanded");
    }
    let command = format!(
        "{} set 1 a!ONOMEDIT_DELAYED_TEST!b",
        command_arg(&script.to_string_lossy())
    );
    let result = onomedit_platform::editor::launch_and_wait(
        &command,
        &edit_path,
        before,
        false,
        Duration::from_secs(5),
        |_| {},
    );
    unsafe {
        match previous {
            Some(value) => std::env::set_var("ONOMEDIT_DELAYED_TEST", value),
            None => std::env::remove_var("ONOMEDIT_DELAYED_TEST"),
        }
    }

    result.expect("batch wrapper with !VAR! argument should succeed");
    assert_eq!(
        fs::read_to_string(&edit_path).unwrap(),
        "a!ONOMEDIT_DELAYED_TEST!b\n"
    );
}

#[test]
fn launch_and_wait_emits_editor_events_into_debug_log() {
    let fake_editor = test_editor();
    let root = tempfile::tempdir().unwrap();
    let edit_path = root.path().join("edit.txt");
    let debug_path = root.path().join("debug.log");
    fs::write(&edit_path, "old_name\n").unwrap();
    let before = onomedit_core::edit_file::signature(&edit_path).unwrap();

    let guard = onomedit_core::debug_log::start_session(onomedit_core::debug_log::DebugOptions {
        console_stderr: false,
        file_path: Some(debug_path.clone()),
        binary: "onomedit-platform-test".into(),
        mode: "cli".into(),
        args: vec!["--debug".into()],
    });
    assert!(guard.file_init_error().is_none());

    let command = format!(
        "{} set 1 new_name",
        command_arg(&fake_editor.to_string_lossy())
    );
    onomedit_platform::editor::launch_and_wait(
        &command,
        &edit_path,
        before,
        false,
        Duration::from_secs(5),
        |_| {},
    )
    .expect("mock editor should update edit file");

    drop(guard);

    let content = fs::read_to_string(&debug_path).unwrap();
    assert!(
        content.contains("[platform.editor] launch status=spawned"),
        "missing launch event:\n{content}"
    );
    assert!(
        content.contains("strategy=process_wait"),
        "missing strategy field:\n{content}"
    );
    assert!(
        content.contains("[platform.editor] wait status=exited_ok"),
        "missing exit completion event:\n{content}"
    );
}

#[test]
fn poll_save_waits_for_truncate_then_write_save_to_settle() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("truncate_save.txt");
    fs::write(&path, "original\n").unwrap();
    let before = onomedit_core::edit_file::signature(&path).unwrap();
    let command = format!("{} launcher", command_arg(&test_editor().to_string_lossy()));
    let path_for_thread = path.clone();
    let mut triggered = false;

    onomedit_platform::editor::launch_and_wait(
        &command,
        &path,
        before,
        true,
        Duration::from_secs(3),
        |_| {
            if !triggered {
                triggered = true;
                let target = path_for_thread.clone();
                std::thread::spawn(move || {
                    // Simulate a non-atomic editor that truncates to 0 bytes, pauses, then writes.
                    fs::write(&target, "").unwrap();
                    std::thread::sleep(Duration::from_millis(30));
                    fs::write(&target, "final saved content\n").unwrap();
                });
            }
        },
    )
    .expect("poll_save should wait for truncate-then-write to settle");

    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "final saved content\n",
        "poll_save returned prematurely on the truncated 0-byte state"
    );
}

#[test]
fn foreground_terminal_editor_is_terminated_on_timeout() {
    // Keep the simulated timeout away from the developer's own terminal and
    // verify that cleanup does not leak control sequences into either pipe.
    const CHILD: &str = "ONOMEDIT_TEST_REDIRECTED_EDITOR";
    if std::env::var_os(CHILD).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "foreground_terminal_editor_is_terminated_on_timeout",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        assert!(!output.stdout.contains(&0x1b));
        assert!(!output.stderr.contains(&0x1b));
        return;
    }

    let root = tempfile::tempdir().unwrap();
    let nvim_exe = named_test_editor(root.path(), if cfg!(windows) { "nvim.exe" } else { "nvim" });

    let edit_path = root.path().join("edit.txt");
    fs::write(&edit_path, "original\n").unwrap();
    let before = onomedit_core::edit_file::signature(&edit_path).unwrap();

    // `delay 0.6` sleeps 600ms before appending `\nsaved`. With a 150ms timeout,
    // `launch_and_wait` must terminate the foreground nvim child before it writes.
    let command = format!("{} delay 0.6", command_arg(&nvim_exe.to_string_lossy()));
    let result = onomedit_platform::editor::launch_and_wait(
        &command,
        &edit_path,
        before,
        false,
        Duration::from_millis(150),
        |_| {},
    );
    assert!(
        matches!(result, Err(onomedit_platform::editor::EditorError::Timeout)),
        "expected Timeout, got: {result:?}"
    );

    std::thread::sleep(Duration::from_millis(650));
    assert_eq!(
        fs::read_to_string(&edit_path).unwrap(),
        "original\n",
        "foreground nvim child was not terminated on timeout"
    );
}
