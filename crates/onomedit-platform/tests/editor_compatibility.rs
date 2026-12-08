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
fn vim_and_neovim_use_process_exit_even_after_quick_exit() {
    let root = tempfile::tempdir().unwrap();
    let executable = root.path().join("Nvim.EXE");
    fs::copy(test_editor(), &executable).expect("copy fake editor as Neovim");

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
