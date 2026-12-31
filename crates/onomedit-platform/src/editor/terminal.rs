//! Best-effort cleanup when a foreground editor cannot run its exit handlers.

use std::io::{self, IsTerminal, Write};
#[cfg(windows)]
use windows::reset;
#[cfg(not(windows))]
use write_reset as reset;

// Console modes and terminal-emulator protocols are independent. In particular,
// restoring cooked input alone still leaves Kitty key releases and SGR mouse
// reports going to the shell. Leave the alternate screen after its keyboard pop.
const RESET: &str = concat!(
    "\x1b[<u\x1b[=0u\x1b[>4;0m", // Kitty keyboard and xterm modifyOtherKeys
    "\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l", // mouse
    "\x1b[?1004l\x1b[?2004l",    // focus and bracketed paste
    "\x1b[?1l\x1b>\x1b[0m\x1b[?1049l\x1b[?25h", // keys, style, screen and cursor
);

pub(super) struct State {
    #[cfg(windows)]
    console: windows::Console,
    #[cfg(unix)]
    tty: Option<String>,
}

impl State {
    pub(super) fn capture() -> Self {
        Self {
            #[cfg(windows)]
            console: windows::Console::capture(),
            #[cfg(unix)]
            tty: if io::stdin().is_terminal() {
                stty("-g")
            } else {
                None
            },
        }
    }

    pub(super) fn restore(self) {
        // Never send escape sequences into a redirected file or pipeline.
        if io::stdout().is_terminal() {
            reset(io::stdout().lock());
        } else if io::stderr().is_terminal() {
            reset(io::stderr().lock());
        }
        #[cfg(windows)]
        self.console.restore();
        #[cfg(unix)]
        if let Some(mode) = self.tty {
            let _ = stty(&mode);
        }
    }
}

fn write_reset(mut output: impl Write) {
    let _ = output.write_all(RESET.as_bytes());
    let _ = output.flush();
}

#[test]
fn cleanup_disables_keyboard_mouse_and_focus_reports() {
    let mut bytes = Vec::new();
    write_reset(&mut bytes);
    let reset = std::str::from_utf8(&bytes).unwrap();
    for sequence in [
        "\x1b[<u",
        "\x1b[=0u",
        "\x1b[>4;0m",
        "\x1b[?1000l",
        "\x1b[?1002l",
        "\x1b[?1003l",
        "\x1b[?1006l",
        "\x1b[?1004l",
        "\x1b[?2004l",
    ] {
        assert!(reset.contains(sequence), "missing {sequence:?}");
    }
    assert!(reset.ends_with("\x1b[?1049l\x1b[?25h"));
}

#[cfg(unix)]
fn stty(arg: &str) -> Option<String> {
    use std::process::{Command, Stdio};

    // Use the system utility's opaque snapshot across Linux and macOS.
    let output = Command::new("/bin/stty")
        .arg(arg)
        .stdin(Stdio::inherit())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(windows)]
mod windows {
    use std::io;
    use std::os::windows::io::{AsRawHandle, RawHandle};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleMode(handle: RawHandle, mode: *mut u32) -> i32;
        fn SetConsoleMode(handle: RawHandle, mode: u32) -> i32;
    }

    fn mode(stream: &impl AsRawHandle) -> Option<u32> {
        let mut mode = 0;
        // SAFETY: the stream owns the handle for the call and mode is writable.
        let ok = unsafe { GetConsoleMode(stream.as_raw_handle(), &mut mode) };
        (ok != 0).then_some(mode)
    }

    fn set_mode(stream: &impl AsRawHandle, mode: u32) -> bool {
        // SAFETY: the handle is borrowed for the call. Windows validates the flags.
        unsafe { SetConsoleMode(stream.as_raw_handle(), mode) != 0 }
    }

    pub(super) fn reset(stream: impl AsRawHandle + io::Write) {
        const ENABLE_PROCESSED_OUTPUT: u32 = 1;
        const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 4;
        // MSYS terminals are pipes and already understand VT sequences.
        if mode(&stream).is_none_or(|flags| {
            set_mode(
                &stream,
                flags | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
            )
        }) {
            super::write_reset(stream);
        }
    }

    pub(super) struct Console {
        input: Option<u32>,
        output: Option<u32>,
        error: Option<u32>,
    }

    impl Console {
        pub(super) fn capture() -> Self {
            Self {
                input: mode(&io::stdin()),
                output: mode(&io::stdout()),
                error: mode(&io::stderr()),
            }
        }

        pub(super) fn restore(self) {
            if let Some(flags) = self.output {
                set_mode(&io::stdout(), flags);
            }
            if let Some(flags) = self.error {
                set_mode(&io::stderr(), flags);
            }
            if let Some(flags) = self.input {
                set_mode(&io::stdin(), flags);
            }
        }
    }

    #[test]
    fn timeout_restores_console_modes_before_reporting() {
        use crate::editor::{EditorError, launch_and_wait};
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        use std::time::Duration;
        use std::{env, fs};

        const TEST: &str =
            "editor::terminal::windows::timeout_restores_console_modes_before_reporting";
        const STAGE: &str = "ONOMEDIT_TEST_CONSOLE_STAGE";
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let exe = env::current_exe().unwrap();
        let mut child = Command::new(&exe);
        child.args(["--exact", TEST, "--nocapture"]);
        match env::var(STAGE).as_deref() {
            Err(_) => {
                // Allocate a private console. Never change the test runner's terminal.
                let output = child
                    .creation_flags(CREATE_NO_WINDOW)
                    .env(STAGE, "attach")
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            }
            Ok("attach") => {
                // The launcher has redirected stdio. Give the test real console handles.
                let console = |name| {
                    fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(name)
                        .unwrap()
                };
                assert!(
                    child
                        .env(STAGE, "run")
                        .stdin(console("CONIN$"))
                        .stdout(console("CONOUT$"))
                        .status()
                        .unwrap()
                        .success()
                );
            }
            Ok("run") if exe.file_stem().unwrap() == "nvim" => {
                // Simulate the editor switching to raw input and VT output.
                assert!(set_mode(&io::stdin(), 0));
                assert!(set_mode(&io::stdout(), 5));
                fs::write(env::args_os().next_back().unwrap(), "modes changed").unwrap();
                std::thread::sleep(Duration::from_secs(10));
            }
            Ok("run") => {
                let root = tempfile::tempdir().unwrap();
                let editor = root.path().join("nvim.exe");
                fs::copy(exe, &editor).unwrap();
                let path = root.path().join("edit.txt");
                fs::write(&path, "original").unwrap();
                let input = mode(&io::stdin()).unwrap();
                let output = mode(&io::stdout()).unwrap();
                assert_ne!(input, 0);
                assert_ne!(output, 5);
                let result = launch_and_wait(
                    &format!("\"{}\" --exact {TEST}", editor.display()),
                    &path,
                    onomedit_core::edit_file::signature(&path).unwrap(),
                    false,
                    Duration::from_secs(1),
                    |_| {
                        assert_eq!(mode(&io::stdin()), Some(input));
                        assert_eq!(mode(&io::stdout()), Some(output));
                    },
                );
                assert!(matches!(result, Err(EditorError::Timeout)));
                assert_eq!(fs::read_to_string(path).unwrap(), "modes changed");
            }
            Ok(_) => panic!("unexpected console test stage"),
        }
    }
}
