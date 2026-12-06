#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    if std::env::var_os("ONOMEDIT_GUI_SMOKE").is_some() {
        let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/onomedit.png"));
        std::process::exit(if icon.is_ok() { 0 } else { 1 });
    }
    std::process::exit(match onomedit::gui::run() {
        Ok(()) => 0,
        Err(error) => {
            #[cfg(windows)]
            show_startup_error(&error.to_string());
            #[cfg(not(windows))]
            eprintln!("无法启动 GUI: {error}");
            1
        }
    });
}

#[cfg(windows)]
fn show_startup_error(error: &str) {
    use std::ptr::null_mut;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    let message: Vec<u16> = format!("无法启动 GUI: {error}")
        .encode_utf16()
        .chain([0])
        .collect();
    let title: Vec<u16> = "Onomedit 启动失败".encode_utf16().chain([0]).collect();
    // SAFETY: both buffers are NUL-terminated and live for the duration of the call.
    unsafe {
        MessageBoxW(
            null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
