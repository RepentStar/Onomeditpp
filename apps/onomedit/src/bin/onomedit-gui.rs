#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    if std::env::var_os("ONOMEDIT_GUI_SMOKE").is_some() {
        let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/onomedit.png"));
        std::process::exit(if icon.is_ok() { 0 } else { 1 });
    }
    std::process::exit(match onomedit::gui::run() {
        Ok(()) => 0,
        Err(error) => {
            let language =
                onomedit::i18n::Language::from_code(&onomedit_core::config::read_language());
            let (title, message) = startup_error_messages(language, &error.to_string());
            #[cfg(windows)]
            show_startup_error(title, &message);
            #[cfg(not(windows))]
            {
                let _ = title;
                eprintln!("{message}");
            }
            1
        }
    });
}

fn startup_error_messages(
    language: onomedit::i18n::Language,
    error: &str,
) -> (&'static str, String) {
    match language {
        onomedit::i18n::Language::ZhCn => ("Onomedit 启动失败", format!("无法启动 GUI: {error}")),
        onomedit::i18n::Language::EnUs => (
            "Onomedit failed to start",
            format!("Could not start the GUI: {error}"),
        ),
    }
}

#[cfg(windows)]
fn show_startup_error(title: &str, message: &str) {
    use std::ptr::null_mut;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    let message: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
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

#[cfg(test)]
mod tests {
    use super::startup_error_messages;
    use onomedit::i18n::Language;

    #[test]
    fn startup_error_messages_are_localized() {
        let (zh_title, zh_msg) = startup_error_messages(Language::ZhCn, "boom");
        assert_eq!(zh_title, "Onomedit 启动失败");
        assert_eq!(zh_msg, "无法启动 GUI: boom");

        let (en_title, en_msg) = startup_error_messages(Language::EnUs, "boom");
        assert_eq!(en_title, "Onomedit failed to start");
        assert_eq!(en_msg, "Could not start the GUI: boom");
    }
}
