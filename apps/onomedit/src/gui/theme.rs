use std::fs;
#[cfg(any(all(unix, not(target_os = "macos")), test))]
use std::path::Path;
use std::path::PathBuf;

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub(crate) fn from_context(context: &egui::Context) -> Self {
        match context.system_theme() {
            Some(egui::Theme::Light) => Self::Light,
            _ => Self::Dark,
        }
    }

    pub(crate) fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) dark: bool,
    pub(crate) bg_canvas: Color32,
    pub(crate) bg_panel: Color32,
    pub(crate) bg_card: Color32,
    pub(crate) bg_elevated: Color32,
    pub(crate) bg_hover: Color32,
    pub(crate) bg_stripe: Color32,
    pub(crate) border: Color32,
    pub(crate) border_strong: Color32,
    pub(crate) text_primary: Color32,
    pub(crate) text_secondary: Color32,
    pub(crate) text_muted: Color32,
    pub(crate) accent: Color32,
    pub(crate) accent_hover: Color32,
    pub(crate) accent_fg: Color32,
    pub(crate) accent_soft: Color32,
    pub(crate) success: Color32,
    pub(crate) success_soft: Color32,
    pub(crate) warning: Color32,
    pub(crate) warning_soft: Color32,
    pub(crate) danger: Color32,
    pub(crate) danger_hover: Color32,
    pub(crate) danger_fg: Color32,
    pub(crate) danger_soft: Color32,
    pub(crate) folder: Color32,
    pub(crate) file: Color32,
}

impl Palette {
    pub(crate) fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                dark: true,
                bg_canvas: Color32::from_rgb(18, 22, 33),
                bg_panel: Color32::from_rgb(23, 28, 42),
                bg_card: Color32::from_rgb(29, 36, 54),
                bg_elevated: Color32::from_rgb(38, 46, 68),
                bg_hover: Color32::from_rgb(47, 57, 82),
                bg_stripe: Color32::from_rgb(25, 31, 47),
                border: Color32::from_rgb(52, 62, 88),
                border_strong: Color32::from_rgb(76, 90, 124),
                text_primary: Color32::from_rgb(238, 237, 246),
                text_secondary: Color32::from_rgb(176, 185, 208),
                text_muted: Color32::from_rgb(122, 134, 162),
                accent: Color32::from_rgb(119, 211, 190),
                accent_hover: Color32::from_rgb(142, 224, 206),
                accent_fg: Color32::from_rgb(15, 23, 30),
                accent_soft: Color32::from_rgba_unmultiplied(119, 211, 190, 34),
                success: Color32::from_rgb(110, 222, 166),
                success_soft: Color32::from_rgba_unmultiplied(110, 222, 166, 30),
                warning: Color32::from_rgb(248, 196, 102),
                warning_soft: Color32::from_rgba_unmultiplied(248, 196, 102, 32),
                danger: Color32::from_rgb(242, 109, 120),
                danger_hover: Color32::from_rgb(250, 132, 142),
                danger_fg: Color32::from_rgb(24, 12, 16),
                danger_soft: Color32::from_rgba_unmultiplied(242, 109, 120, 32),
                folder: Color32::from_rgb(245, 196, 105),
                file: Color32::from_rgb(132, 186, 245),
            },
            ThemeMode::Light => Self {
                dark: false,
                bg_canvas: Color32::from_rgb(244, 246, 250),
                bg_panel: Color32::from_rgb(255, 255, 255),
                bg_card: Color32::from_rgb(255, 255, 255),
                bg_elevated: Color32::from_rgb(237, 241, 248),
                bg_hover: Color32::from_rgb(227, 233, 244),
                bg_stripe: Color32::from_rgb(248, 250, 253),
                border: Color32::from_rgb(214, 221, 234),
                border_strong: Color32::from_rgb(174, 185, 206),
                text_primary: Color32::from_rgb(24, 30, 46),
                text_secondary: Color32::from_rgb(76, 87, 112),
                text_muted: Color32::from_rgb(122, 134, 158),
                accent: Color32::from_rgb(18, 146, 124),
                accent_hover: Color32::from_rgb(14, 124, 105),
                accent_fg: Color32::from_rgb(255, 255, 255),
                accent_soft: Color32::from_rgba_unmultiplied(18, 146, 124, 26),
                success: Color32::from_rgb(22, 138, 86),
                success_soft: Color32::from_rgba_unmultiplied(22, 138, 86, 24),
                warning: Color32::from_rgb(184, 115, 14),
                warning_soft: Color32::from_rgba_unmultiplied(217, 145, 24, 28),
                danger: Color32::from_rgb(208, 56, 72),
                danger_hover: Color32::from_rgb(186, 44, 60),
                danger_fg: Color32::from_rgb(255, 255, 255),
                danger_soft: Color32::from_rgba_unmultiplied(208, 56, 72, 24),
                folder: Color32::from_rgb(206, 136, 24),
                file: Color32::from_rgb(48, 114, 204),
            },
        }
    }
}

pub(crate) fn apply_theme(context: &egui::Context, mode: ThemeMode) -> Palette {
    let palette = Palette::for_mode(mode);
    let mut visuals = if palette.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    visuals.panel_fill = palette.bg_canvas;
    visuals.window_fill = palette.bg_card;
    visuals.extreme_bg_color = if palette.dark {
        Color32::from_rgb(15, 19, 29)
    } else {
        Color32::from_rgb(248, 250, 253)
    };
    visuals.faint_bg_color = palette.bg_stripe;
    visuals.code_bg_color = palette.bg_elevated;
    visuals.override_text_color = Some(palette.text_primary);
    visuals.hyperlink_color = palette.accent;
    visuals.warn_fg_color = palette.warning;
    visuals.error_fg_color = palette.danger;

    let radius = CornerRadius::same(7);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.window_stroke = Stroke::new(1.0_f32, palette.border);

    visuals.selection.bg_fill = palette.accent_soft;
    visuals.selection.stroke = Stroke::new(1.2_f32, palette.accent);

    visuals.widgets.noninteractive.bg_fill = palette.bg_card;
    visuals.widgets.noninteractive.weak_bg_fill = palette.bg_panel;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, palette.text_secondary);
    visuals.widgets.noninteractive.corner_radius = radius;

    visuals.widgets.inactive.bg_fill = palette.bg_elevated;
    visuals.widgets.inactive.weak_bg_fill = palette.bg_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.inactive.corner_radius = radius;

    visuals.widgets.hovered.bg_fill = palette.bg_hover;
    visuals.widgets.hovered.weak_bg_fill = palette.bg_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.hovered.corner_radius = radius;

    visuals.widgets.active.bg_fill = palette.accent_soft;
    visuals.widgets.active.weak_bg_fill = palette.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, palette.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.2_f32, palette.text_primary);
    visuals.widgets.active.corner_radius = radius;

    visuals.widgets.open.bg_fill = palette.bg_hover;
    visuals.widgets.open.weak_bg_fill = palette.bg_hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.open.corner_radius = radius;

    let (egui_theme, system_theme) = match mode {
        ThemeMode::Dark => (egui::Theme::Dark, egui::SystemTheme::Dark),
        ThemeMode::Light => (egui::Theme::Light, egui::SystemTheme::Light),
    };
    context.set_theme(egui_theme);
    context.send_viewport_cmd(egui::ViewportCommand::SetTheme(system_theme));

    let mut style = (*context.style()).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(11.0, 5.5);
    style.spacing.window_margin = Margin::same(14);
    style.spacing.combo_height = 220.0;
    style.spacing.interact_size.y = 26.0;
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(18.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(13.0, FontFamily::Monospace),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(11.5, FontFamily::Proportional),
    );
    context.set_style(style);
    palette
}

#[cfg(windows)]
pub(crate) fn refresh_windows_titlebar(mode: ThemeMode) -> bool {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, EnumWindows, GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowRect,
        GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WM_NCACTIVATE,
    };
    use windows_sys::core::BOOL;

    const DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1: u32 = 19;
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *const c_void,
            cbattribute: u32,
        ) -> i32;
    }

    fn is_onomedit_main_window(hwnd: HWND, pid: u32) -> bool {
        // SAFETY: `hwnd` is a candidate window handle checked for visibility before use.
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return false;
        }
        let mut win_pid: u32 = 0;
        // SAFETY: `win_pid` is a valid out-pointer for `GetWindowThreadProcessId`.
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut win_pid);
        }
        if win_pid != pid {
            return false;
        }
        let mut title_buf = [0u16; 64];
        // SAFETY: `title_buf` is a writable UTF-16 buffer with its exact length passed.
        let len = unsafe { GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32) };
        if len <= 0 {
            return false;
        }
        let title = String::from_utf16_lossy(&title_buf[..len as usize]);
        title.starts_with("Onomedit")
    }

    struct FindWindowState {
        pid: u32,
        found: HWND,
    }

    unsafe extern "system" fn enum_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is a valid pointer to `FindWindowState` passed from `find_app_window`.
        let state = unsafe { &mut *(lparam as *mut FindWindowState) };
        if !is_onomedit_main_window(hwnd, state.pid) {
            return 1;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `rect` is a valid out-pointer for `GetWindowRect`.
        if unsafe { GetWindowRect(hwnd, &mut rect) } != 0
            && rect.right.saturating_sub(rect.left) > 100
            && rect.bottom.saturating_sub(rect.top) > 20
        {
            state.found = hwnd;
            return 0;
        }
        1
    }

    fn find_app_window() -> HWND {
        let current_pid = std::process::id();
        // SAFETY: Win32 foreground window query with null check before dereferencing.
        let fg = unsafe { GetForegroundWindow() };
        if !fg.is_null() {
            // SAFETY: `fg` is a non-null HWND returned by `GetForegroundWindow`.
            let root = unsafe { GetAncestor(fg, GA_ROOT) };
            let candidate = if root.is_null() { fg } else { root };
            if is_onomedit_main_window(candidate, current_pid) {
                return candidate;
            }
        }
        let mut state = FindWindowState {
            pid: current_pid,
            found: std::ptr::null_mut(),
        };
        // SAFETY: `enum_callback` only mutates `state` for the synchronous duration of `EnumWindows`.
        unsafe {
            EnumWindows(
                Some(enum_callback),
                (&mut state as *mut FindWindowState) as LPARAM,
            );
        }
        state.found
    }

    let hwnd = find_app_window();
    if hwnd.is_null() {
        return false;
    }
    // If the window is currently minimized, defer repaint until it is restored.
    // SAFETY: `hwnd` is a verified non-null window handle owned by this process.
    if unsafe { IsIconic(hwnd) } != 0 {
        return false;
    }
    let dark_value: i32 = i32::from(mode == ThemeMode::Dark);
    let size = std::mem::size_of::<i32>() as u32;
    // SAFETY: `hwnd` is a valid visible non-minimized top-level window owned by this process;
    // `dark_value` is a valid 4-byte BOOL integer for `DwmSetWindowAttribute`. Calling
    // `DefWindowProcW(WM_NCACTIVATE)` directly repaints the Windows 10 non-client title bar
    // synchronously without touching winit's WndProc/focus state or moving keyboard focus.
    unsafe {
        let hr = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_value as *const i32).cast::<c_void>(),
            size,
        );
        if hr < 0 {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1,
                (&dark_value as *const i32).cast::<c_void>(),
                size,
            );
        }
        let _ = SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        let is_active = GetForegroundWindow() == hwnd;
        DefWindowProcW(hwnd, WM_NCACTIVATE, usize::from(!is_active), 0);
        DefWindowProcW(hwnd, WM_NCACTIVATE, usize::from(is_active), 0);
    }
    true
}

#[cfg(not(windows))]
pub(crate) fn refresh_windows_titlebar(_mode: ThemeMode) -> bool {
    true
}

pub(crate) fn card_frame(palette: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.bg_card)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 11))
}

pub(crate) fn subtle_card_frame(palette: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.bg_panel)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 9))
}

pub(crate) fn primary_button(ui: &mut egui::Ui, palette: &Palette, label: &str) -> egui::Response {
    let text = egui::RichText::new(label).color(palette.accent_fg).strong();
    let button = egui::Button::new(text)
        .fill(palette.accent)
        .stroke(Stroke::new(1.0_f32, palette.accent_hover))
        .corner_radius(CornerRadius::same(7));
    ui.add(button)
}

pub(crate) fn danger_button(ui: &mut egui::Ui, palette: &Palette, label: &str) -> egui::Response {
    let text = egui::RichText::new(label).color(palette.danger_fg).strong();
    let button = egui::Button::new(text)
        .fill(palette.danger)
        .stroke(Stroke::new(1.0_f32, palette.danger_hover))
        .corner_radius(CornerRadius::same(7));
    ui.add(button)
}

pub(crate) fn soft_danger_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
) -> egui::Response {
    let text = egui::RichText::new(label).color(palette.danger);
    let button = egui::Button::new(text)
        .fill(palette.danger_soft)
        .stroke(Stroke::new(1.0_f32, palette.danger.linear_multiply(0.45)))
        .corner_radius(CornerRadius::same(7));
    ui.add(button)
}

pub(crate) fn tinted_button(ui: &mut egui::Ui, palette: &Palette, label: &str) -> egui::Response {
    let text = egui::RichText::new(label).color(palette.accent).strong();
    let button = egui::Button::new(text)
        .fill(palette.accent_soft)
        .stroke(Stroke::new(1.0_f32, palette.accent.linear_multiply(0.55)))
        .corner_radius(CornerRadius::same(7));
    ui.add(button)
}

pub(crate) fn badge(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).color(fg).small().strong());
        });
}

pub(crate) fn load_logo_texture(context: &egui::Context) -> Option<egui::TextureHandle> {
    let icon =
        eframe::icon_data::from_png_bytes(include_bytes!("../../assets/onomedit.png")).ok()?;
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    Some(context.load_texture("onomedit_logo", image, egui::TextureOptions::LINEAR))
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn has_fc_list_entries(output: &str) -> bool {
    output
        .lines()
        .any(|line| !line.trim().trim_end_matches(':').trim().is_empty())
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn is_supported_font_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("ttf")
                || ext.eq_ignore_ascii_case("otf")
                || ext.eq_ignore_ascii_case("ttc")
        })
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn parse_fc_match_path(output: &str) -> Option<(PathBuf, u32)> {
    let line = output.lines().find(|line| !line.trim().is_empty())?;
    let (file, index) = line.rsplit_once('\t').unwrap_or((line, ""));
    let path = PathBuf::from(file.trim());
    let index = match index.trim() {
        "" => 0,
        value => value.parse::<u16>().ok()?.into(),
    };
    is_supported_font_path(&path).then_some((path, index))
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn fontconfig_data(bytes: Vec<u8>, index: u32) -> Option<egui::FontData> {
    // egui panics when asked to load a missing face. Check the TTC directory
    // and the selected SFNT header before handing it the font.
    let read_u32 = |offset: usize| {
        Some(u32::from_be_bytes(
            bytes.get(offset..offset + 4)?.try_into().ok()?,
        ))
    };
    let offset = if bytes.starts_with(b"ttcf") {
        if index >= read_u32(8)? {
            return None;
        }
        read_u32(12 + usize::from(u16::try_from(index).ok()?) * 4)? as usize
    } else if index == 0 {
        0
    } else {
        return None;
    };
    let header = bytes.get(offset..)?.get(..12)?;
    if !matches!(&header[..4], b"\0\x01\0\0" | b"OTTO" | b"true") {
        return None;
    }
    let mut data = egui::FontData::from_owned(bytes);
    data.index = index;
    Some(data)
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn linux_user_font_candidates(home: &Path) -> Vec<PathBuf> {
    let user_fonts = home.join(".local/share/fonts");
    vec![
        user_fonts.join("NotoSansCJK-Regular.ttc"),
        user_fonts.join("NotoSansCJKsc-Regular.otf"),
        user_fonts.join("NotoSansSC-Regular.otf"),
        user_fonts.join("NotoSansSC-Regular.ttf"),
        user_fonts.join("SourceHanSansCN-Regular.otf"),
        user_fonts.join("wqy-zenhei.ttc"),
        user_fonts.join("wqy-microhei.ttc"),
    ]
}

#[cfg(all(unix, not(target_os = "macos")))]
fn discover_fontconfig_cjk_font() -> Option<(PathBuf, egui::FontData)> {
    use std::process::Stdio;

    let list_output = match std::process::Command::new("fc-list")
        .args([":lang=zh:outline=true", "file"])
        .stdin(Stdio::null())
        .output()
    {
        Ok(output) => output,
        Err(error) => {
            onomedit_core::debug_event!(
                "gui.theme",
                "fontconfig fc_list unavailable error={}",
                error
            );
            return None;
        }
    };
    if !list_output.status.success() {
        onomedit_core::debug_event!(
            "gui.theme",
            "fontconfig fc_list status={:?}",
            list_output.status.code()
        );
        return None;
    }
    let list_stdout = String::from_utf8_lossy(&list_output.stdout);
    if !has_fc_list_entries(&list_stdout) {
        onomedit_core::debug_event!("gui.theme", "fontconfig fc_list zh_outline_entries=0");
        return None;
    }
    for pattern in [
        "sans-serif:lang=zh-cn:outline=true",
        ":lang=zh:outline=true",
    ] {
        let Ok(match_output) = std::process::Command::new("fc-match")
            .args(["-f", "%{file}\t%{index}\n", pattern])
            .stdin(Stdio::null())
            .output()
        else {
            continue;
        };
        if !match_output.status.success() {
            continue;
        }
        if let Ok(match_stdout) = std::str::from_utf8(&match_output.stdout)
            && let Some((path, index)) = parse_fc_match_path(match_stdout)
            && path.is_file()
            && let Ok(bytes) = fs::read(&path)
            && let Some(data) = fontconfig_data(bytes, index)
        {
            onomedit_core::debug_event!(
                "gui.theme",
                "fontconfig matched pattern={:?} path={} index={}",
                pattern,
                path.display(),
                index
            );
            return Some((path, data));
        }
    }
    onomedit_core::debug_event!("gui.theme", "fontconfig fc_match not_found");
    None
}

#[cfg(windows)]
fn system_font_candidates() -> Vec<PathBuf> {
    vec![
        PathBuf::from(r"C:\Windows\Fonts\msyh.ttc"),
        PathBuf::from(r"C:\Windows\Fonts\msyh.ttf"),
        PathBuf::from(r"C:\Windows\Fonts\simhei.ttf"),
        PathBuf::from(r"C:\Windows\Fonts\simsun.ttc"),
    ]
}

#[cfg(target_os = "macos")]
fn system_font_candidates() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/System/Library/Fonts/PingFang.ttc"),
        PathBuf::from("/System/Library/Fonts/STHeiti Medium.ttc"),
        PathBuf::from("/System/Library/Fonts/STHeiti Light.ttc"),
        PathBuf::from("/System/Library/Fonts/Hiragino Sans GB.ttc"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Songti.ttc"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"),
        PathBuf::from("/Library/Fonts/Arial Unicode.ttf"),
        PathBuf::from("/Library/Fonts/NotoSansCJK-Regular.ttc"),
    ]
}

#[cfg(all(unix, not(target_os = "macos")))]
fn system_font_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        candidates.extend(linux_user_font_candidates(Path::new(&home)));
    }
    candidates.extend([
        PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJKsc-Regular.otf"),
        PathBuf::from("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/usr/share/fonts/noto-cjk/NotoSansCJKsc-Regular.otf"),
        PathBuf::from("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/usr/share/fonts/google-noto-cjk/NotoSansCJKsc-Regular.otf"),
        PathBuf::from("/usr/share/fonts/google-noto-sans-cjk-ttc-fonts/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/usr/share/fonts/noto/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansSC-Regular.ttf"),
        PathBuf::from("/usr/share/fonts/adobe-source-han-sans/SourceHanSansCN-Regular.otf"),
        PathBuf::from("/usr/share/fonts/opentype/source-han-sans/SourceHanSansCN-Regular.otf"),
        PathBuf::from("/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc"),
        PathBuf::from("/usr/share/fonts/wqy-zenhei/wqy-zenhei.ttc"),
        PathBuf::from("/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf"),
        PathBuf::from("/usr/share/fonts/droid/DroidSansFallbackFull.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/arphic/uming.ttc"),
    ]);
    candidates
}

fn load_system_font() -> Option<(&'static str, PathBuf, egui::FontData)> {
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some((path, data)) = discover_fontconfig_cjk_font() {
        return Some(("fontconfig", path, data));
    }
    system_font_candidates().into_iter().find_map(|path| {
        let bytes = fs::read(&path).ok()?;
        Some(("fallback", path, egui::FontData::from_owned(bytes)))
    })
}

pub(crate) fn install_system_font(context: &egui::Context) {
    let Some((source, path, data)) = load_system_font() else {
        onomedit_core::debug_event!("gui.theme", "system_font status=not_found");
        return;
    };
    onomedit_core::debug_event!(
        "gui.theme",
        "system_font status=loaded source={} path={} bytes={}",
        source,
        path.display(),
        data.font.len()
    );
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("onomedit_cjk".to_owned(), data.into());
    // Keep CJK + Latin/digits on the same primary typeface across both families so mixed
    // Chinese and ASCII filenames share an identical baseline without superscript drift.
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, "onomedit_cjk".to_owned());
    }
    context.set_fonts(fonts);
}
