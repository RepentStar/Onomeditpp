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
const SETTLE_INTERVAL: Duration = Duration::from_millis(50);

const SAVE_POLL_EDITORS: &[&str] = &[
    "code",
    "code-insiders",
    "codium",
    "geany",
    "gedit",
    "gnome-text-editor",
    "kate",
    "mousepad",
    "notepad",
    "notepad++",
    "pluma",
    "subl",
    "sublime_text",
    "xed",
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
    split_command_with_platform(command, cfg!(windows))
}

fn split_command_with_platform(command: &str, windows: bool) -> Result<Vec<String>, EditorError> {
    if command.trim().is_empty() {
        return Err(EditorError::EmptyCommand);
    }
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut token_started = false;
    for ch in command.chars() {
        if escaped && !windows {
            current.push(ch);
            escaped = false;
            token_started = true;
        } else if ch == '\\' && !windows && quote != Some('\'') {
            escaped = true;
            token_started = true;
        } else if matches!(ch, '\'' | '"') {
            token_started = true;
            if quote == Some(ch) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(ch);
            } else {
                current.push(ch);
            }
        } else if ch.is_whitespace() && quote.is_none() {
            if token_started {
                args.push(std::mem::take(&mut current));
                token_started = false;
            }
        } else {
            current.push(ch);
            token_started = true;
        }
    }
    if quote.is_some() {
        return Err(EditorError::UnclosedQuote);
    }
    if escaped {
        current.push('\\');
        token_started = true;
    }
    if token_started {
        args.push(current);
    }
    if args.first().is_none_or(|arg| arg.trim().is_empty()) {
        return Err(EditorError::EmptyCommand);
    }
    Ok(args)
}

fn compute_deadline(started: Instant, timeout: Duration) -> Instant {
    const MAX_WAIT: Duration = Duration::from_secs(30 * 365 * 24 * 60 * 60);
    started
        .checked_add(timeout)
        .or_else(|| started.checked_add(MAX_WAIT))
        .unwrap_or(started)
}

fn has_explicit_wait_flag(arguments: &[String]) -> bool {
    arguments
        .iter()
        .any(|arg| matches!(arg.as_str(), "-w" | "--wait" | "-W"))
}

fn is_transient_signature_error(error: &std::io::Error) -> bool {
    let common = matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
    );
    #[cfg(windows)]
    {
        common || matches!(error.raw_os_error(), Some(32 | 33))
    }
    #[cfg(not(windows))]
    {
        common
    }
}

struct ChildGuard {
    child: Option<Child>,
    exited: bool,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self {
            child: Some(child),
            exited: false,
        }
    }

    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        if self.exited {
            return Ok(None);
        }
        let status = self
            .child
            .as_mut()
            .expect("child present while not exited")
            .try_wait()?;
        if status.is_some() {
            self.exited = true;
        }
        Ok(status)
    }

    fn terminate_foreground(&mut self) {
        if self.exited {
            return;
        }
        let Some(mut child) = self.child.take() else {
            self.exited = true;
            return;
        };
        if matches!(child.try_wait(), Ok(Some(_))) {
            self.exited = true;
            return;
        }
        #[cfg(unix)]
        {
            const SIGTERM: i32 = 15;
            const GRACEFUL_WAIT: Duration = Duration::from_millis(200);
            const GRACEFUL_POLL: Duration = Duration::from_millis(10);
            unsafe extern "C" {
                fn kill(pid: i32, sig: i32) -> i32;
            }
            if let Ok(pid) = i32::try_from(child.id())
                && pid > 0
            {
                // SAFETY: `child` has not been reaped yet (`try_wait` returned `None`),
                // so its PID still identifies this child process and cannot have been reused.
                // Sending `SIGTERM` gives terminal editors (vim/nvim) a chance to restore TTY state.
                unsafe {
                    kill(pid, SIGTERM);
                }
                let grace_deadline = Instant::now() + GRACEFUL_WAIT;
                loop {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        self.exited = true;
                        return;
                    }
                    let remaining = grace_deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    thread::sleep(GRACEFUL_POLL.min(remaining));
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        self.exited = true;
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if !self.exited
            && let Some(mut child) = self.child.take()
        {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            let _ = thread::Builder::new()
                .name("onomedit-reaper".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
    }
}

pub fn launch_and_wait(
    editor_command: &str,
    edit_path: &Path,
    original_signature: Signature,
    multi_tab: bool,
    timeout: Duration,
    mut on_status: impl FnMut(&str),
) -> Result<(), EditorError> {
    let mut args = split_command(editor_command)?;
    let graphical_vim = inject_graphical_vim_nofork(&mut args);
    let executable = match resolve_command(&args[0]) {
        Some(executable) => executable,
        None => {
            onomedit_core::debug_warn!(
                "platform.editor",
                "launch status=not_found command={:?}",
                args[0]
            );
            return Err(EditorError::NotFound(args[0].clone()));
        }
    };
    let started = Instant::now();
    let deadline = compute_deadline(started, timeout);
    let child = spawn(&executable, &args[1..], edit_path).map_err(|source| {
        onomedit_core::debug_warn!(
            "platform.editor",
            "launch status=spawn_failed exe={:?} arg_count={} err={}",
            executable.display(),
            args.len().saturating_sub(1),
            source
        );
        EditorError::Launch {
            command: editor_command.into(),
            source,
        }
    })?;
    let pid = child.id();
    let mut process = ChildGuard::new(child);
    let foreground_process_editor = is_foreground_process_editor(&executable)
        || (!graphical_vim && is_gui_vim_executable(Path::new(&args[0])));
    let explicit_wait = !multi_tab
        && (has_explicit_wait_flag(&args[1..]) || graphical_vim_blocks(graphical_vim, &args[1..]));
    let save_polling_editor = uses_save_polling(&executable);
    let strategy = if foreground_process_editor {
        "foreground_process"
    } else if multi_tab {
        "multi_tab"
    } else if explicit_wait {
        "explicit_wait"
    } else if save_polling_editor {
        "save_poll"
    } else {
        "process_wait"
    };
    onomedit_core::debug_event!(
        "platform.editor",
        "launch status=spawned exe={:?} arg_count={} strategy={} pid={} multi_tab={} timeout_ms={}",
        executable.display(),
        args.len().saturating_sub(1),
        strategy,
        pid,
        multi_tab,
        timeout.as_millis()
    );
    if !foreground_process_editor && (multi_tab || (save_polling_editor && !explicit_wait)) {
        if multi_tab {
            on_status("编辑器已启动（多标签模式），等待文件保存…");
        } else {
            on_status("检测到单实例/标签式编辑器，等待文件保存…");
        }
        poll_save(
            edit_path,
            original_signature,
            started,
            deadline,
            pid,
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
                if foreground_process_editor && !graphical_vim {
                    process.terminate_foreground();
                }
                onomedit_core::debug_warn!(
                    "platform.editor",
                    "wait status=timeout pid={} strategy={} elapsed_ms={}",
                    pid,
                    strategy,
                    started.elapsed().as_millis()
                );
                on_status("等待编辑器超时，操作已中止");
                return Err(EditorError::Timeout);
            }
            other => other?,
        };
        if let Some(status) = status {
            if !status.success() {
                onomedit_core::debug_warn!(
                    "platform.editor",
                    "wait status=exit_error pid={} exit={} elapsed_ms={}",
                    pid,
                    status,
                    started.elapsed().as_millis()
                );
                return Err(EditorError::Exit(status));
            }
            let unchanged = match signature(edit_path) {
                Ok(current) => current == original_signature,
                Err(error) if is_transient_signature_error(&error) => true,
                Err(error) => return Err(EditorError::Signature(error)),
            };
            if !foreground_process_editor
                && !explicit_wait
                && started.elapsed() < QUICK_EXIT
                && unchanged
            {
                onomedit_core::debug_event!(
                    "platform.editor",
                    "wait status=quick_exit_fallback pid={} transition=save_poll elapsed_ms={}",
                    pid,
                    started.elapsed().as_millis()
                );
                on_status("检测到启动器型编辑器，等待文件保存（超时后放弃）…");
                return poll_save(
                    edit_path,
                    original_signature,
                    started,
                    deadline,
                    pid,
                    &mut process,
                    &mut on_status,
                );
            }
            if Instant::now() >= deadline {
                onomedit_core::debug_warn!(
                    "platform.editor",
                    "wait status=timeout_after_exit pid={} elapsed_ms={}",
                    pid,
                    started.elapsed().as_millis()
                );
                on_status("等待编辑器超时，操作已中止");
                return Err(EditorError::Timeout);
            }
            onomedit_core::debug_event!(
                "platform.editor",
                "wait status=exited_ok pid={} exit={} elapsed_ms={}",
                pid,
                status,
                started.elapsed().as_millis()
            );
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

fn inject_graphical_vim_nofork(args: &mut Vec<String>) -> bool {
    let graphical_vim = is_graphical_vim(args);
    if graphical_vim
        && !args[1..]
            .iter()
            .take_while(|arg| arg.as_str() != "--")
            .any(|arg| matches!(arg.as_str(), "-f" | "--nofork" | "-gf" | "-fg"))
    {
        // GUI Vim otherwise forks and its launcher exits before editing ends.
        args.insert(1, "-f".into());
    }
    graphical_vim
}

fn is_gui_vim_executable(executable: &Path) -> bool {
    executable
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("gvim") || stem.eq_ignore_ascii_case("mvim"))
}

// After -f injection, a local GUI exits only when the window closes. A remote
// invocation can still exit quickly after handing off to another process.
fn graphical_vim_blocks(graphical_vim: bool, flags: &[String]) -> bool {
    graphical_vim
        && !flags
            .iter()
            .take_while(|arg| arg.as_str() != "--")
            .any(|arg| arg.starts_with("--remote"))
}

pub fn is_graphical_vim(args: &[String]) -> bool {
    let Some((executable, flags)) = args.split_first() else {
        return false;
    };
    let executable = Path::new(executable);
    let mut flags = flags.iter().take_while(|arg| arg.as_str() != "--");
    if is_gui_vim_executable(executable) {
        return !flags.any(|arg| arg == "-v");
    }
    executable
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("vim"))
        && flags.any(|arg| matches!(arg.as_str(), "-g" | "-gf" | "-fg"))
}

fn is_foreground_process_editor(executable: &Path) -> bool {
    let name = executable
        .file_stem()
        .unwrap_or(executable.as_os_str())
        .to_string_lossy()
        .to_ascii_lowercase();
    matches!(name.as_str(), "nvim" | "vim")
}

fn observe_save_state(
    path: &Path,
    process: &mut ChildGuard,
) -> Result<Option<Signature>, EditorError> {
    if let Some(status) = process.try_wait()?
        && !status.success()
    {
        return Err(EditorError::Exit(status));
    }
    match signature(path) {
        Ok(current) => Ok(Some(current)),
        Err(error) if is_transient_signature_error(&error) => Ok(None),
        Err(error) => Err(EditorError::Signature(error)),
    }
}

fn poll_save(
    path: &Path,
    original: Signature,
    started: Instant,
    deadline: Instant,
    pid: u32,
    process: &mut ChildGuard,
    on_status: &mut impl FnMut(&str),
) -> Result<(), EditorError> {
    let mut pending: Option<(Signature, u8)> = None;
    loop {
        let observed =
            observe_before_deadline(deadline, Instant::now, || observe_save_state(path, process));
        let sleep_interval = match observed {
            Ok(Some(current)) if current != original => {
                // Non-atomic editors may truncate to 0 bytes before writing content.
                // Wait for consecutive matching observations separated by SETTLE_INTERVAL,
                // requiring an extra settle tick when the candidate is 0 bytes.
                let required_stable: u8 = if current.size == 0 { 2 } else { 1 };
                match pending {
                    Some((last, stable)) if last == current => {
                        let next_stable = stable.saturating_add(1);
                        if next_stable >= required_stable {
                            onomedit_core::debug_event!(
                                "platform.editor",
                                "poll_save status=hit pid={} path={:?} elapsed_ms={}",
                                pid,
                                path.display(),
                                started.elapsed().as_millis()
                            );
                            return Ok(());
                        }
                        pending = Some((current, next_stable));
                    }
                    _ => {
                        pending = Some((current, 0));
                    }
                }
                SETTLE_INTERVAL
            }
            Ok(Some(_)) => {
                pending = None;
                POLL_INTERVAL
            }
            Ok(None) => {
                let was_settling = pending.is_some();
                pending = None;
                if was_settling {
                    SETTLE_INTERVAL
                } else {
                    POLL_INTERVAL
                }
            }
            Err(EditorError::Timeout) => {
                onomedit_core::debug_warn!(
                    "platform.editor",
                    "poll_save status=timeout pid={} elapsed_ms={}",
                    pid,
                    started.elapsed().as_millis()
                );
                on_status("等待保存超时，已中止");
                return Err(EditorError::Timeout);
            }
            Err(EditorError::Exit(status)) => {
                onomedit_core::debug_warn!(
                    "platform.editor",
                    "poll_save status=exit_error pid={} exit={} elapsed_ms={}",
                    pid,
                    status,
                    started.elapsed().as_millis()
                );
                return Err(EditorError::Exit(status));
            }
            Err(error) => {
                onomedit_core::debug_warn!(
                    "platform.editor",
                    "poll_save status=error pid={} err={} elapsed_ms={}",
                    pid,
                    error,
                    started.elapsed().as_millis()
                );
                return Err(error);
            }
        };
        thread::sleep(sleep_interval.min(deadline.saturating_duration_since(Instant::now())));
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

#[cfg(windows)]
const WINDOWS_BATCH_CMD_ARGS: [&str; 4] = ["/V:OFF", "/D", "/S", "/C"];

#[cfg(windows)]
fn windows_cmd_exe() -> PathBuf {
    for var in ["SystemRoot", "WINDIR"] {
        if let Some(root) = env::var_os(var)
            && !root.is_empty()
        {
            let candidate = PathBuf::from(root).join("System32").join("cmd.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    let fallback = PathBuf::from(r"C:\Windows\System32\cmd.exe");
    if fallback.is_file() {
        fallback
    } else {
        PathBuf::from("cmd")
    }
}

#[cfg(windows)]
fn normalize_windows_batch_executable(executable: &Path) -> PathBuf {
    let wide: Vec<u16> = executable
        .as_os_str()
        .encode_wide()
        .map(|ch| if ch == b'/' as u16 { b'\\' as u16 } else { ch })
        .collect();
    PathBuf::from(OsString::from_wide(&wide))
}

fn spawn(executable: &Path, arguments: &[String], edit_path: &Path) -> std::io::Result<Child> {
    #[cfg(windows)]
    if executable
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
    {
        return Command::new(windows_cmd_exe())
            .args(WINDOWS_BATCH_CMD_ARGS)
            .raw_arg(windows_batch_command_line(
                executable, arguments, edit_path,
            )?)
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
) -> std::io::Result<OsString> {
    let normalized_executable = normalize_windows_batch_executable(executable);
    let mut command = vec![b'"' as u16];
    let values = std::iter::once(normalized_executable.as_os_str())
        .chain(arguments.iter().map(OsStr::new))
        .chain(std::iter::once(edit_path.as_os_str()));
    for (index, value) in values.enumerate() {
        if index > 0 {
            command.push(b' ' as u16);
        }
        push_windows_argument(&mut command, value)?;
    }
    command.push(b'"' as u16);
    Ok(OsString::from_wide(&command))
}

#[cfg(windows)]
fn is_cmd_meta(ch: u16) -> bool {
    matches!(
        ch,
        0x20 // space
        | 0x09 // tab
        | 0x22 // "
        | 0x26 // &
        | 0x7c // |
        | 0x3c // <
        | 0x3e // >
        | 0x5e // ^
        | 0x28 // (
        | 0x29 // )
        | 0x25 // %
        | 0x21 // !
        | 0x3b // ;
        | 0x2c // ,
        | 0x3d // =
    )
}

#[cfg(windows)]
fn push_windows_argument(command: &mut Vec<u16>, value: &OsStr) -> std::io::Result<()> {
    let value: Vec<u16> = value.encode_wide().collect();
    if value.iter().any(|ch| matches!(*ch, 0x00 | 0x0a | 0x0d)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "batch command arguments must not contain CR, LF, or NUL",
        ));
    }
    if value.contains(&(b'"' as u16)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Windows batch editor arguments cannot contain '\"'",
        ));
    }
    let quoted = value.is_empty() || value.iter().any(|ch| is_cmd_meta(*ch));
    if !quoted {
        command.extend_from_slice(&value);
        return Ok(());
    }

    command.push(b'"' as u16);
    let mut backslashes = 0usize;
    for ch in value {
        if ch == b'\\' as u16 {
            backslashes += 1;
        } else if ch == b'%' as u16 {
            command.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2));
            command.push(b'"' as u16);
            command.push(b'^' as u16);
            command.push(b'%' as u16);
            command.push(b'"' as u16);
            backslashes = 0;
        } else {
            command.extend(std::iter::repeat_n(b'\\' as u16, backslashes));
            command.push(ch);
            backslashes = 0;
        }
    }
    command.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2));
    command.push(b'"' as u16);
    Ok(())
}

fn has_path_separator(command: &str) -> bool {
    #[cfg(windows)]
    {
        command.contains('/') || command.contains('\\') || command.as_bytes().get(1) == Some(&b':')
    }
    #[cfg(not(windows))]
    {
        command.contains('/')
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

#[cfg(windows)]
fn windows_pathext() -> Vec<String> {
    let raw = env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let extensions: Vec<String> = raw
        .split(';')
        .filter(|ext| !ext.is_empty())
        .map(str::to_owned)
        .collect();
    if extensions.is_empty() {
        [".COM", ".EXE", ".BAT", ".CMD"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    } else {
        extensions
    }
}

#[cfg(windows)]
fn resolve_windows_candidate(base: &Path, extensions: &[String]) -> Option<PathBuf> {
    if base.extension().is_some() && is_executable_file(base) {
        return Some(base.to_path_buf());
    }
    let stem = base.as_os_str();
    for extension in extensions {
        let mut candidate_os = stem.to_os_string();
        candidate_os.push(extension);
        let candidate = PathBuf::from(candidate_os);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn resolve_command(command: &str) -> Option<PathBuf> {
    if command.is_empty() {
        return None;
    }
    #[cfg(windows)]
    let extensions = windows_pathext();
    if has_path_separator(command) {
        let direct = PathBuf::from(command);
        #[cfg(windows)]
        return resolve_windows_candidate(&direct, &extensions);
        #[cfg(not(windows))]
        return is_executable_file(&direct).then_some(direct);
    }
    let path = env::var_os("PATH")?;
    for directory in env::split_paths(&path) {
        if directory.as_os_str().is_empty() {
            continue;
        }
        let candidate = directory.join(command);
        #[cfg(windows)]
        if let Some(resolved) = resolve_windows_candidate(&candidate, &extensions) {
            return Some(resolved);
        }
        #[cfg(not(windows))]
        if is_executable_file(&candidate) {
            return Some(candidate);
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
            split_command("\"/opt/My Editors/edit\" -w").unwrap(),
            ["/opt/My Editors/edit", "-w"]
        );
        assert_eq!(
            split_command_with_platform("\"C:\\Program Files\\edit.exe\" -w", true).unwrap(),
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
            "geany",
            "gedit",
            "gnome-text-editor",
            "kate",
            "xed",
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

    #[test]
    fn split_command_handles_unix_single_quotes_and_empty_quoted_args() {
        assert_eq!(
            split_command_with_platform(r#"myeditor 'a\b' --title '' --empty """#, false).unwrap(),
            ["myeditor", r"a\b", "--title", "", "--empty", ""]
        );
        assert_eq!(
            split_command_with_platform(r#"myeditor "a\"b" c\ d"#, false).unwrap(),
            ["myeditor", "a\"b", "c d"]
        );
        assert_eq!(
            split_command_with_platform(r#"myeditor --title "" --alt ''"#, true).unwrap(),
            ["myeditor", "--title", "", "--alt", ""]
        );
        assert!(matches!(
            split_command_with_platform("\"\"", false),
            Err(EditorError::EmptyCommand)
        ));
        assert!(matches!(
            split_command_with_platform("''", true),
            Err(EditorError::EmptyCommand)
        ));
    }

    #[test]
    fn compute_deadline_caps_huge_timeouts_without_panicking() {
        let started = Instant::now();
        for timeout in [Duration::from_secs_f64(1e15), Duration::MAX] {
            let deadline = compute_deadline(started, timeout);
            assert!(deadline > started);
        }
    }

    #[test]
    fn explicit_wait_flags_are_detected() {
        for args in [
            vec!["-w".to_owned()],
            vec!["--wait".to_owned()],
            vec!["-W".to_owned()],
            vec!["--reuse-window".to_owned(), "-w".to_owned()],
        ] {
            assert!(has_explicit_wait_flag(&args), "{args:?}");
        }
        for args in [
            Vec::<String>::new(),
            vec!["--no-wait".to_owned()],
            vec!["-x".to_owned()],
        ] {
            assert!(!has_explicit_wait_flag(&args), "{args:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_batch_command_line_quotes_metacharacters_and_rejects_control_chars() {
        for bad in ["foo\nbar", "foo\rbar", "foo\0bar", "a\"&calc"] {
            let err = windows_batch_command_line(
                Path::new("C:\\bin\\edit.cmd"),
                &[bad.to_owned()],
                Path::new("C:\\tmp\\edit.txt"),
            )
            .unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
        assert_eq!(WINDOWS_BATCH_CMD_ARGS, ["/V:OFF", "/D", "/S", "/C"]);
        let line = windows_batch_command_line(
            Path::new("C:/bin/my editor.cmd"),
            &[
                "a&b".to_owned(),
                "a|b<c>d^e(f)".to_owned(),
                "a%TEMP%b".to_owned(),
                "a!TEMP!b".to_owned(),
            ],
            Path::new("C:\\Users\\A&B\\edit.txt"),
        )
        .unwrap();
        let text = line.to_string_lossy();
        assert!(text.contains("\"C:\\bin\\my editor.cmd\""), "{text}");
        assert!(text.contains("\"a&b\""), "{text}");
        assert!(text.contains("\"a|b<c>d^e(f)\""), "{text}");
        assert!(text.contains("\"a\"^%\"TEMP\"^%\"b\""), "{text}");
        assert!(text.contains("\"a!TEMP!b\""), "{text}");
        assert!(text.contains("\"C:\\Users\\A&B\\edit.txt\""), "{text}");
    }

    #[test]
    fn graphical_vim_detects_gvim_mvim_and_vim_g_flags() {
        let to_args = |slice: &[&str]| slice.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let joined_gvim = Path::new("Editors").join("GVIM.EXE");
        let joined_gvim = joined_gvim.to_str().unwrap();

        for positive in [
            vec!["gvim"],
            vec!["gvim.exe"],
            vec!["GVIM.EXE", "-u", "NONE"],
            vec![joined_gvim],
            vec!["mvim"],
            vec!["mvim", "--remote-tab-silent"],
            vec!["gvim", "--", "-v"],
            vec!["/usr/bin/gvim"],
            vec!["/opt/homebrew/bin/mvim"],
            vec!["vim", "-g"],
            vec!["vim.exe", "-gf"],
            vec!["VIM", "-fg"],
            vec!["/usr/bin/vim", "-u", "NONE", "-g"],
        ] {
            let args = to_args(&positive);
            assert!(
                is_graphical_vim(&args),
                "{positive:?} should be detected as graphical Vim"
            );
        }

        for negative in [
            vec![],
            vec!["vim"],
            vec!["vim", "-f"],
            vec!["vim", "--", "-g"],
            vec!["gvim", "-v"],
            vec!["mvim", "-v"],
            vec!["nvim", "-g"],
            vec!["code", "-g"],
        ] {
            let args = to_args(&negative);
            assert!(
                !is_graphical_vim(&args),
                "{negative:?} should not be detected as graphical Vim"
            );
        }

        // gvim/mvim are GUI windows, not foreground terminal editors.
        for gui_vim in ["gvim", "gvim.exe", "mvim", "/usr/bin/gvim"] {
            assert!(
                !is_foreground_process_editor(Path::new(gui_vim)),
                "{gui_vim} should not be treated as a foreground terminal editor"
            );
        }
    }

    #[test]
    fn closing_graphical_vim_without_edits_returns_on_process_exit() {
        let root = tempfile::tempdir().unwrap();
        let editor = root
            .path()
            .join(if cfg!(windows) { "gvim.cmd" } else { "gvim" });
        #[cfg(windows)]
        std::fs::write(&editor, "@exit /b 0\r\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&editor, "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let file = root.path().join("edit.txt");
        std::fs::write(&file, "unchanged").unwrap();
        launch_and_wait(
            &format!(r#""{}""#, editor.display()),
            &file,
            signature(&file).unwrap(),
            false,
            Duration::from_secs(5),
            |status| panic!("unexpected polling or timeout: {status}"),
        )
        .unwrap();
    }

    #[test]
    fn local_graphical_vim_quick_exit_does_not_require_a_save() {
        for (command, blocking) in [
            ("gvim", true),
            ("mvim -f", true),
            ("gvim --nofork", true),
            ("vim -gf", true),
            ("gvim -- --remote", true),
            ("gvim --remote", false),
            ("mvim --remote-tab-silent", false),
            ("code", false),
        ] {
            let mut args = split_command(command).unwrap();
            let graphical = inject_graphical_vim_nofork(&mut args);
            assert_eq!(
                graphical_vim_blocks(graphical, &args[1..]),
                blocking,
                "{command}"
            );
        }
    }

    #[test]
    fn inject_graphical_vim_nofork_inserts_once_and_respects_existing_flags_and_double_dash() {
        let to_args = |slice: &[&str]| slice.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();

        for (input, expected) in [
            (vec!["gvim"], vec!["gvim", "-f"]),
            (
                vec!["gvim.exe", "-u", "NONE"],
                vec!["gvim.exe", "-f", "-u", "NONE"],
            ),
            (vec!["mvim", "--", "-f"], vec!["mvim", "-f", "--", "-f"]),
            (vec!["/usr/bin/gvim", "-f"], vec!["/usr/bin/gvim", "-f"]),
            (vec!["gvim", "--nofork"], vec!["gvim", "--nofork"]),
            (
                vec!["mvim", "-f", "-u", "NONE"],
                vec!["mvim", "-f", "-u", "NONE"],
            ),
            (vec!["vim", "-g"], vec!["vim", "-f", "-g"]),
            (vec!["vim", "-gf"], vec!["vim", "-gf"]),
            (vec!["vim", "-fg"], vec!["vim", "-fg"]),
            (vec!["vim", "-g", "--nofork"], vec!["vim", "-g", "--nofork"]),
        ] {
            let mut args = to_args(&input);
            assert!(inject_graphical_vim_nofork(&mut args), "{input:?}");
            assert_eq!(args, to_args(&expected), "{input:?}");
        }

        let mut terminal_vim = to_args(&["vim", "-u", "NONE"]);
        assert!(!inject_graphical_vim_nofork(&mut terminal_vim));
        assert_eq!(terminal_vim, to_args(&["vim", "-u", "NONE"]));
    }

    #[cfg(windows)]
    #[test]
    fn windows_cmd_exe_resolves_system32_cmd() {
        let cmd = windows_cmd_exe();
        let lower = cmd.to_string_lossy().to_ascii_lowercase();
        assert!(
            lower.ends_with("\\system32\\cmd.exe"),
            "expected System32\\cmd.exe, got {cmd:?}"
        );
        assert!(cmd.is_file(), "resolved cmd.exe does not exist: {cmd:?}");
    }
}
