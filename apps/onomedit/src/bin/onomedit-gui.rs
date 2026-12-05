#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    std::process::exit(match onomedit::gui::run() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("无法启动 GUI: {error}");
            1
        }
    });
}
