use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use chrono::Local;

static ENABLED: AtomicBool = AtomicBool::new(false);
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);
static STATE: Mutex<Option<DebugState>> = Mutex::new(None);

#[cfg(test)]
pub(crate) static TEST_SESSION_LOCK: Mutex<()> = Mutex::new(());

#[cfg(windows)]
const CONSOLE_EOL: &str = "\r\n";
#[cfg(not(windows))]
const CONSOLE_EOL: &str = "\n";

struct DebugState {
    session_id: u64,
    console_stderr: bool,
    file: Option<File>,
    file_path: Option<PathBuf>,
    file_write_warned: bool,
    init_warning: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DebugOptions {
    pub console_stderr: bool,
    pub file_path: Option<PathBuf>,
    pub binary: String,
    pub mode: String,
    pub args: Vec<String>,
}

pub struct SessionGuard {
    session_id: u64,
    active: bool,
    started: Instant,
    exit_code: i32,
    file_init_error: Option<String>,
}

impl SessionGuard {
    pub fn set_exit_code(&mut self, code: i32) {
        self.exit_code = code;
    }

    pub fn file_init_error(&self) -> Option<&str> {
        self.file_init_error.as_deref()
    }
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        let elapsed_ms = self.started.elapsed().as_millis();
        let mut guard = STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let is_current = guard
            .as_ref()
            .is_some_and(|state| state.session_id == self.session_id);
        if !is_current {
            return;
        }
        if self.active
            && let Some(state) = guard.as_mut()
        {
            let line = format_record(
                "INFO",
                "session",
                format_args!(
                    "=== session end: exit_code={} elapsed_ms={} ===",
                    self.exit_code, elapsed_ms
                ),
            );
            write_record_locked(state, &line);
            if let Some(mut file) = state.file.take() {
                let _ = file.flush();
            }
        }
        *guard = None;
        ENABLED.store(false, Ordering::Release);
    }
}

#[inline]
pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn default_debug_log_path() -> PathBuf {
    crate::config::config_dir().join("debug.log")
}

pub fn init_warning() -> Option<String> {
    let guard = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.as_ref().and_then(|state| state.init_warning.clone())
}

pub fn start_session(options: DebugOptions) -> SessionGuard {
    let started = Instant::now();
    let (opened_file, file_init_error) = match &options.file_path {
        Some(path) => match open_debug_file(path) {
            Ok(file) => (Some(file), None),
            Err(err) => (
                None,
                Some(format!(
                    "failed to open debug log {}: {err}",
                    path.display()
                )),
            ),
        },
        None => (None, None),
    };

    let has_sink = options.console_stderr || opened_file.is_some();
    let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);

    let file_field = match (&options.file_path, opened_file.is_some()) {
        (Some(path), true) => path.display().to_string(),
        (Some(_), false) => "unavailable".to_owned(),
        (None, _) => "none".to_owned(),
    };
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "<unknown>".to_owned());

    let mut guard = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some(DebugState {
        session_id,
        console_stderr: options.console_stderr,
        file: opened_file,
        file_path: options.file_path.clone(),
        file_write_warned: false,
        init_warning: file_init_error.clone(),
    });
    ENABLED.store(has_sink, Ordering::Release);

    if has_sink && let Some(state) = guard.as_mut() {
        let start_line = format_record(
            "INFO",
            "session",
            format_args!(
                "=== session start: bin={} mode={} version={} os={} arch={} console={} file={} cwd={} args={:?} ===",
                options.binary,
                options.mode,
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
                options.console_stderr,
                file_field,
                cwd,
                options.args,
            ),
        );
        write_record_locked(state, &start_line);

        if let Some(warn) = &file_init_error
            && state.console_stderr
        {
            let warn_line = format_record("WARN", "debug_log", format_args!("{warn}"));
            write_stderr_line(&warn_line);
        }
    }
    drop(guard);

    SessionGuard {
        session_id,
        active: has_sink,
        started,
        exit_code: 0,
        file_init_error,
    }
}

pub fn log_event(level: &str, target: &str, args: fmt::Arguments<'_>) {
    if !is_enabled() {
        return;
    }
    let line = format_record(level, target, args);
    let mut guard = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut() {
        write_record_locked(state, &line);
    }
}

#[macro_export]
macro_rules! debug_event {
    ($target:expr, $($arg:tt)+) => {
        if $crate::debug_log::is_enabled() {
            $crate::debug_log::log_event("DEBUG", $target, ::std::format_args!($($arg)+));
        }
    };
}

#[macro_export]
macro_rules! debug_warn {
    ($target:expr, $($arg:tt)+) => {
        if $crate::debug_log::is_enabled() {
            $crate::debug_log::log_event("WARN", $target, ::std::format_args!($($arg)+));
        }
    };
}

fn format_record(level: &str, target: &str, args: fmt::Arguments<'_>) -> String {
    let timestamp = Local::now().format("%Y-%m-%dT%H:%M:%S%.3f%:z");
    let pid = std::process::id();
    let thread = current_thread_label();
    let raw_message = fmt::format(args);
    let message = escape_single_line(&raw_message);
    format!("[{timestamp}] [{level}] [pid={pid}] [{thread}] [{target}] {message}")
}

fn current_thread_label() -> String {
    let current = std::thread::current();
    if let Some(name) = current.name().filter(|name| !name.is_empty()) {
        escape_single_line(name)
    } else {
        let raw = format!("{:?}", current.id());
        if let Some(id) = raw
            .strip_prefix("ThreadId(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            format!("worker-{id}")
        } else {
            "worker".to_owned()
        }
    }
}

fn escape_single_line(input: &str) -> String {
    if !input.contains(['\r', '\n']) {
        return input.to_owned();
    }
    let mut escaped = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '\r' => escaped.push_str("\\r"),
            '\n' => escaped.push_str("\\n"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn open_debug_file(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        match fs::symlink_metadata(parent) {
            Ok(meta) => {
                if !meta.is_dir() || crate::native_move::is_redirect(&meta) {
                    return Err(io::Error::other(
                        "debug log parent directory must be an ordinary directory",
                    ));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                fs::create_dir_all(parent)?;
                let meta = fs::symlink_metadata(parent)?;
                if !meta.is_dir() || crate::native_move::is_redirect(&meta) {
                    return Err(io::Error::other(
                        "debug log parent directory must be an ordinary directory",
                    ));
                }
            }
            Err(err) => return Err(err),
        }
    }

    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.is_file() || crate::native_move::is_redirect(&meta) {
                return Err(io::Error::other(
                    "debug log path must be an ordinary file, not a symlink or directory",
                ));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || crate::native_move::is_redirect(&meta) {
        return Err(io::Error::other(
            "debug log path must be an ordinary file, not a symlink or directory",
        ));
    }
    Ok(file)
}

fn write_record_locked(state: &mut DebugState, line: &str) {
    if let Some(file) = state.file.as_mut() {
        let write_result = file
            .write_all(line.as_bytes())
            .and_then(|()| file.write_all(b"\n"))
            .and_then(|()| file.flush());
        if let Err(err) = write_result {
            state.file = None;
            if !state.file_write_warned {
                state.file_write_warned = true;
                if state.console_stderr {
                    let path_display = state
                        .file_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "<unknown>".to_owned());
                    let warn_line = format_record(
                        "WARN",
                        "debug_log",
                        format_args!(
                            "failed to write debug log {path_display}: {err}; disabling file logging for this session"
                        ),
                    );
                    write_stderr_line(&warn_line);
                }
            }
            if !state.console_stderr {
                ENABLED.store(false, Ordering::Release);
            }
        }
    }
    if state.console_stderr {
        write_stderr_line(line);
    }
}

fn write_stderr_line(line: &str) {
    let mut stderr = io::stderr().lock();
    let _ = stderr.write_all(line.as_bytes());
    let _ = stderr.write_all(CONSOLE_EOL.as_bytes());
    let _ = stderr.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_options(file_path: Option<PathBuf>) -> DebugOptions {
        DebugOptions {
            console_stderr: false,
            file_path,
            binary: "onomedit-test".into(),
            mode: "cli".into(),
            args: vec!["--debug".into(), "a.txt".into()],
        }
    }

    #[test]
    fn disabled_by_default_creates_no_file_and_skips_macro_args() {
        let _lock = TEST_SESSION_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert!(!is_enabled());
        assert!(init_warning().is_none());

        let mut evaluated = false;
        crate::debug_event!("test.fast_path", "{}", {
            evaluated = true;
            "should not run"
        });
        crate::debug_warn!("test.fast_path", "{}", {
            evaluated = true;
            "should not run"
        });
        assert!(
            !evaluated,
            "macros must not evaluate arguments when disabled"
        );
    }

    #[test]
    fn appends_across_consecutive_sessions_and_flushes_realtime() {
        let _lock = TEST_SESSION_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("nested").join("debug.log");
        assert!(!log_path.exists());

        {
            let mut guard = start_session(test_options(Some(log_path.clone())));
            assert!(is_enabled());
            assert!(guard.file_init_error().is_none());
            assert!(init_warning().is_none());

            crate::debug_event!("test.realtime", "marker=session1_live");
            // Verify real-time flush BEFORE SessionGuard is dropped.
            let live = fs::read_to_string(&log_path).unwrap();
            assert!(live.contains("=== session start:"));
            assert!(live.contains("marker=session1_live"));
            assert!(!live.contains("=== session end:"));

            guard.set_exit_code(0);
        }
        assert!(!is_enabled());

        {
            let mut guard = start_session(test_options(Some(log_path.clone())));
            assert!(is_enabled());
            crate::debug_warn!("test.realtime", "marker=session2_warn");
            guard.set_exit_code(2);
        }
        assert!(!is_enabled());

        let content = fs::read_to_string(&log_path).unwrap();
        assert!(
            !content.contains("\r\n"),
            "debug.log must always use LF line endings"
        );
        let starts = content
            .lines()
            .filter(|line| line.contains("=== session start:"))
            .count();
        let ends = content
            .lines()
            .filter(|line| line.contains("=== session end:"))
            .count();
        assert_eq!(starts, 2);
        assert_eq!(ends, 2);
        assert!(content.contains("marker=session1_live"));
        assert!(content.contains("marker=session2_warn"));
        assert!(content.contains("exit_code=0 "));
        assert!(content.contains("exit_code=2 "));
    }

    #[test]
    fn multithreaded_writes_produce_intact_single_lines() {
        let _lock = TEST_SESSION_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("debug.log");

        let guard = start_session(test_options(Some(log_path.clone())));
        assert!(guard.file_init_error().is_none());

        let thread_count = 4;
        let per_thread = 25;
        std::thread::scope(|scope| {
            for tid in 0..thread_count {
                scope.spawn(move || {
                    for seq in 0..per_thread {
                        crate::debug_event!("test.mt", "mt_tid={tid} mt_seq={seq}");
                    }
                });
            }
        });
        drop(guard);

        let content = fs::read_to_string(&log_path).unwrap();
        let mt_lines: Vec<&str> = content
            .lines()
            .filter(|line| line.contains("[test.mt]"))
            .collect();
        assert_eq!(mt_lines.len(), thread_count * per_thread);
        for tid in 0..thread_count {
            for seq in 0..per_thread {
                let needle = format!("mt_tid={tid} mt_seq={seq}");
                assert!(
                    mt_lines.iter().any(|line| line.ends_with(&needle)),
                    "missing intact line for {needle}"
                );
            }
        }
    }

    #[test]
    fn embedded_newlines_are_escaped_to_single_line() {
        let _lock = TEST_SESSION_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("debug.log");

        let guard = start_session(test_options(Some(log_path.clone())));
        crate::debug_event!("test.escape", "line1\nline2\r\nline3\rend");
        drop(guard);

        let content = fs::read_to_string(&log_path).unwrap();
        let matching: Vec<&str> = content
            .lines()
            .filter(|line| line.contains("[test.escape]"))
            .collect();
        assert_eq!(matching.len(), 1);
        assert!(matching[0].ends_with(r"line1\nline2\r\nline3\rend"));
    }

    #[test]
    fn unwritable_and_redirect_paths_degrade_gracefully() {
        let _lock = TEST_SESSION_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = tempfile::tempdir().unwrap();

        // Case 1: debug.log path is an existing directory.
        let as_dir = dir.path().join("dir_as_log");
        fs::create_dir(&as_dir).unwrap();
        {
            let guard = start_session(test_options(Some(as_dir.clone())));
            assert!(guard.file_init_error().is_some());
            assert!(init_warning().is_some());
            assert!(!is_enabled());
            crate::debug_event!("test.degrade", "must not panic");
        }
        assert!(!is_enabled());

        // Case 2: parent path is an existing regular file.
        let blocker = dir.path().join("blocker_file");
        fs::write(&blocker, "x").unwrap();
        let under_file = blocker.join("debug.log");
        {
            let guard = start_session(test_options(Some(under_file)));
            assert!(guard.file_init_error().is_some());
            assert!(init_warning().is_some());
            assert!(!is_enabled());
        }

        // Case 3: symlink / reparse point rejection.
        #[cfg(unix)]
        {
            let target = dir.path().join("real_target.log");
            fs::write(&target, "original").unwrap();
            let link = dir.path().join("symlink_debug.log");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            let guard = start_session(test_options(Some(link)));
            assert!(guard.file_init_error().is_some());
            assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        }

        #[cfg(windows)]
        {
            let target_dir = dir.path().join("real_dir");
            fs::create_dir(&target_dir).unwrap();
            let junction_dir = dir.path().join("junction_dir");
            let status = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&junction_dir)
                .arg(&target_dir)
                .status();
            if status.is_ok_and(|s| s.success()) {
                let junction_log = junction_dir.join("debug.log");
                let guard = start_session(test_options(Some(junction_log)));
                assert!(
                    guard.file_init_error().is_some(),
                    "junction parent directory must be rejected"
                );
                assert!(!target_dir.join("debug.log").exists());
                let _ = fs::remove_dir(&junction_dir);
            }
        }
    }

    #[test]
    fn core_pipeline_and_restore_emit_key_stage_events_into_debug_log() {
        let _lock = TEST_SESSION_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let work_dir = dir.path().join("work");
        let log_dir = dir.path().join("journal");
        let config_path = dir.path().join("config.json");
        let debug_path = dir.path().join("debug.log");
        fs::create_dir_all(&work_dir).unwrap();

        let file_a = work_dir.join("alpha.txt");
        let file_b = work_dir.join("beta.txt");
        fs::write(&file_a, "a").unwrap();
        fs::write(&file_b, "b").unwrap();

        let guard = start_session(test_options(Some(debug_path.clone())));
        assert!(guard.file_init_error().is_none());

        let mut config = crate::config::try_load_from(&config_path).unwrap();
        config.respect_gitignore = false;
        config.expand_subdirs = false;

        let pipeline = crate::pipeline::RenamePipeline::new(config);
        let raw_paths = vec![
            file_a.to_string_lossy().into_owned(),
            file_b.to_string_lossy().into_owned(),
        ];
        let session = pipeline.prepare(&raw_paths).unwrap();
        fs::write(session.edit_path(), "alpha_new\nbeta\n").unwrap();

        let logger = crate::journal::RenameLogger::new(&log_dir);
        let outcome = pipeline
            .complete(session, false, Some(logger.clone()))
            .unwrap();
        assert_eq!(outcome.result.success.len(), 1);
        assert_eq!(outcome.result.skipped.len(), 1);

        let restored = crate::pipeline::restore(&logger, false, None).unwrap();
        assert_eq!(restored.success.len(), 1);
        assert!(file_a.exists());

        drop(guard);

        let content = fs::read_to_string(&debug_path).unwrap();
        for needle in [
            "=== session start:",
            "[core.config] lock_config status=acquired",
            "[core.config] load status=created_default",
            "[core.collection] collect patterns=2",
            "[core.collection] filter ",
            "[core.collection] dedupe_items ",
            "[core.collection] sort_items ",
            "[core.edit_file] create ",
            "[core.pipeline] prepare status=ok",
            "[core.edit_file] read_lines status=ok",
            "[core.pipeline] finish_plan template=false",
            "[core.pipeline] complete mode=ordinary dry_run=false",
            "[core.journal] lock_operation status=acquired",
            "[core.journal] begin_locked_session status=ok",
            "[core.pipeline] renamer move_ok ",
            "[core.pipeline] renamer skip ",
            "[core.pipeline] renamer done ",
            "[core.journal] snapshot ",
            "[core.journal] verify status=ok",
            "[core.pipeline] restore_snapshot verify=ok",
            "[core.pipeline] restore_snapshot done ",
            "=== session end: exit_code=0 ",
        ] {
            assert!(
                content.contains(needle),
                "expected debug.log to contain {needle:?}, got:\n{content}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn created_debug_log_has_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let _lock = TEST_SESSION_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("debug.log");

        let guard = start_session(test_options(Some(log_path.clone())));
        assert!(guard.file_init_error().is_none());
        drop(guard);

        let mode = fs::metadata(&log_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
