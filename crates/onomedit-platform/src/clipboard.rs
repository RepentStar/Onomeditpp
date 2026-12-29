#[cfg(not(windows))]
use std::io::Read;
#[cfg(not(windows))]
use std::process::{Command, Stdio};
#[cfg(not(windows))]
use std::time::{Duration, Instant};

pub fn parse_path_text(text: &str) -> Vec<String> {
    text.lines()
        .flat_map(|line| split_quoted(line.trim()))
        .filter(|path| !path.is_empty())
        .collect()
}

fn split_quoted(line: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in line.chars() {
        match ch {
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => {
                if !current.is_empty() {
                    paths.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        paths.push(current);
    }
    paths
}

pub fn parse_uri_list(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(parse_file_uri)
        .collect()
}

fn parse_file_uri(uri: &str) -> Option<String> {
    let (scheme, rest) = uri.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let slash_index = rest.find('/')?;
    let authority = &rest[..slash_index];
    if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
        return None;
    }
    percent_decode_path(&rest[slash_index..])
}

fn percent_decode_path(encoded: &str) -> Option<String> {
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = match bytes[index] {
            b'%' => {
                let hi = hex_value(*bytes.get(index + 1)?)?;
                let lo = hex_value(*bytes.get(index + 2)?)?;
                index += 3;
                (hi << 4) | lo
            }
            other => {
                index += 1;
                other
            }
        };
        if byte == 0 {
            return None;
        }
        decoded.push(byte);
    }
    String::from_utf8(decoded).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
const WL_PASTE_TEXT: (&str, &[&str]) =
    ("wl-paste", &["wl-paste", "--no-newline", "--type", "text"]);
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const XCLIP_TEXT: (&str, &[&str]) = ("xclip", &["xclip", "-o", "-selection", "clipboard"]);
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const XSEL_TEXT: (&str, &[&str]) = ("xsel", &["xsel", "-b"]);

#[cfg(any(all(unix, not(target_os = "macos")), test))]
const WL_PASTE_URI_LIST: (&str, &[&str]) = (
    "wl-paste",
    &["wl-paste", "--no-newline", "--type", "text/uri-list"],
);
#[cfg(any(all(unix, not(target_os = "macos")), test))]
const XCLIP_URI_LIST: (&str, &[&str]) = (
    "xclip",
    &[
        "xclip",
        "-o",
        "-selection",
        "clipboard",
        "-t",
        "text/uri-list",
    ],
);

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn linux_text_commands(wayland: bool) -> [(&'static str, &'static [&'static str]); 3] {
    if wayland {
        [WL_PASTE_TEXT, XCLIP_TEXT, XSEL_TEXT]
    } else {
        [XCLIP_TEXT, XSEL_TEXT, WL_PASTE_TEXT]
    }
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn linux_uri_list_commands(wayland: bool) -> [(&'static str, &'static [&'static str]); 2] {
    if wayland {
        [WL_PASTE_URI_LIST, XCLIP_URI_LIST]
    } else {
        [XCLIP_URI_LIST, WL_PASTE_URI_LIST]
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn has_wayland_display() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
}

pub fn get_paths() -> Vec<String> {
    #[cfg(windows)]
    if let Some(paths) = windows_clipboard::get_hdrop() {
        onomedit_core::debug_event!(
            "platform.clipboard",
            "get_paths source=windows_cf_hdrop count={}",
            paths.len()
        );
        return paths;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    for (source, command) in linux_uri_list_commands(has_wayland_display()) {
        if let Some(uri_text) = run(command) {
            let paths = parse_uri_list(&uri_text);
            if !paths.is_empty() {
                onomedit_core::debug_event!(
                    "platform.clipboard",
                    "get_paths source=linux_uri_list tool={} count={}",
                    source,
                    paths.len()
                );
                return paths;
            }
        }
    }
    let paths = get_text().map_or_else(Vec::new, |text| parse_path_text(&text));
    onomedit_core::debug_event!(
        "platform.clipboard",
        "get_paths source=text_fallback count={}",
        paths.len()
    );
    paths
}

pub fn get_text() -> Option<String> {
    #[cfg(windows)]
    {
        let text = windows_clipboard::get_text();
        onomedit_core::debug_event!(
            "platform.clipboard",
            "get_text source=windows_cf_unicodetext available={} len={}",
            text.is_some(),
            text.as_ref().map_or(0, String::len)
        );
        return text;
    }
    #[cfg(target_os = "macos")]
    {
        let text = run(&["pbpaste"]);
        onomedit_core::debug_event!(
            "platform.clipboard",
            "get_text source=pbpaste available={} len={}",
            text.is_some(),
            text.as_ref().map_or(0, String::len)
        );
        return text;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut source = "none";
        let mut text = None;
        for (name, command) in linux_text_commands(has_wayland_display()) {
            if let Some(output) = run(command) {
                source = name;
                text = Some(output);
                break;
            }
        }
        onomedit_core::debug_event!(
            "platform.clipboard",
            "get_text source={} available={} len={}",
            source,
            text.is_some(),
            text.as_ref().map_or(0, String::len)
        );
        return text;
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(not(windows))]
const CLIPBOARD_COMMAND_TIMEOUT: Duration = Duration::from_millis(1500);

#[cfg(not(windows))]
const CLIPBOARD_POLL_INTERVAL: Duration = Duration::from_millis(10);

#[cfg(not(windows))]
fn run(command: &[&str]) -> Option<String> {
    run_with_timeout(command, CLIPBOARD_COMMAND_TIMEOUT)
}

#[cfg(not(windows))]
fn run_with_timeout(command: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(command[0])
        .args(&command[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    onomedit_core::debug_warn!(
                        "platform.clipboard",
                        "command_timeout cmd={:?} timeout_ms={}",
                        command[0],
                        timeout.as_millis()
                    );
                    break None;
                }
                std::thread::sleep(
                    CLIPBOARD_POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())),
                );
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let exit = status?;
    if !exit.success() {
        return None;
    }
    let bytes = reader.join().ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(windows)]
mod windows_clipboard {
    use std::ffi::c_void;

    const CF_UNICODETEXT: u32 = 13;
    const CF_HDROP: u32 = 15;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsClipboardFormatAvailable(format: u32) -> i32;
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
        fn CloseClipboard() -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(memory: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(memory: *mut c_void) -> i32;
        fn GlobalSize(memory: *mut c_void) -> usize;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn DragQueryFileW(drop: *mut c_void, file: u32, path: *mut u16, size: u32) -> u32;
    }

    const OPEN_ATTEMPTS: usize = 5;
    const OPEN_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(10);

    pub(super) fn open_with_retry(
        attempts: usize,
        delay: std::time::Duration,
        mut try_open: impl FnMut() -> bool,
    ) -> bool {
        for attempt in 0..attempts {
            if try_open() {
                return true;
            }
            if attempt + 1 < attempts {
                std::thread::sleep(delay);
            }
        }
        false
    }

    struct Clipboard;

    impl Clipboard {
        fn open(format: u32) -> Option<Self> {
            // SAFETY: IsClipboardFormatAvailable only queries process-global clipboard format availability.
            unsafe {
                if IsClipboardFormatAvailable(format) == 0 {
                    return None;
                }
            }
            open_with_retry(OPEN_ATTEMPTS, OPEN_RETRY_DELAY, || {
                // SAFETY: Passing a null owner handle does not retain any window handle.
                unsafe { OpenClipboard(std::ptr::null_mut()) != 0 }
            })
            .then_some(Self)
        }
    }

    impl Drop for Clipboard {
        fn drop(&mut self) {
            // SAFETY: This guard is created only after OpenClipboard succeeds.
            unsafe { CloseClipboard() };
        }
    }

    pub fn get_text() -> Option<String> {
        let _clipboard = Clipboard::open(CF_UNICODETEXT)?;
        // SAFETY: Clipboard remains open for the whole block. The global handle is locked before reading.
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT);
            if handle.is_null() {
                return None;
            }
            let pointer = GlobalLock(handle).cast::<u16>();
            if pointer.is_null() {
                return None;
            }
            let length = GlobalSize(handle) / 2;
            let slice = std::slice::from_raw_parts(pointer, length);
            let end = slice.iter().position(|value| *value == 0).unwrap_or(length);
            let text = String::from_utf16_lossy(&slice[..end]);
            GlobalUnlock(handle);
            Some(text)
        }
    }

    pub fn get_hdrop() -> Option<Vec<String>> {
        let _clipboard = Clipboard::open(CF_HDROP)?;
        // SAFETY: Clipboard remains open and DragQueryFileW only reads the HDROP handle into owned buffers.
        unsafe {
            let handle = GetClipboardData(CF_HDROP);
            if handle.is_null() {
                return None;
            }
            let count = DragQueryFileW(handle, u32::MAX, std::ptr::null_mut(), 0);
            let mut paths = Vec::with_capacity(count as usize);
            for index in 0..count {
                let length = DragQueryFileW(handle, index, std::ptr::null_mut(), 0);
                let mut buffer = vec![0_u16; length as usize + 1];
                DragQueryFileW(handle, index, buffer.as_mut_ptr(), length + 1);
                paths.push(String::from_utf16_lossy(&buffer[..length as usize]));
            }
            Some(paths)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_windows_paths_without_escaping_backslashes() {
        assert_eq!(
            parse_path_text("\"C:\\a b\\x.txt\" C:\\d\\y.txt"),
            ["C:\\a b\\x.txt", "C:\\d\\y.txt"]
        );
    }

    #[test]
    fn parse_uri_list_decodes_spaces_utf8_localhost_comments_and_crlf() {
        let payload = concat!(
            "# comment line\r\n",
            "\r\n",
            "file:///home/user/my%20file.txt\r\n",
            "file:///tmp/%E4%B8%AD%E6%96%87%20%e6%96%87%e4%bb%b6.txt\r\n",
            "file://localhost/var/data/100%25.log\r\n",
            "FILE://LOCALHOST/opt/app.bin\r\n",
            "   # indented comment\r\n",
            "   \r\n",
        );
        assert_eq!(
            parse_uri_list(payload),
            [
                "/home/user/my file.txt",
                "/tmp/中文 文件.txt",
                "/var/data/100%.log",
                "/opt/app.bin",
            ]
        );
    }

    #[test]
    fn parse_uri_list_rejects_remote_hosts_non_file_schemes_and_invalid_encoding() {
        let payload = concat!(
            "file://remotehost/share/doc.txt\n",
            "file://192.168.1.10/share/doc.txt\n",
            "https://example.com/file.txt\n",
            "http://localhost/file.txt\n",
            "ftp://localhost/file.txt\n",
            "file:///tmp/truncated%\n",
            "file:///tmp/truncated%2\n",
            "file:///tmp/bad-hex%ZZ.txt\n",
            "file:///tmp/bad-utf8-%FF%FE.txt\n",
            "file:///tmp/nul-encoded%00.txt\n",
            "file:///tmp/nul-raw\0.txt\n",
            "file://localhost\n",
            "file://\n",
            "/tmp/plain-path.txt\n",
            "file:///tmp/valid.txt\n",
        );
        assert_eq!(parse_uri_list(payload), ["/tmp/valid.txt"]);
    }

    #[test]
    fn linux_clipboard_commands_prioritize_wayland_or_x11() {
        let wayland_text = linux_text_commands(true);
        assert_eq!(
            wayland_text.map(|(name, _)| name),
            ["wl-paste", "xclip", "xsel"]
        );
        assert_eq!(
            wayland_text[0].1,
            &["wl-paste", "--no-newline", "--type", "text"]
        );

        let x11_text = linux_text_commands(false);
        assert_eq!(
            x11_text.map(|(name, _)| name),
            ["xclip", "xsel", "wl-paste"]
        );
        assert_eq!(x11_text[0].1, &["xclip", "-o", "-selection", "clipboard"]);
        assert_eq!(x11_text[1].1, &["xsel", "-b"]);

        let wayland_uri = linux_uri_list_commands(true);
        assert_eq!(wayland_uri.map(|(name, _)| name), ["wl-paste", "xclip"]);
        assert_eq!(
            wayland_uri[0].1,
            &["wl-paste", "--no-newline", "--type", "text/uri-list"]
        );

        let x11_uri = linux_uri_list_commands(false);
        assert_eq!(x11_uri.map(|(name, _)| name), ["xclip", "wl-paste"]);
        assert_eq!(
            x11_uri[0].1,
            &[
                "xclip",
                "-o",
                "-selection",
                "clipboard",
                "-t",
                "text/uri-list"
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn open_with_retry_handles_transient_contention_and_exhaustion() {
        let mut calls = 0;
        assert!(windows_clipboard::open_with_retry(
            5,
            std::time::Duration::ZERO,
            || {
                calls += 1;
                calls == 3
            },
        ));
        assert_eq!(calls, 3);

        let mut exhausted = 0;
        assert!(!windows_clipboard::open_with_retry(
            5,
            std::time::Duration::ZERO,
            || {
                exhausted += 1;
                false
            },
        ));
        assert_eq!(exhausted, 5);
    }

    #[cfg(unix)]
    #[test]
    fn run_with_timeout_aborts_hung_clipboard_command() {
        let started = Instant::now();
        assert_eq!(
            run_with_timeout(&["sleep", "5"], Duration::from_millis(50)),
            None
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "timed-out command took too long: {:?}",
            started.elapsed()
        );
    }
}
