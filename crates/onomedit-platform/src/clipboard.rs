use onomedit_core::collection::PathSource;
#[cfg(any(unix, test))]
use std::io::{self, Read};
#[cfg(unix)]
use std::process::{Command, Stdio};
#[cfg(any(unix, test))]
use std::time::{Duration, Instant};

const MAX_CLIPBOARD_TEXT_BYTES: usize = 256 * 1024;
const MAX_CLIPBOARD_PATHS_BYTES: usize = 8 * 1024 * 1024;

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
fn linux_commands(wayland: bool) -> [(&'static [&'static str], PathSource); 5] {
    use PathSource::{FileList, Patterns};
    let wl_uri: (&[&str], _) = (
        &["wl-paste", "--no-newline", "--type", "text/uri-list"],
        FileList,
    );
    let wl_text: (&[&str], _) = (&["wl-paste", "--no-newline", "--type", "text"], Patterns);
    let x_uri: (&[&str], _) = (
        &[
            "xclip",
            "-o",
            "-selection",
            "clipboard",
            "-t",
            "text/uri-list",
        ],
        FileList,
    );
    let x_text: (&[&str], _) = (&["xclip", "-o", "-selection", "clipboard"], Patterns);
    let xsel: (&[&str], _) = (&["xsel", "-b"], Patterns);
    if wayland {
        [wl_uri, wl_text, x_uri, x_text, xsel]
    } else {
        [x_uri, x_text, xsel, wl_uri, wl_text]
    }
}

#[cfg(any(unix, test))]
#[derive(Debug, PartialEq, Eq)]
enum ProbeError {
    Unavailable,
    Unsupported,
    Failed,
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn read_linux_clipboard(
    wayland: bool,
    include_files: bool,
    mut probe: impl FnMut(&[&str]) -> Result<String, ProbeError>,
) -> Option<(String, PathSource)> {
    for (command, source) in linux_commands(wayland) {
        if !include_files && source == PathSource::FileList {
            continue;
        }
        let result = probe(command);
        onomedit_core::debug_event!(
            "platform.clipboard",
            "probe tool={} format={:?} error={:?}",
            command[0],
            source,
            result.as_ref().err()
        );
        match result {
            // A successful read owns the result, even if it has no usable paths.
            Ok(text) => return Some((text, source)),
            Err(ProbeError::Unavailable | ProbeError::Unsupported) => continue,
            Err(ProbeError::Failed) => return None,
        }
    }
    None
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn linux_path_input(
    wayland: bool,
    probe: impl FnMut(&[&str]) -> Result<String, ProbeError>,
) -> (Vec<String>, PathSource) {
    match read_linux_clipboard(wayland, true, probe) {
        Some((text, PathSource::FileList)) => (parse_uri_list(&text), PathSource::FileList),
        Some((text, PathSource::Patterns)) => (parse_path_text(&text), PathSource::Patterns),
        None => (Vec::new(), PathSource::Patterns),
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn has_wayland_display() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
}

pub fn get_paths() -> Vec<String> {
    get_path_input().0
}

pub fn get_path_input() -> (Vec<String>, PathSource) {
    #[cfg(windows)]
    if let Some(paths) = windows_clipboard::get_hdrop() {
        onomedit_core::debug_event!(
            "platform.clipboard",
            "get_paths source=windows_cf_hdrop count={}",
            paths.len()
        );
        return (paths, PathSource::FileList);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux_path_input(has_wayland_display(), |command| {
            run(command, MAX_CLIPBOARD_PATHS_BYTES)
        })
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let paths = get_text_with_limit(MAX_CLIPBOARD_PATHS_BYTES)
            .map_or_else(Vec::new, |text| parse_path_text(&text));
        onomedit_core::debug_event!(
            "platform.clipboard",
            "get_paths source=text_fallback count={}",
            paths.len()
        );
        (paths, PathSource::Patterns)
    }
}

pub fn get_text() -> Option<String> {
    get_text_with_limit(MAX_CLIPBOARD_TEXT_BYTES)
}

fn get_text_with_limit(max_bytes: usize) -> Option<String> {
    #[cfg(windows)]
    {
        let text = windows_clipboard::get_text(max_bytes);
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
        let text = run(&["pbpaste"], max_bytes).ok();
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
        return read_linux_clipboard(has_wayland_display(), false, |command| {
            run(command, max_bytes)
        })
        .map(|(text, _)| text);
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(unix)]
const CLIPBOARD_COMMAND_TIMEOUT: Duration = Duration::from_millis(1500);

#[cfg(unix)]
fn run(command: &[&str], max_bytes: usize) -> Result<String, ProbeError> {
    run_with_timeout(command, CLIPBOARD_COMMAND_TIMEOUT, max_bytes)
}

#[cfg(target_os = "macos")]
fn wait_for_pipe(reader: &io::PipeReader, remaining: Duration) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    // Darwin <sys/poll.h> uses unsigned int for nfds_t.
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, nfds: u32, timeout: i32) -> i32;
    }
    const POLLIN: i16 = 0x0001;
    let mut fd = PollFd {
        fd: reader.as_raw_fd(),
        events: POLLIN,
        revents: 0,
    };
    let millis = remaining
        .as_nanos()
        .div_ceil(1_000_000)
        .min(i32::MAX as u128);
    // SAFETY: fd is one writable pollfd and the borrowed pipe stays open during poll.
    match unsafe { poll(&mut fd, 1, millis as i32) } {
        -1 => Err(io::Error::last_os_error()),
        0 => Err(io::ErrorKind::TimedOut.into()),
        // A hangup can still have buffered data. Let read distinguish data from EOF.
        _ => Ok(()),
    }
}

#[cfg(unix)]
fn run_with_timeout(
    command: &[&str],
    timeout: Duration,
    max_bytes: usize,
) -> Result<String, ProbeError> {
    use std::os::fd::OwnedFd;
    use std::os::unix::process::CommandExt;

    let deadline = Instant::now() + timeout;
    // Use a pipe on macOS so draining the last bytes never needs to change
    // socket options after the writer has closed.
    #[cfg(target_os = "macos")]
    let (mut reader, writer) = io::pipe().map_err(|_| ProbeError::Failed)?;
    #[cfg(not(target_os = "macos"))]
    let (mut reader, writer) =
        std::os::unix::net::UnixStream::pair().map_err(|_| ProbeError::Failed)?;
    let mut child = Command::new(command[0])
        .args(&command[1..])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::from(OwnedFd::from(writer)))
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| ProbeError::Unavailable)?;

    let result = read_command_output(
        |buffer, remaining| {
            #[cfg(target_os = "macos")]
            wait_for_pipe(&reader, remaining)?;
            #[cfg(not(target_os = "macos"))]
            reader.set_read_timeout(Some(remaining))?;
            reader.read(buffer)
        },
        deadline,
        max_bytes,
        || {
            child
                .try_wait()
                .map(|status| status.map(|exit| exit.success()))
        },
    );
    if let Err(error) = &result {
        unsafe extern "C" {
            fn killpg(group: i32, signal: i32) -> i32;
        }
        // SAFETY: process_group(0) created a private group. We only reap the
        // leader after EOF, so its PID cannot be reused on this error path.
        unsafe { killpg(child.id() as i32, 9) };
        let _ = child.kill();
        let _ = child.wait();
        onomedit_core::debug_warn!(
            "platform.clipboard",
            "command_failed cmd={:?} error={:?}",
            command[0],
            error
        );
        #[cfg(test)]
        eprintln!("{}: {error:?}", command[0]);
    }
    match result {
        Ok((true, bytes)) => String::from_utf8(bytes).map_err(|_error| {
            #[cfg(test)]
            eprintln!("{}: {:?}", command[0], _error.utf8_error());
            ProbeError::Failed
        }),
        Ok((false, _)) => Err(ProbeError::Unsupported),
        Err(_) => Err(ProbeError::Failed),
    }
}

#[cfg(any(unix, test))]
fn read_command_output(
    mut read: impl FnMut(&mut [u8], Duration) -> io::Result<usize>,
    deadline: Instant,
    max_bytes: usize,
    mut try_wait: impl FnMut() -> io::Result<Option<bool>>,
) -> io::Result<(bool, Vec<u8>)> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 16384];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match read(&mut buffer, remaining) {
            Ok(0) => break,
            Ok(n) => {
                if bytes.len().saturating_add(n) > max_bytes {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("clipboard output exceeded limit of {max_bytes} bytes"),
                    ));
                }
                bytes.extend_from_slice(&buffer[..n]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
            Err(error) => return Err(error),
        }
    }
    while Instant::now() < deadline {
        if let Some(success) = try_wait()? {
            return Ok((success, bytes));
        }
        std::thread::sleep(
            Duration::from_millis(10).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
    Err(io::ErrorKind::TimedOut.into())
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

    const MAX_HDROP_FILES: u32 = 1_000_000;

    pub(super) fn exceeds_global_utf16_limit(global_size: usize, max_bytes: usize) -> bool {
        // Allow 2 UTF-16 bytes per UTF-8 byte plus small NUL/heap alignment slack.
        let max_utf16_bytes = max_bytes.saturating_mul(2).saturating_add(64);
        global_size > max_utf16_bytes
    }

    pub(super) fn decode_utf16_bounded(slice: &[u16], max_bytes: usize) -> Option<String> {
        let end = slice
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(slice.len());
        let text = String::from_utf16_lossy(&slice[..end]);
        if text.len() > max_bytes {
            onomedit_core::debug_warn!(
                "platform.clipboard",
                "windows_clipboard decoded text exceeded size limit len={} max_bytes={}",
                text.len(),
                max_bytes
            );
            return None;
        }
        Some(text)
    }

    pub(super) fn collect_hdrop_paths(
        mut query: impl FnMut(u32, Option<&mut [u16]>) -> u32,
    ) -> Option<Vec<String>> {
        let count = query(u32::MAX, None);
        if count == 0 || count > MAX_HDROP_FILES {
            if count > MAX_HDROP_FILES {
                onomedit_core::debug_warn!(
                    "platform.clipboard",
                    "windows_clipboard CF_HDROP count exceeded limit count={} max={}",
                    count,
                    MAX_HDROP_FILES
                );
            }
            return None;
        }
        let mut paths = Vec::with_capacity((count as usize).min(4096));
        for index in 0..count {
            let length = query(index, None);
            if length == 0 {
                continue;
            }
            let Some(buf_len) = length.checked_add(1) else {
                continue;
            };
            let Ok(alloc_len) = usize::try_from(buf_len) else {
                continue;
            };
            let mut buffer = vec![0_u16; alloc_len];
            let written = query(index, Some(&mut buffer));
            if written == 0 || written > length {
                continue;
            }
            paths.push(String::from_utf16_lossy(&buffer[..written as usize]));
        }
        Some(paths)
    }

    pub fn get_text(max_bytes: usize) -> Option<String> {
        let _clipboard = Clipboard::open(CF_UNICODETEXT)?;
        // SAFETY: Clipboard remains open for the whole block. `GlobalSize` is checked against
        // `max_bytes` before locking/decoding so huge clipboard payloads cannot cause OOM.
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT);
            if handle.is_null() {
                return None;
            }
            let global_size = GlobalSize(handle);
            if exceeds_global_utf16_limit(global_size, max_bytes) {
                onomedit_core::debug_warn!(
                    "platform.clipboard",
                    "windows_clipboard text exceeded size limit global_size={} max_bytes={}",
                    global_size,
                    max_bytes
                );
                return None;
            }
            let pointer = GlobalLock(handle).cast::<u16>();
            if pointer.is_null() {
                return None;
            }
            let length = global_size / 2;
            let slice = std::slice::from_raw_parts(pointer, length);
            let text = decode_utf16_bounded(slice, max_bytes);
            GlobalUnlock(handle);
            text
        }
    }

    pub fn get_hdrop() -> Option<Vec<String>> {
        let _clipboard = Clipboard::open(CF_HDROP)?;
        // SAFETY: `Clipboard` keeps the clipboard open for this whole scope, so the `HDROP`
        // handle from `GetClipboardData(CF_HDROP)` remains valid until `_clipboard` drops.
        // `DragQueryFileW` is called either with a null buffer and size 0 to query counts/lengths,
        // or with an owned mutable UTF-16 buffer and its exact `u16` capacity.
        unsafe {
            let handle = GetClipboardData(CF_HDROP);
            if handle.is_null() {
                return None;
            }
            collect_hdrop_paths(|index, buffer| match buffer {
                None => DragQueryFileW(handle, index, std::ptr::null_mut(), 0),
                Some(buf) => {
                    let cap = u32::try_from(buf.len()).unwrap_or(0);
                    DragQueryFileW(handle, index, buf.as_mut_ptr(), cap)
                }
            })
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
        use PathSource::{FileList, Patterns};
        let expected: [(&[&str], _); 5] = [
            (
                &["wl-paste", "--no-newline", "--type", "text/uri-list"],
                FileList,
            ),
            (&["wl-paste", "--no-newline", "--type", "text"], Patterns),
            (
                &[
                    "xclip",
                    "-o",
                    "-selection",
                    "clipboard",
                    "-t",
                    "text/uri-list",
                ],
                FileList,
            ),
            (&["xclip", "-o", "-selection", "clipboard"], Patterns),
            (&["xsel", "-b"], Patterns),
        ];
        for wayland in [true, false] {
            let mut order = expected;
            if !wayland {
                order.rotate_left(2);
            }
            assert_eq!(linux_commands(wayland), order);
            let mut calls = 0;
            let result = linux_path_input(wayland, |command| {
                assert_eq!(command, order[calls].0);
                calls += 1;
                if calls < 5 {
                    Err(ProbeError::Unavailable)
                } else {
                    Ok("*.txt".into())
                }
            });
            assert_eq!(calls, 5);
            assert_eq!(result, (vec!["*.txt".into()], Patterns));
        }
    }

    #[test]
    fn preferred_display_text_precedes_stale_file_list() {
        for wayland in [true, false] {
            let input = linux_path_input(wayland, |command| {
                if (command[0] == "wl-paste") != wayland {
                    Ok("file:///tmp/old.txt".into())
                } else if command.contains(&"text/uri-list") {
                    Err(ProbeError::Unsupported)
                } else {
                    Ok("/tmp/current*.txt".into())
                }
            });
            assert_eq!(
                input,
                (vec!["/tmp/current*.txt".into()], PathSource::Patterns)
            );
        }
    }

    #[test]
    fn linux_clipboard_stops_on_empty_invalid_or_failed_read() {
        for result in [
            Ok(""),
            Ok("file://remote/tmp/old"),
            Ok("file:///bad%ZZ"),
            Err(ProbeError::Failed),
        ] {
            let mut calls = 0;
            let input = linux_path_input(true, |_| {
                calls += 1;
                result
                    .as_ref()
                    .map(|s| s.to_string())
                    .map_err(|_| ProbeError::Failed)
            });
            assert!(input.0.is_empty());
            assert_eq!(calls, 1);
        }
        let input = linux_path_input(true, |command| {
            assert_eq!(command[0], "wl-paste");
            if command.contains(&"text/uri-list") {
                Err(ProbeError::Unsupported)
            } else {
                Ok("   ".into())
            }
        });
        assert!(input.0.is_empty());
    }

    #[test]
    fn uri_metacharacters_preserve_file_list_source_after_display_fallback() {
        let input = linux_path_input(true, |command| match command[0] {
            "wl-paste" => Err(ProbeError::Unavailable),
            _ => Ok("file:///tmp/%2A.txt\nfile:///tmp/%3F.txt\nfile:///tmp/%5Bab%5D.txt".into()),
        });
        assert_eq!(
            input,
            (
                vec![
                    "/tmp/*.txt".into(),
                    "/tmp/?.txt".into(),
                    "/tmp/[ab].txt".into()
                ],
                PathSource::FileList
            )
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

    #[test]
    fn command_deadline_requires_both_eof_and_exit() {
        let deadline = || Instant::now() + Duration::from_millis(20);
        for result in [
            read_command_output(
                |_, remaining| {
                    std::thread::sleep(remaining);
                    Err(io::ErrorKind::WouldBlock.into())
                },
                deadline(),
                MAX_CLIPBOARD_TEXT_BYTES,
                || Ok(Some(true)),
            ),
            read_command_output(
                |_, _| Ok(0),
                deadline(),
                MAX_CLIPBOARD_TEXT_BYTES,
                || Ok(None),
            ),
        ] {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        }
        let data = vec![b'x'; 1024 * 1024];
        let mut input = data.as_slice();
        let mut ready = false;
        let result = read_command_output(
            |buffer, _| {
                ready = !ready;
                if !ready {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                input.read(&mut buffer[..2048])
            },
            Instant::now() + Duration::from_secs(2),
            MAX_CLIPBOARD_PATHS_BYTES,
            || Ok(Some(true)),
        );
        assert_eq!(result.unwrap(), (true, data));
    }

    #[test]
    fn read_command_output_enforces_max_bytes_without_truncating() {
        let exact = vec![b'a'; 64];
        let mut exact_reader = exact.as_slice();
        let ok = read_command_output(
            |buffer, _| exact_reader.read(&mut buffer[..16]),
            Instant::now() + Duration::from_secs(1),
            64,
            || Ok(Some(true)),
        )
        .unwrap();
        assert_eq!(ok, (true, exact));

        let too_large = vec![b'b'; 65];
        let mut over_reader = too_large.as_slice();
        let err = read_command_output(
            |buffer, _| over_reader.read(&mut buffer[..16]),
            Instant::now() + Duration::from_secs(1),
            64,
            || Ok(Some(true)),
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[cfg(windows)]
    #[test]
    fn windows_clipboard_bounds_utf16_payloads() {
        assert!(!windows_clipboard::exceeds_global_utf16_limit(
            MAX_CLIPBOARD_TEXT_BYTES * 2 + 16,
            MAX_CLIPBOARD_TEXT_BYTES
        ));
        assert!(windows_clipboard::exceeds_global_utf16_limit(
            MAX_CLIPBOARD_TEXT_BYTES * 2 + 1024,
            MAX_CLIPBOARD_TEXT_BYTES
        ));

        let ascii: Vec<u16> = "hello\0ignored".encode_utf16().collect();
        assert_eq!(
            windows_clipboard::decode_utf16_bounded(&ascii, 5).as_deref(),
            Some("hello")
        );
        assert_eq!(windows_clipboard::decode_utf16_bounded(&ascii, 4), None);

        // Multi-byte UTF-8 CJK string: 3 chars = 6 UTF-16 bytes, 9 UTF-8 bytes.
        let cjk: Vec<u16> = "重命名\0".encode_utf16().collect();
        assert_eq!(
            windows_clipboard::decode_utf16_bounded(&cjk, 9).as_deref(),
            Some("重命名")
        );
        assert_eq!(windows_clipboard::decode_utf16_bounded(&cjk, 8), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_hdrop_validates_counts_lengths_and_written_bounds() {
        // Empty and out-of-range counts return None.
        assert_eq!(windows_clipboard::collect_hdrop_paths(|_, _| 0), None);
        assert_eq!(
            windows_clipboard::collect_hdrop_paths(|_, _| 1_000_001),
            None
        );

        // Mixed edge cases:
        // 0: valid normal path
        // 1: zero-length entry (skipped)
        // 2: u32::MAX length overflow (skipped without panic)
        // 3: second query returns 0 written (skipped)
        // 4: second query returns written > length (skipped)
        // 5: second query writes fewer chars than length (sliced strictly to written, no NULs)
        let first: Vec<u16> = "C:\\dir\\a.txt".encode_utf16().collect();
        let shorter: Vec<u16> = "C:\\b.txt".encode_utf16().collect();
        let result =
            windows_clipboard::collect_hdrop_paths(|index, buffer| match (index, buffer) {
                (u32::MAX, None) => 6,
                (0, None) => first.len() as u32,
                (0, Some(buf)) => {
                    buf[..first.len()].copy_from_slice(&first);
                    first.len() as u32
                }
                (1, None) => 0,
                (2, None) => u32::MAX,
                (3, None) => 4,
                (3, Some(_)) => 0,
                (4, None) => 4,
                (4, Some(_)) => 5,
                (5, None) => (shorter.len() + 4) as u32,
                (5, Some(buf)) => {
                    buf[..shorter.len()].copy_from_slice(&shorter);
                    shorter.len() as u32
                }
                _ => unreachable!(),
            });
        assert_eq!(
            result,
            Some(vec!["C:\\dir\\a.txt".to_owned(), "C:\\b.txt".to_owned()])
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_with_timeout_aborts_hung_clipboard_command() {
        for command in [
            &["sleep", "5"][..],
            &["sh", "-c", "printf partial; sleep 5 &"],
            &["sh", "-c", "exec 1>&-; sleep 5"],
        ] {
            let started = Instant::now();
            assert_eq!(
                run_with_timeout(command, Duration::from_millis(50), MAX_CLIPBOARD_TEXT_BYTES),
                Err(ProbeError::Failed)
            );
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "timed-out command took too long: {:?}",
                started.elapsed()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn clipboard_command_drains_large_output_and_distinguishes_probe_errors() {
        let run =
            |cmd: &[&str]| run_with_timeout(cmd, Duration::from_secs(3), MAX_CLIPBOARD_PATHS_BYTES);
        assert_eq!(run(&["printf", "hello"]).unwrap(), "hello");
        let output = run(&["dd", "if=/dev/zero", "bs=65536", "count=16"]).unwrap();
        assert_eq!(output.len(), 1024 * 1024);
        assert!(output.bytes().all(|byte| byte == 0));
        assert_eq!(
            run_with_timeout(
                &["dd", "if=/dev/zero", "bs=65536", "count=16"],
                Duration::from_secs(3),
                MAX_CLIPBOARD_TEXT_BYTES,
            ),
            Err(ProbeError::Failed)
        );
        assert_eq!(
            run(&["/nonexistent/clipboard-helper"]),
            Err(ProbeError::Unavailable)
        );
        assert_eq!(run(&["sh", "-c", "exit 1"]), Err(ProbeError::Unsupported));
        assert_eq!(
            run(&["sh", "-c", "printf '\\377'"]),
            Err(ProbeError::Failed)
        );
    }
}
