use std::fs;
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

fn system_font_candidates() -> Vec<PathBuf> {
    if cfg!(windows) {
        vec![
            PathBuf::from(r"C:\Windows\Fonts\msyh.ttc"),
            PathBuf::from(r"C:\Windows\Fonts\msyh.ttf"),
            PathBuf::from(r"C:\Windows\Fonts\simhei.ttf"),
            PathBuf::from(r"C:\Windows\Fonts\simsun.ttc"),
        ]
    } else if cfg!(target_os = "macos") {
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
    } else {
        vec![
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc"),
            PathBuf::from(
                "/usr/share/fonts/google-noto-sans-cjk-ttc-fonts/NotoSansCJK-Regular.ttc",
            ),
            PathBuf::from("/usr/share/fonts/noto/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/adobe-source-han-sans/SourceHanSansCN-Regular.otf"),
            PathBuf::from("/usr/share/fonts/opentype/source-han-sans/SourceHanSansCN-Regular.otf"),
            PathBuf::from("/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc"),
            PathBuf::from("/usr/share/fonts/wqy-zenhei/wqy-zenhei.ttc"),
            PathBuf::from("/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/arphic/uming.ttc"),
        ]
    }
}

fn system_mono_font_candidates() -> Vec<PathBuf> {
    if cfg!(windows) {
        vec![
            PathBuf::from(r"C:\Windows\Fonts\CascadiaMono.ttf"),
            PathBuf::from(r"C:\Windows\Fonts\consola.ttf"),
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            PathBuf::from("/System/Library/Fonts/SFNSMono.ttf"),
            PathBuf::from("/System/Library/Fonts/Menlo.ttc"),
        ]
    } else {
        vec![
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
            PathBuf::from("/usr/share/fonts/TTF/JetBrainsMono-Regular.ttf"),
        ]
    }
}

pub(crate) fn install_system_font(context: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut updated = false;

    if let Some(bytes) = system_font_candidates()
        .into_iter()
        .find_map(|path| fs::read(path).ok())
    {
        fonts.font_data.insert(
            "onomedit_cjk".to_owned(),
            egui::FontData::from_owned(bytes).into(),
        );
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, "onomedit_cjk".to_owned());
        }
        updated = true;
    }

    if let Some(bytes) = system_mono_font_candidates()
        .into_iter()
        .find_map(|path| fs::read(path).ok())
    {
        fonts.font_data.insert(
            "onomedit_mono".to_owned(),
            egui::FontData::from_owned(bytes).into(),
        );
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "onomedit_mono".to_owned());
        updated = true;
    }

    if updated {
        context.set_fonts(fonts);
    }
}
