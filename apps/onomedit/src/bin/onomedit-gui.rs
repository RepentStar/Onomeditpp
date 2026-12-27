#![cfg_attr(windows, windows_subsystem = "windows")]

use std::ffi::OsString;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct GuiLaunchArgs {
    debug: bool,
}

fn parse_gui_args(
    arguments: impl IntoIterator<Item = OsString>,
    language: onomedit::i18n::Language,
) -> Result<GuiLaunchArgs, String> {
    let mut parsed = GuiLaunchArgs::default();
    for arg in arguments {
        if arg == "--debug" {
            parsed.debug = true;
        } else {
            let text = arg.to_string_lossy();
            return Err(match language {
                onomedit::i18n::Language::ZhCn => {
                    format!("无法识别的参数: {text}（仅支持 --debug）")
                }
                onomedit::i18n::Language::EnUs => {
                    format!("Unrecognized argument: {text} (only --debug is supported)")
                }
            });
        }
    }
    Ok(parsed)
}

fn invalid_args_title(language: onomedit::i18n::Language) -> &'static str {
    match language {
        onomedit::i18n::Language::ZhCn => "Onomedit 参数错误",
        onomedit::i18n::Language::EnUs => "Onomedit invalid argument",
    }
}

fn main() {
    let raw_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let language = onomedit::i18n::Language::from_code(&onomedit_core::config::read_language());
    let launch_args = match parse_gui_args(raw_args.iter().cloned(), language) {
        Ok(args) => args,
        Err(message) => {
            let title = invalid_args_title(language);
            #[cfg(windows)]
            show_startup_error(title, &message);
            #[cfg(not(windows))]
            {
                let _ = title;
                eprintln!("{message}");
            }
            std::process::exit(2);
        }
    };

    let mut debug_guard = launch_args.debug.then(|| {
        onomedit_core::debug_log::start_session(onomedit_core::debug_log::DebugOptions {
            console_stderr: false,
            file_path: Some(onomedit_core::debug_log::default_debug_log_path()),
            binary: "onomedit-gui".to_owned(),
            mode: "gui".to_owned(),
            args: raw_args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
        })
    });

    let exit_code = if std::env::var_os("ONOMEDIT_GUI_SMOKE").is_some() {
        let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/onomedit.png"));
        let code = if icon.is_ok() { 0 } else { 1 };
        onomedit_core::debug_event!("gui.smoke", "icon_ok={} exit_code={}", icon.is_ok(), code);
        code
    } else {
        match onomedit::gui::run() {
            Ok(()) => 0,
            Err(error) => {
                onomedit_core::debug_warn!("gui.startup", "run_failed error={}", error);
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
        }
    };

    if let Some(guard) = debug_guard.as_mut() {
        guard.set_exit_code(exit_code);
    }
    drop(debug_guard);
    std::process::exit(exit_code);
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
    use super::{GuiLaunchArgs, invalid_args_title, parse_gui_args, startup_error_messages};
    use onomedit::i18n::Language;
    use std::ffi::OsString;

    #[test]
    fn startup_error_messages_are_localized() {
        let (zh_title, zh_msg) = startup_error_messages(Language::ZhCn, "boom");
        assert_eq!(zh_title, "Onomedit 启动失败");
        assert_eq!(zh_msg, "无法启动 GUI: boom");

        let (en_title, en_msg) = startup_error_messages(Language::EnUs, "boom");
        assert_eq!(en_title, "Onomedit failed to start");
        assert_eq!(en_msg, "Could not start the GUI: boom");
    }

    #[test]
    fn parse_gui_args_accepts_empty_and_repeatable_debug_and_rejects_unknown_localized() {
        assert_eq!(
            parse_gui_args(Vec::<OsString>::new(), Language::ZhCn).unwrap(),
            GuiLaunchArgs { debug: false }
        );
        assert_eq!(
            parse_gui_args([OsString::from("--debug")], Language::ZhCn).unwrap(),
            GuiLaunchArgs { debug: true }
        );
        assert_eq!(
            parse_gui_args(
                [OsString::from("--debug"), OsString::from("--debug")],
                Language::EnUs
            )
            .unwrap(),
            GuiLaunchArgs { debug: true }
        );

        let zh_err = parse_gui_args([OsString::from("--bogus")], Language::ZhCn).unwrap_err();
        assert!(zh_err.contains("无法识别的参数: --bogus"), "{zh_err}");
        assert!(zh_err.contains("--debug"), "{zh_err}");
        assert_eq!(invalid_args_title(Language::ZhCn), "Onomedit 参数错误");

        let en_err = parse_gui_args(
            [OsString::from("--debug"), OsString::from("--bogus")],
            Language::EnUs,
        )
        .unwrap_err();
        assert!(
            en_err.contains("Unrecognized argument: --bogus"),
            "{en_err}"
        );
        assert!(en_err.contains("--debug"), "{en_err}");
        assert!(
            !en_err
                .chars()
                .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch)),
            "CJK found in en-US error: {en_err}"
        );
        assert_eq!(
            invalid_args_title(Language::EnUs),
            "Onomedit invalid argument"
        );
    }
}
