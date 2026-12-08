use std::env;
#[cfg(windows)]
use std::ffi::{OsStr, OsString};
#[cfg(windows)]
use std::os::windows::ffi::{OsStrExt, OsStringExt};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use onomedit_core::edit_file::{Signature, signature};
use thiserror::Error;

pub const QUICK_EXIT: Duration = Duration::from_secs(2);
pub const POLL_INTERVAL: Duration = Duration::from_millis(300);
pub const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(50);

const SAVE_POLL_EDITORS: &[&str] = &[
    "code",
    "code-insiders",
    "codium",
    "gedit",
    "kate",
    "mousepad",
    "notepad",
    "notepad++",
    "pluma",
    "subl",
    "sublime_text",
];

#[derive(Debug, Error)]
pub enum EditorError {
    #[error("编辑器命令为空，请先配置（config set-editor / config set editor）")]
    EmptyCommand,
    #[error("编辑器命令中的引号未闭合")]
    UnclosedQuote,
    #[error("找不到可执行文件 {0:?}，请检查 PATH 或配置编辑器完整路径")]
    NotFound(String),
    #[error("无法启动编辑器 {command:?}: {source}")]
    Launch {
        command: String,
        source: std::io::Error,
    },
    #[error("无法检查临时文件: {0}")]
    Signature(#[from] std::io::Error),
    #[error("Editor exited unsuccessfully: {0}")]
    Exit(ExitStatus),
    #[error("Editor wait timed out; operation cancelled")]
    Timeout,
}

pub fn split_command(command: &str) -> Result<Vec<String>, EditorError> {
    if command.trim().is_empty() {
        return Err(EditorError::EmptyCommand);
    }
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    for ch in command.chars() {
        if escaped && !cfg!(windows) {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' && !cfg!(windows) {
            escaped = true;
        } else if matches!(ch, '\'' | '"') {
            if quote == Some(ch) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(ch);
            } else {
                current.push(ch);
            }
        } else if ch.is_whitespace() && quote.is_none() {
            if !current.is_empty() {
                args.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if quote.is_some() {
        return Err(EditorError::UnclosedQuote);
    }
    if escaped {
        current.push('\\');
    }
    if !current.is_empty() {
        args.push(current);
    }
    if args.first().is_none_or(|arg| arg.trim().is_empty()) {
        return Err(EditorError::EmptyCommand);
    }
    Ok(args)
}

pub fn launch_and_wait(
    editor_command: &str,
    edit_path: &Path,
    original_signature: Signature,
    multi_tab: bool,
    timeout: Duration,
    mut on_status: impl FnMut(&str),
) -> Result<(), EditorError> {
    let args = split_command(editor_command)?;
    let executable =
        resolve_command(&args[0]).ok_or_else(|| EditorError::NotFound(args[0].clone()))?;
    let started = Instant::now();
    let deadline = started + timeout;
    let mut process =
        spawn(&executable, &args[1..], edit_path).map_err(|source| EditorError::Launch {
            command: editor_command.into(),
            source,
        })?;
    let foreground_process_editor = is_foreground_process_editor(&executable);
    if !foreground_process_editor && (multi_tab || uses_save_polling(&executable)) {
        if multi_tab {
            on_status("编辑器已启动（多标签模式），等待文件保存…");
        } else {
            on_status("检测到单实例/标签式编辑器，等待文件保存…");
        }
        poll_save(
            edit_path,
            original_signature,
            deadline,
            &mut process,
            &mut on_status,
        )?;
        return Ok(());
    }
    loop {
        let observed = observe_before_deadline(deadline, Instant::now, || {
            process.try_wait().map_err(|source| EditorError::Launch {
                command: editor_command.into(),
                source,
            })
        });
        let status = match observed {
            Err(EditorError::Timeout) => {
                on_status("等待编辑器超时，操作已中止");
                return Err(EditorError::Timeout);
            }
            other => other?,
        };
        if let Some(status) = status {
            if !status.success() {
                return Err(EditorError::Exit(status));
            }
            if !foreground_process_editor
                && started.elapsed() < QUICK_EXIT
                && signature(edit_path)? == original_signature
            {
                on_status("检测到启动器型编辑器，等待文件保存（超时后放弃）…");
                return poll_save(
                    edit_path,
                    original_signature,
                    deadline,
                    &mut process,
                    &mut on_status,
                );
            }
            if Instant::now() >= deadline {
                on_status("等待编辑器超时，操作已中止");
                return Err(EditorError::Timeout);
            }
            return Ok(());
        }
        thread::sleep(
            PROCESS_POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())),
        );
    }
}

fn uses_save_polling(executable: &Path) -> bool {
    let name = executable
        .file_stem()
        .unwrap_or(executable.as_os_str())
        .to_string_lossy()
        .to_ascii_lowercase();
    SAVE_POLL_EDITORS.contains(&name.as_str())
}

fn is_foreground_process_editor(executable: &Path) -> bool {
    let name = executable
        .file_stem()
        .unwrap_or(executable.as_os_str())
        .to_string_lossy()
        .to_ascii_lowercase();
    matches!(name.as_str(), "nvim" | "vim")
}

fn poll_save(
    path: &Path,
    original: Signature,
    deadline: Instant,
    process: &mut Child,
    on_status: &mut impl FnMut(&str),
) -> Result<(), EditorError> {
    loop {
        let observed = observe_before_deadline(deadline, Instant::now, || {
            if let Some(status) = process.try_wait()? {
                if !status.success() {
                    return Err(EditorError::Exit(status));
                }
            }
            Ok(signature(path)? != original)
        });
        match observed {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(EditorError::Timeout) => {
                on_status("等待保存超时，已中止");
                return Err(EditorError::Timeout);
            }
            Err(error) => return Err(error),
        }
        thread::sleep(POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())));
    }
}

// Observing a completion can itself cross the deadline (process query or file
// hashing). Confirm eligibility after the observation as well as before it.
fn observe_before_deadline<T>(
    deadline: Instant,
    now: impl Fn() -> Instant,
    observe: impl FnOnce() -> Result<T, EditorError>,
) -> Result<T, EditorError> {
    if now() >= deadline {
        return Err(EditorError::Timeout);
    }
    let result = observe();
    if now() >= deadline {
        return Err(EditorError::Timeout);
    }
    result
}

fn spawn(executable: &Path, arguments: &[String], edit_path: &Path) -> std::io::Result<Child> {
    #[cfg(windows)]
    if executable
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
    {
        return Command::new("cmd")
            .args(["/D", "/S", "/C"])
            .raw_arg(windows_batch_command_line(executable, arguments, edit_path))
            .spawn();
    }
    Command::new(executable)
        .args(arguments)
        .arg(edit_path)
        .spawn()
}

#[cfg(windows)]
fn windows_batch_command_line(
    executable: &Path,
    arguments: &[String],
    edit_path: &Path,
) -> OsString {
    let mut command = vec![b'"' as u16];
    let values = std::iter::once(executable.as_os_str())
        .chain(arguments.iter().map(OsStr::new))
        .chain(std::iter::once(edit_path.as_os_str()));
    for (index, value) in values.enumerate() {
        if index > 0 {
            command.push(b' ' as u16);
        }
        push_windows_argument(&mut command, value);
    }
    command.push(b'"' as u16);
    OsString::from_wide(&command)
}

#[cfg(windows)]
fn push_windows_argument(command: &mut Vec<u16>, value: &OsStr) {
    let value: Vec<u16> = value.encode_wide().collect();
    let quoted = value.is_empty() || value.iter().any(|ch| matches!(*ch, 0x20 | 0x09));
    if quoted {
        command.push(b'"' as u16);
    }

    let mut backslashes = 0;
    for ch in value {
        if ch == b'\\' as u16 {
            backslashes += 1;
        } else if ch == b'"' as u16 {
            command.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2 + 1));
            command.push(ch);
            backslashes = 0;
        } else {
            command.extend(std::iter::repeat_n(b'\\' as u16, backslashes));
            command.push(ch);
            backslashes = 0;
        }
    }
    command.extend(std::iter::repeat_n(
        b'\\' as u16,
        backslashes * if quoted { 2 } else { 1 },
    ));
    if quoted {
        command.push(b'"' as u16);
    }
}

fn resolve_command(command: &str) -> Option<PathBuf> {
    let direct = PathBuf::from(command);
    if direct.is_file() {
        return Some(direct);
    }
    let path = env::var_os("PATH")?;
    #[cfg(windows)]
    let extensions: Vec<String> = env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
        .split(';')
        .map(str::to_owned)
        .collect();
    for directory in env::split_paths(&path) {
        let candidate = directory.join(command);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        for extension in &extensions {
            let candidate = directory.join(format!("{command}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_observations_at_or_after_deadline_always_timeout() {
        use std::cell::Cell;
        let started = Instant::now();
        let deadline = started + Duration::from_secs(1);
        for observed_at in [deadline, deadline + Duration::from_nanos(1)] {
            // Process completion and valid-save observations share this guard.
            for completion in [false, true] {
                let clock = Cell::new(started);
                let result = observe_before_deadline(
                    deadline,
                    || clock.get(),
                    || {
                        clock.set(observed_at);
                        Ok(completion)
                    },
                );
                assert!(matches!(result, Err(EditorError::Timeout)));
            }
        }
        assert!(observe_before_deadline(deadline, || started, || Ok(true)).unwrap());
        let called = Cell::new(false);
        let result = observe_before_deadline(
            deadline,
            || deadline,
            || {
                called.set(true);
                Ok(())
            },
        );
        assert!(matches!(result, Err(EditorError::Timeout)));
        assert!(!called.get());
    }

    #[test]
    fn splits_plain_and_quoted_commands() {
        assert_eq!(split_command("code -w").unwrap(), ["code", "-w"]);
        assert_eq!(
            split_command("\"C:\\Program Files\\edit.exe\" -w").unwrap(),
            ["C:\\Program Files\\edit.exe", "-w"]
        );
        assert!(matches!(
            split_command("   "),
            Err(EditorError::EmptyCommand)
        ));
    }

    #[test]
    fn known_single_instance_editors_poll_for_saves() {
        for editor in [
            "notepad.exe",
            "NOTEPAD++.EXE",
            "code.exe",
            "code-insiders",
            "codium",
            "subl.exe",
            "sublime_text.exe",
            "gedit",
            "kate",
        ] {
            assert!(
                uses_save_polling(Path::new(editor)),
                "{editor} should use save polling"
            );
        }
        for editor in ["vim.exe", "nvim", "nano", "emacsclient"] {
            assert!(
                !uses_save_polling(Path::new(editor)),
                "{editor} should wait for its process"
            );
        }
    }

    #[test]
    fn vim_and_neovim_are_foreground_process_editors() {
        for editor in [
            "nvim",
            "nvim.exe",
            "Nvim.EXE",
            Path::new("Editors").join("nvim").to_str().unwrap(),
            Path::new("Editors").join("VIM.EXE").to_str().unwrap(),
            "/usr/bin/nvim",
            "/usr/bin/vim",
        ] {
            assert!(
                is_foreground_process_editor(Path::new(editor)),
                "{editor} should wait for its foreground process"
            );
        }
        for editor in ["nano", "emacsclient", "code.exe"] {
            assert!(
                !is_foreground_process_editor(Path::new(editor)),
                "{editor} should not be classified as a foreground terminal editor"
            );
        }
    }
}
